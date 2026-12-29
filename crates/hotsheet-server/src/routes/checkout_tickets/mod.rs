//! Checkout-scoped ticket CRUD and attachment routes.

mod attachments;
mod batch;
pub(crate) use attachments::{
    act_on_checkout_ticket_attachment, act_on_checkout_ticket_attachment_by_name,
    add_checkout_ticket_attachment, checkout_git_ticket, delete_checkout_ticket_attachment,
    get_checkout_ticket_attachment, get_checkout_ticket_attachment_by_name,
    get_checkout_ticket_attachment_original, get_checkout_ticket_attachment_thumbnail,
    put_checkout_ticket_attachment_thumbnail, rename_checkout_ticket_attachment,
    update_checkout_ticket_attachment_annotations, update_checkout_ticket_attachment_markup,
    update_checkout_ticket_attachment_metadata, update_ticket_attachment_annotations,
};
pub(crate) use batch::batch_update_checkout_tickets;

use crate::api_error::ApiError;
use crate::dto::{CloseReq, CreateReq, DuplicateOfReq, UpdateReq};
use crate::external_backlinks::{BacklinkFailure, ExternalDuplicate};
use crate::multistore::StoreEntry;
use crate::routes::checkouts::{checkout_entries, checkout_lookup_error};
use crate::routes::feedback_session::{self, Delivery};
use crate::routes::groups;
use crate::routes::project_tools::checkout_settings;
use crate::routes::providers::{
    connection_disabled, do_provider_close, do_provider_create, do_provider_update,
    provider_for_detail, provider_for_duplicate_backlinks, provider_for_native_id,
    provider_for_purge, provider_for_restore, provider_timing_headers, provider_transfer_error,
    read_provider_detail,
};
use crate::routes::store_scoped::ResolvedTicket;
use crate::routes::ticket_writes::{
    AssignReq, do_assign, do_close, do_create, do_update_with_ticket,
};
use crate::routes::tickets::{NoteDoctorQuery, note_doctor_report};
use crate::routes::tickets::{api_ticket, api_ticket_with_settings, contextualize_api_ticket};
use crate::{AppState, multistore, now, provider_overlay};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use hotsheet_model::{CloseReason, Status, Ticket, Timestamp, Ulid};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::provider::canonical_native_id_matches;
use hotsheet_ticketing::{
    ApiTicket, FsStore, ProjectTicketRef, ProviderError, STORE_METADATA_FILE, TicketProvider,
    TicketQuery, ops,
};
use serde::{Deserialize, Serialize};
use std::path::Path as FsPath;
use std::time::Instant;

#[derive(Deserialize)]
pub(crate) struct CheckoutStoreQuery {
    store: Option<String>,
    source: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct LinkFollowUpReq {
    source: String,
    target: String,
}

/// Retry only the idempotent source relation write after a target was created.
pub(crate) async fn link_checkout_follow_up(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(req): Json<LinkFollowUpReq>,
) -> Result<StatusCode, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(checkout_lookup_error)?;
    let source = ProjectTicketRef::from_qualified(&req.source).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "source must be a qualified ticket reference",
        )
    })?;
    let target = ProjectTicketRef::from_qualified(&req.target).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "target must be a qualified ticket reference",
        )
    })?;
    if target.project_id != checkout.id {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "target project must match the checkout",
        ));
    }
    state
        .checkout_registry
        .resolve_source(&target.project_id, &target.connection_id)
        .map_err(checkout_lookup_error)?;
    let (_, source_connection) = state
        .checkout_registry
        .resolve_source(&source.project_id, &source.connection_id)
        .map_err(checkout_lookup_error)?;
    if source_connection.is_external_provider() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "follow-up relationships are not supported by this source provider",
        ));
    }
    let source_ref = resolve_project_ticket_ref(&state, source, None)?;
    let entry = state.hosted_source(&source_connection).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "follow-up source store is unavailable",
        )
    })?;
    let id = Ulid::from_string(&source_ref.native_id)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid Git source ticket id"))?;
    let updated = ops::add_follow_up(&entry.store, &id, target, now())
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
    state.changed_in(&entry, "updated", &updated);
    Ok(StatusCode::NO_CONTENT)
}

fn settle_created_follow_up_link(
    ticket: &mut ApiTicket,
    result: Result<Ticket, hotsheet_ticketing::StoreError>,
) -> Option<Ticket> {
    match result {
        Ok(updated) => Some(updated),
        Err(error) => {
            // The target exists. Treat creation as successful and expose the exact
            // target so callers can retry only the link (HS2-2Z11A5).
            ticket.follow_up_link_error = Some(format!(
                "source link was not saved: {error}; retry the follow-up link operation using this created target"
            ));
            None
        }
    }
}
/// HS2-TTPF14: the one linked source a requested id names (docs/16 §16.7: "Mutations always
/// route to exactly one connection … ambiguity is an error"). An exact connection id wins; a
/// locator names a source only when exactly one linked source has it, because two
/// connections can reach one locator (a Jira project key on two sites).
pub(crate) fn pick_linked_source(
    sources: Vec<hotsheet_ticketing::checkouts::TicketSource>,
    id: &str,
) -> Result<hotsheet_ticketing::checkouts::TicketSource, ApiError> {
    if let Some(exact) = sources.iter().find(|source| source.connection_id == id) {
        return Ok(exact.clone());
    }
    let mut matching: Vec<_> = sources
        .into_iter()
        .filter(|source| source.locator == id)
        .collect();
    match matching.len() {
        0 => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "requested source is not linked to checkout",
        )),
        1 => Ok(matching.remove(0)),
        _ => {
            let ids = matching
                .iter()
                .map(|source| source.connection_id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(ApiError::new(
                StatusCode::CONFLICT,
                format!(
                    "source '{id}' is ambiguous: {} linked connections use it ({ids}); pass the connection id",
                    matching.len()
                ),
            )
            .with_code("ambiguous_source"))
        }
    }
}

