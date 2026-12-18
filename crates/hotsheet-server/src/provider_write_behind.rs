//! Explicit, durable admission for experimental Jira field edits.

use super::*;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderError;
use hotsheet_ticketing::provider_outbox::{DispatchState, OutboxOperation, project_pending_ticket};
use serde_json::{Map, Value};

#[derive(Deserialize)]
pub(super) struct QueuedProviderBatch {
    operations: Vec<QueuedProviderEdit>,
}

#[derive(Deserialize)]
struct QueuedProviderEdit {
    operation_id: String,
    native_id: String,
    patch: ProviderPatch,
}

#[derive(Serialize)]
pub(super) struct QueuedProviderResult {
    operation_id: String,
    state: DispatchState,
    ticket: ApiTicket,
}

#[derive(Serialize)]
pub(super) struct OutboxStatus {
    operation_id: String,
    connection_id: String,
    native_id: String,
    state: DispatchState,
    attempts: i64,
    next_attempt_at: i64,
    last_error: Option<String>,
    conflict: Option<Value>,
}

impl From<OutboxOperation> for OutboxStatus {
    fn from(operation: OutboxOperation) -> Self {
        Self {
            operation_id: operation.operation_id,
            connection_id: operation.connection_id,
            native_id: operation.native_id,
            state: operation.dispatch_state,
            attempts: operation.attempts,
            next_attempt_at: operation.next_attempt_at,
            last_error: operation.last_error,
            conflict: operation.conflict,
        }
    }
}

pub(super) async fn list_jira_operations(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
) -> Result<Json<Vec<OutboxStatus>>, ApiError> {
    let provider = provider_for(&state, &connection_id)?;
    if !provider.descriptor().capabilities.write_behind {
        return Err(ApiError::write_behind_unavailable(
            "write-behind is unavailable for this connection",
        ));
    }
    let outbox = state
        .jira_outbox
        .as_ref()
        .ok_or_else(write_behind_disabled)?;
    let operations = outbox
        .lock_or_recover()
        .recent_for_connection(&connection_id, 1_000)
        .map_err(outbox_error)?;
    Ok(Json(
        operations.into_iter().map(OutboxStatus::from).collect(),
    ))
}

pub(super) async fn retry_jira_operation(
    State(state): State<AppState>,
    Path((connection_id, operation_id)): Path<(String, String)>,
) -> Result<Json<OutboxStatus>, ApiError> {
    let _provider = provider_for(&state, &connection_id)?;
    let outbox = state
        .jira_outbox
        .as_ref()
        .ok_or_else(write_behind_disabled)?;
    let mut guard = outbox.lock_or_recover();
    let current = guard
        .get(&operation_id)
        .map_err(outbox_error)?
        .filter(|operation| operation.connection_id == connection_id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such operation"))?;
    // HS2-FGM2K4: retry is idempotent for every caller (inspector, `hotsheet-cli
    // provider-outbox`, `hotsheet_provider_outbox`). An operation that is already pending
    // or already confirmed answers with its unchanged status; a discarded one stays
    // discarded, because reviving it would resend an edit the user withdrew.
    match current.dispatch_state {
        DispatchState::NeedsAttention => {}
        DispatchState::Discarded => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "discarded operations cannot be retried; queue the edit again",
            ));
        }
        DispatchState::Queued
        | DispatchState::Sending
        | DispatchState::RateLimited
        | DispatchState::Confirmed => return Ok(Json(OutboxStatus::from(current))),
    }
    guard.retry(&operation_id).map_err(outbox_error)?;
    let result = OutboxStatus::from(
        guard
            .get(&operation_id)
            .map_err(outbox_error)?
            .expect("retried row exists"),
    );
    drop(guard);
    state.wake_jira_dispatch();
    emit_operation_event(&state, &connection_id, &current.native_id);
    Ok(Json(result))
}

