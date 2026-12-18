//! Provider ticket routes: read, create, update, feedback, not-working reports, close, assign, and copy/move (HS2-YMG48C).

use crate::api_error::{ActorReq, ApiError, parse_actor, request_creator};
use crate::dto::{
    AiFeedbackReq, CloseReq, CreateReq, DuplicateOfReq, ListParams, UpdateReq, parse_fields,
};
use crate::multistore::StoreEntry;
use crate::routes::checkout_tickets::resolve_project_ticket_ref;
use crate::routes::checkouts::TRUNCATED_HEADER;
use crate::routes::providers::{
    ProviderTransferBody, hosted_provider_registry, provider_for, provider_for_assignment,
    provider_for_close, provider_for_create, provider_for_current_user_assignment,
    provider_for_note_append, provider_for_restore, provider_for_timed_update, provider_read_get,
    provider_read_query, provider_transfer_error,
};
use crate::routes::ticket_writes::AssignReq;
use crate::routes::tickets::api_ticket;
use crate::{AppState, ChangeEvent, initial_status, now, opt_parse};
use axum::Json;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use hotsheet_model::{CloseReason, NoteKind, ReviewRequest, Status, Ticket, Ulid};
use hotsheet_ticketing::{
    ApiTicket, MutationContext, NewTicket, NotWorkingReport, ProviderDraft, ProviderEvidence,
    ProviderMutationTiming, ProviderPatch, copy_between, copy_between_with, move_between, ops,
};
use serde::Deserialize;
use std::time::{Duration, Instant};

/// Full provider tickets by default (the web client's shape). An explicit `compact=true`
/// returns the shared compact row and `fields` keeps only the named keys, so a queue
/// discovery read through a qualified connection is as lean as a store list (HS2-DXD7DZ).
/// The array follows the store lists' bounded-response contract (HS2-6YXGKH): an implicit
/// read that would exceed `STORE_READ_MAX_ROWS` fails with 400, and an explicit `limit`
/// truncates with `x-hotsheet-truncated: true`. Larger reads page through the checkout
/// route with `page_size`.
pub(crate) async fn list_provider_tickets(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    Query(params): Query<ListParams>,
) -> Result<Response, ApiError> {
    let compact = params.compact == Some(true);
    let fields = parse_fields(&params.fields)?;
    let mut query = params.into_query(state.store.root())?;
    let bound = ops::StoreReadBound::new(query.limit).map_err(provider_bound_error)?;
    query.limit = Some(bound.fetch_limit());
    let mut tickets = provider_read_query(&state, &connection_id, &query)?;
    let truncated = bound.finish(&mut tickets).map_err(provider_bound_error)?;
    let mut response = Json(hotsheet_ticketing::wire::provider_list_rows(
        &tickets, compact, &fields,
    ))
    .into_response();
    if truncated {
        response
            .headers_mut()
            .insert(TRUNCATED_HEADER, HeaderValue::from_static("true"));
    }
    Ok(response)
}

/// The store bound's refusals name `page_after`, which provider lists do not support;
/// larger provider reads page through the checkout route instead (HS2-6YXGKH).
fn provider_bound_error(error: ops::StoreReadBoundError) -> ApiError {
    let max = ops::STORE_READ_MAX_ROWS;
    let message = match error {
        ops::StoreReadBoundError::LimitTooLarge => format!(
            "limit must be at most {max}; page larger reads with GET /checkouts/{{checkout}}/tickets and page_size"
        ),
        ops::StoreReadBoundError::TooManyRows => format!(
            "more than {max} tickets match; pass limit (at most {max}) or page with GET /checkouts/{{checkout}}/tickets and page_size"
        ),
    };
    ApiError::new(StatusCode::BAD_REQUEST, message)
}

pub(crate) async fn get_provider_ticket(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
) -> Result<Json<ApiTicket>, ApiError> {
    provider_read_get(&state, &connection_id, &id).map(Json)
}

pub(crate) async fn restore_provider_ticket(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
) -> Result<Json<ApiTicket>, ApiError> {
    let Some(entry) = state.host.get(&connection_id) else {
        // An external provider restores from its own Trash (GitHub Issues GH-5, GitLab
        // HS2-DBKM89, Jira HS2-73Z1R8) or refuses by capability name; unknown connections keep
        // their not-found diagnostics.
        let restored = provider_for_restore(&state, &connection_id)?
            .restore(&id, now())
            .map_err(provider_transfer_error)?;
        announce_external_provider_write(&state, &connection_id, &restored);
        return Ok(Json(restored));
    };
    let ticket = entry
        .resolve(&id)?
        .ok_or_else(|| ApiError::not_found(&id))?;
    let restored = ops::restore(&entry.store, &ticket.id, now())?;
    state.changed_in(&entry, "updated", &restored);
    Ok(Json(api_ticket(&entry, &restored)?))
}

