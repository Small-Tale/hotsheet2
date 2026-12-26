//! Project / checkout registration, sources, repository, code review, and checkout ticket listing.

mod attachment_repair;
mod sync_repair;
pub(crate) use sync_repair::checkout_sync_repair;
mod listing;
mod removal;
pub(crate) use attachment_repair::checkout_attachment_repair;
pub(crate) use listing::{
    TRUNCATED_HEADER, create_corrupt_ticket_repair, list_checkout_corrupt_tickets,
    list_checkout_tickets, prewarm_corrupt_tickets, repair_corrupt_ticket_attachment_names,
};
pub(crate) use removal::remove_checkout_route;

use crate::api_error::ApiError;
use crate::multistore::{StoreEntry, StoreHost};
use crate::routes::auth::{CheckoutRegistration, HostAccess, HostTrust};
use crate::routes::checkout_tickets::{checkout_git_ticket, checkout_ticket_owner};
use crate::routes::guidance::retry_pending_review;
use crate::routes::providers::provider_transfer_error;
use crate::watcher::repository_change_event;
use crate::{AppState, code_review, repository_browser};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use hotsheet_model::Ulid;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::{FsStore, TicketQuery};
use serde::{Deserialize, Serialize};
use std::path::Path as FsPath;
use std::sync::atomic::Ordering;

