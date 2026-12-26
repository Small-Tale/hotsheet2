//! **Session push** (HS2-PEJ962, `docs/13` §13.12): deliver a message into a running
//! *interactive* AI session that a Hot Sheet terminal launched, so Hot Sheet can tell an
//! attached agent about a new note or answered feedback without a human typing it.
//!
//! Each tool reaches its live session differently, so the host keeps one small
//! [`SessionPush`] trait and one adapter per mechanism, selected by the plugin manifest's
//! `[session_push] mechanism` (never by tool id, `docs/05` §5.1). A tool without that
//! section has no adapter and the host reports the capability as unsupported (Antigravity's
//! user-started TUI has no attach point at all).
//!
//! | Mechanism | Adapter | Launch wiring |
//! | --- | --- | --- |
//! | `opencode-http` | [`OpenCodeHttpPush`] — the TUI's own HTTP server | `--port {port}` + a random `OPENCODE_SERVER_PASSWORD` |
//! | `codex-queue` | [`CodexQueuePush`] — `codex queue --thread <id>` | none: the `SessionStart` hook reports the thread id and `CODEX_HOME` |
//! | `claude-inbox` | [`ClaudeInboxPush`] — the session's inbox Unix socket | none: the `SessionStart` hook reports the socket, token, and Claude version |
//!
//! A **reported** mechanism ([`is_reported`]) learns its address after launch from the tool's
//! `SessionStart` hook; the host builds its adapter with [`adapter_for_reported`] from a
//! [`ReportedSession`] and registers it in the same per-terminal map.

mod claude;
mod codex;
mod http;
mod opencode;
mod opencode_v2;

use hotsheet_sync::secret::SecretString;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use claude::{
    ClaudeInboxPush, MECHANISM as CLAUDE_INBOX, SOCKET_FIELD as CLAUDE_SOCKET_FIELD,
    VERIFIED_INBOX_VERSION as CLAUDE_VERIFIED_INBOX_VERSION, VERSION_FIELD as CLAUDE_VERSION_FIELD,
    claude_version_from_env, message_frame as claude_message_frame,
    socket_path as claude_socket_path, version_supported as claude_version_supported,
};
pub use codex::{
    CODEX_HOME_FIELD, CodexQueuePush, MECHANISM as CODEX_QUEUE, codex_error_line,
    codex_question_reply, queued_message_id,
};
pub use http::{HttpPort, HttpRequest, HttpResponse, UreqHttp, basic_auth_header, query_escape};
pub use opencode::{MECHANISM as OPENCODE_HTTP, OpenCodeHttpPush};
pub use opencode_v2::{MECHANISM as OPENCODE_V2_HTTP, OpenCodeV2Push};

fn release_version(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.trim().split('.');
    let triple = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(triple)
}

pub(crate) fn supports_codex_question_reply(version: &str) -> bool {
    release_version(version).is_some_and(|version| version >= (0, 177, 0))
}

/// What to deliver into a live session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushMessage {
    /// Prose the session's agent receives as a new prompt. `banner` additionally shows a
    /// short visible notice in the tool's UI when the mechanism has one.
    Prompt {
        text: String,
        banner: Option<String>,
    },
    /// A command the tool's own UI runs (for example an OpenCode TUI command such as
    /// `agent_cycle`). Only mechanisms that can run UI commands accept it.
    Command { command: String },
}

/// The outcome of a delivered message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushReceipt {
    /// The mechanism that delivered it (`opencode-http`, …).
    pub mechanism: &'static str,
    /// The tool-native session the message went to, when the mechanism addresses one.
    pub session_id: Option<String>,
    /// `false` when the tool accepted the request but cannot confirm it acted on it (the
    /// OpenCode TUI answers `true` to every command, including unknown ones).
    pub confirmed: bool,
}

/// Why a message could not be delivered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    /// The mechanism cannot deliver this kind of message.
    #[error("{0}")]
    Unsupported(String),
    /// The message itself is malformed (for example empty text).
    #[error("{0}")]
    Invalid(String),
    /// The local adapter could not start a child to deliver the message.
    #[error("session unreachable: {0}")]
    NotStarted(String),
    /// The session could not be reached (not listening, exited, network error).
    #[error("session unreachable: {0}")]
    Unreachable(String),
    /// The session answered with an error status.
    #[error("session rejected the message (HTTP {status}): {body}")]
    Rejected { status: u16, body: String },
    /// HS2-4R5MNJ: the adapter keeps the message and delivers it itself once the tool can
    /// take it (a Codex TUI still behind its first-run dialogs). Not delivered yet.
    #[error("held until the session is ready: {0}")]
    Held(String),
}

/// One live session's push adapter. An instance is bound to exactly one launched session;
/// the host keeps it alongside that session's terminal connection and drops it when the
/// terminal exits.
pub trait SessionPush: Send + Sync {
    /// The manifest mechanism this adapter implements.
    fn mechanism(&self) -> &'static str;
    /// The tool-native session id, once known.
    fn session_id(&self) -> Option<String>;
    /// The home used by the local Codex queue, when this adapter targets one.
    fn codex_queue_home(&self) -> Option<std::path::PathBuf> {
        None
    }
    /// Deliver one message. Blocking: callers on an async runtime use `spawn_blocking`.
    fn message(&self, message: &PushMessage) -> Result<PushReceipt, PushError>;
    /// HS2-4R5MNJ: the prompt this adapter already delivered on its own (a held prompt it
    /// pasted once the tool was ready), so the adapter that replaces it answers that same
    /// prompt as delivered instead of sending it twice.
    fn delivered_prompt(&self) -> Option<String> {
        None
    }
}