pub(crate) async fn create_provider_ticket(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    Json(req): Json<CreateReq>,
) -> Result<(StatusCode, Json<ApiTicket>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(do_provider_create(&state, &connection_id, req)?),
    ))
}

pub(crate) fn do_provider_create(
    state: &AppState,
    connection_id: &str,
    req: CreateReq,
) -> Result<ApiTicket, ApiError> {
    if req.follow_up_to.is_some() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "create follow-ups through a checkout so their project-qualified relationship can be recorded",
        ));
    }
    let priority = opt_parse(req.priority.as_deref())?.unwrap_or_default();
    let status = initial_status(req.status.as_deref())?;
    let created_by = request_creator(&req)?;
    let provider = provider_for_create(state, connection_id)?;
    // HS2-PDSHNN, HS2-9KZSD4: an invalid name is the caller's error (400) whatever the
    // provider; a connection has no registry, so it takes a group id, not a name. A
    // checkout route has already resolved names to ids.
    let group = if req.group_resolved {
        req.group.clone()
    } else {
        crate::routes::groups::validate_for_connection(
            provider.as_ref(),
            req.group.clone().map(Some),
        )?
        .flatten()
    };
    // HS2-A820C1: a connection has no registry, so it takes a milestone id; a checkout
    // route has already resolved titles. A provider without the capability refuses.
    let milestone = if req.milestone_resolved {
        req.milestone.clone()
    } else {
        crate::routes::milestones::validate_for_connection(
            provider.as_ref(),
            req.milestone.clone().map(Some),
        )?
        .flatten()
    };
    let due_on = req.due_on.clone().filter(|due| !due.trim().is_empty());
    let new = ops::normalize_new_ticket_input(NewTicket {
        group: None,
        title: req.title,
        category: req.category.unwrap_or_else(|| "issue".into()),
        priority,
        status,
        details: req.details.unwrap_or_default(),
        tags: req.tags.unwrap_or_default(),
        up_next: req.up_next.unwrap_or(false),
        blocked_by: Vec::new(),
        due_on: None,
        milestone: None,
    });
    let created = provider
        .create(
            MutationContext {
                now: now(),
                generated_id: Ulid::new(),
            },
            ProviderDraft {
                group,
                milestone,
                due_on,
                title: new.title,
                category: new.category,
                priority: new.priority,
                status: new.status,
                details: new.details,
                tags: new.tags,
                up_next: new.up_next,
                blocked_by: req.blocked_by.unwrap_or_default(),
                transfer: None,
                created_by,
            },
        )
        .map_err(provider_transfer_error)?;
    // A hosted git create indexes and announces the ticket like `POST /tickets`, so an
    // immediate indexed list and change-event consumers see it (HS2-JAJY53).
    reindex_hosted_provider_change(state, connection_id, &created, "created");
    Ok(created)
}

pub(crate) async fn update_provider_ticket(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
    Json(req): Json<UpdateReq>,
) -> Result<(HeaderMap, Json<ApiTicket>), ApiError> {
    let started = Instant::now();
    let (ticket, timing) = do_provider_update(&state, &connection_id, None, &id, req)?;
    Ok((
        provider_timing_headers(timing, started.elapsed()),
        Json(ticket),
    ))
}

/// A provider-scoped source ledger. Unsupported connections fail explicitly so a
/// synthesis caller cannot mistake an unreadable provider for zero feedback.
pub(crate) async fn list_provider_ai_feedback(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
) -> Result<Json<Vec<hotsheet_ticketing::AiFeedbackRecord>>, ApiError> {
    let provider = provider_for(&state, &connection_id)?;
    provider
        .ai_feedback_records()
        .map(Json)
        .map_err(|error| match error {
            hotsheet_ticketing::ProviderError::Unsupported { .. } => {
                ApiError::new(StatusCode::NOT_IMPLEMENTED, error.to_string())
            }
            _ => provider_transfer_error(error),
        })
}

pub(crate) fn do_rate_ai_feedback(
    state: &AppState,
    entry: &StoreEntry,
    id: &str,
    feedback: AiFeedbackReq,
    actor: Option<&ActorReq>,
    expected_token: Option<&str>,
    publish: bool,
) -> Result<(ApiTicket, Ticket), ApiError> {
    let (feedback, note_actor) = parse_ai_feedback(feedback, actor)?;
    let ticket = entry.resolve(id)?.ok_or_else(|| ApiError::not_found(id))?;
    // The token is compared with the ticket read under the ticket transaction, so a
    // write landing after the resolve above is a conflict (HS2-W3JD5K).
    let updated = ops::rate_ai_content_if(
        &entry.store,
        &ticket.id,
        now(),
        ops::AiContentRating {
            target: &feedback.target,
            rating: feedback.rating,
            explanation: feedback.explanation,
            actor: Some(note_actor),
        },
        |current| {
            if expected_token.is_some_and(|expected| expected != current.updated_at.as_str()) {
                return Err(RateError::Changed);
            }
            Ok(())
        },
    )
    .map_err(|error| match error {
        RateError::Changed => {
            ApiError::ticket_changed(hotsheet_ticketing::provider::TICKET_CHANGED_SINCE_READ)
        }
        RateError::Store(error) if error.is_io_kind(std::io::ErrorKind::InvalidInput) => {
            ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
        }
        RateError::Store(error) => ApiError::from(error),
    })?;
    // A checkout batch publishes once every item has landed (HS2-A8TTD7).
    if publish {
        state.changed_in(entry, "updated", &updated);
    }
    Ok((api_ticket(entry, &updated)?, updated))
}

