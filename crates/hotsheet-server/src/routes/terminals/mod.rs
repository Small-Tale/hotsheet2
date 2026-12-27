//! Terminal routes and the live attach socket (HS2-A6R5QV): settings and the shared
//! terminal info types; the launch, signal, and attach routes live in submodules
//! (HS2-YMG48C).

mod attach;
#[cfg(all(test, unix))]
mod broker_error_tests;
pub(crate) mod claude_usage;
pub(crate) mod codex_watch;
pub(crate) mod continue_seed;
pub(crate) mod hook_turns;
pub(crate) mod launch;
mod native_profile_launch;
pub(crate) mod provider_usage;
mod replay;
mod signals;
#[cfg(all(test, unix))]
mod startup_broker_tests;
pub(crate) mod usage_store;

pub(crate) use attach::attach_terminal;
pub(crate) use claude_usage::{report_claude_activity, report_claude_turn, take_claim_notices};
pub use claude_usage::{resume_claude_usage_follows, stop_claude_usage_follows};
pub use codex_watch::resume_codex_session_watches;
pub(crate) use launch::{
    INHERIT_GLOBAL_SHELL_HISTORY_SETTING, open_terminal, open_terminal_impl,
    release_session_claims, release_session_claims_blocking,
};
pub use launch::{
    prune_orphaned_terminal_names, release_orphaned_drive_sessions,
    resume_broker_terminal_sessions, spawn_orphaned_drive_claim_cleanup,
};
pub(crate) use signals::{
    TerminalAiConnectionReq, answer_terminal_question, ask_terminal_question,
    choose_feedback_primary, clear_feedback_primary, clear_terminal, clear_terminal_halt,
    connect_terminal_ai, disconnect_terminal_ai, emit_permission_rules_changed, halt_terminal,
    kill_terminal, list_permission_rules, list_terminals, poll_terminal_question_answer,
    read_terminal, remember_permission_after_allow, rename_terminal, resolve_permission,
    resolve_terminal_question, revoke_permission_rule, try_live_terminal_infos,
    update_permission_rule, write_terminal,
};
pub(crate) use usage_store::terminal_claim_stores;

use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::project_tools::checkout_settings;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_ticketing::Settings;
use serde::{Deserialize, Serialize};

// ---- terminals (HS2-A6R5QV) ------------------------------------------------------

/// Body for `POST /terminals`: what to run.
#[derive(Clone, Deserialize)]
pub(crate) struct OpenTerminalReq {
    /// The program to spawn (e.g. `bash`, `codex`).
    pub(crate) command: Option<String>,
    /// Command text for the user's default shell to execute.
    pub(crate) shell_command: Option<String>,
    #[serde(default)]
    pub(crate) args: Vec<String>,
    /// Working directory (defaults to the served store root).
    pub(crate) cwd: Option<String>,
    /// Client-chosen terminal id; a ULID is minted when omitted.
    pub(crate) id: Option<String>,
    /// When set, register this terminal as a live AI-tool **connection** for that plugin id
    /// (e.g. `claude`), so `GET /connections` shows it and its busy is fed from the terminal's
    /// OSC-133 / spinner inference (HS2-4M67VN). Omit for a plain shell terminal.
    #[serde(default)]
    pub(crate) connect: Option<String>,
    /// HS2-62M866: an explicit machine-local alias, never the scheduler's account label.
    #[serde(default)]
    pub(crate) native_auth_profile: Option<String>,
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) effort: Option<String>,
    /// HS2-2DPGDY: an orchestrator-started session's role (`worker`, `dispatcher`,
    /// `integrator`), named in the tool's environment.
    #[serde(default)]
    pub(crate) session_role: Option<String>,
    /// HS2-2DPGDY: the tool's first prompt, passed only when its plugin declares
    /// `[launch] prompt_args`.
    #[serde(default)]
    pub(crate) initial_prompt: Option<String>,
    /// HS2-62099G: a caller that stops waiting for the answer after a bounded time
    /// fences the launch: once this many milliseconds have passed since the request
    /// arrived, the server refuses it (409) instead of spawning a terminal nobody
    /// records. Omitted, the launch waits as long as its setup takes.
    #[serde(default)]
    pub(crate) launch_within_ms: Option<u64>,
    /// HS2-7NSYRN: "Continue with <next>" on this terminal's limit halt. The new session is
    /// seeded, as context only, with the conversation the named terminal's tool recorded.
    #[serde(default)]
    pub(crate) continue_from: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct TerminalSettings {
    #[serde(default)]
    inherit_global_shell_history: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct TrashSettings {
    trash_cleanup_days: u32,
}

/// The server project's terminal settings, from the effective value with the Global layer in
/// this server's machine home (HS2-BDW1BN: a value for every project on this machine applies
/// to a project without its own).
pub(crate) fn read_terminal_settings(state: &AppState) -> Result<TerminalSettings, ApiError> {
    read_terminal_settings_from(&Settings::with_global_home(
        state.store.root(),
        state.machine_home(),
    ))
}

/// The settings a terminal opened in `cwd` uses: those of the registered checkout containing
/// it, which Project › Terminals writes (HS2-BDW1BN), else the served store's.
pub(crate) fn read_terminal_settings_for(
    state: &AppState,
    cwd: Option<&str>,
) -> Result<TerminalSettings, ApiError> {
    let checkout =
        cwd.and_then(|cwd| usage_store::checkout_containing(state, std::path::Path::new(cwd)));
    match checkout {
        Some(checkout) => {
            read_terminal_settings_from(&checkout.settings().global_home_at(state.machine_home()))
        }
        None => read_terminal_settings(state),
    }
}

fn read_terminal_settings_from(settings: &Settings) -> Result<TerminalSettings, ApiError> {
    let inherit_global_shell_history = settings
        .inherit_global_shell_history()
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(TerminalSettings {
        inherit_global_shell_history,
    })
}

pub(crate) async fn get_terminal_settings(
    State(state): State<AppState>,
) -> Result<Json<TerminalSettings>, ApiError> {
    Ok(Json(read_terminal_settings(&state)?))
}

pub(crate) async fn put_terminal_settings(
    State(state): State<AppState>,
    Json(value): Json<TerminalSettings>,
) -> Result<Json<TerminalSettings>, ApiError> {
    Settings::new(state.store.root())
        .set(
            INHERIT_GLOBAL_SHELL_HISTORY_SETTING,
            serde_json::Value::Bool(value.inherit_global_shell_history),
            hotsheet_ticketing::Scope::Local,
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(Json(value))
}

pub(crate) async fn get_checkout_terminal_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<TerminalSettings>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    Ok(Json(read_terminal_settings_from(
        &settings.global_home_at(state.machine_home()),
    )?))
}

pub(crate) async fn put_checkout_terminal_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(value): Json<TerminalSettings>,
) -> Result<Json<TerminalSettings>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    settings
        .set(
            INHERIT_GLOBAL_SHELL_HISTORY_SETTING,
            serde_json::Value::Bool(value.inherit_global_shell_history),
            hotsheet_ticketing::Scope::Local,
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(Json(value))
}

