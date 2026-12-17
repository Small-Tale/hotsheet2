//! Store-generic ticket write logic shared by unprefixed and store-scoped routes.

use crate::api_error::{ApiError, parse_actor, request_creator};
use crate::dto::{
    BatchError, BatchReq, BatchResult, CloseReq, CreateReq, DuplicateOfReq, ListParams, UpdateReq,
};
use crate::events::{AssignmentEvent, ChangeEvent};
use crate::multistore::{StoreEntry, StoreInfo};
use crate::routes::checkout_tickets::resolve_project_ticket_ref;
use crate::routes::groups;
use crate::routes::providers::do_rate_ai_feedback;
use crate::routes::tickets::{api_ticket, list_entry_tickets};
use crate::{AppState, initial_status, multistore, notifications, now, opt_parse};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use hotsheet_model::{CloseReason, NoteKind, ReviewKind, ReviewRequest, Ticket, Ulid};
use hotsheet_ticketing::{ApiTicket, FsStore, NewTicket, TicketPatch, ops};
use serde::Deserialize;

/// Body for `POST /stores`: register another local store by its path.
#[derive(Deserialize)]
pub(crate) struct AddStoreBody {
    path: String,
}

/// `POST /stores` — open a store at `path` (building its own in-memory index) and host it.
/// Idempotent: registering an already-hosted store just returns it.
///
/// Hosting a new store opens and reconciles (or rebuilds) its index, which parses every
/// ticket file, and the response counts the added store's tickets. Both run on the blocking
/// pool, so registering a large store never occupies an async request thread (HS2-4XXRJP,
/// HS2-GM4FR2).
pub(crate) async fn add_store(
    State(state): State<AppState>,
    _host: crate::routes::auth::HostAccess,
    Json(body): Json<AddStoreBody>,
) -> Result<(StatusCode, Json<StoreInfo>), ApiError> {
    let (newly, info) = tokio::task::spawn_blocking(move || {
        let store = FsStore::open(&body.path).map_err(crate::hosting::store_open_error)?;
        let id = multistore::store_url_id(&store);
        let newly = state.host_store(store)?;
        let info = state
            .host
            .info(&id)
            .ok_or_else(|| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "store vanished"))?;
        Ok::<_, ApiError>((newly, info))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    let code = if newly {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((code, Json(info)))
}

/// `GET /stores/{store_id}/tickets` — the store-scoped list, served from that store's own
/// index under the same bound as `GET /tickets`. Unknown id → 404.
pub(crate) async fn list_store_tickets(
    State(state): State<AppState>,
    Path(store_id): Path<String>,
    Query(params): Query<ListParams>,
) -> Result<Response, ApiError> {
    let entry = state
        .host
        .get(&store_id)
        .ok_or_else(|| ApiError::not_found(&store_id))?;
    list_entry_tickets(&entry, &store_id, params)
}

// The write logic is store-generic: it operates on a `StoreEntry` so the unprefixed
// (default store) routes and the `/stores/{id}/…` scoped routes share one implementation.

pub(crate) fn do_create(
    state: &AppState,
    entry: &StoreEntry,
    req: CreateReq,
) -> Result<ApiTicket, ApiError> {
    if req.follow_up_to.is_some() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "create follow-ups through a checkout so their project-qualified relationship can be recorded",
        ));
    }
    let prefix = entry.store.metadata()?.ticket_prefix;
    let status = initial_status(req.status.as_deref())?;
    let created_by = request_creator(&req)?;
    // Index-backed blocker lookups (HS2-HEKMKH).
    let blocked_by = ops::resolve_blockers_with(None, &req.blocked_by.unwrap_or_default(), |n| {
        entry.resolve(n)
    })?;
    let group = if req.group_resolved {
        req.group
    } else {
        groups::resolve_for_write(req.group.map(Some))?.flatten()
    };
    let milestone = if req.milestone_resolved {
        req.milestone
    } else {
        crate::routes::milestones::resolve_link_for_store(req.milestone.map(Some))?.flatten()
    };
    let new = NewTicket {
        group,
        milestone,
        due_on: req.due_on.filter(|due| !due.trim().is_empty()),
        title: req.title,
        category: req.category.unwrap_or_else(|| "issue".to_string()),
        priority: opt_parse(req.priority.as_deref())?.unwrap_or_default(),
        status,
        details: req.details.unwrap_or_default(),
        tags: req.tags.unwrap_or_default(),
        up_next: req.up_next.unwrap_or(false),
        blocked_by,
    };
    let ticket = ops::create_by(&entry.store, Ulid::new(), &prefix, now(), new, created_by)?;
    state.changed_in(entry, "created", &ticket);
    api_ticket(entry, &ticket)
}