/// Why a direct AI-feedback rating was refused: a stale token, or the store's own error
/// (whose invalid-input kind maps to 400).
enum RateError {
    Changed,
    Store(hotsheet_ticketing::StoreError),
}

impl From<hotsheet_ticketing::StoreError> for RateError {
    fn from(error: hotsheet_ticketing::StoreError) -> Self {
        Self::Store(error)
    }
}

fn parse_ai_feedback(
    feedback: AiFeedbackReq,
    actor: Option<&ActorReq>,
) -> Result<(hotsheet_model::AiFeedback, hotsheet_model::NoteActor), ApiError> {
    let Some(actor) = parse_actor(actor)? else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "AI feedback requires a rater actor",
        ));
    };
    let note_actor = hotsheet_ticketing::actor::note_actor(Some(&actor)).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "AI feedback requires a rater actor",
        )
    })?;
    if note_actor.id.as_deref().is_none_or(str::is_empty) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "AI feedback requires a stable rater id",
        ));
    }
    let rating =
        serde_json::from_value::<Option<hotsheet_model::AiFeedbackRating>>(feedback.rating)
            .map_err(|error| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!("AI feedback rating: {error}"),
                )
            })?;
    Ok((
        hotsheet_model::AiFeedback {
            target: feedback.target,
            rating,
            explanation: feedback.explanation,
        },
        note_actor,
    ))
}