// ---- terminal memory limits (HS2-Y5DYC0) ------------------------------------------

/// `GET`/`PUT /terminal-limits`: the machine-wide terminal limits with the physical memory their
/// defaults were derived from. The client applies `effective` (keeping conservative defaults for
/// unset limits when it runs on another device or a phone); new terminals take its replay size.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub(crate) struct TerminalLimitsView {
    physical_memory_bytes: Option<u64>,
    defaults: hotsheet_ticketing::terminal_limits::TerminalLimitValues,
    configured: hotsheet_ticketing::terminal_limits::ConfiguredTerminalLimits,
    effective: hotsheet_ticketing::terminal_limits::TerminalLimitValues,
}

/// The machine's physical memory, read once per process.
fn physical_memory() -> Option<u64> {
    static MEMORY: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *MEMORY.get_or_init(hotsheet_terminals::physical_memory_bytes)
}

fn machine_settings(state: &AppState) -> Settings {
    Settings::with_global_home(state.store.root(), state.machine_home())
}

fn settings_error(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
}

/// The configured limits, defaults, and effective values. A stored value outside its accepted
/// range is ignored so the derived default applies.
pub(crate) fn read_terminal_limits(state: &AppState) -> Result<TerminalLimitsView, ApiError> {
    use hotsheet_ticketing::terminal_limits::{
        HISTORY_LINES_SETTING, REPLAY_BYTES_SETTING, WARM_TERMINALS_SETTING, stored_limit,
    };
    let settings = machine_settings(state);
    let stored = |key: &str| -> Result<Option<u64>, ApiError> {
        let value = settings
            .get(key, hotsheet_ticketing::Scope::Global)
            .map_err(settings_error)?;
        Ok(stored_limit(key, value.as_ref()))
    };
    let narrow = |value: Option<u64>| value.and_then(|value| u32::try_from(value).ok());
    let configured = hotsheet_ticketing::terminal_limits::ConfiguredTerminalLimits {
        history_lines: narrow(stored(HISTORY_LINES_SETTING)?),
        replay_bytes: stored(REPLAY_BYTES_SETTING)?,
        warm_terminals: narrow(stored(WARM_TERMINALS_SETTING)?),
    };
    let physical_memory_bytes = physical_memory();
    let defaults =
        hotsheet_ticketing::terminal_limits::default_terminal_limits(physical_memory_bytes);
    let effective =
        hotsheet_ticketing::terminal_limits::effective_terminal_limits(defaults, configured);
    Ok(TerminalLimitsView {
        physical_memory_bytes,
        // Each default is what that limit resolves to while unset; an unset replay follows the
        // effective history, configured or not.
        defaults: hotsheet_ticketing::terminal_limits::TerminalLimitValues {
            replay_bytes: hotsheet_ticketing::terminal_limits::replay_bytes_for_history(
                effective.history_lines,
            ),
            ..defaults
        },
        configured,
        effective,
    })
}

/// The replay buffer a newly spawned terminal gets. An unreadable settings file never blocks a
/// terminal from opening: it gets the memory-derived default instead.
pub(crate) fn terminal_replay_bytes(state: &AppState) -> u64 {
    read_terminal_limits(state).map_or_else(
        |error| {
            tracing::warn!(error = %error.message, "terminal limits unreadable; using defaults");
            hotsheet_ticketing::terminal_limits::default_terminal_limits(physical_memory())
                .replay_bytes
        },
        |view| view.effective.replay_bytes,
    )
}

