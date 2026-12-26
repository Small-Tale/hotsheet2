//! Injected adapters the drive reaches the outside world through — so every drive is
//! testable against a **fake**, never a real process (`docs/05` §5.10, the load-bearing
//! testability rule). The real implementations live in [`crate::system`]; tests inject
//! fakes.

use std::path::{Path, PathBuf};

/// How to launch one process. Content-agnostic — the drive fills it in from the turn's
/// prompt (`docs/13` §13.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Data piped to the child's stdin (e.g. the prompt), if the tool reads it there.
    pub stdin: Option<String>,
    pub env: Vec<(String, String)>,
    /// Keep a bounded tail of the child's stderr for [`SpawnedProcess::stderr_tail`],
    /// still passing every byte through to the host's stderr (HS2-86MK1Y). Set when the
    /// tool declares a structured failure line (`[drive] error_line`).
    pub stderr_tail: bool,
    /// Pipe the child's stdout to the drive ([`SpawnedProcess::take_stdout`]) instead of
    /// inheriting the host's (HS2-93YCV5). Set when the tool declares a structured stdout
    /// protocol (`[drive] output`).
    pub capture_stdout: bool,
}

/// A running child process the drive observes. Injected so a spawn drive can be tested
/// without launching anything real.
pub trait SpawnedProcess {
    /// Whether the process is still running (non-blocking).
    fn is_running(&mut self) -> bool;
    /// Block until it exits; return the exit code (`-1` if it was signalled/unknown).
    fn wait(&mut self) -> i32;
    /// Best-effort terminate (backs the `interrupt` capability).
    fn kill(&mut self);
    /// The kept tail of the child's stderr, after it exited, when the spec asked for one
    /// (HS2-86MK1Y). Lossy UTF-8. `None` when nothing was kept.
    fn stderr_tail(&mut self) -> Option<String> {
        None
    }
    /// The child's stdout, once, when the spec asked to capture it (HS2-93YCV5).
    fn take_stdout(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        None
    }
}

/// Spawns processes. The real impl uses `std::process`; tests inject a fake that records
/// the [`SpawnSpec`] and scripts the child's lifecycle.
pub trait ProcessSpawner {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Box<dyn SpawnedProcess>>;
}

/// A connected Agent Client Protocol session. The real stdio JSON-RPC client owns
/// initialize/session lifecycle; drives depend only on this injected turn boundary.
pub trait AcpClient {
    fn start_turn(
        &self,
        resume: Option<&str>,
        cwd: &Path,
        content: &str,
    ) -> Result<Box<dyn crate::drive::TurnHandle>, crate::drive::DriveError>;

    fn start_turn_with_options(
        &self,
        resume: Option<&str>,
        cwd: &Path,
        content: &str,
        _model: Option<&str>,
        _effort: Option<&str>,
    ) -> Result<Box<dyn crate::drive::TurnHandle>, crate::drive::DriveError> {
        self.start_turn(resume, cwd, content)
    }
}

// ---- codex app-server (persistent daemon) ----------------------------------------

/// A connection to a running **codex app-server** daemon (JSON-RPC over its control
/// socket; `codex 0.148 app-server daemon`). Injected so `hotsheet_ai_drive::AppServerDrive` is
/// testable without a live daemon. `open_thread` maps to `thread/start` (new) or
/// `thread/resume`; `start_turn` maps to `turn/start`.
pub trait AppServerClient {
    /// Start a new thread (`resume = None`) or resume an existing one; returns the
    /// thread id.
    fn open_thread(&self, resume: Option<&str>, cwd: &Path) -> Result<String, AppServerError>;
    /// Send one turn (`turn/start`) with the prompt; returns a handle to observe it.
    fn start_turn(
        &self,
        thread_id: &str,
        content: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Box<dyn AppServerTurn>, AppServerError>;
    /// The most recently opened thread id (for cross-turn resume, HS2-3C1XK3). `None`
    /// until a thread has been opened.
    fn session_id(&self) -> Option<String> {
        None
    }
}

/// A turn running on the app-server — observed via its `turn/started` → `turn/completed`
/// notifications.
pub trait AppServerTurn {
    /// Whether the turn is still in flight (no `turn/completed` yet).
    fn is_running(&mut self) -> bool;
    /// Block until `turn/completed`; return the outcome.
    fn wait(&mut self) -> AppServerOutcome;
    /// `turn/interrupt` the running turn.
    fn interrupt(&mut self);
    /// Pull the next native streamed event, when this app-server exposes one. A handle
    /// without streaming support returns `None` and the generic drive falls back to
    /// [`wait`](Self::wait).
    fn next_event(&mut self) -> Option<crate::drive::TurnEvent> {
        None
    }
    /// Token usage the turn reported on `turn/completed`, if any (`docs/14`, HS2-0WCRZY).
    /// Default `None` — a fake/non-reporting turn contributes no metrics.
    fn usage(&mut self) -> Option<crate::drive::Usage> {
        None
    }
}

/// How an app-server turn finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppServerOutcome {
    Completed,
    Interrupted,
    Failed(String),
    /// HS2-1V5KRJ: a failure the app-server typed as a usage or rate limit.
    Limited {
        message: String,
        /// The halt-path error type (`usage_limit_exceeded` or `rate_limit_exceeded`).
        error_type: String,
        limit: hotsheet_ticketing::sync_ai::ProviderLimit,
    },
}