pub(crate) fn checkout_source_for_create(
    state: &AppState,
    reference: &str,
    requested: Option<&str>,
) -> Result<hotsheet_ticketing::checkouts::TicketSource, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(checkout_lookup_error)?;
    let requested = requested.or(checkout.default_source.as_deref());
    if let Some(id) = requested {
        return pick_linked_source(checkout.sources, id);
    }
    Err(ApiError::new(
        StatusCode::CONFLICT,
        "checkout has no default ticket source; specify ?source=<connection-id>",
    ))
}

/// The sources an unqualified ticket id can belong to, each with the native id to ask it
/// for. Local git sources come first and always qualify. A remote provider qualifies only
/// when `id` has that provider's native shape (an issue number, or a Jira key of its
/// project), so a git slug or ULID never costs a third-party network call (HS2-FXGKBD).
fn unqualified_candidates(
    sources: Vec<hotsheet_ticketing::checkouts::TicketSource>,
    id: &str,
) -> Vec<(hotsheet_ticketing::checkouts::TicketSource, String)> {
    let (local, remote): (Vec<_>, Vec<_>) = sources
        .into_iter()
        .partition(|source| source.is_native_store());
    local
        .into_iter()
        .map(|source| (source, id.to_string()))
        .chain(remote.into_iter().filter_map(|source| {
            let native_id =
                hotsheet_extsync::unqualified_native_id(&source.provider, &source.locator, id)?;
            Some((source, native_id))
        }))
        .collect()
}

pub(crate) fn checkout_ticket_owner(
    state: &AppState,
    reference: &str,
    id: &str,
) -> Result<(hotsheet_ticketing::checkouts::TicketSource, String), ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(checkout_lookup_error)?;
    if let Some((connection_id, native_id)) = id.split_once(':') {
        match state
            .checkout_registry
            .resolve_source(reference, connection_id)
        {
            Ok((_, source)) => return Ok((source, native_id.to_string())),
            Err(hotsheet_ticketing::checkouts::CheckoutError::NotFound(_)) => {}
            Err(error) => {
                return Err(ApiError::new(StatusCode::CONFLICT, error.to_string()));
            }
        }
    }
    let mut found = Vec::new();
    let mut unavailable = None;
    for (source, native_id) in unqualified_candidates(checkout.sources, id) {
        let exists = if source.is_native_store() {
            state
                .host
                .get(&source.connection_id)
                .map(|entry| entry.resolve(&native_id))
                .transpose()?
                .flatten()
                .is_some()
        } else {
            match probe_provider_source(state, &source.connection_id, &native_id) {
                Ok(ticket) => ticket.is_some(),
                // A source that could not answer only matters when no other source owns the id.
                Err(error) => {
                    unavailable.get_or_insert(error);
                    false
                }
            }
        };
        if exists {
            found.push((source, native_id));
        }
    }
    match found.as_slice() {
        [(source, native_id)] => Ok((source.clone(), native_id.clone())),
        [] => Err(unavailable.unwrap_or_else(|| ApiError::not_found(id))),
        _ => Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("ticket {id} is ambiguous across checkout sources; use its qualified id"),
        )),
    }
}

pub(crate) fn resolve_project_ticket_ref(
    state: &AppState,
    reference: ProjectTicketRef,
    expected_checkout: Option<&str>,
) -> Result<ProjectTicketRef, ApiError> {
    let (checkout, source) = state
        .checkout_registry
        .resolve_source(&reference.project_id, &reference.connection_id)
        .map_err(checkout_lookup_error)?;
    if expected_checkout.is_some_and(|expected| checkout.id != expected) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "the duplicate target must belong to the source checkout",
        ));
    }
    let native_id = if source.is_native_store() {
        let entry = state.hosted_source(&source).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                format!("checkout links an unhosted git source: {}", source.locator),
            )
        })?;
        entry
            .resolve(&reference.native_id)?
            .ok_or_else(|| ApiError::not_found(&reference.qualified()))?
            .id
            .to_string()
    } else {
        let canonical = provider_for_native_id(state, &source.connection_id)?
            .resolve_native_id(&reference.native_id)
            .map_err(provider_transfer_error)?;
        if !canonical_native_id_matches(&source.provider, &reference.native_id, &canonical) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "provider returned an unrelated native id",
            ));
        }
        canonical
    };
    Ok(ProjectTicketRef {
        project_id: checkout.id,
        connection_id: source.connection_id,
        native_id,
    })
}