pub(crate) async fn get_terminal_limits(
    State(state): State<AppState>,
) -> Result<Json<TerminalLimitsView>, ApiError> {
    let view = tokio::task::spawn_blocking(move || read_terminal_limits(&state))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    Ok(Json(view))
}

/// Replace all three limits: a `null` or missing field clears that limit back to its default.
pub(crate) async fn put_terminal_limits(
    State(state): State<AppState>,
    Json(value): Json<hotsheet_ticketing::terminal_limits::ConfiguredTerminalLimits>,
) -> Result<Json<TerminalLimitsView>, ApiError> {
    use hotsheet_ticketing::terminal_limits::{
        HISTORY_LINES_SETTING, REPLAY_BYTES_SETTING, WARM_TERMINALS_SETTING,
    };
    hotsheet_ticketing::terminal_limits::validate_terminal_limits(&value)
        .map_err(|error| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    let running = state.clone();
    let view = tokio::task::spawn_blocking(move || {
        let settings = machine_settings(&state);
        for (key, limit) in [
            (HISTORY_LINES_SETTING, value.history_lines.map(u64::from)),
            (REPLAY_BYTES_SETTING, value.replay_bytes),
            (WARM_TERMINALS_SETTING, value.warm_terminals.map(u64::from)),
        ] {
            match limit {
                Some(limit) => settings
                    .set(
                        key,
                        serde_json::Value::from(limit),
                        hotsheet_ticketing::Scope::Global,
                    )
                    .map_err(settings_error)?,
                None => {
                    settings
                        .unset(key, hotsheet_ticketing::Scope::Global)
                        .map_err(settings_error)?;
                }
            }
        }
        read_terminal_limits(&state)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    if let Err(error) = apply_live_replay_limit(&running, view.effective.replay_bytes).await {
        tracing::warn!(%error, "running replay limit was not updated");
    }
    Ok(Json(view))
}

/// Reconcile running PTYs after a headless CLI write to the shared machine settings file.
pub(crate) async fn reconcile_terminal_limits(
    State(state): State<AppState>,
) -> Result<Json<TerminalLimitsView>, ApiError> {
    let reader = state.clone();
    let view = tokio::task::spawn_blocking(move || read_terminal_limits(&reader))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    apply_live_replay_limit(&state, view.effective.replay_bytes)
        .await
        .map_err(|error| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error))?;
    Ok(Json(view))
}

async fn apply_live_replay_limit(state: &AppState, bytes: u64) -> Result<(), String> {
    if let Some(broker) = &state.terminal_broker {
        match broker
            .call(hotsheet_terminals::BrokerRequest::ResizeReplay { bytes })
            .await
        {
            Ok(hotsheet_terminals::BrokerResponse::Ok) => {}
            Ok(response) => {
                return Err(format!(
                    "terminal broker rejected replay resize: {response:?}"
                ));
            }
            Err(error) => return Err(format!("terminal broker replay resize failed: {error}")),
        }
    } else {
        let replay_bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        for key in state.terminals.list() {
            if let Some(term) = state.terminals.get(&key).filter(|term| term.is_alive()) {
                term.resize_replay(replay_bytes);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod replay_limit_tests {
    use super::*;
    use hotsheet_ticketing::{FsStore, StoreMetadata};

    fn test_state(dir: &tempfile::TempDir) -> AppState {
        let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        AppState::new(store, "secret".into())
            .unwrap()
            .with_machine_home(dir.path().join("home"))
    }

    fn replay_limit(bytes: u64) -> hotsheet_ticketing::terminal_limits::ConfiguredTerminalLimits {
        hotsheet_ticketing::terminal_limits::ConfiguredTerminalLimits {
            history_lines: None,
            replay_bytes: Some(bytes),
            warm_terminals: None,
        }
    }

    #[tokio::test]
    async fn saving_replay_limit_resizes_an_existing_direct_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(&dir);
        let key = ("project".to_string(), "live".to_string());
        let term = state
            .terminals
            .get_or_spawn(key, hotsheet_terminals::TermSpec::new("cat"))
            .unwrap();
        assert_eq!(term.replay_capacity(), hotsheet_terminals::SCROLLBACK_BYTES);
        let view = put_terminal_limits(State(state.clone()), Json(replay_limit(64 * 1024)))
            .await
            .unwrap();
        assert_eq!(view.0.effective.replay_bytes, 64 * 1024);
        assert_eq!(term.replay_capacity(), 64 * 1024);
        term.kill().unwrap();
    }

    #[tokio::test]
    async fn reconciling_a_headless_history_change_resizes_a_direct_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(&dir);
        let term = state
            .terminals
            .get_or_spawn(
                ("project".into(), "live".into()),
                hotsheet_terminals::TermSpec::new("cat"),
            )
            .unwrap();
        machine_settings(&state)
            .set(
                hotsheet_ticketing::terminal_limits::HISTORY_LINES_SETTING,
                serde_json::json!(1_000),
                hotsheet_ticketing::Scope::Global,
            )
            .unwrap();
        let view = reconcile_terminal_limits(State(state)).await.unwrap();
        assert_eq!(
            term.replay_capacity(),
            view.0.effective.replay_bytes as usize
        );
        term.kill().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn saving_replay_limit_resizes_an_existing_broker_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("broker.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let manager = std::sync::Arc::new(hotsheet_terminals::TerminalManager::new());
        let term = manager
            .get_or_spawn(
                ("project".into(), "live".into()),
                hotsheet_terminals::TermSpec::new("cat"),
            )
            .unwrap();
        tokio::spawn(hotsheet_terminals::serve_broker(
            listener,
            "project".into(),
            manager,
        ));
        let state = test_state(&dir).with_terminal_broker_at(
            crate::terminal_broker::TerminalBroker::at(&socket, "project"),
        );
        let view = put_terminal_limits(State(state), Json(replay_limit(128 * 1024)))
            .await
            .unwrap();
        assert_eq!(view.0.effective.replay_bytes, 128 * 1024);
        assert_eq!(term.replay_capacity(), 128 * 1024);
        term.kill().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reconciling_headless_replay_change_resizes_a_broker_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("broker.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let manager = std::sync::Arc::new(hotsheet_terminals::TerminalManager::new());
        let term = manager
            .get_or_spawn(
                ("project".into(), "live".into()),
                hotsheet_terminals::TermSpec::new("cat"),
            )
            .unwrap();
        tokio::spawn(hotsheet_terminals::serve_broker(
            listener,
            "project".into(),
            manager,
        ));
        let state = test_state(&dir).with_terminal_broker_at(
            crate::terminal_broker::TerminalBroker::at(&socket, "project"),
        );
        machine_settings(&state)
            .set(
                hotsheet_ticketing::terminal_limits::REPLAY_BYTES_SETTING,
                serde_json::json!(128 * 1024),
                hotsheet_ticketing::Scope::Global,
            )
            .unwrap();
        let view = reconcile_terminal_limits(State(state)).await.unwrap();
        assert_eq!(
            term.replay_capacity(),
            view.0.effective.replay_bytes as usize
        );
        term.kill().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn older_broker_rejects_resize_without_blocking_the_saved_setting() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("broker.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let broker = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut lines = tokio::io::BufReader::new(read);
            let mut request = String::new();
            lines.read_line(&mut request).await.unwrap();
            assert!(request.contains("resize_replay"));
            write
                .write_all(b"{\"result\":\"err\",\"message\":\"bad request: unknown variant\"}\n")
                .await
                .unwrap();
        });
        let state = test_state(&dir).with_terminal_broker_at(
            crate::terminal_broker::TerminalBroker::at(&socket, "project"),
        );
        machine_settings(&state)
            .set(
                hotsheet_ticketing::terminal_limits::REPLAY_BYTES_SETTING,
                serde_json::json!(128 * 1024),
                hotsheet_ticketing::Scope::Global,
            )
            .unwrap();
        let error = reconcile_terminal_limits(State(state.clone()))
            .await
            .unwrap_err();
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            read_terminal_limits(&state)
                .unwrap()
                .configured
                .replay_bytes,
            Some(128 * 1024)
        );
        broker.await.unwrap();
    }
}

pub(crate) async fn get_checkout_trash_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<TrashSettings>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let trash_cleanup_days = settings
        .trash_cleanup_days()
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(Json(TrashSettings { trash_cleanup_days }))
}

pub(crate) async fn put_checkout_trash_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(value): Json<TrashSettings>,
) -> Result<Json<TrashSettings>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    settings
        .set(
            hotsheet_ticketing::TRASH_CLEANUP_DAYS_SETTING,
            serde_json::json!(value.trash_cleanup_days),
            hotsheet_ticketing::Scope::Shared,
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    // "Apply now" (HS2-KPD942): a shorter retention purges what it newly covers immediately.
    crate::routes::checkout_tickets::purge_checkout_trash_past(
        &state,
        &reference,
        value.trash_cleanup_days,
    )?;
    Ok(Json(value))
}

/// One terminal as reported by `GET /terminals`.
#[derive(Serialize)]
pub(crate) struct TerminalInfo {
    pub(crate) id: String,
    /// Immutable creation kind; never inferred from terminal output or command names.
    pub(crate) kind: hotsheet_terminals::TerminalKind,
    /// The PTY is still running.
    pub(crate) alive: bool,
    /// Nonzero AI startup exit status; the terminal read endpoint retains its bounded replay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) exit_code: Option<u32>,
    /// Inferred busy (a tool is actively working) vs idle.
    pub(crate) busy: bool,
    /// The shell's reported working directory (OSC 7), if any (HS2-RCKEJ9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cwd: Option<String>,
    /// Immutable launch directory used for project ownership (HS2-S46J0W).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) launch_cwd: Option<String>,
    /// A currently-open hyperlink URI (OSC 8), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<String>,
    /// Tool progress percent 0-100 (OSC 9;4), if reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    progress: Option<u8>,
    /// The AI tool an `ai` terminal launched (for example `claude`), from its immutable
    /// `<tool>-<id>` worker id; clients name AI tabs after it (HS2-HZK0NK).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tool: Option<String>,
    /// The user's saved tab name (HS2-89FPV1), absent when the terminal was never renamed;
    /// clients then derive a default name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The terminal's AI session halted on an API error and is waiting for the user
    /// (HS2-HJ4D1H); absent while it is running normally.
    #[serde(skip_serializing_if = "Option::is_none")]
    halt: Option<TerminalHalt>,
    /// Only on a default AI launch's reply (HS2-3NE8RA): how the server chose its provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) launch: Option<crate::routes::launch_provider_order::LaunchOutcome>,
    /// Only on the reply to a launch with `continue_from` (HS2-7NSYRN): whether the new
    /// session was seeded with the halted terminal's transcript.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) seed: Option<continue_seed::ContinueSeed>,
    /// An interactive question from the AI session awaiting an answer in this terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    question: Option<TerminalQuestion>,
    /// An AI session in this terminal started with Hot Sheet's hooks active, so its permission
    /// prompts come to Hot Sheet (HS2-EV1XK3); absent when no session has reported in.
    #[serde(skip_serializing_if = "Option::is_none")]
    ai_connection: Option<TerminalAiConnection>,
    /// Most recent trusted hook report, even if that session later ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_hook_report: Option<TerminalAiConnection>,
    /// A live `hotsheet-mcp` lease names this terminal (HS2-HNXE38). Separate from
    /// `ai_connection`, which means permission prompts are routed to Hot Sheet. Always
    /// serialized, so a client can tell `false` from a server that predates the field
    /// (HS2-670ADP).
    pub(crate) mcp_connected: bool,
    /// This terminal's AI session is its project's primary session: proactive feedback
    /// delivery goes here when no claim names a session (HS2-DB2FQ2). Absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) feedback_primary: bool,
    /// HS2-H3S7YQ: the primary role is held because a person chose this terminal, not by the
    /// derived oldest-terminal rule. Absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) feedback_primary_chosen: bool,
    /// HS2-H3S7YQ: this live terminal's AI session accepts pushed messages, so it may be chosen
    /// as the project's feedback-primary session. Absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) feedback_eligible: bool,
    /// HS2-6MNMVB: an orchestrator started this terminal's session on this machine;
    /// names the hosted operation a person takes over or pauses. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) orchestrator: Option<TerminalOrchestrator>,
    /// HS2-RG91SK: since when the terminal has been idle (its last turn finished, or its
    /// launch), in milliseconds since the epoch; absent while busy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) idle_since_ms: Option<u64>,
    /// HS2-G2X7RT: for an orchestrator's live session whose tool reports its session
    /// start, whether it has: `false` while it may wait on a first-run question a
    /// person answers in this terminal. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tool_ready: Option<bool>,
}

/// HS2-6MNMVB: the orchestrator-owned session in a terminal, by identifiers and labels.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct TerminalOrchestrator {
    /// The checkout the session runs in, for `/checkouts/{checkout}/target-sessions`.
    pub(crate) checkout_id: String,
    pub(crate) operation_id: String,
    /// The orchestration project's label.
    pub(crate) project: String,
    /// `orchestrator`, or `human` once a person took it over.
    pub(crate) owner: hotsheet_ticketing::orchestration::SessionOwner,
    pub(crate) paused: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TerminalHookSource {
    #[default]
    SessionStart,
    PermissionRequest,
}

/// An AI session whose `SessionStart` or interactive permission hook reported in from a terminal
/// (HS2-EV1XK3, HS2-XYSXVT). A tool runs a project hook only once it is installed and trusted,
/// so this proves the hook is live.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TerminalAiConnection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent: Option<String>,
    /// Explicit registered checkout binding for worker reads; never inferred from cwd.
    #[serde(skip)]
    pub(crate) checkout_id: Option<String>,
    /// The registered checkout whose stores record this session's usage (HS2-B4EQ87):
    /// `checkout_id` when reported, else the checkout containing the terminal's directory.
    #[serde(skip)]
    pub(crate) usage_checkout: Option<String>,
    /// RFC 3339 time the session reported in.
    #[serde(default)]
    at: String,
    #[serde(default)]
    source: TerminalHookSource,
    /// Internal lifecycle identity; the terminal API need not expose Codex/Claude session ids.
    #[serde(skip)]
    session_id: Option<String>,
    /// The `CODEX_HOME` a Codex session reported (HS2-FKM97G); `None` is the default home.
    /// Internal like `session_id`: it addresses the session on its daemon and message queue.
    #[serde(skip)]
    codex_home: Option<String>,
    /// The inbox a Claude session reported (HS2-M15CHN): its socket path, per-session token,
    /// and Claude version. The token is a credential: it stays in server memory and is never
    /// serialized.
    #[serde(skip)]
    claude_inbox: Option<ClaudeInbox>,
}

/// A Claude session's inbox socket, as its `SessionStart` hook reported it (HS2-M15CHN).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClaudeInbox {
    pub(crate) socket: String,
    pub(crate) token: Option<hotsheet_sync::secret::SecretString>,
    pub(crate) tool_version: Option<String>,
}

