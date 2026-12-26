//! The session-push mechanisms this crate registers with the host's tool-neutral registry
//! (`hotsheet_aitools::session_push`, HS2-1EWG1G). Each one builds this crate's adapters,
//! so a host binary that links the crate keeps HS2-FDNC72's native in-process path while
//! its own source names no tool.

use std::path::Path;
use std::sync::Arc;

use hotsheet_aitools::session_push::{
    PushLaunch, PushMechanism, ReportedSession, SessionPush, register as register_mechanism,
};

use super::{
    CLAUDE_INBOX, CODEX_QUEUE, ClaudeInboxPush, OPENCODE_HTTP, OPENCODE_V2_HTTP, OpenCodeHttpPush,
    OpenCodeV2Push, UreqHttp,
};

/// Register every mechanism below. Idempotent.
pub(crate) fn register() {
    register_mechanism(&OpenCodeHttp);
    register_mechanism(&OpenCodeV2Http);
    register_mechanism(&CodexQueue);
    register_mechanism(&ClaudeInbox);
}

/// The OpenCode TUI's own HTTP server, wired into the launch.
struct OpenCodeHttp;

impl PushMechanism for OpenCodeHttp {
    fn name(&self) -> &'static str {
        OPENCODE_HTTP
    }

    fn learns_session_id(&self) -> bool {
        true
    }

    fn launch_adapter(&self, launch: PushLaunch) -> Option<Arc<dyn SessionPush>> {
        Some(Arc::new(OpenCodeHttpPush::new(
            launch,
            Arc::new(UreqHttp::default()),
        )))
    }

    fn restored_adapter(
        &self,
        launch: PushLaunch,
        session_id: Option<String>,
    ) -> Option<Arc<dyn SessionPush>> {
        Some(Arc::new(OpenCodeHttpPush::restored(
            launch,
            session_id,
            Arc::new(UreqHttp::default()),
        )))
    }
}

/// OpenCode v2's private server, which the host's launch wrapper selects itself; a manifest
/// never declares it.
struct OpenCodeV2Http;

impl PushMechanism for OpenCodeV2Http {
    fn name(&self) -> &'static str {
        OPENCODE_V2_HTTP
    }

    fn declarable(&self) -> bool {
        false
    }

    fn restored_adapter(
        &self,
        launch: PushLaunch,
        session_id: Option<String>,
    ) -> Option<Arc<dyn SessionPush>> {
        let session_id = session_id?;
        Some(Arc::new(OpenCodeV2Push::new(
            launch.port,
            launch.password.expose(),
            session_id,
            Arc::new(UreqHttp::default()),
        )))
    }
}

/// `codex queue --thread <id>`, addressed by the `SessionStart` hook's report.
struct CodexQueue;

impl PushMechanism for CodexQueue {
    fn name(&self) -> &'static str {
        CODEX_QUEUE
    }

    fn reported(&self) -> bool {
        true
    }

    fn needs_program(&self) -> bool {
        true
    }

    fn reported_adapter(
        &self,
        reported: &ReportedSession,
        program: &Path,
    ) -> Option<Arc<dyn SessionPush>> {
        let spec = hotsheet_plugins::SessionPushSpec {
            mechanism: CODEX_QUEUE.into(),
            port_args: Vec::new(),
            password_env: None,
        };
        super::adapter_for_reported(&spec, reported, program)
    }
}

/// The Claude session's inbox socket, addressed by the `SessionStart` hook's report.
struct ClaudeInbox;

impl PushMechanism for ClaudeInbox {
    fn name(&self) -> &'static str {
        CLAUDE_INBOX
    }

    fn reported(&self) -> bool {
        true
    }

    fn reported_adapter(
        &self,
        reported: &ReportedSession,
        _program: &Path,
    ) -> Option<Arc<dyn SessionPush>> {
        ClaudeInboxPush::from_reported(reported).map(|push| Arc::new(push) as Arc<dyn SessionPush>)
    }
}
