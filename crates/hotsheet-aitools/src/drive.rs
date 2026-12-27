//! The **drive** interface — how the host tells a running AI tool to do something and
//! observes it (`docs/13`). One interface with optional capabilities each tool conforms
//! to as applicable; the caller **never branches on the tool id** (`docs/05` §5.1).
//!
//! `run` is the only required method. Optional capabilities are probed by presence
//! (`drive.supports_interrupt()`, a `TurnHandle` that acts), never a bool flag that can
//! drift from reality.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::ports::{AcpClient, AppServerClient, ProcessSpawner};

/// The transport a tool speaks — a **declarative data tag** (identity, not behavior),
/// so a client and the server agree without a mirror (`docs/13` §13.3). It routes `run`
/// to the right drive; it does not carry behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// A long-lived session driven by injecting each turn as a user message into a running
    /// stream process (the `claude-channel` transport; renamed for its shape, HS2-HSPDJM).
    Channel,
    /// A one-shot process per turn (Codex `exec`, Antigravity `--print`).
    Spawn,
    /// A long-lived backing daemon driven over JSON-RPC (Codex app-server).
    AppServer,
    /// The Agent Client Protocol (OpenCode, Goose).
    Acp,
    /// An interactive session running in a hosted PTY (a tool launched in a terminal,
    /// HS2-4M67VN) — busy is fed from the terminal's OSC-133 / spinner inference.
    Pty,
}

/// A drive's declarative identity.
#[derive(Debug, Clone)]
pub struct DriveInfo {
    pub transport: Transport,
}

/// Which live connection a `run` targets when several exist (the main channel vs. a
/// git-worktree worker's). `None` selects the default/only one.
#[derive(Debug, Clone, Default)]
pub struct Target(pub Option<String>);

/// Host-provided context a drive needs for one `run`. v1 carries the working directory
/// and the injected process spawner; the permission sink and connection registry are
/// added here as those land (`docs/13` §13.3).
pub struct DriveCtx<'a> {
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Spawn drives launch through this. (Always provide one; app-server drives ignore it.)
    pub spawner: &'a dyn ProcessSpawner,
    /// Extra environment for a spawn-transport launch (e.g. the HS2-103 safety `PATH`
    /// shim, or `--env` pairs the caller passed). The stream transports get their env at
    /// spawn time instead, so they ignore this (`docs/13` §13.0, HS2-0TWTZ4).
    pub env: Vec<(String, String)>,
    /// Present for the app-server (persistent daemon) drive; other transports ignore it.
    pub app_server: Option<&'a dyn AppServerClient>,
    /// Present for the channel drive (a turn on a running stream session); other
    /// transports ignore it.
    pub channel: Option<&'a dyn ChannelClient>,
    /// Present for an ACP subprocess/session (OpenCode); other transports ignore it.
    pub acp: Option<&'a dyn AcpClient>,
}

/// Why a turn finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoneReason {
    Completed,
    Failed {
        exit_code: i32,
        message: Option<String>,
        /// A typed limit the tool reported for this failure (HS2-86MK1Y), one of the
        /// error types `stuck_causes::is_usage_limit` accepts; `None` for any other failure.
        error_type: Option<String>,
        /// Safe structured context for diagnostics (HS2-TB7WHR).
        provider_limit: Option<hotsheet_ticketing::sync_ai::ProviderLimit>,
    },
    Interrupted,
}

impl DoneReason {
    pub fn failed(exit_code: i32, message: impl Into<String>) -> Self {
        let message = message.into();
        Self::Failed {
            exit_code,
            message: (!message.trim().is_empty()).then(|| message.trim().to_owned()),
            error_type: None,
            provider_limit: None,
        }
    }

    /// How a background session ended, as a sync repair ask records it (HS2-QR1K8R,
    /// HS2-SPVT6W): `Ok` when the turn completed, otherwise the reason it did not.
    pub fn session_result(&self) -> Result<(), String> {
        match self {
            Self::Completed => Ok(()),
            Self::Interrupted => Err("the session was interrupted".to_string()),
            Self::Failed {
                exit_code, message, ..
            } => Err(message
                .clone()
                .unwrap_or_else(|| format!("the tool exited with status {exit_code}"))),
        }
    }

    /// The stable client fallback also marks failures with no provider diagnostic as halted.
    pub fn failure_message(&self) -> Option<String> {
        match self {
            Self::Failed { message, .. } => Some(
                message
                    .as_deref()
                    .map(str::trim)
                    .filter(|message| !message.is_empty())
                    .unwrap_or("The tool turn failed.")
                    .to_owned(),
            ),
            _ => None,
        }
    }
}

/// A tool wants approval mid-turn (the channel/ACP shapes surface these; `docs/13` §13.4,
/// wired to the permission bridge in §5.7 later). Minimal for now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermReq {
    /// The tool/action asking (e.g. `"Bash"`, `"Edit"`).
    pub tool: String,
    /// A short human-facing description of what it wants to do.
    pub summary: String,
}

