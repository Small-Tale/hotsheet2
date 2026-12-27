//! The **message session** operation (HS2-PEJ962, `docs/13` §13.12): push a prompt or a
//! UI command into a live AI terminal session through that tool's session-push adapter.
//!
//! The per-tool protocol lives behind the host's tool-neutral
//! `hotsheet_aitools::session_push` contract, whose mechanisms a plugin crate registers
//! (HS2-1EWG1G); this module only keeps the per-terminal adapters, wires a supported tool's
//! launch so its session is reachable, and maps the operation onto HTTP.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_aitools::session_push::{
    self, PushError, PushLaunch, PushMessage, PushReceipt, SessionPush, StartupPush,
    StartupTerminal, SupervisedLaunch,
};
use hotsheet_sync::LockExt;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api_error::ApiError;

/// Live session-push adapters keyed by terminal (= connection) id.
pub(crate) type SessionPushes = Arc<Mutex<HashMap<String, Arc<dyn SessionPush>>>>;

/// The connection action a push-capable session advertises in `GET /connections`.
pub(crate) const MESSAGE_ACTION: &str = "message";
/// How long a held startup prompt waits for the session to take it: the orchestrator's own
/// role prompt window, after which it reads as failed (HS2-4R5MNJ).
const STARTUP_HOLD: std::time::Duration =
    std::time::Duration::from_millis(hotsheet_ticketing::orchestration::ROLE_PROMPT_WINDOW_MS);

/// A replacement adapter that answers the prompt its predecessor already delivered as
/// delivered, once, instead of sending it again (HS2-4R5MNJ).
struct AlreadyDelivered {
    inner: Arc<dyn SessionPush>,
    text: Mutex<Option<String>>,
    /// The mechanism that delivered it (the startup adapter's).
    delivered_by: &'static str,
}

impl SessionPush for AlreadyDelivered {
    fn mechanism(&self) -> &'static str {
        self.inner.mechanism()
    }
    fn session_id(&self) -> Option<String> {
        self.inner.session_id()
    }
    fn queue_home(&self) -> Option<std::path::PathBuf> {
        self.inner.queue_home()
    }
    fn question_reply(&self, item_id: &str, answers: &[(&str, &str)]) -> Option<String> {
        self.inner.question_reply(item_id, answers)
    }
    fn message(&self, message: &PushMessage) -> Result<PushReceipt, PushError> {
        if let PushMessage::Prompt { text, .. } = message {
            let mut delivered = self.text.lock_or_recover();
            if delivered.as_deref() == Some(text.as_str()) {
                *delivered = None;
                return Ok(PushReceipt {
                    mechanism: self.delivered_by,
                    session_id: self.inner.session_id(),
                    confirmed: false,
                });
            }
        }
        self.inner.message(message)
    }
}

/// HS2-THVXSE (HS2-4R5MNJ): register a freshly spawned session's startup adapter, which
/// its mechanism offers until the session's hook reports, and feed it the terminal output.
pub(crate) fn register_startup_push(
    state: &AppState,
    id: &str,
    spec: &hotsheet_plugins::SessionPushSpec,
) {
    let write: Box<dyn Fn(Vec<u8>) -> Result<(), PushError> + Send + Sync> =
        if let Some(broker) = &state.terminal_broker {
            let broker = broker.clone();
            let id = id.to_string();
            let runtime = tokio::runtime::Handle::current();
            Box::new(move |data| {
                let request = hotsheet_terminals::BrokerRequest::Input {
                    id: id.clone(),
                    data,
                };
                // Called only from blocking threads (the output watcher hands each chunk to one).
                match runtime.block_on(broker.call(request)) {
                    Ok(hotsheet_terminals::BrokerResponse::Ok) => Ok(()),
                    Ok(other) => Err(PushError::Unreachable(format!(
                        "terminal broker: {other:?}"
                    ))),
                    Err(error) => Err(PushError::Unreachable(error.to_string())),
                }
            })
        } else {
            let Some(term) = state
                .terminals
                .get(&crate::routes::terminals::term_key(state, id))
            else {
                return;
            };
            Box::new(move |data| {
                term.write(&data)
                    .map_err(|error| PushError::Unreachable(error.to_string()))
            })
        };
    let Some(adapter) = session_push::startup_adapter(
        spec,
        StartupTerminal {
            write,
            now_ms: Box::new(crate::routes::permissions::now_ms),
            hold: STARTUP_HOLD,
        },
    ) else {
        return;
    };
    register(state, id, adapter.clone());
    watch_startup_output(state, id, adapter);
}

