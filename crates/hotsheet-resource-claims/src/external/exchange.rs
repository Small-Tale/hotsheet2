//! HS2-DRMG92: how one claim operation reaches an external backend. [`ExternalBackend`]
//! keeps every host-side rule (token minting, validation, withdrawal, the provisional
//! fallback, the approval re-check); an [`Exchange`] only carries one operation there and
//! brings back the answer, or says none was read.
//!
//! [`OneShot`] is the v1 protocol of `docs/36` §36.16: one process per operation, the
//! envelope on stdin, the last JSON line of stdout. The first-party bridge
//! (`hs-claim-backend`) runs the same [`one_shot`] code for the host when the operation
//! goes through the plugin protocol instead (`super::supervised`).
//!
//! HS2-4B8S1X: this module encodes the envelope and reads the answer; it starts no
//! process. The [`CommandRunner`] does, and the host's in-process one is the runner the
//! program installed (`super::command::native_runner`).
//!
//! [`ExternalBackend`]: super::ExternalBackend

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::command::{CommandRunner, RunError, tail};
use crate::cancel::WaitCancel;

/// The envelope protocol version Hot Sheet writes.
pub const PROTOCOL_VERSION: u32 = 1;
const MAX_ERROR_MESSAGE: usize = 500;

/// An answer the backend gave: `ok` with a result, or its own failure.
#[derive(Debug, Deserialize)]
pub(crate) struct Reply {
    pub(crate) ok: bool,
    #[serde(default)]
    pub(crate) result: Value,
    #[serde(default)]
    pub(crate) error: Option<WireError>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireError {
    pub(crate) code: String,
    #[serde(default)]
    pub(crate) message: String,
    #[serde(default)]
    pub(crate) holder: Option<WireClaim>,
}

/// A claim as a plugin reports it, before Hot Sheet validates it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct WireClaim {
    pub(crate) claim_id: String,
    pub(crate) fencing_token: u64,
    pub(crate) acquired_at_ms: u64,
    pub(crate) expires_at_ms: u64,
    #[serde(default)]
    pub(crate) metadata: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WireListed {
    pub(crate) resource: String,
    #[serde(flatten)]
    pub(crate) claim: WireClaim,
}

/// No answer was read, so the backend may or may not have acted (HS2-Q9HWQC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoAnswer {
    /// The run failed, timed out, crashed, printed no result, or lied about success.
    Unreachable(String),
    /// The caller's [`WaitCancel`] stopped the run (HS2-P234BH).
    Interrupted,
}

/// Which configuration an operation is for.
pub(crate) struct Context<'a> {
    pub(crate) backend: &'a str,
    pub(crate) configuration: &'a str,
    /// Resolved settings, secrets included.
    pub(crate) settings: &'a Value,
}

/// One claim operation: the v1 `op` name and its `request` object (`docs/36` §36.16).
pub(crate) struct Operation<'a> {
    pub(crate) op: &'a str,
    pub(crate) request: Value,
    /// How long the run may take; a `wait` adds its own timeout to the operation's.
    pub(crate) timeout: Duration,
    pub(crate) cancel: Option<&'a WaitCancel>,
}

/// Carries one operation to a backend.
pub(crate) trait Exchange: Send + Sync {
    fn exchange(&self, context: &Context<'_>, operation: Operation<'_>) -> Result<Reply, NoAnswer>;
}

/// Control characters removed, bounded: plugin text is shown to users.
pub(crate) fn clean(message: &str) -> String {
    let text: String = message.chars().filter(|c| !c.is_control()).collect();
    text.chars().take(MAX_ERROR_MESSAGE).collect()
}

/// One v1 run of `program`: the envelope on stdin, the last JSON result line of stdout.
/// `left_running` is told when the plugin exited but left a process holding its output
/// (HS2-BR14FM); that process was already stopped and the answer is still used.
pub(crate) fn one_shot(
    runner: &dyn CommandRunner,
    program: &str,
    args: &[String],
    context: &Context<'_>,
    operation: Operation<'_>,
    left_running: &dyn Fn(),
) -> Result<Reply, NoAnswer> {
    let input = json!({
        "protocol": PROTOCOL_VERSION,
        "backend": context.backend,
        "configuration": { "id": context.configuration },
        "op": operation.op,
        "settings": context.settings,
        "request": operation.request,
    })
    .to_string();
    let output = match operation.cancel {
        None => runner.run(program, args, input.as_bytes(), operation.timeout),
        Some(cancel) => {
            runner.run_cancellable(program, args, input.as_bytes(), operation.timeout, cancel)
        }
    }
    .map_err(|e| match e {
        RunError::Cancelled { .. } => NoAnswer::Interrupted,
        e => NoAnswer::Unreachable(format!("plugin '{}': {e}", context.backend)),
    })?;
    if output.left_running {
        left_running();
    }
    let reply: Option<Reply> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line.trim()).ok());
    let exit = || output.code.map_or("a signal".into(), |c| c.to_string());
    let Some(reply) = reply else {
        return Err(NoAnswer::Unreachable(format!(
            "plugin '{}' exited with {} without a result: {}",
            context.backend,
            exit(),
            clean(&tail(&output.stderr, 300))
        )));
    };
    if reply.ok && !output.success {
        return Err(NoAnswer::Unreachable(format!(
            "plugin '{}' reported success but exited with {}",
            context.backend,
            exit()
        )));
    }
    Ok(reply)
}

/// The v1 protocol run in this process.
pub(crate) struct OneShot {
    pub(crate) runner: Arc<dyn CommandRunner>,
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
}

impl Exchange for OneShot {
    fn exchange(&self, context: &Context<'_>, operation: Operation<'_>) -> Result<Reply, NoAnswer> {
        let op = operation.op.to_owned();
        one_shot(
            self.runner.as_ref(),
            &self.program,
            &self.args,
            context,
            operation,
            &|| warn_left_running(context, &op),
        )
    }
}

/// HS2-BR14FM: identifiers only, never settings, request or output.
pub(crate) fn warn_left_running(context: &Context<'_>, op: &str) {
    tracing::warn!(
        plugin = %context.backend,
        configuration = %context.configuration,
        op,
        "claim plugin exited but left a process running that held its output; \
         that process was stopped"
    );
}