/// One event from a streaming turn (the async view of a running turn). A drive that can
/// stream yields these in order, ending with exactly one [`TurnEvent::Done`]; a drive that
/// can't returns `None` from [`TurnHandle::next_event`] and the caller uses
/// [`TurnHandle::wait`] instead.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnEvent {
    /// Assistant output text produced during the turn.
    Output(String),
    /// A permission request the host must answer. Live hosts can route it through the shared
    /// permission bridge; transports without that integration may treat it as informational.
    PermissionAsked(PermReq),
    /// Token usage the turn reported (`docs/14`, HS2-0WCRZY) — emitted just before `Done`
    /// when the tool exposes it, so the host can record a `UsageEvent`.
    Usage(Usage),
    /// A tool-native, narratable activity payload. The transport captures the exact
    /// protocol object and identifies its declared plugin activity source; the host maps
    /// it into the shared activity vocabulary and supplies project/ticket attribution.
    NativeActivity {
        source: String,
        payload: serde_json::Value,
    },
    /// The turn finished; terminal.
    Done(DoneReason),
}

/// Thread-safe external control for a running turn. The owning pump consumes the request
/// and invokes the concrete handle, so protocol/process handles never cross threads.
///
/// A drive whose turn blocks between events (the Claude channel) registers a wake callback
/// with [`on_interrupt`](Self::on_interrupt) so a Stop request reaches the owner thread
/// immediately instead of after the next streamed event (HS2-V0SWSM). Callbacks only wake;
/// the owning thread still does the work.
#[derive(Clone, Default)]
pub struct TurnControl(Arc<ControlState>);

#[derive(Default)]
struct ControlState {
    requested: AtomicBool,
    wakers: std::sync::Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
}

impl TurnControl {
    pub fn request_interrupt(&self) {
        self.0.requested.store(true, Ordering::SeqCst);
        let wakers = hotsheet_sync::LockExt::lock_or_recover(&self.0.wakers);
        for wake in wakers.iter() {
            wake();
        }
    }

    pub fn interrupt_requested(&self) -> bool {
        self.0.requested.load(Ordering::SeqCst)
    }

    /// Run `wake` whenever an interrupt is requested — immediately when one already was.
    /// It must be cheap and non-blocking (it runs on the requesting thread).
    pub fn on_interrupt(&self, wake: impl Fn() + Send + Sync + 'static) {
        let mut wakers = hotsheet_sync::LockExt::lock_or_recover(&self.0.wakers);
        if self.interrupt_requested() {
            wake();
        }
        wakers.push(Box::new(wake));
    }
}

/// A handle to observe one running turn, **uniform across transports** (`docs/13`
/// §13.4). Exposes busy + a terminal wait + interrupt, with an optional streaming
/// `TurnEvent` view for persistent-channel drives.
pub trait TurnHandle {
    /// Whether the turn is still working (derived from the transport's native signal).
    fn is_busy(&mut self) -> bool;
    /// Block until the turn finishes; returns why.
    fn wait(&mut self) -> DoneReason;
    /// Interrupt this turn if the drive supports it; returns whether it acted.
    fn interrupt(&mut self) -> bool {
        false
    }
    /// Pull the next streaming [`TurnEvent`], blocking until one is available. A streaming
    /// drive yields events in order ending with one [`TurnEvent::Done`], then `None`. The
    /// default is a non-streaming drive: it returns `None` and the caller falls back to
    /// [`wait`](Self::wait). Absence is the signal — no bool flag to drift.
    fn next_event(&mut self) -> Option<TurnEvent> {
        None
    }
    /// Token usage the turn reported, if the transport exposes it (`docs/14`, HS2-0WCRZY).
    /// Default `None`; the app-server (codex) handle overrides it.
    fn usage(&mut self) -> Option<Usage> {
        None
    }
    /// The tool session this turn ran in, when the turn itself reports one (HS2-93YCV5: a
    /// spawn tool's stdout names its conversation). Default `None`: the session, if any,
    /// comes from the connected channel or app-server instead.
    fn session_id(&self) -> Option<String> {
        None
    }
    /// Let `control`'s Stop reach this turn while it blocks in
    /// [`next_event`](Self::next_event) (HS2-93YCV5). Default: nothing to wake, because
    /// the drive's events never block on a quiet tool or it wakes itself.
    fn wake_on_interrupt(&mut self, _control: &TurnControl) {}
}