/// HS2-4R5MNJ: feed the new TUI's output to its startup adapter until the prompt is
/// pasted, the hold ends, or the terminal ends. Driven by the output itself:
/// nothing is read on a timer. A paste is recorded through the role-prompt retry, as any
/// other readiness event.
fn watch_startup_output(state: &AppState, id: &str, adapter: Arc<dyn StartupPush>) {
    let (state, id) = (state.clone(), id.to_string());
    let deadline = tokio::time::Instant::now() + STARTUP_HOLD + std::time::Duration::from_secs(5);
    let pasted = move |state: &AppState, id: &str| {
        crate::routes::orchestration_sessions::retry_role(state, id);
        crate::routes::ticket_terminals::retry(state, id);
    };
    if let Some(broker) = state.terminal_broker.clone() {
        tokio::spawn(async move {
            let Ok(stream) = hotsheet_terminals::BrokerStream::open(&broker.socket, &id).await
            else {
                return;
            };
            let (mut output, _input) = stream.into_split();
            loop {
                let frame = tokio::select! {
                    frame = output.next() => frame,
                    () = tokio::time::sleep_until(deadline) => return,
                };
                let bytes = match frame {
                    Ok(Some(hotsheet_terminals::StreamOut::Scrollback { data, .. }))
                    | Ok(Some(hotsheet_terminals::StreamOut::Output { data })) => data.into_vec(),
                    Ok(Some(hotsheet_terminals::StreamOut::Size { .. })) => continue,
                    _ => return,
                };
                let observer = adapter.clone();
                let Ok(done) = tokio::task::spawn_blocking(move || observer.observe(&bytes)).await
                else {
                    return;
                };
                if done {
                    pasted(&state, &id);
                    return;
                }
                if adapter.delivered_prompt().is_some() {
                    return;
                }
            }
        });
        return;
    }
    let Some(term) = state
        .terminals
        .get(&crate::routes::terminals::term_key(&state, &id))
    else {
        return;
    };
    let (scrollback, mut output) = term.subscribe_with_scrollback();
    tokio::spawn(async move {
        let observe = |bytes: Vec<u8>| {
            let observer = adapter.clone();
            async move {
                tokio::task::spawn_blocking(move || observer.observe(&bytes))
                    .await
                    .unwrap_or(false)
            }
        };
        if observe(scrollback).await {
            pasted(&state, &id);
            return;
        }
        loop {
            let bytes = tokio::select! {
                bytes = output.recv() => bytes,
                () = tokio::time::sleep_until(deadline) => return,
            };
            match bytes {
                Ok(bytes) => {
                    if observe(bytes).await {
                        pasted(&state, &id);
                        return;
                    }
                    if adapter.delivered_prompt().is_some() {
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

/// A launch prepared for session push: extra launch args/env plus the adapter to register
/// once the terminal is actually spawned (never on a reattach).
pub(crate) struct PreparedSessionPush {
    pub(crate) args: Vec<String>,
    pub(crate) env: Vec<(String, String)>,
    pub(crate) adapter: Arc<dyn SessionPush>,
    pub(crate) broker_state: hotsheet_terminals::BrokerPushState,
}

/// Prepare session push for an interactive launch of `plugin`, or `None` when the tool
/// declares no `[session_push]` or this host has no adapter for its mechanism.
pub(crate) fn prepare_session_push(
    plugin: &hotsheet_plugins::Plugin,
    directory: &str,
    model: Option<&str>,
) -> Result<Option<PreparedSessionPush>, ApiError> {
    let Some(spec) = plugin.manifest.session_push.as_ref() else {
        return Ok(None);
    };
    // A reported mechanism (Codex) registers when its SessionStart hook reports the address.
    if session_push::is_reported(spec) {
        return Ok(None);
    }
    if !session_push::is_supported(spec) {
        tracing::warn!(
            tool = plugin.id(),
            mechanism = spec.mechanism,
            "unknown session-push mechanism; the session will not accept messages"
        );
        return Ok(None);
    }
    let port = session_push::allocate_loopback_port().map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("allocating a session port: {error}"),
        )
    })?;
    let directory = hotsheet_sync::paths::canonicalize(directory)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| directory.to_string());
    let launch = PushLaunch {
        port,
        // Two ULIDs: 160 random bits that only this server and the launched tool know.
        password: format!(
            "{}{}",
            hotsheet_model::Ulid::new(),
            hotsheet_model::Ulid::new()
        )
        .into(),
        directory,
        model: model.map(str::to_string),
        launched_at_ms: crate::routes::permissions::now_ms(),
    };
    let wiring = session_push::launch_wiring(spec, &launch).unwrap_or_default();
    let broker_state = hotsheet_terminals::BrokerPushState {
        mechanism: spec.mechanism.clone(),
        port: launch.port,
        password: launch.password.clone(),
        directory: launch.directory.clone(),
        launched_at_ms: launch.launched_at_ms,
        model: launch.model.clone(),
        session_id: None,
    };
    let Some(adapter) = session_push::adapter_for(spec, launch) else {
        return Ok(None);
    };
    Ok(Some(PreparedSessionPush {
        args: wiring.args,
        env: wiring.env,
        adapter,
        broker_state,
    }))
}

/// HS2-THVXSE (HS2-W42KWS): a supervised launch starts its private server before the TUI.
/// The supervisor's mechanism and its assigned session id replace the declared ones here, so
/// the supervisor, the live adapter and the detached broker all use one address without a
/// session-list race.
pub(crate) fn prepare_supervised(push: &mut PreparedSessionPush, supervised: &SupervisedLaunch) {
    push.args.clear(); // The manifest's `{port}` arguments belong to the supervisor's server.
    push.broker_state.mechanism = supervised.mechanism.into();
    push.broker_state.session_id = Some(supervised.session_id.clone());
    if let Some(adapter) = session_push::restore(
        &push.broker_state.mechanism,
        launch_of(&push.broker_state),
        Some(supervised.session_id.clone()),
    ) {
        push.adapter = adapter;
    }
}

/// Restore a launch-wired adapter from state retained beside its live broker PTY.
pub(crate) fn restore_broker_push(
    state: &AppState,
    id: &str,
    push: hotsheet_terminals::BrokerPushState,
) {
    // HS2-1EWG1G: the registered mechanism rebuilds its own adapter; a mechanism that keeps
    // no launch state (a reported one) restores nothing.
    if let Some(adapter) = session_push::restore(&push.mechanism, launch_of(&push), push.session_id)
    {
        register(state, id, adapter);
    }
}

/// The launch an adapter was built for, from the state kept beside its broker PTY.
fn launch_of(push: &hotsheet_terminals::BrokerPushState) -> PushLaunch {
    PushLaunch {
        port: push.port,
        password: push.password.clone(),
        directory: push.directory.clone(),
        model: push.model.clone(),
        launched_at_ms: push.launched_at_ms,
    }
}

/// Register a spawned terminal's adapter.
pub(crate) fn register(state: &AppState, terminal_id: &str, adapter: Arc<dyn SessionPush>) {
    state
        .session_pushes
        .lock_or_recover()
        .insert(terminal_id.to_string(), adapter);
}

/// Register (or replace) the adapter for a session whose `SessionStart` hook reported its
/// address after launch (HS2-FKM97G): the shared registration path for reported mechanisms.
/// The terminal's earlier reported adapter is dropped first; a launch-wired adapter (OpenCode)
/// is never replaced. A tool without a reported mechanism, or a report without a usable
/// address, registers nothing.
pub(crate) fn register_reported(
    state: &AppState,
    terminal_id: &str,
    agent: Option<&str>,
    reported: &session_push::ReportedSession,
) {
    // HS2-4R5MNJ: a prompt the bootstrap adapter pasted on its own is answered as delivered
    // by the adapter that replaces it, never sent a second time.
    let delivered = adapter(state, terminal_id).and_then(|current| {
        current
            .delivered_prompt()
            .map(|text| (text, current.mechanism()))
    });
    unregister_reported(state, terminal_id);
    let Some(plugin) = agent.and_then(|agent| hotsheet_plugins::find_in(agent, &state.plugin_dirs))
    else {
        return;
    };
    let Some(spec) = plugin
        .manifest
        .session_push
        .as_ref()
        .filter(|spec| session_push::is_reported(spec))
    else {
        return;
    };
    let program = match state.session_push_programs.get(plugin.id()) {
        Some(program) => program.clone(),
        // A socket-based mechanism (Claude's inbox, HS2-M15CHN) never runs the tool.
        None if !session_push::reported_needs_program(&spec.mechanism) => {
            std::path::PathBuf::from(plugin.id())
        }
        None => {
            let declared = plugin
                .manifest
                .launch
                .as_ref()
                .map(|launch| launch.program.clone())
                .unwrap_or_else(|| plugin.id().to_string());
            match hotsheet_aitools::launch_safety::resolve_program(&declared) {
                Ok(program) => program,
                Err(error) => {
                    tracing::warn!(tool = plugin.id(), %error, "session push program not found");
                    return;
                }
            }
        }
    };
    let Some(adapter) = session_push::adapter_for_reported(spec, reported, &program) else {
        return;
    };
    let adapter: Arc<dyn SessionPush> = match delivered {
        Some((text, delivered_by)) => Arc::new(AlreadyDelivered {
            inner: adapter,
            text: Mutex::new(Some(text)),
            delivered_by,
        }),
        None => adapter,
    };
    let mut pushes = state.session_pushes.lock_or_recover();
    // Never displace a launch-wired adapter registered for this terminal.
    if pushes
        .get(terminal_id)
        .is_none_or(|current| is_replaceable_reported(current.mechanism()))
    {
        pushes.insert(terminal_id.to_string(), adapter);
    }
}

/// Drop the terminal's hook-reported adapter (SessionEnd, kill, shell exit, or a newer
/// report); a launch-wired adapter stays until its terminal exits.
pub(crate) fn unregister_reported(state: &AppState, terminal_id: &str) {
    let mut pushes = state.session_pushes.lock_or_recover();
    if pushes
        .get(terminal_id)
        .is_some_and(|current| is_replaceable_reported(current.mechanism()))
    {
        pushes.remove(terminal_id);
    }
}

fn is_replaceable_reported(mechanism: &str) -> bool {
    session_push::is_startup_mechanism(mechanism) || session_push::is_reported_mechanism(mechanism)
}

/// Drop an ended terminal's adapter.
/// Forget a terminal's adapter; returns whether it had one (it could have been its project's
/// primary for proactive feedback delivery, HS2-DB2FQ2).
pub(crate) fn unregister(pushes: &SessionPushes, terminal_id: &str) -> bool {
    pushes.lock_or_recover().remove(terminal_id).is_some()
}

/// The adapter for a connection, if it accepts messages.
pub(crate) fn adapter(state: &AppState, connection_id: &str) -> Option<Arc<dyn SessionPush>> {
    state
        .session_pushes
        .lock_or_recover()
        .get(connection_id)
        .cloned()
}

/// `POST /connections/{id}/message` body: exactly one of `text` (a prompt, with an
/// optional visible `banner`) or `command` (a tool UI command).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MessageConnectionReq {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    banner: Option<String>,
    #[serde(default)]
    command: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct MessageConnectionResp {
    delivered: bool,
    mechanism: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    /// `false` when the tool accepted the request but cannot confirm it acted on it.
    confirmed: bool,
}

/// `POST /connections/{id}/message` — deliver a prompt or command into a live session.
///
/// - `404 connection_not_found` — no live connection with that id.
/// - `422 session_push_unsupported` — the connection's tool has no session-push mechanism
///   (Antigravity, or a tool whose adapter is not built), or the mechanism cannot carry
///   this kind of message.
/// - `502 session_unreachable` / `502 session_rejected` — the session's API is not
///   listening or answered with an error.
/// - `409 session_prompt_held` — the session cannot take a prompt yet (a new Codex TUI
///   behind its first-run dialogs); the host keeps it and sends it once the session is
///   ready (HS2-4R5MNJ). Nothing was delivered yet.
pub(crate) async fn message_connection(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<MessageConnectionReq>,
) -> Result<Json<MessageConnectionResp>, ApiError> {
    let message = match (req.text, req.command) {
        (Some(text), None) => PushMessage::Prompt {
            text,
            banner: req.banner,
        },
        (None, Some(command)) if req.banner.is_none() => PushMessage::Command { command },
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "send exactly one of `text` (with an optional `banner`) or `command`",
            ));
        }
    };
    let Some(adapter) = adapter(&state, &id) else {
        let tool = state
            .drive_registry
            .lock_or_recover()
            .get(&id)
            .map(|connection| connection.tool.clone());
        return Err(match tool {
            Some(tool) => ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("{} sessions cannot be messaged", tool_name(&state, &tool)),
            )
            .with_code("session_push_unsupported"),
            None => ApiError::new(StatusCode::NOT_FOUND, format!("no live connection '{id}'"))
                .with_code("connection_not_found"),
        });
    };
    let launch_wired = session_push::learns_session_id(adapter.mechanism());
    let receipt = tokio::task::spawn_blocking(move || adapter.message(&message))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
        .map_err(push_error)?;
    if let (true, Some(broker), Some(session_id)) =
        (launch_wired, &state.terminal_broker, &receipt.session_id)
        && let Err(error) = broker
            .call(hotsheet_terminals::BrokerRequest::SetPushSession {
                id: id.clone(),
                session_id: session_id.clone(),
            })
            .await
    {
        tracing::warn!(%error, terminal = %id, "could not retain resolved push session in broker");
    }
    Ok(Json(MessageConnectionResp {
        delivered: true,
        mechanism: receipt.mechanism,
        session_id: receipt.session_id,
        confirmed: receipt.confirmed,
    }))
}