pub(crate) fn do_update(
    state: &AppState,
    entry: &StoreEntry,
    id: &str,
    req: UpdateReq,
) -> Result<ApiTicket, ApiError> {
    do_update_with_ticket(state, entry, id, req, true).map(|(response, _)| response)
}

pub(crate) fn do_update_with_ticket(
    state: &AppState,
    entry: &StoreEntry,
    id: &str,
    req: UpdateReq,
    publish: bool,
) -> Result<(ApiTicket, Ticket), ApiError> {
    if let Some(feedback) = req.ai_feedback.clone() {
        req.validate_feedback_only()?;
        return do_rate_ai_feedback(
            state,
            entry,
            id,
            feedback,
            req.actor.as_ref(),
            req.expected_token.as_deref(),
            publish,
        );
    }
    let ticket = entry.resolve(id)?.ok_or_else(|| ApiError::not_found(id))?;
    let commit_claim = req.commit_claim();
    let note_text = req.note.clone();
    if req
        .expected_token
        .as_deref()
        .is_some_and(|token| token != ticket.updated_at.as_str())
    {
        return Err(ApiError::ticket_changed(format!(
            "ticket '{}' changed since it was read",
            ticket.slug
        )));
    }
    if req.note_id.is_some() {
        ops::validate_note_kind_edit(req.note_kind)?;
    }
    if req.note_kind.is_some()
        && req.note_id.is_none()
        && req.note.as_deref().is_none_or(str::is_empty)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "note_kind requires note or note_id",
        ));
    }
    let edit_note_id = req
        .note_id
        .as_deref()
        .map(|note_id| {
            Ulid::from_string(note_id).map_err(|_| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!("invalid note ULID '{note_id}'"),
                )
            })
        })
        .transpose()?;
    if let Some(note_id) = edit_note_id
        && !ticket.notes.iter().any(|note| note.id == note_id)
    {
        return Err(ApiError::not_found(&format!("note {note_id}")));
    }
    if edit_note_id.is_none()
        && req.note_summary.is_some()
        && req.note.as_deref().is_none_or(str::is_empty)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "note_summary requires a non-empty note",
        ));
    }
    if edit_note_id.is_none() && req.note_summary == Some(None) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "cannot clear a newly appended note summary",
        ));
    }
    // With `note_id` the link applies to that existing note (HS2-J4G9GB).
    if edit_note_id.is_none()
        && req.response_to.is_some()
        && req.note.as_deref().is_none_or(str::is_empty)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "response_to requires an appended note or note_id",
        ));
    }
    // An invalid existing-note link refuses the whole request before any field writes.
    if let (Some(note_id), Some(Some(request_id))) = (edit_note_id, req.response_to.as_ref()) {
        ops::validate_note_response_link(&ticket, &note_id, req.note_kind, request_id)?;
    }
    let confidence_change = req.note_confidence_change(edit_note_id.is_some())?;
    // A present `blocked_by` (even []) replaces the set; absent leaves it unchanged.
    let blocked_by = match req.blocked_by {
        Some(needles) => Some(ops::resolve_blockers_with(
            Some(&ticket.id),
            &needles,
            |n| entry.resolve(n),
        )?),
        None => None,
    };
    let actor = parse_actor(req.actor.as_ref())?;
    let group = if req.group_resolved {
        req.group
    } else {
        groups::resolve_for_write(req.group)?
    };
    let milestone = if req.milestone_resolved {
        req.milestone
    } else {
        crate::routes::milestones::resolve_link_for_store(req.milestone)?
    };
    let patch = TicketPatch {
        group,
        milestone,
        due_on: req
            .due_on
            .map(|due| due.filter(|due| !due.trim().is_empty())),
        actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
        title: req.title,
        details: req.details,
        category: req.category,
        priority: opt_parse(req.priority.as_deref())?,
        status: opt_parse(req.status.as_deref())?,
        started_phase: req
            .started_phase
            .as_ref()
            .map(|phase| opt_parse(phase.as_deref()))
            .transpose()?,
        tags: req.tags,
        up_next: req.up_next,
        blocked_by,
        follow_ups: None,
        blocked_reason: req.blocked_reason,
    };
    // Role-specific rules run before any write (HS2-RD4M29).
    let scores_now = match edit_note_id {
        Some(_) => matches!(confidence_change, Some(Some(_))),
        None => {
            note_text.as_deref().is_some_and(|text| !text.is_empty())
                && confidence_change.flatten().is_some()
        }
    };
    let completes = hotsheet_ticketing::actor::completes(ticket.status, patch.status);
    hotsheet_ticketing::actor::check_completion(
        actor.as_ref(),
        &ticket.slug,
        completes,
        scores_now || hotsheet_ticketing::actor::scored_in_current_cycle(&ticket),
    )?;
    let remote = check_remote_commits(
        state,
        entry,
        None,
        actor.as_ref(),
        completes,
        &ticket.slug,
        &commit_claim,
    )?;
    // The check above fails fast; this one, on the ticket read under the ticket
    // transaction, is authoritative against a write landing in between (HS2-W3JD5K).
    let expected_token = req.expected_token.as_deref();
    let updated = ops::update_if(&entry.store, &ticket.id, now(), patch, |current| {
        if expected_token.is_some_and(|token| token != current.updated_at.as_str()) {
            return Err(ApiError::ticket_changed(format!(
                "ticket '{}' changed since it was read",
                current.slug
            )));
        }
        Ok(())
    })?;
    // An optional note append/edit rides the same update call (parity with CLI + MCP).
    // An edit may change only the confidence (HS2-CY4CWC); empty text is never written.
    let note_text_edit = req.note.filter(|t| !t.is_empty());
    let mut written_note = None;
    let latest = match edit_note_id {
        Some(note_id) => {
            let edit = ops::NoteEditInput {
                kind: req.note_kind,
                text: note_text_edit,
                summary: req.note_summary,
                confidence: confidence_change,
                actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                allow_feedback_prompt_edit: req.edit_feedback_prompt,
                response_to: req.response_to,
            };
            if edit.is_empty() {
                updated
            } else {
                written_note = Some(note_id);
                ops::edit_note_with_metadata(&entry.store, &ticket.id, &note_id, now(), edit)?
            }
        }
        None => match note_text_edit {
            Some(text) => ops::add_note_with_metadata(
                &entry.store,
                &ticket.id,
                *written_note.insert(Ulid::new()),
                now(),
                req.note_kind.unwrap_or(NoteKind::Regular),
                ops::NoteMetadataInput {
                    kind_explicit: req.note_kind.is_some(),
                    human_edited: false,
                    summary: req.note_summary.flatten(),
                    confidence: confidence_change.flatten(),
                    actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                    ai_feedback: None,
                    response_to: req.response_to.flatten(),
                },
                text,
            )?,
            None => updated,
        },
    };
    let latest = hotsheet_ticketing::completion_remote::record(
        &entry.store,
        &latest.id,
        now(),
        actor.as_ref(),
        &remote,
    )?
    .unwrap_or(latest);
    if publish {
        state.changed_in(entry, "updated", &latest);
    }
    let mut response = api_ticket(entry, &latest)?;
    if let Some(text) = note_text.filter(|text| !text.is_empty()) {
        // Cross-ticket `attachment:[SLUG]` selectors resolve through the index (HS2-2MJCMV).
        response.warnings =
            ops::attachment_reference_warnings_with(&latest, &text, |needle| entry.resolve(needle));
    }
    // HS2-C1CFSH: an explicit regular note never opens a request; say so.
    response.warnings.extend(
        written_note
            .into_iter()
            .flat_map(|id| ops::note_feedback_marker_warning(&latest, &id)),
    );
    response
        .warnings
        .extend(remote.warning().map(str::to_owned));
    // HS2-K6KG1T: an edit that ends a claim says so.
    response
        .warnings
        .extend(ops::claim_released_by_edit_notice(&ticket, &latest));
    Ok((response, latest))
}