/// Token usage observed for one turn, mapped from a tool's native telemetry (`docs/14`,
/// HS2-8PSAFE). The host turns this + the active ticket into a `UsageEvent` it records.
///
/// `tokens_in` is the **total** input the model processed, including any cached-prompt
/// tokens (cache-read + cache-creation) the tool reports separately — they're summed in so
/// the count is complete; `cache_read_in` keeps the cache-read subset (HS2-ZBP3G1, docs/14).
/// `cost_usd` carries a tool-reported cost when the tool provides one (e.g. Claude Code's
/// `total_cost_usd`); otherwise `None`, and the metrics layer prices it from the table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    /// The model that ran, when the tool reports it.
    pub model: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// The prompt-cache reads included in `tokens_in`, when the tool reports them
    /// (HS2-ZBP3G1). The live tokens-per-minute rate excludes them.
    pub cache_read_in: u64,
    /// A tool-reported cost in USD, when available (HS2-CQ6B96). `None` → priced from the table.
    pub cost_usd: Option<f64>,
    /// The session's conversation context after this turn, when the tool reports it
    /// (HS2-6ZBZ9V). Session-scoped: never added to account or metrics totals.
    pub context: Option<ConversationContext>,
}

/// A driven session's latest conversation context reading (HS2-6ZBZ9V). Codex reports the
/// current context in `last.totalTokens`, the model's window in `modelContextWindow`, and the
/// session's usage in `total`. Absent counters stay `None`: nothing is derived from a guess.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversationContext {
    pub used_tokens: Option<u64>,
    pub context_window_tokens: Option<u64>,
    pub total_input_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
}

/// A failed `run`.
#[derive(Debug, thiserror::Error)]
pub enum DriveError {
    #[error("spawning '{program}': {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    /// A channel/ACP drive with no live session to hit (`docs/13` §13.8).
    #[error("{0}")]
    NotConnected(String),
    /// The app-server (persistent daemon) transport failed.
    #[error("app-server: {0}")]
    AppServer(String),
    /// A connected protocol peer returned an invalid response or timed out.
    #[error("protocol: {0}")]
    Protocol(String),
}

/// A live, persistent session driven by the channel transport: a turn is one user message
/// injected into the running stream process (`docs/13` §13.6, the interface's acceptance
/// shape). Injected into [`DriveCtx`] so a plugin crate's channel drive is testable
/// against a scripted tool, never a real process (HS2-HSPDJM names it for the shape).
pub trait ChannelClient {
    /// The running session id (from the `system/init` event), for `Target`/resume; `None`
    /// until it's been observed.
    fn session_id(&self) -> Option<String>;
    /// The session's cumulative cost so far (Claude's `result.total_cost_usd`), so the host
    /// can pass it back as the baseline when it resumes the session (HS2-4JPDJA).
    fn session_cost_usd(&self) -> Option<f64> {
        None
    }
    /// Inject one user message; returns a streaming [`TurnHandle`] for that turn.
    fn start_turn(&self, content: &str) -> Result<Box<dyn TurnHandle>, DriveError>;
}

/// Steer a running (or one-shot) AI tool. `run` is the only required method.
pub trait Drive {
    /// Declarative identity (the transport tag).
    fn info(&self) -> DriveInfo;

    /// Send one prompt/turn to `target`, returning a handle the host observes. May
    /// start a process (spawn shapes) or POST to a running session (channel shapes).
    fn run(
        &self,
        target: &Target,
        content: &str,
        ctx: &DriveCtx,
    ) -> Result<Box<dyn TurnHandle>, DriveError>;

    /// Whether a running turn can be interrupted (via its `TurnHandle`). Absence is the
    /// signal — a tool that can't declares `false` and nothing calls it.
    fn supports_interrupt(&self) -> bool {
        false
    }

    /// The long-lived [`BackingService`] this drive depends on, if any. A generic caller
    /// warms/health-checks it **without importing the tool's daemon module** (closes the
    /// `docs/13` §13.5 leak by construction). Spawn/channel shapes own their process per
    /// turn and return the `None` default; the app-server shape returns its daemon.
    fn service(&self) -> Option<&dyn BackingService> {
        None
    }

    /// A runtime model catalog, when this transport can query one. Presence of this
    /// object is the capability signal; callers never infer support from the tool id.
    fn model_catalog(&self) -> Option<&dyn crate::model_catalog::RuntimeModelCatalogSource> {
        None
    }
}

/// A persistent process a drive connects to across turns (e.g. the Codex `app-server`
/// daemon), rather than spawning per turn. Exposed through [`Drive::service`] so a
/// tool-id-free caller can prestart/health-check it without depending on a concrete
/// tool's daemon module (`docs/13` §13.5). Live-only: the fakes used in tests return a
/// no-op service or `None`.
pub trait BackingService {
    /// Stable identity for logs/metrics (e.g. `"codex-app-server"`).
    fn name(&self) -> &str;

    /// Idempotently start the service if it is not already running, so the next
    /// connection succeeds. Cheap to call repeatedly — HS1's `daemon start` semantics.
    fn prestart(&self) -> std::io::Result<()>;
}