pub(crate) fn checkout_source_error(
    error: hotsheet_ticketing::checkouts::CheckoutError,
) -> ApiError {
    match error {
        hotsheet_ticketing::checkouts::CheckoutError::Endpoint(error) => {
            ApiError::new(StatusCode::CONFLICT, error.to_string())
        }
        // HS2-726EXJ: the store exists but its Git layout or role refuses it.
        hotsheet_ticketing::checkouts::CheckoutError::Store(
            error @ hotsheet_ticketing::StoreError::Admission(_),
        ) => ApiError::new(StatusCode::CONFLICT, error.to_string()),
        other => ApiError::new(StatusCode::BAD_REQUEST, other.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct RegisterCheckoutBody {
    root: String,
    alias: Option<String>,
    repository: Option<String>,
    #[serde(default)]
    stores: Vec<String>,
    #[serde(default)]
    sources: Vec<hotsheet_ticketing::checkouts::TicketSource>,
    default_source: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct OpenProjectBody {
    root: String,
    alias: Option<String>,
    repository: Option<String>,
    /// Explicit git stores. When omitted, conservative filesystem discovery is used.
    stores: Option<Vec<String>>,
    /// Explicit provider-neutral sources. When supplied, these are authoritative.
    sources: Option<Vec<hotsheet_ticketing::checkouts::TicketSource>>,
    default_source: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct OpenProjectResponse {
    checkout: hotsheet_ticketing::checkouts::Checkout,
    discovered: bool,
}

pub(crate) async fn retry_pending_guidance(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
) {
    let state = state.clone();
    let checkout = checkout.clone();
    match tokio::task::spawn_blocking(move || retry_pending_review(&state, &checkout)).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("pending Rulesync review could not be queued after source registration")
        }
    }
}

fn schedule_setup_freshness(state: &AppState, checkout: &hotsheet_ticketing::checkouts::Checkout) {
    let settings = checkout.settings().requiring_existing_project_root();
    let id = checkout.id.clone();
    if !state
        .setup_refreshes
        .with_lock(|active| active.insert(id.clone()))
    {
        return;
    }
    let active = state.setup_refreshes.clone();
    let inputs = SetupRefreshInputs::of(state, checkout);
    let observer = state.open_background_observer();
    let state = state.clone();
    let checkout = checkout.clone();
    tokio::task::spawn_blocking(move || {
        observer.notify(crate::OpenBackgroundWork::SetupRefreshStarted);
        if let Err(error) = settings.migrate_existing() {
            tracing::warn!(%error, "settings migration failed");
        }
        // HS2-K99RB5: the app setting, or this project's override, chooses whether opening
        // refreshes generated AI-tool files, asks first, or leaves them alone. Read after
        // migration, with the Global layer in this server's machine home.
        let mode = settings
            .global_home_at(state.machine_home())
            .refresh_on_open()
            .unwrap_or_default();
        match mode {
            hotsheet_ticketing::setup_refresh::RefreshOnOpen::Automatic => {
                refresh_setup_reporting_refusals(&state, &checkout.id, &inputs);
            }
            hotsheet_ticketing::setup_refresh::RefreshOnOpen::Ask => {
                crate::routes::setup_refresh_permissions::ask(&state, &checkout, &inputs);
            }
            hotsheet_ticketing::setup_refresh::RefreshOnOpen::Off => {
                tracing::debug!(checkout = %checkout.id, "project-open setup refresh is off");
            }
        }
        {
            let mut active = active.lock_or_recover();
            active.remove(&id);
        }
        observer.notify(crate::OpenBackgroundWork::SetupRefreshFinished);
    });
}

/// What a project's setup refresh runs against: the store custom plugins may still name,
/// the project, the enabled tools and the plugin search path.
pub(crate) struct SetupRefreshInputs {
    pub(crate) store: std::path::PathBuf,
    pub(crate) project: std::path::PathBuf,
    pub(crate) enabled: Option<std::collections::HashSet<String>>,
    pub(crate) plugin_dirs: Vec<std::path::PathBuf>,
}

impl SetupRefreshInputs {
    pub(crate) fn of(state: &AppState, checkout: &hotsheet_ticketing::checkouts::Checkout) -> Self {
        let settings = checkout.settings();
        // Custom plugins may still use a store path; built-in MCP entries use the project.
        // Choose any linked Git source without consulting the default source.
        let store = checkout
            .sources
            .iter()
            .find(|source| source.is_native_store())
            .map_or_else(
                || state.store.root().to_path_buf(),
                |source| std::path::PathBuf::from(&source.locator),
            );
        // Same resolution as the CLI: an explicit empty list disables every tool (HS2-8B3VJP).
        let enabled = hotsheet_plugins::enabled_plugins_from_setting(
            settings
                .get("enabled_plugins", hotsheet_ticketing::Scope::Shared)
                .ok()
                .flatten()
                .as_ref(),
        );
        Self {
            store,
            project: std::path::PathBuf::from(&checkout.root),
            enabled,
            plugin_dirs: state.plugin_dirs.as_ref().clone(),
        }
    }
}

/// The project-open AI-tool refresh (HS2-52X9PN). A tool whose existing config setup
/// refuses to replace ([`hotsheet_plugins::SetupError::UnreadableConfig`]) is held for
/// this run, so every other tool still refreshes, and each refusal is logged and
/// published as a checkout-scoped warning in the notification inbox the client shows.
/// Any other refusal stops the run (nothing was written) and is reported the same way.
/// The message names the file and the headless `hotsheet-cli setup <tool>` rerun.
pub(crate) fn refresh_setup_reporting_refusals(
    state: &AppState,
    checkout_id: &str,
    inputs: &SetupRefreshInputs,
) {
    let mut held = std::collections::HashSet::new();
    loop {
        let error = match hotsheet_plugins::refresh_setup_holding(
            &inputs.store,
            &inputs.project,
            inputs.enabled.as_ref(),
            &inputs.plugin_dirs,
            &held,
        ) {
            Ok(report) => {
                report_setup_removals(state, checkout_id, &report.removed);
                return;
            }
            Err(error) => error,
        };
        if !publish_setup_refusal(state, checkout_id, &error, &mut held) {
            return;
        }
    }
}

/// Log and publish one refused setup refresh as a checkout-scoped inbox warning. Returns
/// whether the run can continue: a refused config holds only its tool (HS2-52X9PN).
pub(crate) fn publish_setup_refusal(
    state: &AppState,
    checkout_id: &str,
    error: &hotsheet_plugins::SetupError,
    held: &mut std::collections::HashSet<String>,
) -> bool {
    let (key, retry) = match error {
        hotsheet_plugins::SetupError::UnreadableConfig { tool, path, .. } => {
            (format!("{tool}:{path}"), held.insert(tool.clone()))
        }
        _ => ("refresh".to_string(), false),
    };
    tracing::warn!(checkout = %checkout_id, %error, "AI tool setup refresh refused");
    state.publish_notification(crate::notifications::NewNotification {
        message: format!("AI tool setup refresh\n{error}"),
        severity: "warning".into(),
        checkout: Some(checkout_id.to_string()),
        store: None,
        ticket: None,
        recipient: None,
        dedupe_key: Some(format!("setup-refresh:{checkout_id}:{key}")),
    });
    retry
}

/// HS2-W3EZNE: a project-open refresh that removed or edited setup files of tools the
/// project disabled says so, as a log line and a checkout-scoped notice in the inbox the
/// client shows (pushed on the live-update stream, never polled). It lists each tool's
/// project-relative paths. A refresh that changed nothing reports nothing, so reopening a
/// settled project stays quiet.
pub(crate) fn report_setup_removals(
    state: &AppState,
    checkout_id: &str,
    removed: &[hotsheet_plugins::RemovalReport],
) {
    if removed.is_empty() {
        return;
    }
    let mut lines = vec!["AI tool setup removed for disabled tools".to_string()];
    for tool in removed {
        tracing::info!(
            checkout = %checkout_id,
            tool = %tool.tool,
            removed = ?tool.removed,
            edited = ?tool.edited,
            "project-open refresh removed setup for a disabled tool"
        );
        let mut changes = Vec::new();
        if !tool.removed.is_empty() {
            changes.push(format!("removed {}", tool.removed.join(", ")));
        }
        if !tool.edited.is_empty() {
            changes.push(format!("edited {}", tool.edited.join(", ")));
        }
        lines.push(format!("{}: {}", tool.tool, changes.join("; ")));
    }
    let message = lines.join("\n");
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(message.as_bytes());
    state.publish_notification(crate::notifications::NewNotification {
        message,
        severity: "info".into(),
        checkout: Some(checkout_id.to_string()),
        store: None,
        ticket: None,
        recipient: None,
        dedupe_key: Some(format!(
            "setup-removed:{checkout_id}:{}",
            hex_prefix(&digest)
        )),
    });
}

fn hex_prefix(digest: &[u8]) -> String {
    digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Keep the generated checkout projection fresh without making project opening wait for a
/// full scan of every linked ticket store. The short delay also gives the client's initial
/// ticket-index requests priority over this best-effort local projection refresh.
pub(crate) fn regenerate_checkout_worklist_indexed(
    host: &StoreHost,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
) -> anyhow::Result<usize> {
    let query = TicketQuery {
        up_next_only: true,
        open_only: true,
        ..TicketQuery::default()
    };
    let mut tickets = std::collections::BTreeMap::new();
    for source in checkout.sources.iter().filter(|source| {
        source.is_native_store()
            && checkout
                .store_instance_ids
                .contains_key(&source.connection_id)
    }) {
        let entry = host.get(&source.connection_id).ok_or_else(|| {
            anyhow::anyhow!("checkout links an unhosted store: {}", source.locator)
        })?;
        let rows = entry.read_index(|index| index.query(&query))?;
        for row in rows {
            let id = Ulid::from_string(&row.id)?;
            if let std::collections::btree_map::Entry::Vacant(ticket) = tickets.entry(id) {
                match entry.store.read_ticket(&id) {
                    Ok(value) => {
                        ticket.insert(value);
                    }
                    Err(error) if error.is_io_kind(std::io::ErrorKind::NotFound) => {
                        tracing::warn!(ticket_id = %id, "indexed worklist ticket vanished before read (HS2-KJ9WSC)");
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
    Ok(
        hotsheet_ticketing::worklist::regenerate_checkout_from_tickets(
            checkout,
            &tickets.into_values().collect::<Vec<_>>(),
        )?,
    )
}

fn schedule_worklist_regeneration(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
) {
    let checkout = checkout.clone();
    let host = state.host.clone();
    let refresher = state.worklist_refresher.clone();
    let observer = state.open_background_observer();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        // Run on the shared refresher so it never overlaps a write's refresh (HS2-Z99TJN).
        refresher.request(std::path::PathBuf::from(&checkout.root), move || {
            observer.notify(crate::OpenBackgroundWork::WorklistRegenerationStarted);
            if let Err(error) = regenerate_checkout_worklist_indexed(&host, &checkout) {
                tracing::warn!(checkout_root = %checkout.root, %error, "worklist regenerate failed");
            }
            observer.notify(crate::OpenBackgroundWork::WorklistRegenerationFinished);
        });
    });
}

/// Open a code checkout for client use: discover or accept its git ticket stores, host
/// them in this machine server, and persist the checkout-to-store links atomically from
/// the client's point of view. An empty result is valid and lets a settings UI ask the
/// user to choose one or more providers explicitly.
///
/// Store discovery (a directory walk) and hosting each git source (which opens and
/// reconciles or rebuilds its index, parsing every ticket file) run on the blocking pool,
/// so opening a project with a large store never occupies an async request thread
/// (HS2-2VBN8Y).
pub(crate) async fn open_project(
    State(state): State<AppState>,
    _host: HostAccess,
    Json(mut body): Json<OpenProjectBody>,
) -> Result<(StatusCode, Json<OpenProjectResponse>), ApiError> {
    // HS2-86ES0B: a remembered root that an explicit relocate moved opens the checkout at
    // its current root. An existing folder is never redirected.
    if let Some(moved) = state
        .checkout_registry
        .follow_relocation(FsPath::new(&body.root))
        .map_err(checkout_lookup_error)?
    {
        body.root = moved.root;
    }
    let discovered = body.stores.is_none() && body.sources.is_none();
    let source_mode = if body.sources.is_some() {
        hotsheet_ticketing::checkouts::OpenSourceMode::Explicit
    } else if body.stores.is_some() {
        hotsheet_ticketing::checkouts::OpenSourceMode::SelectedGitStore
    } else {
        hotsheet_ticketing::checkouts::OpenSourceMode::Discovered
    };
    let discovery_root = body.root.clone();
    let explicit_stores = body.stores;
    let explicit_sources = body.sources;
    let existing = state
        .checkout_registry
        .list()
        .map_err(checkout_lookup_error)?
        .into_iter()
        .find(|checkout| {
            checkout.root
                == hotsheet_sync::paths::canonicalize(FsPath::new(&body.root))
                    .unwrap_or_default()
                    .to_string_lossy()
        });
    let sources = tokio::task::spawn_blocking(move || {
        let stores = match explicit_stores {
            Some(paths) => paths.into_iter().map(std::path::PathBuf::from).collect(),
            None if explicit_sources.is_none() => {
                hotsheet_ticketing::checkouts::discover_ticket_stores(FsPath::new(&discovery_root))
                    .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?
            }
            None => Vec::new(),
        };
        let mut sources = explicit_sources.unwrap_or_default();
        sources.extend(
            stores
                .iter()
                .cloned()
                .map(hotsheet_ticketing::checkouts::TicketSource::git),
        );
        // Validate without maintenance before provider admission. A rejected external
        // link must not reconcile a Git index or start hosting a store (HS2-6H8ZY6).
        for source in sources.iter().filter(|source| source.is_native_store()) {
            FsStore::open_without_maintenance(&source.locator)
                .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
        }
        Ok::<_, ApiError>(sources)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    let root = FsPath::new(&body.root);
    let mut requested_git_sources = sources
        .iter()
        .filter(|source| source.is_native_store())
        .cloned()
        .collect::<Vec<_>>();
    let checkout = state
        .checkout_registry
        .open_registered_sources(
            &state.provider_config(),
            root,
            body.alias.as_deref(),
            body.repository,
            hotsheet_ticketing::checkouts::OpenSourceSelection {
                sources,
                default_source: body.default_source,
                mode: source_mode,
            },
        )
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
    // HS2-FVWKJC: a relinked `.hotsheet2/store` can add the newly linked store even when
    // this request selected another one. Host every Git source the open newly linked.
    for source in checkout.sources.iter().filter(|source| {
        source.is_native_store()
            && existing
                .as_ref()
                .is_none_or(|prior| prior.source(&source.connection_id).is_none())
    }) {
        if !requested_git_sources
            .iter()
            .any(|requested| requested.locator == source.locator)
        {
            requested_git_sources.push(source.clone());
        }
    }
    let hosting_state = state.clone();
    tokio::task::spawn_blocking(move || {
        for source in &requested_git_sources {
            if existing.as_ref().is_some_and(|prior| {
                prior.source(&source.connection_id).is_some()
                    && !prior.store_instance_ids.contains_key(&source.connection_id)
            }) {
                continue;
            }
            let store = FsStore::open(&source.locator).map_err(crate::hosting::store_open_error)?;
            hosting_state.host_project_store(store)?;
        }
        Ok::<_, ApiError>(())
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    // Setup's plan writer adds a missing push policy. Seed it through Settings' locked
    // mutation before responding, so a background refresh cannot overwrite settings
    // saved immediately after a source-free project opens (HS2-TSXSH6).
    let settings = checkout.settings().requiring_existing_project_root();
    if matches!(
        settings.get("push_policy", hotsheet_ticketing::Scope::Shared),
        Ok(None)
    ) && let Err(error) = settings.set(
        "push_policy",
        serde_json::json!("push-per-ticket"),
        hotsheet_ticketing::Scope::Shared,
    ) {
        tracing::warn!(%error, "could not seed project push policy before setup refresh");
    }
    state.watch_checkout_repository(&checkout);
    schedule_worklist_regeneration(&state, &checkout);
    schedule_setup_freshness(&state, &checkout);
    retry_pending_guidance(&state, &checkout).await;
    Ok((
        StatusCode::CREATED,
        Json(OpenProjectResponse {
            checkout,
            discovered,
        }),
    ))
}

#[derive(Debug, Deserialize)]
pub(crate) struct FollowRelocationBody {
    root: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct FollowRelocationResponse {
    checkout: Option<hotsheet_ticketing::checkouts::Checkout>,
}

/// HS2-86ES0B: the checkout an explicit relocate moved away from a vanished `root`, or
/// `null`. The local bridge asks before it prepares an open, so a restored tab that
/// remembered the old path reopens the checkout at its current root.
pub(crate) async fn follow_project_relocation(
    State(state): State<AppState>,
    _host: HostAccess,
    Json(body): Json<FollowRelocationBody>,
) -> Result<Json<FollowRelocationResponse>, ApiError> {
    let checkout = state
        .checkout_registry
        .follow_relocation(FsPath::new(&body.root))
        .map_err(checkout_lookup_error)?;
    Ok(Json(FollowRelocationResponse { checkout }))
}

pub(crate) async fn list_checkouts(
    State(state): State<AppState>,
) -> Result<Json<Vec<hotsheet_ticketing::checkouts::Checkout>>, ApiError> {
    state
        .checkout_registry
        .list()
        .map(Json)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Register a checkout root and its sources. It starts no host program, so a device
/// certificate (a headless remote CLI) may call it as well as host-trusted callers
/// (HS2-QGDQRV).
pub(crate) async fn register_checkout(
    State(state): State<AppState>,
    _registration: CheckoutRegistration,
    Json(body): Json<RegisterCheckoutBody>,
) -> Result<(StatusCode, Json<hotsheet_ticketing::checkouts::Checkout>), ApiError> {
    let mut sources = body.sources;
    sources.extend(
        body.stores
            .into_iter()
            .map(hotsheet_ticketing::checkouts::TicketSource::git),
    );
    let default_source = body
        .default_source
        .or_else(|| (sources.len() == 1).then(|| sources[0].connection_id.clone()));
    let entry = state
        .checkout_registry
        .register_registered_sources(
            &state.provider_config(),
            FsPath::new(&body.root),
            body.alias.as_deref(),
            body.repository,
            sources,
            default_source,
        )
        .map_err(|error| match error {
            // HS2-726EXJ: an existing store whose Git layout refuses it is a conflict.
            hotsheet_ticketing::checkouts::CheckoutError::Store(
                error @ hotsheet_ticketing::StoreError::Admission(_),
            ) => ApiError::new(StatusCode::CONFLICT, error.to_string()),
            other => ApiError::new(StatusCode::BAD_REQUEST, other.to_string()),
        })?;
    hotsheet_ticketing::worklist::regenerate_checkout(&entry)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.watch_checkout_repository(&entry);
    retry_pending_guidance(&state, &entry).await;
    Ok((StatusCode::CREATED, Json(entry)))
}

pub(crate) async fn resolve_checkout(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<hotsheet_ticketing::checkouts::Checkout>, ApiError> {
    state
        .checkout_registry
        .describe(&reference)
        .map(Json)
        .map_err(checkout_lookup_error)
}

#[derive(Deserialize)]
pub(crate) struct CheckoutSourceBody {
    provider: String,
    locator: String,
    #[serde(default)]
    make_default: bool,
}

pub(crate) async fn add_checkout_source(
    State(state): State<AppState>,
    Path((reference, connection_id)): Path<(String, String)>,
    host: HostTrust,
    Json(body): Json<CheckoutSourceBody>,
) -> Result<Json<hotsheet_ticketing::checkouts::Checkout>, ApiError> {
    let (source, newly_hosted) = if body.provider.is_native_store() {
        // A Git source's locator is a store path on the host (HS2-S8R3PD).
        host.require()?;
        // Hosting a new store builds its index (a full ticket parse): keep it off the
        // async request threads (HS2-2VBN8Y). It is hosted as a project store, so the
        // unhost sweep releases it once no open project references it (HS2-7AK1Q7); an
        // already pinned store stays pinned.
        let hosting_state = state.clone();
        let locator = body.locator;
        let (store, added) = tokio::task::spawn_blocking(move || {
            let store = FsStore::open(&locator).map_err(crate::hosting::store_open_error)?;
            let added = hosting_state.host_project_store(store.clone())?;
            Ok::<_, ApiError>((store, added))
        })
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
        let source = hotsheet_ticketing::checkouts::TicketSource::git(store.root());
        if source.connection_id != connection_id {
            if added {
                state.unhost_store(&source.connection_id);
            }
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("git source id must be {}", source.connection_id),
            ));
        }
        (source, added)
    } else {
        (
            hotsheet_ticketing::checkouts::TicketSource {
                connection_id,
                provider: body.provider,
                locator: body.locator,
            },
            false,
        )
    };
    let hosted_id = newly_hosted.then(|| source.connection_id.clone());
    let checkout = state
        .checkout_registry
        .add_registered_source(
            &state.provider_config(),
            &reference,
            source,
            body.make_default,
        )
        .map_err(|error| {
            // A store this request hosted for a link that never happened is released now.
            if let Some(id) = &hosted_id {
                state.unhost_store(id);
            }
            checkout_source_error(error)
        })?;
    retry_pending_guidance(&state, &checkout).await;
    Ok(Json(checkout))
}

/// Remove a ticket source from one project (HS2-SM9PM8). A connection no other project
/// links afterwards is deleted with it; its account stays signed in.
pub(crate) async fn remove_checkout_source(
    State(state): State<AppState>,
    Path((reference, connection_id)): Path<(String, String)>,
) -> Result<Json<hotsheet_ticketing::connection_removal::SourceDetach>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let detached = hotsheet_ticketing::connection_removal::detach_source(
            &state.provider_config(),
            &state.checkout_registry,
            &reference,
            &connection_id,
        )
        .map_err(|error| match error {
            hotsheet_ticketing::connection_removal::ConnectionRemovalError::Checkout(
                hotsheet_ticketing::checkouts::CheckoutError::NotFound(_),
            ) => ApiError::new(StatusCode::NOT_FOUND, error.to_string()),
            hotsheet_ticketing::connection_removal::ConnectionRemovalError::Provider(error) => {
                provider_transfer_error(error)
            }
            other => ApiError::new(StatusCode::BAD_REQUEST, other.to_string()),
        })?;
        crate::github_webhooks::forget_connection(&state, &connection_id);
        Ok(Json(detached))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

#[derive(Deserialize)]
pub(crate) struct CheckoutDefaultSourceBody {
    connection_id: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct CheckoutSourceColorBody {
    color: String,
}

#[derive(Deserialize)]
pub(crate) struct CheckoutSourceTicketPrefixBody {
    ticket_prefix: String,
}

#[derive(serde::Serialize)]
pub(crate) struct CheckoutSourceTicketPrefixResponse {
    ticket_prefix: String,
}

#[derive(Deserialize)]
pub(crate) struct RelinkGitSourceBody {
    path: String,
    #[serde(default)]
    review_unverified_recovery: bool,
}

#[derive(Serialize)]
pub(crate) struct RelinkGitSourceResponse {
    checkouts: Vec<hotsheet_ticketing::checkouts::Checkout>,
    connection_id: String,
}

pub(crate) async fn relink_checkout_git_source(
    State(state): State<AppState>,
    Path((reference, connection_id)): Path<(String, String)>,
    _host: HostAccess,
    Json(body): Json<RelinkGitSourceBody>,
) -> Result<Json<RelinkGitSourceResponse>, ApiError> {
    let hosting_state = state.clone();
    let path = body.path;
    let reviewed = body.review_unverified_recovery;
    let old_id = connection_id.clone();
    let (updated, new_id) = tokio::task::spawn_blocking(move || {
        let store = FsStore::open_without_maintenance(&path).map_err(|error| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("Choose a Hot Sheet ticket repository: {error}"),
            )
        })?;
        let replacement = hotsheet_ticketing::checkouts::TicketSource::git(store.root());
        let added = hosting_state.host_project_store(store)?;
        let result = if reviewed {
            hosting_state
                .checkout_registry
                .recover_unverified_git_source(
                    &reference,
                    &old_id,
                    std::path::Path::new(&replacement.locator),
                )
        } else {
            hosting_state.checkout_registry.relink_git_source(
                &reference,
                &old_id,
                std::path::Path::new(&replacement.locator),
            )
        };
        let updated = match result {
            Ok(updated) => updated,
            Err(error) => {
                if added {
                    hosting_state.unhost_store(&replacement.connection_id);
                }
                return Err(ApiError::new(StatusCode::BAD_REQUEST, error.to_string()));
            }
        };
        Ok::<_, ApiError>((updated, replacement.connection_id))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    for checkout in &updated {
        schedule_worklist_regeneration(&state, checkout);
        schedule_setup_freshness(&state, checkout);
    }
    if !updated.is_empty() && new_id != connection_id {
        state.unhost_store(&connection_id);
    } else if new_id != connection_id {
        state.unhost_store(&new_id);
    }
    Ok(Json(RelinkGitSourceResponse {
        checkouts: updated,
        connection_id: new_id,
    }))
}

pub(crate) async fn set_checkout_source_color(
    State(state): State<AppState>,
    Path((reference, connection_id)): Path<(String, String)>,
    Json(body): Json<CheckoutSourceColorBody>,
) -> Result<Json<hotsheet_ticketing::checkouts::Checkout>, ApiError> {
    state
        .checkout_registry
        .set_source_color(&reference, &connection_id, &body.color)
        .map(Json)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

/// Change the prefix new tickets in one of this checkout's Git sources use (HS2-8QJ6W3).
/// Existing tickets keep their slugs; the store commits its metadata change. Only a Git
/// source linked to this checkout is accepted, and an invalid prefix is a 400.
pub(crate) async fn set_checkout_source_ticket_prefix(
    State(state): State<AppState>,
    Path((reference, connection_id)): Path<(String, String)>,
    Json(body): Json<CheckoutSourceTicketPrefixBody>,
) -> Result<Json<CheckoutSourceTicketPrefixResponse>, ApiError> {
    let lookup = state.clone();
    let metadata = tokio::task::spawn_blocking(move || {
        let (_, entry) = checkout_entries(&lookup, &reference)?
            .into_iter()
            .find(|(id, _)| *id == connection_id)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "this project has no Git ticket source with that id",
                )
            })?;
        entry
            .store
            .set_ticket_prefix(&body.ticket_prefix)
            .map_err(ApiError::from)
    })
    .await
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("ticket prefix task failed: {error}"),
        )
    })??;
    Ok(Json(CheckoutSourceTicketPrefixResponse {
        ticket_prefix: metadata.ticket_prefix,
    }))
}

pub(crate) async fn set_checkout_default_source(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<CheckoutDefaultSourceBody>,
) -> Result<Json<hotsheet_ticketing::checkouts::Checkout>, ApiError> {
    let checkout = state
        .checkout_registry
        .set_registered_default_source(
            &state.provider_config(),
            &reference,
            body.connection_id.as_deref(),
        )
        .map_err(checkout_source_error)?;
    retry_pending_guidance(&state, &checkout).await;
    Ok(Json(checkout))
}

pub(crate) async fn checkout_repository_status(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<repository_browser::RepositoryOverview>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    // HS2-GMYHNT: this client reads the status itself; the monitor compares once more so
    // every other client hears of a change a lagging stream has not reported yet.
    state.catch_up_checkout_repository(&checkout.id);
    let root: std::path::PathBuf = checkout.root.into();
    let observation = state.repository_freshness.observation(&checkout.id);
    let read_root = root.clone();
    let (overview, lookup) = tokio::task::spawn_blocking(move || {
        let mut overview = repository_browser::discover(&read_root)?;
        if !overview.initialized {
            return Ok((overview, None));
        }
        // HS2-QFCZFM: local refs only; the remote is read by a check, never by this route.
        let (lookup, tracking_tip) = hotsheet_ticketing::remote_freshness::local_upstream(
            &read_root,
            overview.status.branch.as_deref(),
        );
        overview.remote_freshness = Some(hotsheet_ticketing::remote_freshness::view(
            &lookup,
            tracking_tip.as_deref(),
            observation.as_ref(),
        ));
        Ok((overview, Some(lookup)))
    })
    .await
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("repository discovery task failed: {error}"),
        )
    })?
    .map_err(repository_browser_api_error)?;
    // HS2-QFCZFM: the first status read of an upstream (the project opening) checks the
    // remote once in the background; its result reaches clients as `repository_changed`.
    if let Some(lookup) = lookup
        && state
            .repository_freshness
            .claim_first_check(&checkout.id, &lookup)
    {
        let (state, checkout_id) = (state.clone(), checkout.id.clone());
        tokio::spawn(async move {
            match state.repository_freshness.check(&checkout_id, root).await {
                Ok(outcome) if outcome.changed => announce_repository(&state, &checkout_id),
                Ok(_) => {}
                Err(error) => tracing::debug!(%error, "first remote freshness check failed"),
            }
        });
    }
    Ok(Json(overview))
}

/// HS2-QFCZFM: check the checkout's upstream remote tip now with a read-only
/// `git ls-remote`, coalesced with any check already running for the checkout. Clients
/// hear of a changed result through `repository_changed`; an unchanged one is silent.
pub(crate) async fn check_checkout_repository_freshness(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<hotsheet_ticketing::remote_freshness::RemoteFreshness>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let outcome = state
        .repository_freshness
        .check(&checkout.id, checkout.root.into())
        .await
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error))?;
    if outcome.changed {
        announce_repository(&state, &checkout.id);
    }
    Ok(Json(outcome.freshness))
}

pub(crate) fn announce_repository(state: &AppState, checkout_id: &str) {
    crate::events::emit_change(
        &state.event_log,
        &state.events,
        repository_change_event(checkout_id),
    );
}

/// Git object and attachment sizes for the checkout's code repository and each linked
/// ticket source, with GitHub-limit levels (HS2-QF44T7). Measured on the blocking pool:
/// `git count-objects` plus a bounded attachment walk per store.
pub(crate) async fn checkout_repository_size(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<hotsheet_ticketing::repository_size::RepositorySizeReport>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    tokio::task::spawn_blocking(move || hotsheet_ticketing::repository_size::report(&checkout))
        .await
        .map(Json)
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("repository size task failed: {error}"),
            )
        })
}