#[derive(Debug, Deserialize)]
pub(crate) struct AssignReq {
    /// Present replaces the assignee set; absent leaves it unchanged.
    pub(crate) assignees: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) reviews: Vec<ReviewInput>,
    /// Review requests to remove, each a request id or a person's email (HS2-GWT24J).
    /// Removals apply before `reviews` are added.
    #[serde(default)]
    pub(crate) remove_reviews: Vec<String>,
    /// The ticket's `updated_at` as the caller read it (HS2-6PDA6C). A stale token is refused
    /// with `ticket_changed` before anything is replaced or removed; absent skips the check.
    #[serde(default)]
    pub(crate) expected_token: Option<String>,
}
#[derive(Debug, Deserialize)]
pub(crate) struct ReviewInput {
    pub(crate) who: String,
    pub(crate) kind: ReviewKind,
}

pub(crate) fn do_assign(
    state: &AppState,
    entry: &StoreEntry,
    id: &str,
    req: AssignReq,
) -> Result<ApiTicket, ApiError> {
    let before = entry.resolve(id)?.ok_or_else(|| ApiError::not_found(id))?;
    let at = now();
    let reviews = req
        .reviews
        .into_iter()
        .map(|r| ReviewRequest {
            who: r.who,
            kind: r.kind,
            by: Ulid::new(),
            at: at.clone(),
            requested_by: None,
        })
        .collect();
    // Compared with the ticket read under the ticket transaction (HS2-6PDA6C, HS2-W3JD5K).
    let expected_token = req.expected_token.as_deref();
    let ticket = ops::assign_if(
        &entry.store,
        &before.id,
        at,
        req.assignees,
        reviews,
        &req.remove_reviews,
        |current| {
            if expected_token.is_some_and(|token| token != current.updated_at.as_str()) {
                return Err(ApiError::ticket_changed(format!(
                    "ticket '{}' changed since it was read",
                    current.slug
                )));
            }
            Ok(())
        },
    )?;
    let newly_assigned = ticket
        .assignees
        .iter()
        .filter(|who| !before.assignees.contains(who))
        .cloned()
        .collect::<Vec<_>>();
    let review_requested = ticket
        .review_requests
        .iter()
        .filter(|r| !before.review_requests.iter().any(|old| old.by == r.by))
        .map(|r| r.who.clone())
        .collect::<Vec<_>>();
    state.changed_in(entry, "assigned", &ticket);
    let requested_by = hotsheet_ticketing::current_user_email(entry.store.root());
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: multistore::store_url_id(&entry.store),
        kind: "assignment".into(),
        id: ticket.id.to_string(),
        slug: ticket.slug.clone(),
        message: None,
        activity: None,
        assignment: Some(AssignmentEvent {
            newly_assigned: newly_assigned.clone(),
            review_requested: review_requested.clone(),
            requested_by: requested_by.clone(),
        }),
        turn: None,
        milestone: None,
    });
    for (recipient, action) in newly_assigned
        .iter()
        .map(|v| (v, "assigned"))
        .chain(review_requested.iter().map(|v| (v, "review-requested")))
    {
        state.publish_notification(notifications::NewNotification {
            message: format!("{action}: {} — {}", ticket.slug, ticket.title),
            severity: "info".into(),
            checkout: None,
            store: Some(multistore::store_url_id(&entry.store)),
            ticket: Some(ticket.slug.clone()),
            recipient: Some(recipient.clone()),
            dedupe_key: Some(format!("{action}:{}:{recipient}", ticket.id)),
        });
    }
    api_ticket(entry, &ticket)
}