pub(crate) async fn create_checkout_ticket(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(q): Query<CheckoutStoreQuery>,
    Json(mut req): Json<CreateReq>,
) -> Result<(StatusCode, Json<ApiTicket>), ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let source = checkout_source_for_create(
        &state,
        &reference,
        q.source.as_deref().or(q.store.as_deref()),
    )?;
    // Resolve and verify a Git source before creating the target. External source providers
    // cannot persist this relationship, so reject them explicitly (HS2-2Z11A5).
    let follow_up_source = req
        .follow_up_to
        .as_deref()
        .map(|raw| {
            let parsed = ProjectTicketRef::from_qualified(raw).ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "follow_up_to must be a qualified ticket reference",
                )
            })?;
            let (_, source) = state
                .checkout_registry
                .resolve_source(&parsed.project_id, &parsed.connection_id)
                .map_err(checkout_lookup_error)?;
            if source.is_external_provider() {
                return Err(ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "follow-up relationships are not supported by this source provider",
                ));
            }
            let source_ref = resolve_project_ticket_ref(&state, parsed, None)?;
            let entry = state.hosted_source(&source).ok_or_else(|| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    "follow-up source store is unavailable",
                )
            })?;
            let id = Ulid::from_string(&source_ref.native_id).map_err(|_| {
                ApiError::new(StatusCode::BAD_REQUEST, "invalid Git source ticket id")
            })?;
            Ok::<_, ApiError>((entry, id))
        })
        .transpose()?;
    // The checkout route owns the relation write; the provider adapter receives only
    // fields it can authoritatively create in the target provider.
    req.follow_up_to = None;
    // HS2-PDSHNN, HS2-9KZSD4: a project is one group namespace across its Git sources,
    // named by the checkout's registry; a name resolves to (or creates) its group id.
    if source.is_native_store() && req.group.is_some() {
        req.group =
            groups::resolve_for_checkout(&state, &reference, req.group.take().map(Some))?.flatten();
        req.group_resolved = true;
    } else if req.group.is_some() {
        let (group, resolved) = groups::resolve_for_checkout_provider(
            &state,
            &reference,
            &source.connection_id,
            req.group.take().map(Some),
        )?;
        req.group = group.flatten();
        req.group_resolved = resolved;
    }
    // HS2-A820C1: a milestone title resolves through the checkout's registry; an unknown
    // title is refused (a link never creates a milestone).
    if source.is_native_store() && req.milestone.is_some() {
        req.milestone = crate::routes::milestones::resolve_link_for_checkout(
            &state,
            &reference,
            req.milestone.take().map(Some),
        )?
        .flatten();
        req.milestone_resolved = true;
    }
    let mut ticket = if source.is_native_store() {
        let entry = state.hosted_source(&source).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                format!("checkout links an unhosted git source: {}", source.locator),
            )
        })?;
        do_create(&state, &entry, req)?
    } else {
        do_provider_create(&state, &source.connection_id, req)?
    };
    if let Some((entry, source_id)) = follow_up_source {
        let target = ProjectTicketRef {
            project_id: checkout.id,
            connection_id: ticket.connection_id.clone(),
            native_id: ticket.native_id.clone(),
        };
        if let Some(updated) = settle_created_follow_up_link(
            &mut ticket,
            ops::add_follow_up(&entry.store, &source_id, target, now()),
        ) {
            state.changed_in(&entry, "updated", &updated);
        }
    }
    Ok((
        StatusCode::CREATED,
        Json(contextualize_api_ticket(ticket, &settings)?),
    ))
}

#[cfg(test)]
mod follow_up_recovery_tests {
    use super::*;
    use hotsheet_model::Timestamp;
    use hotsheet_ticketing::{NewTicket, StoreMetadata};

    #[test]
    fn hs2_2z11a5_link_failure_returns_created_target_and_repair_does_not_create_again() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        let create = |title: &str| {
            ops::create(
                &store,
                Ulid::new(),
                "HS",
                Timestamp::from("2026-10-28T00:00:00Z"),
                NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let source = create("Source");
        let target = create("Target");
        let mut response = ApiTicket::from_provider(&target, "git", None);
        let injected =
            hotsheet_ticketing::StoreError::Io(std::io::Error::other("injected link failure"));
        assert!(settle_created_follow_up_link(&mut response, Err(injected)).is_none());
        assert_eq!(response.id, target.id.to_string());
        assert!(
            response
                .follow_up_link_error
                .as_deref()
                .unwrap()
                .contains("retry")
        );
        assert!(store.read_ticket(&source.id).unwrap().follow_ups.is_empty());
        let reference = ProjectTicketRef {
            project_id: "project".into(),
            connection_id: "git".into(),
            native_id: target.id.to_string(),
        };
        for _ in 0..2 {
            ops::add_follow_up(
                &store,
                &source.id,
                reference.clone(),
                Timestamp::from("2026-10-28T00:01:00Z"),
            )
            .unwrap();
        }
        assert_eq!(
            store.read_ticket(&source.id).unwrap().follow_ups,
            vec![reference]
        );
        assert_eq!(store.read_ticket(&target.id).unwrap().id, target.id);
    }
}
type CheckoutTicket = (
    hotsheet_ticketing::checkouts::Checkout,
    hotsheet_ticketing::checkouts::TicketSource,
    ResolvedTicket,
);

/// Resolve ownership and retain the fetched payload. A successful qualified reference
/// reads its checkout/source once; an unqualified reference reads each candidate once
/// while preserving ambiguity detection (including remote providers).
pub(crate) fn resolve_checkout_ticket(
    state: &AppState,
    reference: &str,
    id: &str,
) -> Result<CheckoutTicket, ApiError> {
    resolve_checkout_ticket_with_git_read(state, reference, id, CheckoutGitRead::Host)
}

#[derive(Clone, Copy)]
enum CheckoutGitRead {
    Host,
    ReadOnly,
}

fn resolve_checkout_ticket_with_git_read(
    state: &AppState,
    reference: &str,
    id: &str,
    git_read: CheckoutGitRead,
) -> Result<CheckoutTicket, ApiError> {
    state.retire_detached_installed_sources();
    if let Some((connection_id, native_id)) = id.split_once(':') {
        match state
            .checkout_registry
            .resolve_source(reference, connection_id)
        {
            Ok((checkout, source)) => {
                let ticket = read_checkout_ticket_source(
                    state, &checkout, &source, native_id, true, git_read,
                )?
                .ok_or_else(|| ApiError::not_found(id))?;
                return Ok((checkout, source, ticket));
            }
            Err(hotsheet_ticketing::checkouts::CheckoutError::NotFound(_)) => {}
            Err(error) => return Err(ApiError::new(StatusCode::CONFLICT, error.to_string())),
        }
    }
    let (checkout, _) = checkout_settings(state, reference)?;
    let mut found = None;
    let mut unavailable = None;
    for (source, native_id) in unqualified_candidates(checkout.sources.clone(), id) {
        // A source that could not answer only matters when no other source owns the id.
        let ticket = match read_checkout_ticket_source(
            state, &checkout, &source, &native_id, false, git_read,
        ) {
            Ok(ticket) => ticket,
            Err(error) => {
                unavailable.get_or_insert(error);
                None
            }
        };
        if let Some(ticket) = ticket {
            if found.is_some() {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    format!(
                        "ticket {id} is ambiguous across checkout sources; use its qualified id"
                    ),
                ));
            }
            found = Some((source, ticket));
        }
    }
    let (source, ticket) =
        found.ok_or_else(|| unavailable.unwrap_or_else(|| ApiError::not_found(id)))?;
    Ok((checkout, source, ticket))
}