/// `project_id` is the route's checkout, preferred as the code checkout of an AI
/// completion's remote-commit check (HS2-Z0VYZ5); provider-scoped routes pass `None`.
pub(crate) fn do_provider_update(
    state: &AppState,
    connection_id: &str,
    project_id: Option<&str>,
    id: &str,
    req: UpdateReq,
) -> Result<(ApiTicket, ProviderMutationTiming), ApiError> {
    if let Some(feedback) = req.ai_feedback.clone() {
        req.validate_feedback_only()?;
        let provider = provider_for(state, connection_id)?;
        let (feedback, actor) = parse_ai_feedback(feedback, req.actor.as_ref())?;
        let ticket = provider
            .rate_ai_content(id, now(), feedback, actor, req.expected_token.as_deref())
            .map_err(|error| match error {
                hotsheet_ticketing::ProviderError::Unsupported { .. } => {
                    ApiError::new(StatusCode::NOT_IMPLEMENTED, error.to_string())
                }
                hotsheet_ticketing::ProviderError::Store(ref store_error)
                    if store_error.is_io_kind(std::io::ErrorKind::InvalidInput) =>
                {
                    ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                }
                _ => provider_transfer_error(error),
            })?;
        reindex_hosted_provider_write(state, connection_id, &ticket);
        return Ok((ticket, ProviderMutationTiming::default()));
    }
    let provider = match (&req.note_id, &req.note) {
        (None, Some(_)) => provider_for_note_append(state, connection_id)?,
        (None, None) => provider_for_timed_update(state, connection_id)?,
        (Some(_), _) => provider_for(state, connection_id)?,
    };
    if req.note_id.is_some()
        && req.note_kind.is_some()
        && !provider.descriptor().capabilities.note_kind_edit
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("provider connection '{connection_id}' does not support note_kind_edit"),
        ));
    }
    // HS2-J4G9GB: linking an existing note is a separate, explicitly reported capability.
    if req.note_id.is_some()
        && req.response_to.is_some()
        && !provider.descriptor().capabilities.note_response_link
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("provider connection '{connection_id}' does not support note_response_link"),
        ));
    }
    if req.note_id.is_some() && !provider.supports_note_edit() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("provider connection '{connection_id}' does not support note editing"),
        ));
    }
    if req.note_id.is_some()
        && req.note_summary.is_some()
        && !provider.descriptor().capabilities.note_kind_edit
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("provider connection '{connection_id}' does not support note summary editing"),
        ));
    }
    if req.note_id.is_none()
        && req.note_summary.is_some()
        && req.note.as_deref().is_none_or(str::is_empty)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "note_summary requires a non-empty note",
        ));
    }
    if req.note_id.is_none() && req.note_summary == Some(None) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "cannot clear a newly appended note summary",
        ));
    }
    if req.response_to.is_some()
        && req.note_id.is_none()
        && req.note.as_deref().is_none_or(str::is_empty)
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "response_to requires an appended note or note_id",
        ));
    }
    // A hosted Markdown store refuses an invalid existing-note link before any field writes.
    if let (Some(note_id), Some(Some(request_id))) = (req.note_id.as_deref(), &req.response_to)
        && let Some(entry) = state.host.get(connection_id)
        && let Ok(native) = Ulid::from_string(id)
        && let Ok(note_id) = Ulid::from_string(note_id)
        && let Ok(current) = entry.store.read_ticket(&native)
        && current.notes.iter().any(|note| note.id == note_id)
    {
        ops::validate_note_response_link(&current, &note_id, req.note_kind, request_id)?;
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
    let confidence_change = req.note_confidence_change(req.note_id.is_some())?;
    // An append's null means "no score"; only an edit can clear one (HS2-CY4CWC).
    let note_confidence = confidence_change.flatten();
    if (note_confidence.is_some() || (req.note_id.is_some() && confidence_change.is_some()))
        && !provider.supports_note_confidence()
    {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("provider connection '{connection_id}' does not support note confidence"),
        ));
    }
    let status = opt_parse(req.status.as_deref())?;
    let actor = parse_actor(req.actor.as_ref())?;
    let remote = if actor
        .as_ref()
        .is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai)
        && status == Some(Status::Completed)
    {
        let current = provider.get(id).map_err(provider_transfer_error)?;
        let scores_now = match &req.note_id {
            Some(_) => matches!(confidence_change, Some(Some(_))),
            None => req.note.is_some() && note_confidence.is_some(),
        };
        let completes = hotsheet_ticketing::actor::completes(current.status, status);
        hotsheet_ticketing::actor::check_completion(
            actor.as_ref(),
            &current.slug,
            completes,
            scores_now || hotsheet_ticketing::actor::api_scored_in_current_cycle(&current),
        )?;
        check_remote_commits(
            state,
            connection_id,
            project_id,
            actor.as_ref(),
            completes,
            &current.slug,
            &req.commit_claim(),
        )?
    } else {
        hotsheet_ticketing::completion_remote::Outcome::NotApplicable
    };
    let group = if req.group_resolved {
        req.group.clone()
    } else {
        crate::routes::groups::validate_for_connection(provider.as_ref(), req.group.clone())?
    };
    let milestone = if req.milestone_resolved {
        req.milestone.clone()
    } else {
        crate::routes::milestones::validate_for_connection(
            provider.as_ref(),
            req.milestone.clone(),
        )?
    };
    let due_on = req
        .due_on
        .clone()
        .map(|due| due.filter(|due| !due.trim().is_empty()));
    let timestamp = now();
    let edited_at = timestamp.clone();
    let note = req.note.clone();
    let note_id = req.note_id.clone();
    let note_kind = req.note_kind.unwrap_or(NoteKind::Regular);
    let note_summary = req.note_summary.clone();
    let allow_feedback_prompt_edit = req.edit_feedback_prompt;
    let (mut ticket, timing) = provider
        .update_timed(
            id,
            timestamp.clone(),
            ProviderPatch {
                group,
                milestone,
                due_on,
                actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                expected_token: req.expected_token,
                title: req.title,
                details: req.details,
                category: req.category,
                priority: opt_parse(req.priority.as_deref())?,
                status,
                started_phase: req
                    .started_phase
                    .as_ref()
                    .map(|phase| opt_parse(phase.as_deref()))
                    .transpose()?,
                tags: req.tags,
                up_next: req.up_next,
                blocked_by: req.blocked_by,
                blocked_reason: req.blocked_reason,
            },
        )
        .map_err(|error| match &error {
            // HS2-0R7XCR: a refused phase is the caller's request, as on the other surfaces.
            hotsheet_ticketing::ProviderError::Store(
                hotsheet_ticketing::StoreError::StartedPhaseRequiresStarted { .. },
            ) => ApiError::new(StatusCode::BAD_REQUEST, error.to_string()),
            _ => provider_transfer_error(error),
        })?;
    // The fields are already written even if a later compound note or outcome step fails.
    state.external_backlinks.invalidate(connection_id);
    let edit = ops::NoteEditInput {
        kind: req.note_kind,
        text: note,
        summary: note_summary.clone(),
        confidence: confidence_change,
        actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
        allow_feedback_prompt_edit,
        response_to: if note_id.is_some() {
            req.response_to.clone()
        } else {
            None
        },
    };
    match (note_id, edit) {
        (Some(note_id), edit) if !edit.is_empty() => {
            ticket = provider
                .edit_note_with_metadata(id, &note_id, timestamp, edit)
                .map_err(|error| match &error {
                    hotsheet_ticketing::ProviderError::Store(
                        hotsheet_ticketing::StoreError::InvalidFeedbackResponse(_),
                    ) => ApiError::invalid_response_target(error.to_string()),
                    _ => provider_transfer_error(error),
                })?;
            // HS2-C1CFSH: an explicit regular note never opens a request; say so.
            ticket
                .warnings
                .extend(hotsheet_ticketing::wire::api_note_feedback_marker_warning(
                    &ticket, &note_id,
                ));
        }
        (
            None,
            ops::NoteEditInput {
                text: Some(note), ..
            },
        ) => {
            // HS2-C1CFSH and HS2-4ZC8VT feedback-authoring warnings.
            let marker_warning = ops::note_feedback_warnings(
                note_kind,
                req.note_kind.is_some(),
                matches!(req.response_to, Some(Some(_))),
                actor
                    .as_ref()
                    .is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai),
                &note,
            );
            ticket = provider
                .add_note_with_metadata(
                    id,
                    MutationContext {
                        now: timestamp,
                        generated_id: Ulid::new(),
                    },
                    note_kind,
                    ops::NoteMetadataInput {
                        kind_explicit: req.note_kind.is_some(),
                        human_edited: false,
                        summary: note_summary.flatten(),
                        confidence: note_confidence,
                        actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                        ai_feedback: None,
                        response_to: req.response_to.clone().flatten(),
                    },
                    note,
                )
                .map_err(|error| match &error {
                    hotsheet_ticketing::ProviderError::Store(
                        hotsheet_ticketing::StoreError::InvalidFeedbackResponse(_),
                    ) => ApiError::invalid_response_target(error.to_string()),
                    // HS2-0HV47E: the adapters' typed refusal, matched by its constant.
                    hotsheet_ticketing::ProviderError::Conflict { message, .. }
                        if message
                            == hotsheet_ticketing::provider::INVALID_NOTE_RESPONSE_TARGET =>
                    {
                        ApiError::invalid_response_target(error.to_string())
                    }
                    _ => provider_transfer_error(error),
                })?;
            ticket.warnings.extend(marker_warning);
        }
        _ => {}
    }
    let mut ticket = with_remote_outcome(provider.as_ref(), id, actor.as_ref(), &remote, ticket)?;
    // HS2-0R7XCR: an edit that ends a claim says so. This route only sees the ticket after the
    // edit, so the release is the history's last event, stamped with this edit's time.
    if ticket.claimed_by.is_none()
        && let Some(released) = ticket.claim_history.last().filter(|event| {
            event.kind == hotsheet_model::ClaimEventKind::Release && event.at == edited_at
        })
    {
        let notice = ops::released_claim_notice(&released.worker, &ticket.slug, ticket.status);
        ticket.warnings.push(notice);
    }
    reindex_hosted_provider_write(state, connection_id, &ticket);
    // A completed command ticket in an external provider is cleaned up now, and the caller
    // sees the archived or trashed result (HS2-27C161).
    let ticket = if status.is_some() {
        crate::command_cleanup::after_provider_write(state, connection_id, ticket)
    } else {
        ticket
    };
    Ok((ticket, timing))
}