pub(super) async fn discard_jira_operation(
    State(state): State<AppState>,
    Path((connection_id, operation_id)): Path<(String, String)>,
) -> Result<Json<OutboxStatus>, ApiError> {
    let provider = provider_for(&state, &connection_id)?;
    let outbox = state
        .jira_outbox
        .as_ref()
        .ok_or_else(write_behind_disabled)?;
    let current = outbox
        .lock_or_recover()
        .get(&operation_id)
        .map_err(outbox_error)?
        .filter(|operation| operation.connection_id == connection_id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such operation"))?;
    match current.dispatch_state {
        DispatchState::Sending => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "sending operations cannot be discarded",
            ));
        }
        // HS2-FGM2K4: a repeated discard, or one after Jira confirmed the edit, answers
        // with the settled status unchanged and makes no Jira read.
        DispatchState::Discarded | DispatchState::Confirmed => {
            return Ok(Json(OutboxStatus::from(current)));
        }
        DispatchState::Queued | DispatchState::RateLimited | DispatchState::NeedsAttention => {}
    }
    // An operation never claimed by the dispatcher cannot have reached Jira. Once
    // a send was attempted, read back before discarding because a timeout may
    // have happened after Jira applied the write.
    let already_applied = if current.attempts == 0 {
        false
    } else {
        let remote = provider
            .get(&current.native_id)
            .map_err(provider_transfer_error)?;
        let remote = serde_json::to_value(remote).map_err(internal_json_error)?;
        let desired = patch_fields(&current.patch)?;
        desired
            .iter()
            .all(|(field, value)| remote.get(field) == Some(value))
    };
    let mut guard = outbox.lock_or_recover();
    if already_applied {
        guard.settle_applied(&operation_id).map_err(outbox_error)?;
    } else {
        guard.discard(&operation_id).map_err(outbox_error)?;
    }
    let result = OutboxStatus::from(
        guard
            .get(&operation_id)
            .map_err(outbox_error)?
            .expect("settled row exists"),
    );
    drop(guard);
    state.wake_jira_dispatch();
    emit_operation_event(&state, &connection_id, &current.native_id);
    Ok(Json(result))
}

pub(super) async fn queue_jira_updates(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    Json(request): Json<QueuedProviderBatch>,
) -> Result<(StatusCode, Json<Vec<QueuedProviderResult>>), ApiError> {
    let provider = provider_for(&state, &connection_id)?;
    if !provider.descriptor().capabilities.write_behind || state.jira_outbox.is_none() {
        return Err(ApiError::write_behind_unavailable(
            "durable queued edits are unavailable for this provider connection",
        ));
    }
    if request.operations.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "operations must not be empty",
        ));
    }
    let outbox = state.jira_outbox.as_ref().expect("feature gate checked");
    let mut admissions = Vec::with_capacity(request.operations.len());
    for edit in request.operations {
        validate_edit(&edit)?;
        let existing = outbox
            .lock_or_recover()
            .get(&edit.operation_id)
            .map_err(outbox_error)?;
        let base = if let Some(existing) = existing {
            if existing.connection_id != connection_id || existing.native_id != edit.native_id {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "operation id belongs to another ticket",
                ));
            }
            serde_json::from_value::<ApiTicket>(existing.base_ticket)
                .map_err(internal_json_error)?
        } else {
            provider
                .get(&edit.native_id)
                .map_err(provider_transfer_error)?
        };
        if base.connection_id != connection_id || base.native_id != edit.native_id {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "provider returned a different ticket",
            ));
        }
        admissions.push(
            OutboxAdmission::new(edit.operation_id, &base, edit.patch).map_err(outbox_error)?,
        );
    }
    let mut guard = outbox.lock_or_recover();
    let admitted = guard.admit_batch(&admissions).map_err(outbox_error)?;
    drop(guard);
    let mut results = Vec::with_capacity(admitted.len());
    for operation in admitted {
        let pending = outbox
            .lock_or_recover()
            .pending_for_ticket(&operation.connection_id, &operation.native_id)
            .map_err(outbox_error)?;
        let base = pending.first().map_or_else(
            || operation.base_ticket.clone(),
            |first| first.base_ticket.clone(),
        );
        let projected = if pending.is_empty() {
            serde_json::to_value(
                provider
                    .get(&operation.native_id)
                    .map_err(provider_transfer_error)?,
            )
            .map_err(internal_json_error)?
        } else {
            project_pending_ticket(&base, &pending).map_err(outbox_error)?
        };
        results.push(QueuedProviderResult {
            operation_id: operation.operation_id,
            state: operation.dispatch_state,
            ticket: serde_json::from_value(projected).map_err(internal_json_error)?,
        });
    }
    state.wake_jira_dispatch();
    for admission in &admissions {
        emit_operation_event(&state, &admission.connection_id, &admission.native_id);
    }
    Ok((StatusCode::ACCEPTED, Json(results)))
}