pub(crate) async fn assign_ticket(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AssignReq>,
) -> Result<Json<ApiTicket>, ApiError> {
    Ok(Json(do_assign(&state, &state.default_entry(), &id, req)?))
}

pub(crate) fn do_close(
    state: &AppState,
    entry: &StoreEntry,
    id: &str,
    source_project_id: Option<&str>,
    req: CloseReq,
) -> Result<ApiTicket, ApiError> {
    let ticket = entry.resolve(id)?.ok_or_else(|| ApiError::not_found(id))?;
    let reason: CloseReason = opt_parse(Some(req.reason.as_str()))?.expect("reason present");
    let actor = parse_actor(req.actor.as_ref())?;
    let completes = hotsheet_ticketing::actor::close_completes(ticket.status, reason);
    hotsheet_ticketing::actor::check_completion(
        actor.as_ref(),
        &ticket.slug,
        completes,
        hotsheet_ticketing::actor::scored_in_current_cycle(&ticket),
    )?;
    let remote = check_remote_commits(
        state,
        entry,
        source_project_id,
        actor.as_ref(),
        completes,
        &ticket.slug,
        &hotsheet_ticketing::completion_remote::CommitClaim {
            commits: req.commits.clone(),
            no_commit: req.no_commit,
        },
    )?;
    let dup = match req.duplicate_of {
        Some(DuplicateOfReq::Legacy(reference)) => {
            let target = entry
                .resolve(&reference)?
                .ok_or_else(|| ApiError::not_found(&reference))?;
            if target.id == ticket.id {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "a ticket cannot be a duplicate of itself",
                ));
            }
            Some(target.id.to_string())
        }
        Some(DuplicateOfReq::Qualified(reference)) => {
            let target = resolve_project_ticket_ref(state, reference, source_project_id)?;
            if target.connection_id == multistore::store_url_id(&entry.store)
                && target.native_id == ticket.id.to_string()
            {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "a ticket cannot be a duplicate of itself",
                ));
            }
            Some(target.qualified())
        }
        None => None,
    };
    let closed = ops::close_as(
        &entry.store,
        &ticket.id,
        now(),
        reason,
        dup,
        hotsheet_ticketing::actor::note_actor(actor.as_ref()).as_ref(),
    )?;
    let closed = hotsheet_ticketing::completion_remote::record(
        &entry.store,
        &closed.id,
        now(),
        actor.as_ref(),
        &remote,
    )?
    .unwrap_or(closed);
    state.changed_in(entry, "closed", &closed);
    let mut response = api_ticket(entry, &closed)?;
    response
        .warnings
        .extend(remote.warning().map(str::to_owned));
    Ok(response)
}

