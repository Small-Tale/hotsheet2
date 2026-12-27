//! **Session push** (HS2-PEJ962, `docs/13` §13.12): deliver a message into a running
//! *interactive* AI session that a Hot Sheet terminal launched, so Hot Sheet can tell an
//! attached agent about a new note or answered feedback without a human typing it.
//!
//! Each tool reaches its live session differently, so the host keeps one small
//! [`SessionPush`] trait (tool-neutral, in `hotsheet_aitools::session_push`) and one adapter
//! per mechanism, selected by the plugin manifest's `[session_push] mechanism` through the
//! mechanisms [`crate::install`] registers with the host (HS2-1EWG1G), never by tool id
//! (`docs/05` §5.1). A tool without that section has no adapter and the host reports the
//! capability as unsupported (Antigravity's user-started TUI has no attach point at all).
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
//!
//! HS2-THVXSE: `opencode-http` runs a v2 program through the internal `opencode-v2-http`
//! supervisor (the host executable's `--opencode-v2-terminal` wrapper), `codex-queue` gives
//! a fresh TUI the one-shot `codex-pty-bootstrap` startup adapter ([`CodexStartupPush`]),
//! and the Codex and Claude `SessionStart` report fields are this crate's reporters.

mod claude;
mod codex;
mod codex_startup;
mod http;
mod mechanisms;
mod opencode;
mod opencode_v2;
mod opencode_v2_launch;
mod reporters;

use std::path::{Path, PathBuf};
use std::sync::Arc;

// HS2-1EWG1G: the tool-neutral contract lives in the host crate; these adapters implement it.
pub use hotsheet_aitools::session_push::{
    LaunchWiring, PushError, PushLaunch, PushMessage, PushReceipt, ReportedSession, SessionPush,
    allocate_loopback_port,
};
pub(crate) use mechanisms::register as register_mechanisms;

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
pub use codex_startup::{CodexStartupPush, MECHANISM as CODEX_STARTUP};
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
    Some(hotsheet_aitools::session_push::declared_wiring(
        spec, launch,
    ))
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

#[cfg(test)]
mod tests;