fn read_checkout_ticket_source(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    source: &hotsheet_ticketing::checkouts::TicketSource,
    id: &str,
    required: bool,
    git_read: CheckoutGitRead,
) -> Result<Option<ResolvedTicket>, ApiError> {
    if source.provider == "git" {
        let entry = match git_read {
            CheckoutGitRead::Host => state.hosted_source(source),
            CheckoutGitRead::ReadOnly => state.host.get(&source.connection_id),
        };
        if let Some(entry) = entry {
            let Some(ticket) = entry.resolve(id)? else {
                return Ok(None);
            };
            let store = multistore::store_url_id(&entry.store);
            let mut api = ApiTicket::from_provider(&ticket, &store, None);
            crate::routes::tickets::apply_detail_phase_estimate(&entry, &ticket, &mut api)?;
            crate::routes::tickets::apply_detail_claim_standing(&entry, &mut api);
            return Ok(Some(ResolvedTicket { ticket: api, store }));
        }
        if let CheckoutGitRead::ReadOnly = git_read {
            // A backlink GET may have been addressed by an unqualified id. Resolve
            // it across linked stores without turning a probe into an open project.
            let store = checkout
                .verified_git_source(&source.connection_id)
                .map_err(checkout_lookup_error)?;
            return Ok(ops::resolve(&store, id)?.map(|ticket| ResolvedTicket {
                ticket: ApiTicket::from_provider(&ticket, &source.connection_id, None),
                store: source.connection_id.clone(),
            }));
        }
        return if required {
            Err(ApiError::new(
                StatusCode::CONFLICT,
                "checkout links an unhosted git source",
            ))
        } else {
            Ok(None)
        };
    }
    // A qualified reference names this source explicitly, so say why it cannot be read.
    if required && connection_disabled(state, &source.connection_id)? {
        return Err(provider_transfer_error(
            hotsheet_ticketing::ProviderError::Disabled {
                connection_id: source.connection_id.clone(),
            },
        ));
    }
    let ticket = if hotsheet_extsync::is_installed_source(&source.provider) {
        match state.read_installed_source(&checkout.id, &source.connection_id, |provider| {
            provider.get(id)
        }) {
            Ok(ticket) => Some(ticket),
            Err(ProviderError::NotFound { .. } | ProviderError::InvalidNativeId { .. }) => None,
            Err(error) => return Err(provider_transfer_error(error)),
        }
    } else {
        probe_provider_source(state, &source.connection_id, id)?
    };
    Ok(ticket.map(|ticket| ResolvedTicket {
        store: source.connection_id.clone(),
        ticket,
    }))
}

/// Read `id` from an external provider source. `None` when the source does not hold it,
/// including an id the provider cannot represent: a git ULID is never a GitHub issue number,
/// so probing every linked source for an unqualified id must not fail on that (HS2-GKERTK).
fn probe_provider_source(
    state: &AppState,
    connection_id: &str,
    id: &str,
) -> Result<Option<ApiTicket>, ApiError> {
    // A disabled source is not read, so for an unqualified probe it holds nothing (HS2-SF6W34).
    if connection_disabled(state, connection_id)? {
        return Ok(None);
    }
    let provider = provider_for_detail(state, connection_id)?;
    let result = read_provider_detail(state, provider.as_ref(), connection_id, id);
    match result {
        Ok(ticket) => Ok(Some(ticket)),
        Err(provider_overlay::OverlayReadError::Provider(
            hotsheet_ticketing::ProviderError::NotFound { .. }
            | hotsheet_ticketing::ProviderError::InvalidNativeId { .. },
        )) => Ok(None),
        Err(error) => Err(provider_transfer_error(error)),
    }
}

pub(crate) async fn get_checkout_ticket(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<CheckoutTicketDetail>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let (checkout, source, mut resolved) = resolve_checkout_ticket(&state, &reference, &id)?;
        resolved.ticket = contextualize_api_ticket(resolved.ticket, &checkout.settings())?;
        // HS2-T0ENZG: a provider ticket shows its bound process claim like a list row.
        if source.provider != "git" {
            let native = resolved.ticket.native_id.clone();
            let claims = crate::provider_process_claims::ticket_view_claims(
                &state,
                std::path::Path::new(&checkout.root),
                &source.connection_id,
                &[native.as_str()],
            );
            if let Some(display) = claims.get(&native) {
                crate::provider_process_claims::apply_ticket_view_claim(
                    &mut resolved.ticket,
                    display,
                );
            }
        }
        Ok(Json(checkout_ticket_detail(&state, &checkout.id, resolved)))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

#[derive(Serialize)]
pub(crate) struct CheckoutTicketDetail {
    #[serde(flatten)]
    pub(crate) resolved: ResolvedTicket,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkout_phase_estimate_ms: Option<u64>,
}

fn checkout_ticket_detail(
    state: &AppState,
    reference: &str,
    resolved: ResolvedTicket,
) -> CheckoutTicketDetail {
    let checkout_phase_estimate_ms = checkout_phase_estimate(state, reference, &resolved.ticket);
    CheckoutTicketDetail {
        resolved,
        checkout_phase_estimate_ms,
    }
}

fn checkout_phase_estimate(state: &AppState, reference: &str, ticket: &ApiTicket) -> Option<u64> {
    if ticket.status != Status::Started
        || ticket.started_phase_since.is_none()
        || ticket.claimed_by.as_deref().is_none_or(str::is_empty)
    {
        return None;
    }
    let expiry = Timestamp::new(ticket.claim_lease_expires_at.as_deref()?).instant()?;
    if expiry <= time::OffsetDateTime::now_utc() {
        return None;
    }

    // Same Git source set and per-ticket sample rule as the explicit checkout phase report.
    // An unavailable store or index leaves the optional estimate absent, so a readable
    // ticket can still use its claim ETA.
    let phase = ticket.started_phase?;
    let mut samples = Vec::new();
    for (_, entry) in checkout_entries(state, reference).ok()? {
        samples.extend(
            entry
                .read_index(|index| index.completed_phase_durations(phase))
                .ok()?,
        );
    }
    hotsheet_ticketing::phase_timing::median_ms(samples)
}

pub(crate) async fn get_checkout_ticket_note_doctor(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Query(query): Query<NoteDoctorQuery>,
) -> Result<Json<hotsheet_model::note_doctor::NoteDoctorReport>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let (_, source, resolved) = resolve_checkout_ticket(&state, &reference, &id)?;
        if source.provider != "git" {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "note doctor is unsupported by this source provider",
            ));
        }
        let entry = state
            .hosted_source(&source)
            .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "source store is unavailable"))?;
        let ticket_id = Ulid::from_string(&resolved.ticket.id)
            .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        let ticket = entry
            .store
            .read_ticket(&ticket_id)
            .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        Ok(Json(note_doctor_report(&ticket, query)?))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