impl std::fmt::Debug for ClaudeInbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeInbox")
            .field("socket", &self.socket)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("tool_version", &self.tool_version)
            .finish()
    }
}

/// The address a connection's hook reported, for a reported session-push mechanism
/// (HS2-FKM97G). Add each tool's hook-reported fields here; adapters read them by name.
pub(crate) fn reported_session(
    connection: &TerminalAiConnection,
) -> hotsheet_aitools::session_push::ReportedSession {
    let mut fields = std::collections::BTreeMap::new();
    if let Some(home) = &connection.codex_home {
        fields.insert(
            hotsheet_aitools::session_push::TOOL_HOME_FIELD.to_string(),
            home.clone(),
        );
    }
    if let Some(inbox) = &connection.claude_inbox {
        use hotsheet_aitools::session_push::{SOCKET_FIELD, TOOL_VERSION_FIELD};
        fields.insert(SOCKET_FIELD.to_string(), inbox.socket.clone());
        if let Some(version) = &inbox.tool_version {
            fields.insert(TOOL_VERSION_FIELD.to_string(), version.clone());
        }
    }
    hotsheet_aitools::session_push::ReportedSession {
        session_id: connection.session_id.clone(),
        fields,
        // HS2-7AJ57B: the inbox token stays a typed SecretString, never a plain map value.
        token: connection
            .claude_inbox
            .as_ref()
            .and_then(|inbox| inbox.token.clone()),
    }
}