/// Every linked Git ticket store's sync health (HS2-ADHFKZ): last attempt and success,
/// unpublished commits, and a durable failure state with its reason and next step.
/// Read-only and local (no fetch); `ticket_store_sync` change events say when to reload.
pub(crate) async fn checkout_repository_sync(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<hotsheet_ticketing::sync_health::TicketStoreSyncReport>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    tokio::task::spawn_blocking(move || hotsheet_ticketing::sync_health::checkout_report(&checkout))
        .await
        .map(Json)
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("ticket store sync task failed: {error}"),
            )
        })
}

/// Reopen admission after the blocking history operation, even if its client disconnects.
struct RepositoryAdmission(std::sync::Arc<crate::LifecycleControl>);

impl RepositoryAdmission {
    fn close(state: &AppState, operation: &str) -> Result<Self, ApiError> {
        if state
            .lifecycle
            .quiescing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "server is already quiescing",
            ));
        }
        let admission = Self(state.lifecycle.clone());
        if !state.quiescence_report().quiescent {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                format!("server has active work; finish it before {operation}"),
            ));
        }
        Ok(admission)
    }
}

impl Drop for RepositoryAdmission {
    fn drop(&mut self) {
        self.0.reopen_admission();
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct CompactionQuery {
    source: String,
    #[serde(default = "default_compaction_age")]
    min_age_days: u64,
    #[serde(default = "default_compaction_threshold")]
    oversized_bytes: u64,
}

fn default_compaction_age() -> u64 {
    90
}

fn default_compaction_threshold() -> u64 {
    10_000_000
}

/// Read-only compaction preview. The host-authorized POST and the headless CLI both
/// execute the reviewed rewrite with exact confirmation and a new mirror backup.
pub(crate) async fn checkout_repository_compaction(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<CompactionQuery>,
) -> Result<Json<hotsheet_ticketing::repository_compaction::CompactionPlan>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let source = checkout
        .source(&query.source)
        .filter(|source| source.is_native_store())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "source is not a linked Git ticket store",
            )
        })?;
    let root = std::path::PathBuf::from(&source.locator);
    if hotsheet_sync::paths::canonicalize(&root).ok()
        == hotsheet_sync::paths::canonicalize(std::path::PathBuf::from(&checkout.root)).ok()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "ticket store shares the code repository",
        ));
    }
    let age = query.min_age_days;
    let threshold = query.oversized_bytes;
    tokio::task::spawn_blocking(move || {
        let store = FsStore::open_without_maintenance(&root).map_err(|error| error.to_string())?;
        hotsheet_ticketing::repository_compaction::plan_store(
            &store,
            time::OffsetDateTime::now_utc(),
            age,
            threshold,
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
    .map(Json)
    .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))
}