/// Everything an adapter needs to know about the session the host is launching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushLaunch {
    /// Loopback port allocated for the session (substituted for `{port}`).
    pub port: u16,
    /// Per-session random secret (exported through `password_env`).
    pub password: SecretString,
    /// The session's working directory (the terminal's cwd).
    pub directory: String,
    /// The model the launch selected (`provider/model` for OpenCode), if any.
    pub model: Option<String>,
    /// When the launch happened (Unix ms); a session created before it is not this one.
    pub launched_at_ms: u64,
}

/// Arguments and environment to add to an interactive launch for a push-capable session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchWiring {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Whether this host has an adapter for the manifest's mechanism.
pub fn is_supported(spec: &hotsheet_plugins::SessionPushSpec) -> bool {
    spec.mechanism == OPENCODE_HTTP || is_reported(spec)
}

/// Whether the mechanism's address is reported by the tool's `SessionStart` hook after
/// launch, rather than wired into the launch (no port, no password, no launch adapter).
pub fn is_reported(spec: &hotsheet_plugins::SessionPushSpec) -> bool {
    is_reported_mechanism(&spec.mechanism)
}

/// [`is_reported`] by mechanism name, for an already-built adapter.
pub fn is_reported_mechanism(mechanism: &str) -> bool {
    mechanism == CODEX_QUEUE || mechanism == CLAUDE_INBOX
}

/// Whether a reported mechanism runs the tool's own binary to deliver (`codex queue`), so the
/// host must resolve it. The Claude inbox writes to a socket and needs no program.
pub fn reported_needs_program(mechanism: &str) -> bool {
    mechanism == CODEX_QUEUE
}

/// A session address a tool's `SessionStart` hook reported (HS2-FKM97G): the tool-native
/// session id plus mechanism-specific fields (`codex_home` for `codex-queue`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportedSession {
    pub session_id: Option<String>,
    /// Plain address fields only: a credential never goes in this map (HS2-7AJ57B).
    pub fields: BTreeMap<String, String>,
    /// The session's messaging credential (Claude's `CLAUDE_CODE_MESSAGING_TOKEN`). A typed
    /// field, so `Debug` prints `<redacted>` and the policy scan can see it (HS2-7AJ57B).
    pub token: Option<SecretString>,
}

/// Build the adapter for a hook-reported session, or `None` when the mechanism is not a
/// reported one or the report lacks a usable address. `program` is the tool's resolved
/// binary (the plugin's `[launch] program`).
pub fn adapter_for_reported(
    spec: &hotsheet_plugins::SessionPushSpec,
    reported: &ReportedSession,
    program: &Path,
) -> Option<Arc<dyn SessionPush>> {
    if spec.mechanism == CODEX_QUEUE {
        let thread = reported.session_id.as_deref()?;
        let home = reported
            .fields
            .get(CODEX_HOME_FIELD)
            .filter(|home| !home.trim().is_empty())
            .map(PathBuf::from);
        return CodexQueuePush::new(program, thread, home)
            .map(|push| Arc::new(push) as Arc<dyn SessionPush>);
    }
    if spec.mechanism == CLAUDE_INBOX {
        return ClaudeInboxPush::from_reported(reported)
            .map(|push| Arc::new(push) as Arc<dyn SessionPush>);
    }
    None
}

/// The launch arguments/environment that make the session reachable, or `None` when the
/// mechanism is unknown to this host.
pub fn launch_wiring(
    spec: &hotsheet_plugins::SessionPushSpec,
    launch: &PushLaunch,
) -> Option<LaunchWiring> {
    if !is_supported(spec) || is_reported(spec) {
        return None;
    }
    let port = launch.port.to_string();
    let args = spec
        .port_args
        .iter()
        .map(|arg| arg.replace("{port}", &port))
        .collect();
    let env = spec
        .password_env
        .iter()
        .map(|name| (name.clone(), launch.password.expose().to_owned()))
        .collect();
    Some(LaunchWiring { args, env })
}

/// Build the adapter for a launched session, or `None` when the mechanism is unknown.
pub fn adapter_for(
    spec: &hotsheet_plugins::SessionPushSpec,
    launch: PushLaunch,
    http: Arc<dyn HttpPort>,
) -> Option<Arc<dyn SessionPush>> {
    if spec.mechanism == OPENCODE_HTTP {
        return Some(Arc::new(OpenCodeHttpPush::new(launch, http)));
    }
    None
}

/// A free loopback TCP port for a session's local API. The listener is released before the
/// tool binds it, so a racing process could take it; the tool then fails to bind and the
/// push reports the session unreachable instead of reaching the wrong process (every
/// request carries the per-session password).
pub fn allocate_loopback_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests;