fn emit_operation_event(state: &AppState, connection_id: &str, native_id: &str) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: connection_id.into(),
        kind: "updated".into(),
        id: native_id.into(),
        slug: format!("{connection_id}:{native_id}"),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// One bounded dispatch pass. The server loop calls it repeatedly; tests can drive it
/// deterministically against fake Jira transports without sleeping for the interval.
pub async fn dispatch_jira_once(state: &AppState) -> Result<usize, ApiError> {
    dispatch_jira_at(state, OffsetDateTime::now_utc().unix_timestamp()).await
}

pub async fn dispatch_jira_at(state: &AppState, now: i64) -> Result<usize, ApiError> {
    let Some(outbox) = &state.jira_outbox else {
        return Ok(0);
    };
    let claimed = outbox
        .lock_or_recover()
        .claim_ready(now, 4)
        .map_err(outbox_error)?;
    for operation in &claimed {
        emit_operation_event(state, &operation.connection_id, &operation.native_id);
    }
    let count = claimed.len();
    let jobs = claimed.into_iter().map(|operation| {
        let state = state.clone();
        tokio::task::spawn_blocking(move || dispatch_one(&state, operation, now))
    });
    for result in futures_util::future::join_all(jobs).await {
        result.map_err(|error| {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
        })??;
    }
    Ok(count)
}

/// Start the Jira dispatch loop when the outbox is configured.
///
/// HS2-SDDD2A: the loop sleeps until it has work instead of on a fixed interval. A new
/// admission, retry, or discard wakes it, and the outbox's next retry time or lease expiry
/// sets its timer. Each pass counts as background work, so a safe restart refuses while
/// it runs; while a restart or compaction check holds admission closed no pass starts. Every
/// wait ends when the server starts stopping.
pub fn spawn_jira_dispatch_loop(state: AppState) -> Option<tokio::task::JoinHandle<()>> {
    state.jira_outbox.as_ref()?;
    Some(tokio::spawn(run_jira_dispatch_loop(state)))
}

async fn run_jira_dispatch_loop(state: AppState) {
    let mut failures: u32 = 0;
    loop {
        if state.is_stopping() {
            return;
        }
        let Some(work) = state.begin_background_work() else {
            tokio::select! {
                () = state.admission_open() => continue,
                () = state.stopping() => return,
            }
        };
        let pass = dispatch_jira_once(&state).await;
        drop(work);
        let wait = match pass.and_then(|claimed| next_dispatch_wait(&state, claimed)) {
            Ok(wait) => {
                failures = 0;
                wait
            }
            Err(error) => {
                tracing::warn!(error = %error.message, "Jira outbox dispatch failed");
                failures = failures.saturating_add(1);
                // Bounded backoff: 2 s doubling to about a minute.
                Some(Duration::from_secs(1 << failures.min(6)))
            }
        };
        tokio::select! {
            () = state.jira_dispatch_wake.notified() => {}
            () = sleep_for(wait) => {}
            () = state.stopping() => return,
        }
    }
}

/// How long to wait before the next pass: none while the last pass claimed work (more may
/// be ready), until the outbox's next retry or lease expiry otherwise, and indefinitely (until
/// a wake) when nothing is pending. A due time that the pass could not claim waits a second,
/// so the loop never spins.
fn next_dispatch_wait(state: &AppState, claimed: usize) -> Result<Option<Duration>, ApiError> {
    if claimed > 0 {
        return Ok(Some(Duration::ZERO));
    }
    let Some(outbox) = &state.jira_outbox else {
        return Ok(None);
    };
    let next = outbox
        .lock_or_recover()
        .next_dispatch_at()
        .map_err(outbox_error)?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    Ok(next.map(|at| Duration::from_secs(at.saturating_sub(now).max(1).unsigned_abs())))
}