impl AppServerOutcome {
    /// The drive's view of this outcome.
    pub fn done_reason(&self) -> crate::drive::DoneReason {
        use crate::drive::DoneReason;
        match self {
            Self::Completed => DoneReason::Completed,
            Self::Interrupted => DoneReason::Interrupted,
            Self::Failed(message) => DoneReason::failed(1, message.clone()),
            Self::Limited {
                message,
                error_type,
                limit,
            } => match DoneReason::failed(1, message.clone()) {
                DoneReason::Failed {
                    exit_code, message, ..
                } => DoneReason::Failed {
                    exit_code,
                    message,
                    error_type: Some(error_type.clone()),
                    provider_limit: Some(*limit),
                },
                other => other,
            },
        }
    }
}

/// An app-server connection/protocol failure.
#[derive(Debug, thiserror::Error)]
pub enum AppServerError {
    #[error("codex app-server unavailable: {0}")]
    Unavailable(String),
    #[error("codex app-server protocol error: {0}")]
    Protocol(String),
    #[error("codex app-server protocol error: timeout waiting for {0} response")]
    Timeout(String),
}

// ---- the JSON-RPC byte transport under the real client ---------------------------

/// A newline-delimited JSON-RPC **duplex** to a codex app-server. This is the lowest
/// seam: the real client (`hotsheet_ai_drive::codex`) speaks the `initialize`/`thread/*`/`turn/*`
/// protocol over it, while tests inject a **scripted daemon** so the entire protocol
/// engine is exercised with no live `codex` (`docs/05` §5.10). The real transport bridges
/// `codex app-server proxy` stdio to the running daemon's control socket.
///
/// It splits into a [`RpcWriter`] the client sends requests on and a [`RpcReader`] a
/// background thread drains for responses + notifications.
pub trait RpcTransport {
    fn split(self: Box<Self>) -> (Box<dyn RpcWriter>, Box<dyn RpcReader>);
    /// A handle that can signal the process behind this transport, when there is one
    /// (HS2-V0SWSM). Taken before [`split`](Self::split); the default — a loopback or
    /// socket transport with no owned process — returns `None`, so the caller cannot stop it.
    fn process_signals(&self) -> Option<Box<dyn ProcessSignals>> {
        None
    }
}

/// Signal a transport's backing process so a stopped or timed-out turn cannot keep working
/// unobserved (HS2-V0SWSM). The real impl wraps the spawned `Child`; tests inject a fake
/// that can ignore the polite request. Escalation lives in [`crate::procio::stop_process`].
pub trait ProcessSignals: Send {
    /// Ask the process to stop (SIGTERM on Unix).
    fn terminate(&mut self);
    /// Force it to stop (SIGKILL on Unix) and reap it. Returns whether descendant
    /// cleanup was confirmed; `false` means the root was stopped but tools may remain.
    fn kill(&mut self) -> bool;
    /// Whether it has exited (non-blocking; reaps an exited child).
    fn has_exited(&mut self) -> bool;
}

/// The write half of an [`RpcTransport`] — sends one JSON message at a time.
pub trait RpcWriter: Send {
    /// Send one JSON-RPC message. The transport frames it (appends the newline).
    fn send(&mut self, msg: &str) -> std::io::Result<()>;
    /// Close the outbound half when a short-lived client is finished. Stream transports
    /// use this to deliver EOF and let their backing process exit.
    fn close(&mut self) {}
}

/// The read half of an [`RpcTransport`] — yields one JSON message at a time.
pub trait RpcReader: Send {
    /// Block for the next message; `Ok(None)` means the peer closed the connection.
    fn recv(&mut self) -> std::io::Result<Option<String>>;
}
