//! Passive provider measurements on one live Hot Sheet terminal (HS2-B93V1H).

use std::collections::BTreeMap;
use std::sync::Mutex;

use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use hotsheet_sync::LockExt;
use hotsheet_terminals::native_profile::{NativeProfileLaunch, PROFILE_TOKEN_HEADER};
use hotsheet_ticketing::provider_usage::session::{SessionUsageObservation, SessionUsageSnapshot};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::term_key;
use crate::{AppState, ChangeEvent, api_error::ApiError, routes::auth::Caller};

#[derive(Default)]
pub(crate) struct TerminalProviderUsage {
    observations: Mutex<BTreeMap<String, SessionReading>>,
}

/// One terminal's latest observation and the provider of the session that reported it.
#[derive(Clone)]
struct SessionReading {
    provider: String,
    observation: SessionUsageObservation,
    scope: AllowanceScope,
}

/// Only an exact proof from the actual named PTY launch may turn a session reading
/// into a profile observation. Old brokers, reattachments and invalid proof keep
/// per-terminal context available without attributing it to any host account.
#[derive(Clone)]
enum AllowanceScope {
    Session,
    Native(NativeProfileLaunch),
    UnverifiedNative,
}

impl AllowanceScope {
    fn claude(launch: Option<&NativeProfileLaunch>, token: Option<&str>) -> Option<Self> {
        match (launch, token) {
            (None, None) => Some(Self::Session),
            (Some(launch), Some(token)) if launch.matches(token) => {
                Some(Self::Native(launch.clone()))
            }
            // A token from a replaced PTY cannot erase its successor's allowance.
            (Some(_), Some(token)) if token != "unverified" => None,
            _ => Some(Self::UnverifiedNative),
        }
    }
}

impl SessionReading {
    /// HS2-6Q98HJ: whether this reading takes part in the host snapshot's session allowances.
    fn has_allowance(&self) -> bool {
        !self.observation.subscription.is_empty()
            && !matches!(self.scope, AllowanceScope::UnverifiedNative)
    }
}

#[derive(Default)]
pub(crate) struct HostSessionAllowances {
    pub(crate) session: BTreeMap<String, SessionUsageObservation>,
    pub(crate) native_claude: BTreeMap<(String, String), SessionUsageObservation>,
}

fn keep_newest<K: Ord>(
    readings: &mut BTreeMap<K, SessionUsageObservation>,
    key: K,
    observation: &SessionUsageObservation,
) {
    if readings
        .get(&key)
        .is_none_or(|current| current.observed_at_ms < observation.observed_at_ms)
    {
        readings.insert(key, observation.clone());
    }
}

impl TerminalProviderUsage {
    /// Collect anonymous and named session readings from one coherent cache view.
    /// Both select the newest live observation carrying allowance windows. A registry
    /// generation is verified independently by the native snapshot boundary.
    pub(crate) fn host_allowances(&self) -> HostSessionAllowances {
        let mut newest = HostSessionAllowances::default();
        for reading in self.observations.lock_or_recover().values() {
            if !reading.has_allowance() {
                continue;
            }
            match &reading.scope {
                AllowanceScope::Session => keep_newest(
                    &mut newest.session,
                    reading.provider.clone(),
                    &reading.observation,
                ),
                AllowanceScope::Native(launch) => keep_newest(
                    &mut newest.native_claude,
                    (launch.alias.clone(), launch.generation.clone()),
                    &reading.observation,
                ),
                _ => {}
            }
        }
        newest
    }
}

/// A PTY exit or unreachable broker can retire only its own named observation. A
/// replacement terminal with the same id and profile generation has a new launch proof.
pub(crate) fn forget_native_launch(
    state: &AppState,
    terminal_id: &str,
    launch: Option<&NativeProfileLaunch>,
) {
    let Some(launch) = launch else { return };
    let mut observations = state.terminal_provider_usage.observations.lock_or_recover();
    let matches = observations.get(terminal_id).is_some_and(
        |reading| matches!(&reading.scope, AllowanceScope::Native(current) if current == launch),
    );
    if matches {
        let removed = observations.remove(terminal_id);
        drop(observations);
        if let Some(reading) = removed.filter(SessionReading::has_allowance) {
            crate::provider_usage::emit(state, &reading.provider);
        }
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
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Result<StatusCode, ApiError> {
    // HS2-RR7J5R: the tool's registered status-line reader decodes the report, before any
    // other check, as the typed body extractor did.
    let report = hotsheet_aitools::status_line::decode("claude", body)
        .map_err(|why| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, why))?;
    if caller != Caller::LocalBearer {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "status-line reports need the local host bearer",
        ));
    }
    let Some(launch) = terminal_native_profile(&state, &id).await else {
        return Err(ApiError::not_found(&id));
    };
    let token = headers
        .get(PROFILE_TOKEN_HEADER)
        .map(|value| value.to_str().unwrap_or("unverified"));
    let scope = AllowanceScope::claude(launch.as_ref(), token).ok_or_else(session_unavailable)?;
    if !record_session_usage_with_scope(
        &state,
        &id,
        "claude",
        &report.session_id,
        report.observation,
        scope,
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
    record_session_usage_with_scope(
        state,
        terminal_id,
        provider,
        native_session_id,
        observation,
        AllowanceScope::Session,
    )
}

fn record_session_usage_with_scope(
    state: &AppState,
    terminal_id: &str,
    provider: &str,
    native_session_id: &str,
    observation: SessionUsageObservation,
    scope: AllowanceScope,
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
            scope,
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
    terminal_native_profile(state, id).await.is_some()
}

/// Outer `None` means no live PTY, inner `None` is an ordinary or legacy launch.
/// The detached broker retains the original launch proof, not a reattachment request.
async fn terminal_native_profile(
    state: &AppState,
    id: &str,
) -> Option<Option<NativeProfileLaunch>> {
    if let Some(broker) = &state.terminal_broker {
        return broker
            .info(id)
            .await
            .ok()
            .flatten()
            .filter(|info| info.alive)
            .map(|info| info.native_profile);
    }
    state
        .terminals
        .get(&term_key(state, id))
        .filter(|term| term.is_alive())
        .map(|term| term.native_profile().cloned())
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