pub(crate) fn provider_timing_headers(
    timing: ProviderMutationTiming,
    total: Duration,
) -> HeaderMap {
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    let value = format!(
        "provider_read;dur={:.1}, provider_token;dur={:.1}, provider_write;dur={:.1}, provider_ack;dur={:.1}, provider_queue;dur={:.1}, provider_total;dur={:.1}",
        ms(timing.remote_read),
        ms(timing.token_check),
        ms(timing.remote_write),
        ms(timing.acknowledgement),
        ms(timing.queue_wait),
        ms(total),
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        "server-timing",
        axum::http::HeaderValue::from_str(&value).expect("numeric provider timing"),
    );
    headers
}

/// A provider-route write to a hosted git store reindexes and broadcasts the ticket at
/// once, like the legacy route, so an immediate list read sees it (read-your-writes; the
/// derived `latest_confidence` column depends on it, HS2-RD4M29). External providers are
/// authoritative remotely and have no local index row; their write is announced as a
/// scoped invalidation instead (HS2-YBF6Y3).
fn reindex_hosted_provider_write(state: &AppState, connection_id: &str, ticket: &ApiTicket) {
    reindex_hosted_provider_change(state, connection_id, ticket, "updated");
}

/// Reindex and broadcast one hosted git provider-route write under `kind` (`created` or
/// `updated`). For an external provider (GitHub, GitLab, Jira) publish a `changed`
/// invalidation scoped to the connection and native id, the same shape a GitHub webhook
/// delivers, so every other open client re-reads the ticket instead of waiting for a
/// webhook GitLab and Jira never send (HS2-YBF6Y3).
fn reindex_hosted_provider_change(
    state: &AppState,
    connection_id: &str,
    ticket: &ApiTicket,
    kind: &str,
) {
    let Some(entry) = state.host.get(connection_id) else {
        announce_external_provider_write(state, connection_id, ticket);
        return;
    };
    let Ok(id) = Ulid::from_string(&ticket.native_id) else {
        return;
    };
    if let Ok(ticket) = entry.store.read_ticket(&id) {
        state.changed_in(&entry, kind, &ticket);
    }
}