#[derive(Debug, Serialize)]
pub(crate) struct DuplicateBacklink {
    reference: String,
    project_id: String,
    project_name: String,
    connection_id: String,
    pub(crate) native_id: String,
    qualified_id: String,
    pub(crate) slug: String,
    pub(crate) title: String,
}

#[derive(Debug, Serialize)]
struct DuplicateBacklinkProject {
    project_id: String,
    project_name: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct DuplicateBacklinkResponse {
    pub(crate) backlinks: Vec<DuplicateBacklink>,
    inaccessible_projects: Vec<DuplicateBacklinkProject>,
}

fn duplicate_reference_matches(reference: &str, target: &ProjectTicketRef) -> bool {
    if let Some(exact) = ProjectTicketRef::from_qualified(reference) {
        return exact == *target;
    }
    reference == target.native_id
}

/// Whether a store ticket is a duplicate close of `target`, the authoritative check for
/// both an indexed candidate row and an unindexed scan.
fn is_duplicate_of(ticket: &Ticket, target: &ProjectTicketRef) -> bool {
    ticket.close_reason == Some(CloseReason::Duplicate)
        && ticket
            .duplicate_of
            .as_deref()
            .is_some_and(|reference| duplicate_reference_matches(reference, target))
}

/// The duplicate backlinks in one linked Git store. A read never hosts the store
/// (HS2-V7NK9T): hosting starts a watcher and sync loop that only explicit open and host
/// actions own, and a store hosted here would sit outside `project_hosted`, where the
/// unhost sweep never releases it. A store that is already hosted answers from its
/// maintained reverse index; any other store is scanned once from its files and dropped.
fn git_duplicate_backlink_rows(
    state: &AppState,
    locator: &str,
    target: &ProjectTicketRef,
) -> Result<Vec<hotsheet_index::DuplicateBacklinkRow>, ApiError> {
    let store = FsStore::open_without_maintenance(locator)?;
    if let Some(entry) = state.host.get(&multistore::store_url_id(&store)) {
        let rows = entry
            .index
            .lock_or_recover()
            .duplicate_backlinks(&target.qualified(), &target.native_id)?;
        // A watcher retains the last healthy index row for corrupt files. Validate only
        // indexed matches, outside the index lock, to retain the old resilient scan's
        // omission of corrupt or removed sources.
        return Ok(rows
            .into_iter()
            .filter_map(|mut row| {
                let id = Ulid::from_string(&row.id).ok()?;
                let ticket = entry.store.read_ticket(&id).ok()?;
                if !is_duplicate_of(&ticket, target) {
                    return None;
                }
                row.slug = ticket.slug;
                row.title = ticket.title;
                Some(row)
            })
            .collect());
    }
    // Keep the boundary checks hosting would have applied, so an unreadable or
    // unsupported store still reports its project as inaccessible.
    store
        .metadata()
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
    hotsheet_ticketing::store_git::admit_store(
        store.root(),
        hotsheet_ticketing::store_git::StoreRole::TicketSource,
    )
    .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
    // Corrupt files are omitted, matching the indexed path above.
    Ok(store
        .list_tickets_resilient()?
        .tickets
        .into_iter()
        .filter(|ticket| is_duplicate_of(ticket, target))
        .map(|ticket| hotsheet_index::DuplicateBacklinkRow {
            id: ticket.id.to_string(),
            slug: ticket.slug,
            title: ticket.title,
        })
        .collect())
}

pub(crate) async fn get_checkout_ticket_duplicate_backlinks(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<DuplicateBacklinkResponse>, ApiError> {
    let (backlinks, inaccessible_projects) = tokio::task::spawn_blocking(move || {
        let (checkout, source, resolved) = resolve_checkout_ticket_with_git_read(
            &state,
            &reference,
            &id,
            CheckoutGitRead::ReadOnly,
        )?;
        // A remembered checkout may outlive its working directory. It has no usable
        // backlinks while absent, and should not warn on every ticket.
        if !FsPath::new(&checkout.root).is_dir() {
            return Ok((Vec::new(), Vec::new()));
        }
        let target = ProjectTicketRef {
            project_id: checkout.id.clone(),
            connection_id: source.connection_id,
            native_id: resolved.ticket.native_id,
        };
        // Only this checkout's sources participate (HS2-G0X8KH). Hosted sources query
        // maintained indexes; unhosted Git sources are scanned without hosting them
        // (HS2-V7NK9T). No host-registry lock spans indexing or file I/O.
        let mut backlinks = Vec::new();
        let mut inaccessible_projects = Vec::new();
        let mut inaccessible = false;
        for source in &checkout.sources {
            let tickets = if source.provider == "git" {
                // A directory can be recreated after a remembered temporary checkout is
                // deleted (for example by an old setup tool) without recreating its HS2
                // ticket store. A locator without HS2 metadata is no longer a searchable
                // source, not a transient lookup failure that should warn on every ticket.
                if !FsPath::new(&source.locator)
                    .join(STORE_METADATA_FILE)
                    .is_file()
                {
                    continue;
                }
                let indexed = git_duplicate_backlink_rows(&state, &source.locator, &target);
                match indexed {
                    Ok(rows) => {
                        for row in rows {
                            let source_reference = ProjectTicketRef {
                                project_id: checkout.id.clone(),
                                connection_id: source.connection_id.clone(),
                                native_id: row.id.clone(),
                            };
                            backlinks.push(DuplicateBacklink {
                                reference: source_reference.qualified(),
                                project_id: checkout.id.clone(),
                                project_name: checkout.alias.clone(),
                                connection_id: source.connection_id.clone(),
                                qualified_id: format!("{}:{}", source.connection_id, row.id),
                                native_id: row.id,
                                slug: row.slug,
                                title: row.title,
                            });
                        }
                        continue;
                    }
                    Err(_) => {
                        inaccessible = true;
                        continue;
                    }
                }
            } else if connection_disabled(&state, &source.connection_id).unwrap_or(false) {
                // Disabled sources are not read; they are not "inaccessible" (HS2-SF6W34).
                continue;
            } else {
                match state.external_backlinks.read(
                    &source.connection_id,
                    || {
                        provider_for_duplicate_backlinks(&state, &source.connection_id)
                            .map_err(BacklinkFailure::admission)
                    },
                    |provider| {
                        let rows = provider
                            .query(&TicketQuery::default())
                            .map_err(BacklinkFailure::query)?;
                        Ok(rows
                            .into_iter()
                            .filter_map(ExternalDuplicate::from_ticket)
                            .collect())
                    },
                ) {
                    Ok(tickets) => tickets,
                    Err(_) => {
                        inaccessible = true;
                        continue;
                    }
                }
            };
            for ticket in tickets.iter() {
                if !duplicate_reference_matches(&ticket.duplicate_of, &target) {
                    continue;
                }
                let source_reference = ProjectTicketRef {
                    project_id: checkout.id.clone(),
                    connection_id: ticket.connection_id.clone(),
                    native_id: ticket.native_id.clone(),
                };
                backlinks.push(DuplicateBacklink {
                    reference: source_reference.qualified(),
                    project_id: checkout.id.clone(),
                    project_name: checkout.alias.clone(),
                    connection_id: ticket.connection_id.clone(),
                    native_id: ticket.native_id.clone(),
                    qualified_id: ticket.qualified_id.clone(),
                    slug: ticket.slug.clone(),
                    title: ticket.title.clone(),
                });
            }
        }
        if inaccessible {
            inaccessible_projects.push(DuplicateBacklinkProject {
                project_id: checkout.id,
                project_name: checkout.alias,
            });
        }
        backlinks.sort_by(|left, right| {
            left.project_name
                .cmp(&right.project_name)
                .then(left.slug.cmp(&right.slug))
                .then(left.reference.cmp(&right.reference))
        });
        backlinks.dedup_by(|left, right| left.reference == right.reference);
        Ok::<_, ApiError>((backlinks, inaccessible_projects))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    Ok(Json(DuplicateBacklinkResponse {
        backlinks,
        inaccessible_projects,
    }))
}
pub(crate) async fn update_checkout_ticket(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(mut req): Json<UpdateReq>,
) -> Result<(HeaderMap, Json<CheckoutUpdateResult>), ApiError> {
    let started = Instant::now();
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let (source, native_id) = checkout_ticket_owner(&state, &reference, &id)?;
    if source.provider != "git" {
        if req.ai_feedback.is_none() {
            let (group, resolved) = groups::resolve_for_checkout_provider(
                &state,
                &reference,
                &source.connection_id,
                req.group.take(),
            )?;
            req.group = group;
            req.group_resolved = resolved;
        }
        // HS2-H9Z9KZ: the same trigger as a Git note, delivered best-effort.
        let notify = req.note.as_deref().is_some_and(|note| !note.is_empty())
            && req.note_id.is_none()
            && req.ai_feedback.is_none();
        // Providers such as GitHub read comments back without an actor; the request decides.
        let request_human = crate::api_error::parse_actor(req.actor.as_ref())
            .ok()
            .flatten()
            .is_some_and(|actor| actor.role == hotsheet_model::AttachmentActorRole::Human);
        let (ticket, timing) = do_provider_update(
            &state,
            &source.connection_id,
            Some(&checkout.id),
            &native_id,
            req,
        )?;
        let feedback_delivery = if notify {
            feedback_session::after_provider_note(
                &state,
                &checkout,
                &source.connection_id,
                &ticket,
                request_human,
            )
            .await
        } else {
            None
        };
        return Ok((
            provider_timing_headers(timing, started.elapsed()),
            Json(CheckoutUpdateResult {
                detail: checkout_ticket_detail(
                    &state,
                    &checkout.id,
                    ResolvedTicket {
                        store: source.connection_id.clone(),
                        ticket: contextualize_api_ticket(ticket, &settings)?,
                    },
                ),
                feedback_delivery,
            }),
        ));
    }
    let entry = state.hosted_source(&source).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "checkout links an unhosted git source",
        )
    })?;
    let notify = req.note.as_deref().is_some_and(|note| !note.is_empty())
        && req.note_id.is_none()
        && req.ai_feedback.is_none();
    // HS2-PDSHNN, HS2-9KZSD4: a project is one group namespace across its Git sources,
    // named by the checkout's registry; a name resolves to (or creates) its group id.
    if matches!(req.group, Some(Some(_))) && req.ai_feedback.is_none() {
        req.group = groups::resolve_for_checkout(&state, &reference, req.group.take())?;
        req.group_resolved = true;
    }
    // HS2-A820C1: the milestone resolves through the checkout's registry.
    if matches!(req.milestone, Some(Some(_))) && req.ai_feedback.is_none() {
        req.milestone = crate::routes::milestones::resolve_link_for_checkout(
            &state,
            &reference,
            req.milestone.take(),
        )?;
        req.milestone_resolved = true;
    }
    let (mut api, ticket) = do_update_with_ticket(&state, &entry, &native_id, req, true)?;
    let feedback_delivery = if notify {
        feedback_session::after_human_note(
            &state,
            &checkout,
            &source.connection_id,
            &entry,
            &ticket,
        )
        .await
    } else {
        None
    };
    if matches!(feedback_delivery, Some(Delivery::Sent { .. })) {
        let mut refreshed = api_ticket(
            &entry,
            &entry
                .resolve(&native_id)?
                .ok_or_else(|| ApiError::not_found(&native_id))?,
        )?;
        refreshed.warnings = api.warnings;
        refreshed.follow_up_link_error = api.follow_up_link_error;
        api = refreshed;
    }
    Ok((
        HeaderMap::new(),
        Json(CheckoutUpdateResult {
            detail: checkout_ticket_detail(
                &state,
                &checkout.id,
                ResolvedTicket {
                    store: multistore::store_url_id(&entry.store),
                    ticket: contextualize_api_ticket(api, &settings)?,
                },
            ),
            feedback_delivery,
        }),
    ))
}

#[derive(Serialize)]
pub(crate) struct CheckoutUpdateResult {
    #[serde(flatten)]
    detail: CheckoutTicketDetail,
    #[serde(skip_serializing_if = "Option::is_none")]
    feedback_delivery: Option<Delivery>,
}

pub(crate) async fn delete_checkout_ticket_note(
    State(state): State<AppState>,
    Path((reference, id, note_id)): Path<(String, String, String)>,
) -> Result<Json<ResolvedTicket>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let (entry, ticket) = checkout_git_ticket(&state, &reference, &id)?;
    let note_id = Ulid::from_string(&note_id)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid note ULID"))?;
    let updated = ops::delete_note(&entry.store, &ticket.id, &note_id, now())?;
    state.changed_in(&entry, "updated", &updated);
    Ok(Json(ResolvedTicket {
        store: multistore::store_url_id(&entry.store),
        ticket: api_ticket_with_settings(&entry, &updated, &settings)?,
    }))
}
pub(crate) async fn close_checkout_ticket(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(mut req): Json<CloseReq>,
) -> Result<Json<ResolvedTicket>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let source_project = checkout.id.clone();
    let settings = checkout.settings();
    let (source, native_id) = checkout_ticket_owner(&state, &source_project, &id)?;
    if let Some(DuplicateOfReq::Legacy(raw)) = &req.duplicate_of
        && let Some(target) = ProjectTicketRef::from_qualified(raw)
    {
        req.duplicate_of = Some(DuplicateOfReq::Qualified(target));
    }
    if source.provider != "git" {
        let target = match req.duplicate_of.take() {
            Some(DuplicateOfReq::Legacy(reference)) => {
                let (_, target_source, resolved) =
                    resolve_checkout_ticket(&state, &source_project, &reference)?;
                Some(ProjectTicketRef {
                    project_id: source_project.clone(),
                    connection_id: target_source.connection_id,
                    native_id: resolved.ticket.native_id,
                })
            }
            Some(DuplicateOfReq::Qualified(reference)) => Some(resolve_project_ticket_ref(
                &state,
                reference,
                Some(&source_project),
            )?),
            None => None,
        };
        if target.as_ref().is_some_and(|target| {
            target.connection_id == source.connection_id && target.native_id == native_id
        }) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "a ticket cannot be a duplicate of itself",
            ));
        }
        // The same completion rules as the provider-scoped close route (HS2-Z0VYZ5).
        let ticket = do_provider_close(
            &state,
            &source.connection_id,
            Some(&source_project),
            &native_id,
            &req,
            target.map(|target| target.qualified()),
        )?;
        return Ok(Json(ResolvedTicket {
            store: source.connection_id,
            ticket: contextualize_api_ticket(ticket, &settings)?,
        }));
    }
    let entry = state.hosted_source(&source).ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "checkout links an unhosted git source",
        )
    })?;
    Ok(Json(ResolvedTicket {
        store: multistore::store_url_id(&entry.store),
        ticket: contextualize_api_ticket(
            do_close(&state, &entry, &native_id, Some(&source_project), req)?,
            &settings,
        )?,
    }))
}
/// Restore a Trash ticket to its pre-deletion status (HS2-MWDR19). A provider with its own
/// restorable Trash (GitHub Issues GH-5, GitLab HS2-DBKM89, Jira HS2-73Z1R8) restores
/// natively; any other provider refuses by capability name.
pub(crate) async fn restore_checkout_ticket(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<ResolvedTicket>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let (source, native_id) = checkout_ticket_owner(&state, &reference, &id)?;
    if source.provider != "git" {
        let ticket = provider_for_restore(&state, &source.connection_id)?
            .restore(&native_id, now())
            .map_err(provider_transfer_error)?;
        state.external_backlinks.invalidate(&source.connection_id);
        return Ok(Json(ResolvedTicket {
            store: source.connection_id,
            ticket: contextualize_api_ticket(ticket, &settings)?,
        }));
    }
    let (entry, ticket) = checkout_git_ticket(&state, &reference, &id)?;
    Ok(Json(ResolvedTicket {
        store: multistore::store_url_id(&entry.store),
        ticket: contextualize_api_ticket(
            do_restore(&state, &entry, &ticket.id.to_string())?,
            &settings,
        )?,
    }))
}