#[derive(Debug, Deserialize)]
pub(crate) struct ExecuteCompactionBody {
    source: String,
    head: String,
    branch: String,
    fingerprint: String,
    min_age_days: u64,
    oversized_bytes: u64,
    backup: std::path::PathBuf,
    confirm: String,
}

/// Execute the reviewed plan through the same engine as the headless CLI. Admission
/// closes before checking quiescence so no server mutation or sync can race the
/// history rewrite (HS2-RFJ1GN). The core's recovery marker keeps this source
/// read-only after admission reopens, including across a server restart.
///
/// The body names a host `backup` path the server writes a mirror to, so the route needs
/// host access like every arbitrary-host-path route (HS2-JTBA4F, HS2-S8R3PD); the
/// extractor runs before the body, so a refused caller never closes admission.
pub(crate) async fn execute_checkout_repository_compaction(
    _host: HostAccess,
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<ExecuteCompactionBody>,
) -> Result<Json<hotsheet_ticketing::repository_compaction::CompactionResult>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let source = checkout
        .source(&body.source)
        .filter(|source| source.is_native_store())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "source is not a linked Git ticket store",
            )
        })?;
    let root = std::path::PathBuf::from(&source.locator);
    if hotsheet_sync::paths::canonicalize(&root).ok()
        == hotsheet_sync::paths::canonicalize(std::path::PathBuf::from(&checkout.root)).ok()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "ticket store shares the code repository",
        ));
    }
    let admission = RepositoryAdmission::close(&state, "attachment compaction")?;
    let result = tokio::task::spawn_blocking(move || {
        let _admission = admission;
        let store = FsStore::open_without_maintenance(&root).map_err(|error| error.to_string())?;
        let plan = hotsheet_ticketing::repository_compaction::plan_store(
            &store,
            time::OffsetDateTime::now_utc(),
            body.min_age_days,
            body.oversized_bytes,
        )
        .map_err(|error| error.to_string())?;
        if plan.head != body.head
            || plan.branch != body.branch
            || plan.fingerprint != body.fingerprint
        {
            return Err("compaction preview changed; refresh and review the full plan".into());
        }
        // The shared engine acquires sync/rewrite, ticket, and Git locks in order
        // and revalidates this plan while holding them (HS2-RFJ1GN).
        hotsheet_ticketing::repository_compaction::execute_store(
            &store,
            time::OffsetDateTime::now_utc(),
            &plan,
            &body.backup,
            &body.confirm,
        )
        .map_err(|error| error.to_string())
    })
    .await;
    result
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
        .map(Json)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))
}