/// HS2-R8ZH4K: an AI completion's commits must be on the remote. The code checkout is the
/// route's project checkout, else any registered checkout linked to this store.
fn check_remote_commits(
    state: &AppState,
    entry: &StoreEntry,
    project_id: Option<&str>,
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    completes: bool,
    slug: &str,
    claim: &hotsheet_ticketing::completion_remote::CommitClaim,
) -> Result<hotsheet_ticketing::completion_remote::Outcome, ApiError> {
    use hotsheet_ticketing::completion_remote as remote;
    if !completes || !actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai) {
        return Ok(remote::Outcome::NotApplicable);
    }
    let preferred = project_id
        .and_then(|id| state.checkout_registry.resolve(id).ok())
        .map(|checkout| std::path::PathBuf::from(checkout.root));
    let candidates = remote::checkout_candidates(
        &state.checkout_registry,
        entry.store.root(),
        preferred.as_deref(),
    );
    let repo = remote::code_checkout(&candidates, entry.store.root());
    Ok(remote::check(
        actor,
        completes,
        slug,
        repo.as_deref(),
        claim,
        true,
    )?)
}

pub(crate) async fn create_ticket(
    State(state): State<AppState>,
    Json(req): Json<CreateReq>,
) -> Result<(StatusCode, Json<ApiTicket>), ApiError> {
    let ticket = do_create(&state, &state.default_entry(), req)?;
    Ok((StatusCode::CREATED, Json(ticket)))
}

pub(crate) async fn update_ticket(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateReq>,
) -> Result<Json<ApiTicket>, ApiError> {
    Ok(Json(do_update(&state, &state.default_entry(), &id, req)?))
}