fn do_restore(state: &AppState, entry: &StoreEntry, id: &str) -> Result<ApiTicket, ApiError> {
    let ticket = entry.resolve(id)?.ok_or_else(|| ApiError::not_found(id))?;
    let restored = ops::restore(&entry.store, &ticket.id, now())?;
    state.changed_in(entry, "updated", &restored);
    api_ticket(entry, &restored)
}

/// Empty the checkout's Trash: git sources purge their files; an external provider
/// permanently deletes each Trash ticket only where its credentials allow it (GH-5). A ticket
/// the provider kept is listed under `retained` with the reason, never counted as purged.
pub(crate) async fn empty_checkout_trash(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let entries = checkout_entries(&state, &reference)?;
    let (checkout, _) = checkout_settings(&state, &reference)?;
    let providers = checkout
        .sources
        .into_iter()
        .filter(|source| source.provider != "git")
        .collect::<Vec<_>>();
    if entries.is_empty() && providers.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "this checkout has no git-backed Hot Sheet Trash capability",
        ));
    }
    let mut purged = Vec::new();
    for (_, entry) in entries {
        for ticket in ops::purge_trash(&entry.store, &now(), 0)? {
            state.removed_in(&entry, &ticket);
            purged.push(ticket.slug);
        }
    }
    let mut retained = Vec::new();
    let mut unavailable = Vec::new();
    for source in providers {
        // A disabled source is never contacted (HS2-SF6W34), so it has nothing to empty.
        if connection_disabled(&state, &source.connection_id)? {
            continue;
        }
        // One unreachable provider must not hide what the others already removed.
        let report = provider_for_purge(&state, &source.connection_id).and_then(|provider| {
            hotsheet_ticketing::purge_provider_trash(provider.as_ref(), &now(), None)
                .map_err(provider_transfer_error)
        });
        match report {
            Ok(report) => {
                purged.extend(report.purged);
                retained.extend(report.retained);
            }
            Err(error) => unavailable.push(serde_json::json!({
                "connection_id": source.connection_id,
                "message": error.message,
            })),
        }
    }
    Ok(Json(serde_json::json!({
        "purged": purged.len(),
        "tickets": purged,
        "retained": retained,
        "unavailable": unavailable,
    })))
}