pub(crate) async fn initialize_checkout_repository(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<repository_browser::RepositoryOverview>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let root: std::path::PathBuf = checkout.root.clone().into();
    let overview = tokio::task::spawn_blocking(move || repository_browser::initialize(&root))
        .await
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("repository initialization task failed: {error}"),
            )
        })?
        .map_err(repository_setup_api_error)?;
    state.watch_checkout_repository(&checkout);
    state.emit(repository_change_event(&checkout.id));
    Ok(Json(overview))
}

#[derive(Deserialize)]
pub(crate) struct RepositoryRemoteBody {
    remote: String,
}

pub(crate) async fn configure_checkout_repository_remote(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<RepositoryRemoteBody>,
) -> Result<Json<repository_browser::RepositoryOverview>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let root: std::path::PathBuf = checkout.root.clone().into();
    let overview = tokio::task::spawn_blocking(move || {
        repository_browser::configure_origin(&root, &body.remote)
    })
    .await
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("repository remote task failed: {error}"),
        )
    })?
    .map_err(repository_setup_api_error)?;
    state.emit(repository_change_event(&checkout.id));
    Ok(Json(overview))
}

pub(crate) async fn checkout_repository_files(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<repository_browser::RepositoryFilePageQuery>,
) -> Result<
    Json<repository_browser::RepositoryPage<hotsheet_ticketing::repository_status::RepositoryFile>>,
    ApiError,
> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let root: std::path::PathBuf = checkout.root.into();
    tokio::task::spawn_blocking(move || repository_browser::files_page(&root, query))
        .await
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("repository file discovery task failed: {error}"),
            )
        })?
        .map(Json)
        .map_err(repository_browser_api_error)
}

pub(crate) async fn checkout_repository_commits(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<repository_browser::RepositoryPageQuery>,
) -> Result<Json<code_review::CodeReviewPage>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let root: std::path::PathBuf = checkout.root.into();
    tokio::task::spawn_blocking(move || repository_browser::commits_page(&root, query))
        .await
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("repository commit discovery task failed: {error}"),
            )
        })?
        .map(Json)
        .map_err(repository_browser_api_error)
}

pub(crate) async fn open_checkout_repository_review(
    State(state): State<AppState>,
    _host: HostAccess,
    Path(reference): Path<String>,
    Json(target): Json<code_review::ReviewTarget>,
) -> Result<StatusCode, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let root: std::path::PathBuf = checkout.root.into();
    tokio::task::spawn_blocking(move || {
        let status = hotsheet_ticketing::repository_status::snapshot(&root)?;
        code_review::launch_repository(&root, status.ahead as usize, &target)
            .map_err(repository_browser::RepositoryBrowserError::from)
    })
    .await
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("repository review launch task failed: {error}"),
        )
    })?
    .map_err(repository_browser_api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn checkout_repository_file_action(
    State(state): State<AppState>,
    _host: HostAccess,
    Path(reference): Path<String>,
    Json(request): Json<repository_browser::RepositoryFileActionRequest>,
) -> Result<StatusCode, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let root: std::path::PathBuf = checkout.root.into();
    tokio::task::spawn_blocking(move || repository_browser::act_on_file(&root, &request))
        .await
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("repository file action task failed: {error}"),
            )
        })?
        .map_err(repository_browser_api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn repository_browser_api_error(
    error: repository_browser::RepositoryBrowserError,
) -> ApiError {
    use repository_browser::RepositoryBrowserError;
    if matches!(
        error,
        RepositoryBrowserError::HostLaunchRefused(_)
            | RepositoryBrowserError::Review(code_review::CodeReviewError::HostLaunchRefused(_))
    ) {
        return host_launch_refused_api_error(&error);
    }
    let status = match error {
        RepositoryBrowserError::UnknownFile
        | RepositoryBrowserError::UnsafePath
        | RepositoryBrowserError::MissingFile
        | RepositoryBrowserError::Review(code_review::CodeReviewError::InvalidTarget) => {
            StatusCode::BAD_REQUEST
        }
        RepositoryBrowserError::Review(code_review::CodeReviewError::DifftoolNotConfigured) => {
            StatusCode::CONFLICT
        }
        RepositoryBrowserError::Status(_)
        | RepositoryBrowserError::Review(code_review::CodeReviewError::NotRepository) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        RepositoryBrowserError::Review(_)
        | RepositoryBrowserError::Launch(_)
        | RepositoryBrowserError::HostLaunchRefused(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiError::new(status, error.to_string())
}

/// HS2-69PZNK: a test-run server's refused host launch. The status and code match the
/// dev bridge's HS2-Z5S49Z refusal, so a spec sees one shape whichever layer refused.
fn host_launch_refused_api_error(error: &dyn std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
        .with_code(crate::host_launch_guard::HOST_LAUNCH_REFUSED_CODE)
}

fn repository_setup_api_error(error: repository_browser::RepositorySetupError) -> ApiError {
    use hotsheet_ticketing::repository_setup::RepositorySetupError as Setup;
    use repository_browser::RepositorySetupError;
    let status = match &error {
        RepositorySetupError::Setup(Setup::InvalidRemote) => StatusCode::BAD_REQUEST,
        RepositorySetupError::Setup(Setup::NotRepository | Setup::OriginAlreadyConfigured(_)) => {
            StatusCode::CONFLICT
        }
        RepositorySetupError::Setup(Setup::Git { .. } | Setup::Status(_))
        | RepositorySetupError::Discovery(_) => StatusCode::UNPROCESSABLE_ENTITY,
        RepositorySetupError::Setup(Setup::Io(_)) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiError::new(status, error.to_string())
}

/// One ticket's usage history for the timeline (HS2-ZA7W6E, HS2-J14225). Usage events are
/// recorded in the git store that owns the ticket; a ticket from another provider has no
/// local usage, so it yields an empty history rather than a capability error.
pub(crate) async fn get_checkout_ticket_usage(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<hotsheet_ticketing::metrics::TicketUsage>, ApiError> {
    let (source, _) = checkout_ticket_owner(&state, &reference, &id)?;
    if source.is_external_provider() {
        return Ok(Json(hotsheet_ticketing::metrics::TicketUsage::default()));
    }
    let (entry, ticket) = checkout_git_ticket(&state, &reference, &id)?;
    let ulid = ticket.id.to_string();
    tokio::task::spawn_blocking(move || {
        hotsheet_ticketing::metrics::ticket_usage(&entry.store, &ulid)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
    .map(Json)
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))
}

pub(crate) async fn get_checkout_code_review(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<code_review::CodeReview>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let (source, _) = checkout_ticket_owner(&state, &reference, &id)?;
    let (_, ticket) = checkout_git_ticket(&state, &reference, &id)?;
    let ticket_ref = hotsheet_model::ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: source.connection_id,
        native_id: ticket.id.to_string(),
    };
    let slug = ticket.slug;
    let follow_ups = ticket.follow_ups;
    let classification = checkout
        .settings()
        .get_effective("code_review_file_classes")
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?
        .map(serde_json::from_value::<code_review::CodeReviewClassification>)
        .transpose()
        .map_err(|error| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("invalid code_review_file_classes setting: {error}"),
            )
        })?
        .unwrap_or_default();
    let root: std::path::PathBuf = checkout.root.into();
    let mut review = tokio::task::spawn_blocking(move || {
        code_review::discover_for_ticket(&root, &slug, &classification, &ticket_ref)
    })
    .await
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("code review discovery task failed: {error}"),
        )
    })?
    .map_err(code_review_api_error)?;
    review.follow_ups = follow_ups
        .into_iter()
        .map(|target| {
            let mut evidence = code_review::FollowUpEvidence {
                target: target.clone(),
                state: "invalid",
                slug: None,
                title: None,
                native_url: None,
            };
            if hotsheet_ticketing::ProjectTicketRef::from_qualified(&target.qualified()).as_ref()
                != Some(&target)
            {
                return evidence;
            }
            let id = format!("{}:{}", target.connection_id, target.native_id);
            match super::checkout_tickets::resolve_checkout_ticket(&state, &target.project_id, &id)
            {
                Ok((_, _, resolved))
                    if resolved.ticket.status == hotsheet_model::Status::Deleted =>
                {
                    evidence.state = "deleted";
                }
                Ok((_, _, resolved)) => {
                    evidence.state = "resolved";
                    evidence.slug = Some(resolved.ticket.slug);
                    evidence.title = Some(resolved.ticket.title);
                    evidence.native_url = resolved.ticket.native_url;
                }
                Err(error) if error.status == StatusCode::NOT_FOUND => evidence.state = "missing",
                Err(_) => evidence.state = "unavailable",
            }
            evidence
        })
        .collect();
    Ok(Json(review))
}