/// Announce a synchronous provider write and hand its ticket back as the response.
fn announced_provider_write(
    state: &AppState,
    connection_id: &str,
    ticket: ApiTicket,
) -> Json<ApiTicket> {
    reindex_hosted_provider_write(state, connection_id, &ticket);
    Json(ticket)
}

fn announce_external_provider_write(state: &AppState, connection_id: &str, ticket: &ApiTicket) {
    state.external_backlinks.invalidate(connection_id);
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: connection_id.into(),
        kind: "changed".into(),
        id: ticket.native_id.clone(),
        slug: ticket.slug.clone(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

pub(crate) async fn report_provider_ticket_not_working(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
    mut multipart: Multipart,
) -> Result<Json<ApiTicket>, ApiError> {
    let provider = provider_for(&state, &connection_id)?;
    if !provider.descriptor().capabilities.not_working_report {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!(
                "provider connection '{connection_id}' does not support an atomic Not Working report"
            ),
        ));
    }
    let timestamp = now();
    let mut note = None;
    let mut expected_token = None;
    let mut evidence = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?
    {
        match field.name() {
            Some("note") => {
                note =
                    Some(field.text().await.map_err(|error| {
                        ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                    })?);
            }
            Some("expected_token") => {
                expected_token =
                    Some(field.text().await.map_err(|error| {
                        ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                    })?);
            }
            Some("evidence") => {
                let filename = field.file_name().unwrap_or("attachment").to_string();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
                evidence.push(ProviderEvidence {
                    id: Ulid::new(),
                    filename,
                    created_at: timestamp.clone(),
                    bytes: bytes.to_vec(),
                });
            }
            _ => {}
        }
    }
    let note = note.and_then(|text| (!text.trim().is_empty()).then(|| (Ulid::new(), text)));
    if note.is_none() && evidence.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a Not Working report requires a note or at least one evidence attachment",
        ));
    }
    provider
        .report_not_working(
            &id,
            timestamp,
            NotWorkingReport {
                expected_token,
                note,
                evidence,
            },
        )
        .map_err(provider_transfer_error)
        .map(|ticket| announced_provider_write(&state, &connection_id, ticket))
}

#[derive(Deserialize)]
pub(crate) struct NotWorkingJsonRequest {
    note: Option<String>,
    expected_token: Option<String>,
    #[serde(default)]
    evidence: Vec<NotWorkingJsonEvidence>,
}

#[derive(Deserialize)]
struct NotWorkingJsonEvidence {
    filename: String,
    content_base64: String,
}

pub(crate) async fn report_provider_ticket_not_working_json(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
    Json(body): Json<NotWorkingJsonRequest>,
) -> Result<Json<ApiTicket>, ApiError> {
    use base64::Engine;

    let provider = provider_for(&state, &connection_id)?;
    if !provider.descriptor().capabilities.not_working_report {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!(
                "provider connection '{connection_id}' does not support an atomic Not Working report"
            ),
        ));
    }
    let timestamp = now();
    let note = body
        .note
        .and_then(|text| (!text.trim().is_empty()).then(|| (Ulid::new(), text)));
    let evidence = body
        .evidence
        .into_iter()
        .map(|item| {
            if item.filename.trim().is_empty() {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "evidence filename is required",
                ));
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(item.content_base64)
                .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid evidence base64"))?;
            Ok(ProviderEvidence {
                id: Ulid::new(),
                filename: item.filename,
                created_at: timestamp.clone(),
                bytes,
            })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    if note.is_none() && evidence.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a Not Working report requires a note or at least one evidence attachment",
        ));
    }
    provider
        .report_not_working(
            &id,
            timestamp,
            NotWorkingReport {
                expected_token: body.expected_token,
                note,
                evidence,
            },
        )
        .map_err(provider_transfer_error)
        .map(|ticket| announced_provider_write(&state, &connection_id, ticket))
}

pub(crate) async fn delete_provider_ticket_note(
    State(state): State<AppState>,
    Path((connection_id, id, note_id)): Path<(String, String, String)>,
) -> Result<Json<ApiTicket>, ApiError> {
    let provider = provider_for(&state, &connection_id)?;
    if !provider.supports_note_delete() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("provider connection '{connection_id}' does not support note deletion"),
        ));
    }
    provider
        .delete_note(&id, &note_id, now())
        .map_err(provider_transfer_error)
        .map(|ticket| announced_provider_write(&state, &connection_id, ticket))
}