#[derive(Deserialize)]
pub(crate) struct TrashPurgePreviewQuery {
    days: u32,
}

/// How many Trash tickets applying a `days` retention would purge right now, across the
/// checkout's git ticket sources (HS2-KPD942). A checkout without git Trash previews zero.
pub(crate) async fn preview_checkout_trash_purge(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<TrashPurgePreviewQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut count = 0;
    for (_, entry) in checkout_entries(&state, &reference)? {
        count += ops::trash_due_for_purge(&entry.store, &now(), i64::from(query.days))?.len();
    }
    Ok(Json(serde_json::json!({
        "trash_cleanup_days": query.days,
        "purge_count": count,
    })))
}

/// Purge every checkout Trash ticket past `days`, announcing each removal, so a retention
/// applied from Settings takes effect now instead of on the next background sweep.
pub(crate) fn purge_checkout_trash_past(
    state: &AppState,
    reference: &str,
    days: u32,
) -> Result<usize, ApiError> {
    let mut purged = 0;
    for (_, entry) in checkout_entries(state, reference)? {
        for ticket in ops::purge_trash(&entry.store, &now(), i64::from(days))? {
            state.removed_in(&entry, &ticket);
            purged += 1;
        }
    }
    Ok(purged)
}

pub(crate) async fn assign_checkout_ticket(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(req): Json<AssignReq>,
) -> Result<Json<ResolvedTicket>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let (entry, ticket) = checkout_git_ticket(&state, &reference, &id)?;
    Ok(Json(ResolvedTicket {
        store: multistore::store_url_id(&entry.store),
        ticket: contextualize_api_ticket(
            do_assign(&state, &entry, &ticket.id.to_string(), req)?,
            &settings,
        )?,
    }))
}

