//! How a v1 claim-backend command is run, without running one (HS2-4B8S1X).
//!
//! The host never starts a claim-backend plugin process itself (docs/38 §38.6, "one
//! supervisor"). A v1 command runs either in the first-party bridge `hs-claim-backend`
//! under the plugin supervisor, or, as the in-process fallback of HS2-EPAEFN, through the
//! [`CommandRunner`] the program installed with [`install_native_runner`]. The first-party
//! crate `hotsheet-claim-backends` owns the real runner (one process tree per run, killed
//! as a tree, HS2-CYDK9Z) and installs it from `hotsheet_claim_backends::install()`, which
//! every host binary calls at startup (pinned by `tests/host_boundary.rs`).
//!
//! A program that installed none still builds external backends; each in-process run then
//! fails to start, which reads like a missing command ("no answer", nothing ran).

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use crate::cancel::WaitCancel;

/// What a finished plugin process left behind.
#[derive(Debug, Clone)]
pub struct ProcessOutput {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// HS2-BR14FM: the plugin exited but something it started still held its output
    /// open after the drain grace; that process tree was ended.
    pub left_running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error("could not start '{program}': {message}")]
    Spawn { program: String, message: String },
    #[error("'{program}' did not finish within {seconds}s and was stopped")]
    Timeout { program: String, seconds: u64 },
    #[error("waiting for '{program}': {message}")]
    Wait { program: String, message: String },
    /// HS2-P234BH: the caller's cancel ended the run; the process was stopped.
    #[error("'{program}' was stopped because the wait was cancelled")]
    Cancelled { program: String },
}

/// Runs a v1 command once: the envelope on stdin, killed when it outlives `timeout`.
/// Injected so unit tests never start a process.
pub trait CommandRunner: Send + Sync {
    fn run(
        &self,
        program: &str,
        args: &[String],
        stdin: &[u8],
        timeout: Duration,
    ) -> Result<ProcessOutput, RunError>;

    /// HS2-P234BH: [`Self::run`] that `cancel` ends early with [`RunError::Cancelled`]. The
    /// default honours only a cancel made before the run starts.
    fn run_cancellable(
        &self,
        program: &str,
        args: &[String],
        stdin: &[u8],
        timeout: Duration,
        cancel: &WaitCancel,
    ) -> Result<ProcessOutput, RunError> {
        if cancel.is_cancelled() {
            return Err(RunError::Cancelled {
                program: program.to_owned(),
            });
        }
        self.run(program, args, stdin, timeout)
    }
}

fn installed() -> &'static OnceLock<Arc<dyn CommandRunner>> {
    static NATIVE: OnceLock<Arc<dyn CommandRunner>> = OnceLock::new();
    &NATIVE
}

/// HS2-4B8S1X: install the runner of this program's in-process v1 runs. The first one
/// installed stays; later calls change nothing, so `install()` is idempotent.
pub fn install_native_runner(runner: Arc<dyn CommandRunner>) {
    installed().get_or_init(|| runner);
}

/// The installed in-process runner, else one that starts nothing.
pub fn native_runner() -> Arc<dyn CommandRunner> {
    installed().get().map_or_else(
        || Arc::new(NotInstalled) as Arc<dyn CommandRunner>,
        Arc::clone,
    )
}

/// The runner of a program that installed none: every run fails to start.
#[derive(Debug, Clone, Copy)]
struct NotInstalled;

impl CommandRunner for NotInstalled {
    fn run(
        &self,
        program: &str,
        _args: &[String],
        _stdin: &[u8],
        _timeout: Duration,
    ) -> Result<ProcessOutput, RunError> {
        Err(RunError::Spawn {
            program: program.to_owned(),
            message: "this program has no in-process claim-backend runner; \
                      it runs v1 claim backends only through the packaged \
                      claim-backends bridge"
                .to_owned(),
        })
    }
}

/// The last `max` bytes of a process stream as lossy text, for error messages.
pub(crate) fn tail(bytes: &[u8], max: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.len() <= max {
        return text.to_owned();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-4B8S1X: without an installed runner nothing starts, and the failure is a spawn
    /// failure (no answer, nothing ran) naming the command.
    #[test]
    fn hs2_4b8s1x_an_uninstalled_runner_starts_nothing() {
        let error = NotInstalled
            .run("v1-plugin-command", &[], b"{}", Duration::from_secs(1))
            .unwrap_err();
        assert!(
            matches!(&error, RunError::Spawn { program, .. } if program == "v1-plugin-command"),
            "{error:?}"
        );
        let cancel = WaitCancel::new();
        cancel.cancel();
        assert!(matches!(
            NotInstalled.run_cancellable(
                "v1-plugin-command",
                &[],
                b"",
                Duration::from_secs(1),
                &cancel
            ),
            Err(RunError::Cancelled { .. })
        ));
        // Nothing in this crate installs one, so the host's own runner starts nothing.
        assert!(matches!(
            native_runner().run("v1-plugin-command", &[], b"{}", Duration::from_secs(1)),
            Err(RunError::Spawn { .. })
        ));
    }
}