pub(crate) async fn close_provider_ticket(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
    Json(mut req): Json<CloseReq>,
) -> Result<Json<ApiTicket>, ApiError> {
    let duplicate_of = match req.duplicate_of.take() {
        Some(DuplicateOfReq::Legacy(reference)) => Some(reference),
        Some(DuplicateOfReq::Qualified(reference)) => {
            let target = resolve_project_ticket_ref(&state, reference, None)?;
            // This compatibility route is provider-scoped rather than checkout-scoped,
            // so it has no source project identity to compare. Treat the same provider
            // connection/native pair as the same underlying ticket. Checkout routes use
            // all three ProjectTicketRef fields below.
            if target.connection_id == connection_id && target.native_id == id {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "a ticket cannot be a duplicate of itself",
                ));
            }
            Some(target.qualified())
        }
        None => None,
    };
    do_provider_close(&state, &connection_id, None, &id, &req, duplicate_of).map(Json)
}

/// Close a provider ticket after the AI completion rules (HS2-RD4M29, HS2-Z0VYZ5), for
/// both the provider-scoped and the checkout-scoped close routes. `project_id` is the
/// route's checkout, preferred as the code checkout; `duplicate_of` is already resolved.
pub(crate) fn do_provider_close(
    state: &AppState,
    connection_id: &str,
    project_id: Option<&str>,
    id: &str,
    req: &CloseReq,
    duplicate_of: Option<String>,
) -> Result<ApiTicket, ApiError> {
    let provider = provider_for_close(state, connection_id)?;
    let reason: CloseReason = opt_parse(Some(&req.reason))?.expect("required close reason");
    // HS2-28BZE5: refuse a reason or duplicate the provider cannot record, before any read.
    hotsheet_ticketing::provider::check_close_capability(
        provider.as_ref(),
        reason,
        duplicate_of.as_deref(),
    )
    .map_err(provider_transfer_error)?;
    let actor = parse_actor(req.actor.as_ref())?;
    let remote = if actor
        .as_ref()
        .is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai)
    {
        let current = provider.get(id).map_err(provider_transfer_error)?;
        let completes = hotsheet_ticketing::actor::close_completes(current.status, reason);
        hotsheet_ticketing::actor::check_completion(
            actor.as_ref(),
            &current.slug,
            completes,
            hotsheet_ticketing::actor::api_scored_in_current_cycle(&current),
        )?;
        check_remote_commits(
            state,
            connection_id,
            project_id,
            actor.as_ref(),
            completes,
            &current.slug,
            &hotsheet_ticketing::completion_remote::CommitClaim {
                commits: req.commits.clone(),
                no_commit: req.no_commit,
            },
        )?
    } else {
        hotsheet_ticketing::completion_remote::Outcome::NotApplicable
    };
    let closed = provider
        .close(id, now(), reason, duplicate_of)
        .map_err(provider_transfer_error)?;
    state.external_backlinks.invalidate(connection_id);
    let closed = with_remote_outcome(provider.as_ref(), id, actor.as_ref(), &remote, closed)?;
    reindex_hosted_provider_write(state, connection_id, &closed);
    Ok(closed)
}

/// HS2-Z0VYZ5: an AI completion of a provider ticket must have its commits on the remote,
/// exactly as a Git-store completion (HS2-R8ZH4K). The code checkout is the route's
/// checkout, else a registered checkout linking this connection (or, for a hosted Git
/// connection, its store); the provider itself never holds code.
fn check_remote_commits(
    state: &AppState,
    connection_id: &str,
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
    let store_root = state
        .host
        .get(connection_id)
        .map(|entry| entry.store.root().to_path_buf());
    let repo = remote::provider_code_checkout(
        &state.checkout_registry,
        connection_id,
        store_root.as_deref(),
        preferred.as_deref(),
    );
    Ok(remote::check(
        actor,
        completes,
        slug,
        repo.as_deref(),
        claim,
        true,
    )?)
}

/// Record a passing remote-commit check on the written ticket: the opt-out's history note
/// through the provider, and the warning when no code checkout was known.
fn with_remote_outcome(
    provider: &dyn hotsheet_ticketing::TicketProvider,
    id: &str,
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    remote: &hotsheet_ticketing::completion_remote::Outcome,
    ticket: ApiTicket,
) -> Result<ApiTicket, ApiError> {
    let mut ticket = match hotsheet_ticketing::completion_remote::record_provider(
        provider,
        id,
        now(),
        actor,
        remote,
    )
    .map_err(provider_transfer_error)?
    {
        Some(mut recorded) => {
            recorded.warnings.splice(0..0, ticket.warnings);
            recorded
        }
        None => ticket,
    };
    ticket.warnings.extend(remote.warning().map(str::to_owned));
    Ok(ticket)
}