#[cfg(test)]
mod linked_source_tests {
    use super::*;

    fn linked(connection_id: &str, locator: &str) -> hotsheet_ticketing::checkouts::TicketSource {
        hotsheet_ticketing::checkouts::TicketSource {
            connection_id: connection_id.into(),
            provider: "jira".into(),
            locator: locator.into(),
        }
    }

    /// HS2-TTPF14: two connections to one locator (Jira project `ENG` on two sites) make the
    /// locator ambiguous; an exact connection id always wins, even over another source whose
    /// locator spells it; an unknown id is not linked.
    #[test]
    fn hs2_ttpf14_a_locator_shared_by_two_connections_is_ambiguous() {
        let sources = vec![
            linked("jira-eng", "ENG"),
            linked("jira-eng-2", "ENG"),
            linked("jira-ops", "jira-eng-2"),
        ];
        let error = pick_linked_source(sources.clone(), "ENG").unwrap_err();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert!(error.has_code("ambiguous_source"));
        assert!(
            error.message.contains("jira-eng, jira-eng-2"),
            "{}",
            error.message
        );
        assert_eq!(
            pick_linked_source(sources.clone(), "jira-eng-2")
                .unwrap()
                .connection_id,
            "jira-eng-2",
            "the exact connection id wins over a locator that spells it"
        );
        assert_eq!(
            pick_linked_source(vec![linked("jira-eng", "ENG")], "ENG")
                .unwrap()
                .connection_id,
            "jira-eng",
            "a locator one source has still names it"
        );
        assert_eq!(
            pick_linked_source(sources, "OPS").unwrap_err().status,
            StatusCode::BAD_REQUEST
        );
    }
}