pub(crate) async fn delete_ticket_note(
    State(state): State<AppState>,
    Path((id, note_id)): Path<(String, String)>,
) -> Result<Json<ApiTicket>, ApiError> {
    let entry = state.default_entry();
    let ticket = entry
        .resolve(&id)?
        .ok_or_else(|| ApiError::not_found(&id))?;
    let note_id = Ulid::from_string(&note_id)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid note ULID"))?;
    let updated = ops::delete_note(&entry.store, &ticket.id, &note_id, now())?;
    state.changed_in(&entry, "updated", &updated);
    Ok(Json(api_ticket(&entry, &updated)?))
}

pub(crate) async fn add_ticket_attachment(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<ApiTicket>), ApiError> {
    let entry = state.default_entry();
    let ticket = entry
        .resolve(&id)?
        .ok_or_else(|| ApiError::not_found(&id))?;
    let filename = attachment_filename(&headers)?;
    let metadata = attachment_metadata(&headers)?;
    let (updated, _) = entry.store.write_attachment_with_metadata(
        &ticket.id,
        Ulid::new(),
        now(),
        &filename,
        &body,
        metadata,
    )?;
    state.changed_in(&entry, "attachment_added", &updated);
    Ok((StatusCode::CREATED, Json(api_ticket(&entry, &updated)?)))
}

pub(crate) fn attachment_filename(headers: &HeaderMap) -> Result<String, ApiError> {
    let raw = headers
        .get("x-hotsheet-filename")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "missing x-hotsheet-filename"))?;
    if headers
        .get("x-hotsheet-filename-encoding")
        .and_then(|value| value.to_str().ok())
        != Some("percent")
    {
        return Ok(raw.to_owned());
    }
    decode_attachment_header(raw, "filename")
}

pub(crate) fn attachment_metadata(
    headers: &HeaderMap,
) -> Result<hotsheet_model::AttachmentMetadata, ApiError> {
    use hotsheet_model::{
        AttachmentActor, AttachmentActorRole, AttachmentMetadata, AttachmentPurpose,
    };
    let encoded = headers
        .get("x-hotsheet-metadata-encoding")
        .and_then(|value| value.to_str().ok())
        == Some("percent");
    let text = |name: &'static str| -> Result<Option<String>, ApiError> {
        let Some(raw) = headers.get(name).and_then(|value| value.to_str().ok()) else {
            return Ok(None);
        };
        let value = if encoded {
            decode_attachment_header(raw, name)?
        } else {
            raw.to_owned()
        };
        Ok((!value.trim().is_empty()).then_some(value))
    };
    let role = match text("x-hotsheet-actor-role")?.as_deref() {
        None => None,
        Some("human") => Some(AttachmentActorRole::Human),
        Some("ai") => Some(AttachmentActorRole::Ai),
        Some("system") => Some(AttachmentActorRole::System),
        Some("unknown") => Some(AttachmentActorRole::Unknown),
        Some(_) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "attachment actor role must be human, ai, system, or unknown",
            ));
        }
    };
    let identity = text("x-hotsheet-actor-identity")?;
    let display_name = text("x-hotsheet-actor-name")?;
    if role.is_none() && (identity.is_some() || display_name.is_some()) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "attachment actor identity/name requires actor role",
        ));
    }
    let purpose = text("x-hotsheet-attachment-purpose")?
        .as_deref()
        .map(|value| {
            value.parse::<AttachmentPurpose>().map_err(|_| {
                ApiError::new(StatusCode::BAD_REQUEST, "attachment purpose is invalid")
            })
        })
        .transpose()?;
    let metadata = AttachmentMetadata {
        batch_id: text("x-hotsheet-attachment-batch")?,
        batch_label: text("x-hotsheet-attachment-batch-label")?,
        actor: role.map(|role| AttachmentActor {
            identity,
            display_name,
            role,
        }),
        purpose,
    };
    validate_attachment_metadata(&metadata)?;
    Ok(metadata)
}

pub(crate) fn validate_attachment_metadata(
    metadata: &hotsheet_model::AttachmentMetadata,
) -> Result<(), ApiError> {
    metadata
        .validate()
        .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, message))
}

fn decode_attachment_header(raw: &str, field: &str) -> Result<String, ApiError> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes
                .get(index + 1)
                .and_then(|value| (*value as char).to_digit(16));
            let low = bytes
                .get(index + 2)
                .and_then(|value| (*value as char).to_digit(16));
            let (Some(high), Some(low)) = (high, low) else {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!("invalid encoded attachment {field}"),
                ));
            };
            decoded.push(((high << 4) | low) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("invalid encoded attachment {field}"),
        )
    })
}