async fn sleep_for(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

impl AppState {
    /// Wake the Jira dispatch loop for new or newly retryable work (HS2-SDDD2A). A wake
    /// that arrives during a pass is kept, so the loop runs once more right after it.
    pub(crate) fn wake_jira_dispatch(&self) {
        self.jira_dispatch_wake.notify_one();
    }
}

fn patch_fields(patch: &ProviderPatch) -> Result<Map<String, Value>, ApiError> {
    let value = serde_json::to_value(patch).map_err(internal_json_error)?;
    let mut fields = Map::new();
    for key in ["title", "details", "category", "priority", "tags"] {
        if let Some(value) = value.get(key).filter(|value| !value.is_null()) {
            fields.insert(key.into(), value.clone());
        }
    }
    Ok(fields)
}

fn dispatch_one(
    state: &AppState,
    operation: OutboxOperation,
    now_epoch: i64,
) -> Result<(), ApiError> {
    let outbox = state
        .jira_outbox
        .as_ref()
        .expect("claimed outbox operation");
    let outcome = (|| -> Result<(), ProviderError> {
        let provider = provider_for(state, &operation.connection_id).map_err(|error| {
            ProviderError::Conflict {
                ticket: operation.native_id.clone(),
                message: error.message,
            }
        })?;
        let remote = provider.get(&operation.native_id)?;
        let desired = patch_fields(&operation.patch).map_err(|error| ProviderError::Conflict {
            ticket: operation.native_id.clone(),
            message: error.message,
        })?;
        let remote_value = serde_json::to_value(&remote).expect("ApiTicket serializes");
        if desired
            .iter()
            .all(|(field, value)| remote_value.get(field) == Some(value))
        {
            outbox
                .lock_or_recover()
                .confirm(&operation.operation_id)
                .map_err(|error| ProviderError::Conflict {
                    ticket: operation.native_id.clone(),
                    message: error.to_string(),
                })?;
            return Ok(());
        }
        let mut conflict = Map::new();
        for (field, desired_value) in &desired {
            let current = remote_value.get(field).cloned().unwrap_or(Value::Null);
            if operation.base_ticket.get(field) != Some(&current) && &current != desired_value {
                conflict.insert(field.clone(), current);
            }
        }
        // HS2-NJQVQF: the write is the only side effect. A dispatcher whose lease lapsed
        // and was taken over leaves the row to its new owner instead of writing twice.
        {
            let mut guard = outbox.lock_or_recover();
            let still_held = guard
                .renew_lease(&operation.operation_id)
                .map_err(|error| ProviderError::Conflict {
                    ticket: operation.native_id.clone(),
                    message: error.to_string(),
                })?;
            if !still_held {
                return Ok(());
            }
            if !conflict.is_empty() {
                guard
                    .record_conflict(&operation.operation_id, &Value::Object(conflict))
                    .map_err(|error| ProviderError::Conflict {
                        ticket: operation.native_id.clone(),
                        message: error.to_string(),
                    })?;
            }
        }
        let mut patch = operation.patch.clone();
        patch.expected_token = remote.concurrency_token.clone();
        let written = provider.update(&operation.native_id, now(), patch)?;
        let written_value = serde_json::to_value(&written).expect("ApiTicket serializes");
        if !desired
            .iter()
            .all(|(field, value)| written_value.get(field) == Some(value))
        {
            outbox
                .lock_or_recover()
                .needs_attention(
                    &operation.operation_id,
                    "provider acknowledgement did not contain local intent",
                    Some(&written_value),
                )
                .map_err(|error| ProviderError::Conflict {
                    ticket: operation.native_id.clone(),
                    message: error.to_string(),
                })?;
            return Ok(());
        }
        outbox
            .lock_or_recover()
            .confirm(&operation.operation_id)
            .map_err(|error| ProviderError::Conflict {
                ticket: operation.native_id.clone(),
                message: error.to_string(),
            })?;
        Ok(())
    })();
    if let Err(error) = outcome {
        let epoch = now_epoch;
        let mut guard = outbox.lock_or_recover();
        let settled = (|| -> Result<(), OutboxError> {
            match error {
                ProviderError::RateLimited {
                    retry_after_seconds,
                    ..
                } => {
                    let until =
                        epoch.saturating_add(retry_after_seconds.unwrap_or(30).max(1) as i64);
                    guard.defer(
                        &operation.operation_id,
                        until,
                        "provider rate limited",
                        true,
                    )?;
                    guard.defer_connection(&operation.connection_id, until)?;
                }
                ProviderError::Authentication { .. }
                | ProviderError::Disabled { .. }
                | ProviderError::NotFound { .. }
                | ProviderError::Unsupported { .. } => {
                    guard.needs_attention(&operation.operation_id, &error.to_string(), None)?;
                }
                // A manual retry starts another eight-attempt window without erasing
                // the lifetime send count used for uncertain-write readback.
                _ if operation.attempts % 8 == 0 => {
                    guard.needs_attention(&operation.operation_id, &error.to_string(), None)?;
                }
                _ => {
                    let delay = (1_i64 << operation.attempts.min(6))
                        + i64::from(operation.operation_id.as_bytes()[0] % 3);
                    guard.defer(
                        &operation.operation_id,
                        epoch.saturating_add(delay),
                        &error.to_string(),
                        false,
                    )?;
                }
            }
            Ok(())
        })();
        match settled {
            Ok(()) => {}
            // HS2-N1987W: the fenced transition only misses when this dispatcher no longer
            // holds the row's `sending` lease, so the row already belongs to its new owner.
            // Yield quietly instead of reporting a dispatch failure.
            Err(OutboxError::InvalidTransition(id)) => {
                tracing::debug!(operation_id = %id, "Jira outbox lease lost; yielding row");
                return Ok(());
            }
            Err(error) => return Err(outbox_error(error)),
        }
    }
    emit_operation_event(state, &operation.connection_id, &operation.native_id);
    Ok(())
}

fn validate_edit(edit: &QueuedProviderEdit) -> Result<(), ApiError> {
    if edit.operation_id.trim().is_empty() || edit.native_id.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "operation_id and native_id are required",
        ));
    }
    let patch = &edit.patch;
    if patch.status.is_some()
        || patch.started_phase.is_some()
        || patch.up_next.is_some()
        || patch.blocked_by.is_some()
        || patch.blocked_reason.is_some()
        || patch.group.is_some()
        || patch.milestone.is_some()
        || patch.due_on.is_some()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "queued edits support only Jira title, details, category, priority, and tags",
        ));
    }
    if patch.title.is_none()
        && patch.details.is_none()
        && patch.category.is_none()
        && patch.priority.is_none()
        && patch.tags.is_none()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "queued edit has no supported field change",
        ));
    }
    Ok(())
}