fn tool_name(state: &AppState, tool: &str) -> String {
    hotsheet_plugins::find_in(tool, &state.plugin_dirs)
        .map(|plugin| plugin.manifest.display_name.clone())
        .unwrap_or_else(|| tool.to_string())
}

fn push_error(error: PushError) -> ApiError {
    let message = error.to_string();
    match error {
        PushError::Invalid(_) => ApiError::new(StatusCode::BAD_REQUEST, message),
        PushError::Unsupported(_) => ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message)
            .with_code("session_push_unsupported"),
        PushError::Unreachable(_) | PushError::NotStarted(_) => {
            ApiError::new(StatusCode::BAD_GATEWAY, message).with_code("session_unreachable")
        }
        PushError::Rejected { .. } => {
            ApiError::new(StatusCode::BAD_GATEWAY, message).with_code("session_rejected")
        }
        // HS2-4R5MNJ: kept, and sent by the host once the session is ready; not delivered.
        PushError::Held(_) => {
            ApiError::new(StatusCode::CONFLICT, message).with_code("session_prompt_held")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(text: &str) -> PushMessage {
        PushMessage::Prompt {
            text: text.into(),
            banner: None,
        }
    }

    /// HS2-4R5MNJ: the adapter that replaces the bootstrap after SessionStart answers the
    /// prompt the bootstrap pasted as delivered, once, and passes everything else on.
    #[test]
    fn hs2_4r5mnj_the_replacement_never_sends_the_pasted_prompt_again() {
        struct Counting(Mutex<Vec<String>>);
        impl SessionPush for Counting {
            fn mechanism(&self) -> &'static str {
                "codex-thread-queue"
            }
            fn session_id(&self) -> Option<String> {
                Some("thread-1".into())
            }
            fn message(&self, message: &PushMessage) -> Result<PushReceipt, PushError> {
                if let PushMessage::Prompt { text, .. } = message {
                    self.0.lock().unwrap().push(text.clone());
                }
                Ok(PushReceipt {
                    mechanism: "codex-thread-queue",
                    session_id: Some("thread-1".into()),
                    confirmed: true,
                })
            }
        }
        let inner = Arc::new(Counting(Mutex::new(Vec::new())));
        let replacement = AlreadyDelivered {
            inner: inner.clone(),
            text: Mutex::new(Some("role".into())),
            delivered_by: "test-startup",
        };
        assert_eq!(
            replacement.message(&prompt("role")).unwrap().mechanism,
            "test-startup"
        );
        assert!(inner.0.lock().unwrap().is_empty());
        *replacement.text.lock().unwrap() = Some("role".into());
        assert!(!replacement.message(&prompt("role")).unwrap().confirmed);
        assert!(inner.0.lock().unwrap().is_empty());
        assert!(replacement.message(&prompt("role")).unwrap().confirmed);
        assert!(replacement.message(&prompt("next")).unwrap().confirmed);
        assert_eq!(*inner.0.lock().unwrap(), ["role", "next"]);
    }
}