pub(crate) async fn close_ticket(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<CloseReq>,
) -> Result<Json<ApiTicket>, ApiError> {
    Ok(Json(do_close(
        &state,
        &state.default_entry(),
        &id,
        None,
        req,
    )?))
}

/// `POST /batch` — apply the same field update to many tickets (HS2-86). One bad id doesn't
/// abort the rest: each ticket's outcome is reported. Default-store.
pub(crate) async fn batch_update(
    State(state): State<AppState>,
    Json(mut req): Json<BatchReq>,
) -> Result<Json<BatchResult>, ApiError> {
    let entry = state.default_entry();
    // HS2-PDSHNN, HS2-9KZSD4: validate the group once for the whole selection. A store
    // takes group ids only, so an invalid value or a name refuses the batch before any
    // write.
    if matches!(req.update.group, Some(Some(_))) {
        req.update.group = groups::resolve_for_write(req.update.group.take())?;
        req.update.group_resolved = true;
    }
    // HS2-A820C1: the same for the milestone; a store takes milestone ids only.
    if matches!(req.update.milestone, Some(Some(_))) {
        req.update.milestone =
            crate::routes::milestones::resolve_link_for_store(req.update.milestone.take())?;
        req.update.milestone_resolved = true;
    }
    let mut updated = Vec::new();
    let mut errors = Vec::new();
    for id in &req.ids {
        match do_update(&state, &entry, id, req.update.clone()) {
            Ok(t) => updated.push(t.slug),
            Err(e) => errors.push(BatchError {
                id: id.clone(),
                message: e.message,
            }),
        }
    }
    Ok(Json(BatchResult { updated, errors }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use hotsheet_model::AttachmentPurpose;

    const PURPOSE: &str = "x-hotsheet-attachment-purpose";

    #[test]
    fn hs2_f4997b_attachment_purpose_header_preserves_absence_and_encoding() {
        let mut headers = HeaderMap::new();
        assert_eq!(attachment_metadata(&headers).unwrap().purpose, None);

        headers.insert(PURPOSE, HeaderValue::from_static(" "));
        assert_eq!(attachment_metadata(&headers).unwrap().purpose, None);

        headers.insert(
            "x-hotsheet-metadata-encoding",
            HeaderValue::from_static("percent"),
        );
        headers.insert(PURPOSE, HeaderValue::from_static("%20%09"));
        assert_eq!(attachment_metadata(&headers).unwrap().purpose, None);

        headers.insert(PURPOSE, HeaderValue::from_static("%72eference"));
        assert_eq!(
            attachment_metadata(&headers).unwrap().purpose,
            Some(AttachmentPurpose::Reference)
        );
    }

    #[test]
    fn hs2_f4997b_attachment_purpose_header_preserves_error_order() {
        let mut headers = HeaderMap::new();
        let check_error = |headers: &HeaderMap, message| {
            let error = attachment_metadata(headers).unwrap_err();
            assert_eq!(error.status, StatusCode::BAD_REQUEST);
            assert_eq!(error.message, message);
        };

        headers.insert(
            "x-hotsheet-actor-identity",
            HeaderValue::from_static("sample"),
        );
        headers.insert(
            "x-hotsheet-attachment-batch-label",
            HeaderValue::from_static("sample"),
        );
        headers.insert(
            "x-hotsheet-metadata-encoding",
            HeaderValue::from_static("percent"),
        );
        headers.insert(PURPOSE, HeaderValue::from_static("%"));
        check_error(
            &headers,
            "attachment actor identity/name requires actor role",
        );

        headers.remove("x-hotsheet-actor-identity");
        check_error(
            &headers,
            "invalid encoded attachment x-hotsheet-attachment-purpose",
        );

        headers.insert(PURPOSE, HeaderValue::from_static("%20reference"));
        check_error(&headers, "attachment purpose is invalid");

        headers.insert(PURPOSE, HeaderValue::from_static("reference"));
        check_error(&headers, "attachment batch_label requires batch_id");
    }
}