pub(crate) async fn assign_provider_ticket(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
    Json(req): Json<AssignReq>,
) -> Result<Json<ApiTicket>, ApiError> {
    let at = now();
    let reviews = req
        .reviews
        .into_iter()
        .map(|review| ReviewRequest {
            who: review.who,
            kind: review.kind,
            by: Ulid::new(),
            at: at.clone(),
            requested_by: None,
        })
        .collect();
    let provider = provider_for_assignment(&state, &connection_id)?;
    // HS2-6PDA6C: a stale token is refused on a fresh read before anything is written.
    if let Some(token) = req.expected_token.as_deref()
        && provider
            .get(&id)
            .map_err(provider_transfer_error)?
            .updated_at
            != token
    {
        return Err(ApiError::ticket_changed(
            hotsheet_ticketing::provider::TICKET_CHANGED_SINCE_READ,
        ));
    }
    provider
        .assign_changes(&id, at, req.assignees, reviews, req.remove_reviews)
        .map_err(provider_transfer_error)
        .map(|ticket| announced_provider_write(&state, &connection_id, ticket))
}

pub(crate) async fn assign_provider_current_user(
    State(state): State<AppState>,
    Path((connection_id, id)): Path<(String, String)>,
) -> Result<Json<ApiTicket>, ApiError> {
    provider_for_current_user_assignment(&state, &connection_id)?
        .assign_current_user(&id)
        .map_err(provider_transfer_error)
        .map(|ticket| announced_provider_write(&state, &connection_id, ticket))
}

pub(crate) async fn provider_copy_route(
    State(state): State<AppState>,
    Json(body): Json<ProviderTransferBody>,
) -> Result<(StatusCode, Json<hotsheet_ticketing::TransferOutcome>), ApiError> {
    // The server-wide lock must precede admission. A waiting retry may have a
    // different current source configuration by the time it can run.
    let outcome = state
        .injected_providers
        .with_transfer_operation(&body.operation_id, || {
            copy_between(
                &hosted_provider_registry(
                    &state,
                    &body.source.connection_id,
                    &body.destination_connection,
                    false,
                )?,
                body.source,
                &body.destination_connection,
                &body.operation_id,
                now(),
            )
            .map_err(provider_transfer_error)
        })?;
    Ok((StatusCode::CREATED, Json(outcome)))
}

/// Body for a paste or drag copy into a checkout (HS2-3AJS22).
#[derive(Debug, Deserialize)]
pub(crate) struct CheckoutCopyBody {
    source: hotsheet_ticketing::TicketRef,
    /// The checkout the source ticket was read through, so its store is hosted first.
    #[serde(default)]
    source_checkout: Option<String>,
    operation_id: String,
    #[serde(default, flatten)]
    copy: hotsheet_ticketing::CopyOptions,
}

/// Host a checkout source's store if it is not hosted yet (a no-op for external providers,
/// which the provider configuration already registers).
fn host_checkout_source(
    state: &AppState,
    reference: &str,
    connection_id: &str,
) -> Result<(), ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(crate::routes::checkouts::checkout_lookup_error)?;
    if let Some(source) = checkout
        .sources
        .iter()
        .find(|source| source.connection_id == connection_id)
    {
        state.hosted_source(source);
    }
    Ok(())
}

/// `POST /checkouts/{reference}/ticket-copies`: copy a hosted ticket into the checkout's
/// default ticket source (HS2-3AJS22). Paste and drag both use it: the transfer keeps
/// note authorship, activity notes, attachments, the creator and source provenance, with
/// the caller's de-duplicated title, the source's Up Next, and dependencies dropped.
pub(crate) async fn checkout_ticket_copy_route(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(body): Json<CheckoutCopyBody>,
) -> Result<(StatusCode, Json<hotsheet_ticketing::TransferOutcome>), ApiError> {
    let destination =
        crate::routes::checkout_tickets::checkout_source_for_create(&state, &reference, None)?;
    state.hosted_source(&destination);
    if let Some(source_checkout) = body.source_checkout.as_deref() {
        host_checkout_source(&state, source_checkout, &body.source.connection_id)?;
    }
    let outcome = copy_between_with(
        &hosted_provider_registry(
            &state,
            &body.source.connection_id,
            &destination.connection_id,
            false,
        )?,
        body.source,
        &destination.connection_id,
        &body.operation_id,
        now(),
        &body.copy,
    )
    .map_err(provider_transfer_error)?;
    Ok((StatusCode::CREATED, Json(outcome)))
}

pub(crate) async fn provider_move_route(
    State(state): State<AppState>,
    Json(body): Json<ProviderTransferBody>,
) -> Result<Json<hotsheet_ticketing::TransferOutcome>, ApiError> {
    if !body.confirm {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "provider move requires confirm=true",
        ));
    }
    let outcome = state
        .injected_providers
        .with_transfer_operation(&body.operation_id, || {
            move_between(
                &hosted_provider_registry(
                    &state,
                    &body.source.connection_id,
                    &body.destination_connection,
                    true,
                )?,
                body.source,
                &body.destination_connection,
                &body.operation_id,
                now(),
            )
            .map_err(provider_transfer_error)
        })?;
    Ok(Json(outcome))
}