fn outbox_error(error: OutboxError) -> ApiError {
    let status = match error {
        OutboxError::Backpressure { .. } => StatusCode::TOO_MANY_REQUESTS,
        OutboxError::ChangedPayload(_)
        | OutboxError::ExpiredOperation(_)
        | OutboxError::MismatchedBase => StatusCode::CONFLICT,
        OutboxError::EmptyIdentity
        | OutboxError::InvalidOperationId(_)
        | OutboxError::InvalidProjectionOrder(_)
        | OutboxError::UnsupportedProjectionField { .. }
        | OutboxError::InvalidProjectionTicket
        | OutboxError::InvalidCapacity => StatusCode::BAD_REQUEST,
        OutboxError::InvalidTransition(_) => StatusCode::CONFLICT,
        OutboxError::Io(_) | OutboxError::Sqlite(_) | OutboxError::Json(_) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    ApiError::new(status, error.to_string())
}

/// HS2-FGM2K4: a server started without `HOTSHEET_JIRA_WRITE_BEHIND=1` has no outbox. The typed
/// code lets headless callers tell this refusal from an operation conflict.
fn write_behind_disabled() -> ApiError {
    ApiError::write_behind_unavailable(
        "write-behind is disabled; start the Hot Sheet server with HOTSHEET_JIRA_WRITE_BEHIND=1",
    )
}

fn internal_json_error(error: serde_json::Error) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

#[cfg(test)]
#[path = "provider_write_behind_tests.rs"]
mod tests;