/// Why a terminal's AI session stopped: the tool's error category and message (for example
/// Claude Code's `StopFailure` `overloaded` / "Selected model is at capacity").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TerminalHalt {
    error_type: String,
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    /// RFC 3339 time the halt was reported.
    #[serde(default)]
    at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuestionDelivery {
    Pending,
    Uncertain,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TerminalQuestion {
    question: String,
    tool_use_id: String,
    #[serde(default)]
    questions: serde_json::Value,
    #[serde(skip)]
    session_id: Option<String>,
    #[serde(skip)]
    answer: Option<serde_json::Value>,
    /// HS2-M6VHW4: a send may already be queued; never offer another answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivery: Option<QuestionDelivery>,
    #[serde(skip)]
    structured_codex_reply: bool,
    #[serde(skip)]
    codex_home: Option<std::path::PathBuf>,
    at: String,
    /// The question came from a Codex rollout, whose agent no hook waits on: an in-app answer is
    /// queued to the session as user input instead of being polled (HS2-D0QTGB). Clients see
    /// `agent: "codex"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
}

/// The AI tool of an `ai` terminal, recovered from its `<tool>-<id>` worker id. Shell terminals,
/// workers that do not follow that shape, and an explicit-command terminal that also connects a
/// tool (whose session worker is in the reserved `terminal` namespace) have none.
pub(crate) fn ai_terminal_tool(
    kind: hotsheet_terminals::TerminalKind,
    worker: Option<&str>,
    id: &str,
) -> Option<String> {
    if kind != hotsheet_terminals::TerminalKind::Ai {
        return None;
    }
    worker?
        .strip_suffix(&format!("-{id}"))
        .filter(|tool| !tool.is_empty() && *tool != "terminal")
        .map(str::to_string)
}

/// A terminal's push-capable AI session went away with its terminal. Announce it like a session
/// leaving Hot Sheet, so every client refetches its terminals and shows the project's newly
/// promoted primary without polling (HS2-DB2FQ2).
pub(crate) fn announce_session_push_gone(state: &AppState, id: &str) {
    state.emit(crate::ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "terminal_ai_connection".into(),
        id: id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// The claim worker id a terminal's session runs as (HS2-P57XHV), from the broker when
/// terminals live there, else the in-process manager.
pub(crate) async fn terminal_worker(state: &AppState, id: &str) -> Option<String> {
    if let Some(tb) = &state.terminal_broker {
        return match tb.call(hotsheet_terminals::BrokerRequest::List).await {
            Ok(hotsheet_terminals::BrokerResponse::List { terminals }) => terminals
                .into_iter()
                .find(|t| t.id == id)
                .and_then(|t| t.worker),
            _ => None,
        };
    }
    state
        .terminals
        .get(&term_key(state, id))
        .and_then(|t| t.worker_id().map(str::to_owned))
}

/// Every live terminal's claim worker id, by terminal id (HS2-EGKKA0). `None` when the broker
/// cannot list its terminals, so a transient failure never reads as "no prompts".
pub(crate) async fn terminal_workers(
    state: &AppState,
) -> Option<std::collections::HashMap<String, String>> {
    if let Some(tb) = &state.terminal_broker {
        return match tb.call(hotsheet_terminals::BrokerRequest::List).await {
            Ok(hotsheet_terminals::BrokerResponse::List { terminals }) => Some(
                terminals
                    .into_iter()
                    .filter(|t| t.alive)
                    .filter_map(|t| Some((t.id, t.worker?)))
                    .collect(),
            ),
            _ => None,
        };
    }
    Some(
        state
            .terminals
            .list()
            .into_iter()
            .filter_map(|key| {
                let term = state.terminals.get(&key)?;
                let worker = term
                    .is_alive()
                    .then(|| term.worker_id().map(str::to_owned))??;
                Some((key.1, worker))
            })
            .collect(),
    )
}

/// The terminal prompts each live terminal's session is waiting at (HS2-EGKKA0), read from hook
/// state only: an unanswered `AskUserQuestion` the terminal reported, and a pending bridged
/// permission request whose connection is the session id the terminal's AI session reported.
/// A terminal without a worker id, or a session that reported no id, yields nothing.
pub(crate) fn awaiting_prompts(
    state: &AppState,
    workers: &std::collections::HashMap<String, String>,
) -> Vec<crate::project_activity::PromptReport> {
    use crate::project_activity::PromptKind;
    use hotsheet_sync::LockExt;
    let questions = state.terminal_questions.lock_or_recover().clone();
    let sessions: std::collections::HashMap<String, String> = state
        .terminal_ai_connections
        .lock_or_recover()
        .iter()
        .filter_map(|(id, connection)| Some((id.clone(), connection.session_id.clone()?)))
        .collect();
    let pending = state.permissions.pending();
    let mut prompts = Vec::new();
    for (terminal, worker) in workers {
        if let Some(question) = questions
            .get(terminal)
            .filter(|question| question.answer.is_none())
        {
            let since = hotsheet_model::Timestamp::new(&question.at).instant();
            prompts.push((
                worker.clone(),
                terminal.clone(),
                PromptKind::Question,
                since,
            ));
        }
        if sessions
            .get(terminal)
            .is_some_and(|session| pending.iter().any(|request| request.connection == *session))
        {
            prompts.push((
                worker.clone(),
                terminal.clone(),
                PromptKind::Permission,
                None,
            ));
        }
    }
    prompts
}

/// Terminal `id`'s halt error type and report time while its halt still carries `message`
/// (HS2-EGKKA0); `None` once it was cleared or replaced by a different report.
pub(crate) fn terminal_halt_kind(
    state: &AppState,
    id: &str,
    message: &str,
) -> Option<(String, Option<time::OffsetDateTime>)> {
    use hotsheet_sync::LockExt;
    state
        .terminal_halts
        .lock_or_recover()
        .get(id)
        .filter(|halt| halt.message == message)
        .map(|halt| {
            (
                halt.error_type.clone(),
                hotsheet_model::Timestamp::new(&halt.at).instant(),
            )
        })
}

/// The terminal-manager key for a terminal id — the served store root is the project.
pub(crate) fn term_key(state: &AppState, id: &str) -> hotsheet_terminals::TermKey {
    (state.store.root().display().to_string(), id.to_string())
}

pub(crate) fn term_info(term: &hotsheet_terminals::Terminal, id: &str) -> TerminalInfo {
    let osc = term.term_state();
    let (alive, exit_code) = term.process_status();
    TerminalInfo {
        id: id.to_string(),
        kind: term.kind(),
        alive,
        exit_code,
        busy: term.activity() == hotsheet_terminals::Activity::Busy,
        idle_since_ms: term.idle_since_ms(),
        cwd: osc.cwd,
        launch_cwd: term.launch_cwd().map(str::to_string),
        link: osc.link,
        progress: osc.progress,
        tool: ai_terminal_tool(term.kind(), term.worker_id(), id),
        name: None,
        halt: None,
        launch: None,
        seed: None,
        question: None,
        ai_connection: None,
        last_hook_report: None,
        mcp_connected: false,
        feedback_primary: false,
        feedback_primary_chosen: false,
        feedback_eligible: false,
        orchestrator: None,
        tool_ready: None,
    }
}

/// Map a broker terminal-info onto the HTTP `TerminalInfo`.
pub(crate) fn broker_info(bi: hotsheet_terminals::BrokerTermInfo) -> TerminalInfo {
    let tool = ai_terminal_tool(bi.kind, bi.worker.as_deref(), &bi.id);
    TerminalInfo {
        id: bi.id,
        kind: bi.kind,
        // HS2-VBFGXR: an older broker can observe the exit after its liveness probe.
        alive: bi.alive && bi.exit_code.is_none(),
        exit_code: bi.exit_code,
        busy: bi.busy,
        idle_since_ms: bi.idle_since_ms,
        cwd: bi.cwd,
        launch_cwd: bi.launch_cwd,
        link: bi.link,
        progress: bi.progress,
        tool,
        name: None,
        halt: None,
        launch: None,
        seed: None,
        question: None,
        ai_connection: None,
        last_hook_report: None,
        mcp_connected: false,
        feedback_primary: false,
        feedback_primary_chosen: false,
        feedback_eligible: false,
        orchestrator: None,
        tool_ready: None,
    }
}

#[cfg(test)]
mod broker_status_tests {
    use super::broker_info;

    #[test]
    fn hs2_vbfgxr_http_uses_exit_status_from_an_older_broker() {
        for (frame, expected) in [
            (
                r#"{"id":"launch","kind":"ai","alive":true,"busy":false}"#,
                (true, None),
            ),
            (
                r#"{"id":"launch","kind":"ai","alive":true,"busy":false,"exit_code":17}"#,
                (false, Some(17)),
            ),
        ] {
            let info = broker_info(serde_json::from_str(frame).unwrap());
            assert_eq!((info.alive, info.exit_code), expected);
        }
    }
}

/// Map a non-success broker response to an `ApiError` (HS2-FW64Z1). An op the running broker
/// predates is `501`, an unknown terminal `404`, and an op failure `400` like the in-process
/// path. A reply the route did not expect is a bad upstream reply (`502`), never a bare 500.
pub(crate) fn broker_err(resp: hotsheet_terminals::BrokerResponse) -> ApiError {
    use hotsheet_terminals::BrokerResponse as R;
    match resp {
        unsupported if unsupported.is_unsupported_request() => {
            ApiError::terminal_broker_unsupported(
                "the running terminal broker predates this operation; it applies after the broker \
             restarts",
            )
        }
        R::Err { message } => ApiError::new(StatusCode::BAD_REQUEST, message),
        R::NotFound => ApiError::new(StatusCode::NOT_FOUND, "no such terminal"),
        other => ApiError::terminal_broker(&std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unexpected broker response: {other:?}"),
        )),
    }
}

/// HS2-2AN9C8: record a turn boundary terminal `id`'s Claude or Codex session reported.
pub(crate) fn note_hook_turn(state: &AppState, id: &str, boundary: hook_turns::TurnBoundary) {
    use hotsheet_sync::LockExt;
    state.terminal_hook_turns.lock_or_recover().record(
        id,
        boundary,
        crate::routes::permissions::now_ms(),
    );
    // HS2-23G0Z8: the session is idle now, so what waited for the turn proceeds.
    if boundary == hook_turns::TurnBoundary::Ended {
        crate::claim_conflict_push::turn_ended(state, id);
    }
}

/// HS2-2AN9C8: terminal `id`'s session ended; its next session starts unreported.
pub(crate) fn forget_hook_turn(state: &AppState, id: &str) {
    use hotsheet_sync::LockExt;
    state.terminal_hook_turns.lock_or_recover().forget(id);
    crate::claim_conflict_push::forget_terminal(state, id);
}

/// HS2-23G0Z8: the session id terminal `id`'s AI session reported, if it is connected.
pub(crate) fn terminal_session_id(state: &AppState, id: &str) -> Option<String> {
    use hotsheet_sync::LockExt;
    state
        .terminal_ai_connections
        .lock_or_recover()
        .get(id)
        .and_then(|connection| connection.session_id.clone())
}

/// HS2-23G0Z8: whether `session_id` is the session connected to terminal `id` for `agent`.
pub(crate) fn is_connected_session(
    state: &AppState,
    id: &str,
    agent: &str,
    session_id: &str,
) -> bool {
    use hotsheet_sync::LockExt;
    state
        .terminal_ai_connections
        .lock_or_recover()
        .get(id)
        .is_some_and(|connection| {
            connection.agent.as_deref() == Some(agent)
                && connection.session_id.as_deref() == Some(session_id)
        })
}

/// HS2-2AN9C8: whether terminal `id` is busy, by its tool's report when it made one.
pub(crate) fn hook_busy_or(state: &AppState, id: &str, inferred: bool) -> bool {
    use hotsheet_sync::LockExt;
    state
        .terminal_hook_turns
        .lock_or_recover()
        .busy_or(id, inferred)
}

#[cfg(test)]
mod shell_history_setting_tests {
    use super::*;
    use hotsheet_ticketing::{FsStore, Scope, StoreMetadata};

    /// HS2-BDW1BN: a terminal opened in a registered checkout reads that checkout's effective
    /// shell-history choice (Global < Local), which Project › Terminals writes; elsewhere the
    /// served store's settings apply.
    #[test]
    fn hs2_bdw1bn_a_launch_reads_its_checkouts_effective_shell_history() {
        let dir = tempfile::tempdir().unwrap();
        let store_dir = dir.path().join("store");
        let store = FsStore::init_git(&store_dir, &StoreMetadata::new("HS")).unwrap();
        let home = dir.path().join("home");
        let state = AppState::new(store, "secret".into())
            .unwrap()
            .with_machine_home(&home)
            .with_checkout_registry(dir.path().join("checkouts.json"));
        let root = dir.path().join("checkout");
        std::fs::create_dir_all(root.join("src")).unwrap();
        let checkout = state
            .checkout_registry
            .register(&root, None, None, vec![store_dir])
            .unwrap();
        let inside = root.join("src").display().to_string();
        let read = |cwd: Option<&str>| {
            read_terminal_settings_for(&state, cwd)
                .unwrap()
                .inherit_global_shell_history
        };
        assert!(!read(Some(&inside)));
        let settings = checkout.settings().global_home_at(&home);
        settings
            .set(
                INHERIT_GLOBAL_SHELL_HISTORY_SETTING,
                true.into(),
                Scope::Global,
            )
            .unwrap();
        assert!(read(Some(&inside)));
        settings
            .set(
                INHERIT_GLOBAL_SHELL_HISTORY_SETTING,
                false.into(),
                Scope::Local,
            )
            .unwrap();
        assert!(!read(Some(&inside)));
        // Outside any checkout: the store's own settings, which still see the machine value.
        let outside = dir.path().display().to_string();
        assert!(read(Some(&outside)));
        assert!(read(None));
    }
}
