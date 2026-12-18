//! Passive provider measurements on one live Hot Sheet terminal (HS2-B93V1H).

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use hotsheet_aitools::claude_status_line::ClaudeStatusLineReport;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_usage::session::{SessionUsageObservation, SessionUsageSnapshot};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::term_key;
use crate::{AppState, ChangeEvent, api_error::ApiError, routes::auth::Caller};

#[derive(Default)]
pub(crate) struct TerminalProviderUsage {
    observations: Mutex<HashMap<String, SessionReading>>,
}

/// One terminal's latest observation and the provider of the session that reported it.
#[derive(Clone)]
struct SessionReading {
    provider: String,
    observation: SessionUsageObservation,
}

impl SessionReading {
    /// HS2-6Q98HJ: whether this reading takes part in the host snapshot's session allowances.
    fn has_allowance(&self) -> bool {
        !self.observation.subscription.is_empty()
    }
}

impl TerminalProviderUsage {
    /// HS2-6Q98HJ: per provider, the newest bound session observation that carries allowance
    /// windows. Every stored reading belongs to the terminal's current registered session:
    /// a binding change or the terminal's end forgets it first.
    pub(crate) fn newest_session_allowances(&self) -> BTreeMap<String, SessionUsageObservation> {
        let mut newest = BTreeMap::<String, SessionUsageObservation>::new();
        for reading in self.observations.lock_or_recover().values() {
            if !reading.has_allowance() {
                continue;
            }
            if newest
                .get(&reading.provider)
                .is_none_or(|current| current.observed_at_ms < reading.observation.observed_at_ms)
            {
                newest.insert(reading.provider.clone(), reading.observation.clone());
            }
        }
        newest
    }
}

/// Forget terminal `terminal_id`'s reading. Called with the terminal connection lock held,
/// before its binding changes are visible. A forgotten allowance changes the host snapshot,
/// so its provider's `provider_usage` event follows (HS2-6Q98HJ).
pub(crate) fn forget(state: &AppState, terminal_id: &str) {
    let removed = state
        .terminal_provider_usage
        .observations
        .lock_or_recover()
        .remove(terminal_id);
    if let Some(reading) = removed.filter(SessionReading::has_allowance) {
        crate::provider_usage::emit(state, &reading.provider);
    }
}

pub(crate) async fn read_terminal_provider_usage(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionUsageSnapshot>, ApiError> {
    if !terminal_live(&state, &id).await {
        return Err(ApiError::not_found(&id));
    }
    let connections = state.terminal_ai_connections.lock_or_recover();
    let provider = match connections
        .get(&id)
        .filter(|connection| connection.session_id.is_some())
    {
        Some(connection) => connection.agent.clone().ok_or_else(session_unavailable)?,
        // HS2-1BK0TS: a Codex watch restored after a restart, before Codex reports again.
        None => super::codex_watch::watched_binding(&state, &id)
            .map(|binding| binding.provider.to_owned())
            .ok_or_else(session_unavailable)?,
    };
    let now = time_ms(OffsetDateTime::now_utc());
    let mut observation = state
        .terminal_provider_usage
        .observations
        .lock_or_recover()
        .get(&id)
        .map(|reading| reading.observation.clone());
    if let Some(observation) = &mut observation {
        observation.refresh_availability(now);
    }
    Ok(Json(SessionUsageSnapshot {
        provider,
        as_of_ms: now,
        observation,
    }))
}

pub(crate) async fn report_claude_status_line(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(caller): Extension<Caller>,
    Json(report): Json<ClaudeStatusLineReport>,
) -> Result<StatusCode, ApiError> {
    if caller != Caller::LocalBearer {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "status-line reports need the local host bearer",
        ));
    }
    if !terminal_live(&state, &id).await {
        return Err(ApiError::not_found(&id));
    }
    let session_id = report.session_id.clone();
    if !record_session_usage(
        &state,
        &id,
        "claude",
        &session_id,
        report.into_observation(),
    ) {
        return Err(session_unavailable());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Publish usage only for the existing registered binding. Lock the connection before
/// the cache, as the lifecycle code does when retiring an observation. With no live session
/// connection, a terminal's current Codex watch is that binding for its own session from its
/// report time (HS2-1BK0TS); a live connection always takes precedence.
pub(crate) fn record_session_usage(
    state: &AppState,
    terminal_id: &str,
    provider: &str,
    native_session_id: &str,
    observation: SessionUsageObservation,
) -> bool {
    let now = time_ms(OffsetDateTime::now_utc());
    if observation.observed_at_ms > now || observation.observed_at_ms == 0 {
        return false;
    }
    let allowance_changed;
    {
        let connections = state.terminal_ai_connections.lock_or_recover();
        let started_ms = match connections
            .get(terminal_id)
            .filter(|connection| connection.session_id.is_some())
        {
            Some(connection) => {
                if connection.agent.as_deref() != Some(provider)
                    || connection.session_id.as_deref() != Some(native_session_id)
                {
                    return false;
                }
                OffsetDateTime::parse(&connection.at, &Rfc3339)
                    .ok()
                    .map(time_ms)
            }
            None => match super::codex_watch::watched_binding(state, terminal_id) {
                Some(binding)
                    if binding.provider == provider && binding.session_id == native_session_id =>
                {
                    Some(binding.reported_at_ms)
                }
                _ => return false,
            },
        };
        if started_ms.is_some_and(|started| observation.observed_at_ms < started) {
            return false;
        }
        let mut observations = state.terminal_provider_usage.observations.lock_or_recover();
        // A later record with the same millisecond replaces the earlier one: callers deliver a
        // source's records in order (HS2-1F2YAB). Only a strictly older reading is ignored.
        if observations.get(terminal_id).is_some_and(|previous| {
            previous.observation.observed_at_ms > observation.observed_at_ms
        }) {
            return true;
        }
        let reading = SessionReading {
            provider: provider.to_owned(),
            observation,
        };
        // HS2-6Q98HJ: an allowance reported or replaced can change the host snapshot.
        allowance_changed = reading.has_allowance()
            || observations
                .get(terminal_id)
                .is_some_and(SessionReading::has_allowance);
        observations.insert(terminal_id.to_owned(), reading);
    }
    state.emit(ChangeEvent {
        cursor: None,
        store: String::new(),
        kind: "terminal_provider_usage".into(),
        id: terminal_id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    });
    if allowance_changed {
        crate::provider_usage::emit(state, provider);
    }
    true
}

async fn terminal_live(state: &AppState, id: &str) -> bool {
    if let Some(broker) = &state.terminal_broker {
        return broker
            .info(id)
            .await
            .is_ok_and(|info| info.is_some_and(|info| info.alive));
    }
    state
        .terminals
        .get(&term_key(state, id))
        .is_some_and(|term| term.is_alive())
}

fn session_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "terminal provider session is unavailable",
    )
}

fn time_ms(time: OffsetDateTime) -> u64 {
    u64::try_from(time.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[cfg(all(test, unix))]
#[path = "provider_usage_tests.rs"]
mod tests;