pub(crate) async fn open_checkout_code_review(
    State(state): State<AppState>,
    _host: HostAccess,
    Path((reference, id)): Path<(String, String)>,
    Json(target): Json<code_review::ReviewTarget>,
) -> Result<StatusCode, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|e| ApiError::new(StatusCode::NOT_FOUND, e.to_string()))?;
    let (source, _) = checkout_ticket_owner(&state, &reference, &id)?;
    let (_, ticket) = checkout_git_ticket(&state, &reference, &id)?;
    let ticket_ref = hotsheet_model::ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: source.connection_id,
        native_id: ticket.id.to_string(),
    };
    let root: std::path::PathBuf = checkout.root.into();
    let slug = ticket.slug;
    tokio::task::spawn_blocking(move || {
        let review = code_review::discover_for_ticket(
            &root,
            &slug,
            &code_review::CodeReviewClassification::default(),
            &ticket_ref,
        )?;
        code_review::launch(&root, &review, &target)
    })
    .await
    .map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("code review launch task failed: {error}"),
        )
    })?
    .map_err(code_review_api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn code_review_api_error(error: code_review::CodeReviewError) -> ApiError {
    if matches!(error, code_review::CodeReviewError::HostLaunchRefused(_)) {
        return host_launch_refused_api_error(&error);
    }
    let status = match error {
        code_review::CodeReviewError::NotRepository => StatusCode::UNPROCESSABLE_ENTITY,
        code_review::CodeReviewError::DifftoolNotConfigured => StatusCode::CONFLICT,
        code_review::CodeReviewError::InvalidTarget => StatusCode::BAD_REQUEST,
        code_review::CodeReviewError::Git(_)
        | code_review::CodeReviewError::Launch(_)
        | code_review::CodeReviewError::HostLaunchRefused(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiError::new(status, error.to_string())
}

pub(crate) fn checkout_lookup_error(
    error: hotsheet_ticketing::checkouts::CheckoutError,
) -> ApiError {
    use hotsheet_ticketing::checkouts::CheckoutError;
    let status = match error {
        CheckoutError::NotFound(_) => StatusCode::NOT_FOUND,
        CheckoutError::Invalid(_)
        | CheckoutError::Ambiguous(_)
        | CheckoutError::Store(hotsheet_ticketing::StoreError::Admission(_)) => {
            StatusCode::CONFLICT
        }
        _ => StatusCode::BAD_REQUEST,
    };
    ApiError::new(status, error.to_string())
}

pub(crate) fn checkout_entries(
    state: &AppState,
    reference: &str,
) -> Result<Vec<(String, StoreEntry)>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(checkout_lookup_error)?;
    let mut entries = Vec::new();
    for source in checkout
        .sources
        .into_iter()
        .filter(|source| source.is_native_store())
    {
        let store_path = source.locator;
        let canonical = hotsheet_sync::paths::canonicalize(FsPath::new(&store_path))
            .unwrap_or_else(|_| store_path.clone().into());
        let find = || {
            state.host.locations().into_iter().find(|(_, root)| {
                hotsheet_sync::paths::canonicalize(root).unwrap_or_else(|_| root.clone())
                    == canonical
            })
        };
        // A sweep may have unhosted it while the project stayed open (HS2-ARJ9J1).
        let found = find().or_else(|| {
            let store = FsStore::open(&store_path).ok()?;
            state.host_project_store(store).ok()?;
            find()
        });
        let Some((store_id, _)) = found else {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                format!("checkout {reference} links an unhosted store: {store_path}"),
            ));
        };
        if let Some(entry) = state.host.get(&store_id) {
            entries.push((store_id, entry));
        }
    }
    Ok(entries)
}
