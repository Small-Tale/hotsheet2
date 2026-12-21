//! The **detached terminal broker** (`docs/05` §5.4, HS2-8HHFHN) — a separate process that
//! owns the PTYs so **terminals survive a server restart**. The server (or CLI) talks to it
//! over a per-project **Unix-domain socket** with a line-delimited JSON request/response
//! protocol; because the broker is its own process, restarting the server just reconnects to
//! the still-running broker and its live terminals.
//!
//! This module is the protocol + the [`serve_broker`] loop (host a [`TerminalManager`] over a
//! socket) + the [`BrokerClient`] the server uses. Wiring the server's `/terminals` routes to
//! route through a client (spawn/discover/reconnect) is layered on top.

use std::path::Path;
#[cfg(unix)]
use std::sync::Mutex;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(unix)]
use std::sync::{Arc, Weak};
use std::time::Duration;

use hotsheet_sync::secret::SecretString;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};

#[cfg(unix)]
pub use crate::broker_socket::SocketCleanup;
#[cfg(not(unix))]
pub struct SocketCleanup;
#[cfg(unix)]
use crate::manager::TerminalManager;
use crate::native_profile::NativeProfileLaunch;
#[cfg(unix)]
use crate::sizing::{SizeClaimOwner, ViewportClaim};
#[cfg(unix)]
use crate::terminal::TermSpec;
use crate::terminal::TerminalKind;
#[cfg(unix)]
use crate::viewer_output::{VIEWER_QUEUE_FRAMES, ViewerFrame, pump_viewer_output};
use crate::wire_bytes::{BytesEncoding, WireBytes};

/// Detached brokers exit after this long with no terminals and no connected clients.
pub const DEFAULT_IDLE_GRACE: Duration = Duration::from_secs(5 * 60);

/// The machine home under which the broker journals the child processes it starts.
pub const PROCESS_JOURNAL_HOME_ENV: &str = "HOTSHEET_PROCESS_JOURNAL_HOME";
pub const STARTUP_STDERR_ENV: &str = "HOTSHEET_BROKER_CAPTURE_STARTUP_STDERR";

/// Pure resolution of [`PROCESS_JOURNAL_HOME_ENV`]: a blank value counts as unset, so the
/// broker never journals into a relative `""` home in its working directory (HS2-15ZN8E).
pub fn resolve_process_journal_home(
    value: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    hotsheet_sync::env_path::non_blank(value)
}

/// A real millis clock for the broker process (the size arbiter is deterministic given it).
/// Distinct from the terminal's injected test clock — the broker runs as its own process.
#[cfg(unix)]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A request the server/CLI sends the broker (one JSON line).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Protocol-level liveness check (stronger than merely accepting a socket connection).
    Ping,
    /// The broker's macOS bootstrap namespace state, answered with [`Response::Health`]
    /// (HS2-CY01TZ). Brokers that predate it answer `Err { "bad request: …" }`.
    Health,
    /// Which build this broker runs and how many terminals it hosts, answered with
    /// [`Response::Identity`] (HS2-H0WFJG). Brokers that predate it answer
    /// `Err { "bad request: …" }`, which callers treat as an unknown build.
    Identity,
    /// Exit now, but only when the broker hosts no terminals and the requester is its only
    /// client (HS2-H0WFJG): answered with [`Response::Retired`] or [`Response::Busy`]. A server
    /// running another build uses it to replace an idle broker from its own build. It never
    /// ends a terminal; a broker with terminals keeps running until its ordinary idle exit.
    RetireIfIdle,
    /// Open (or reattach to) a terminal `id` running `command`.
    Open {
        id: String,
        #[serde(default)]
        kind: TerminalKind,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        env: Vec<(String, String)>,
        /// The replay buffer for a newly spawned terminal, in bytes (HS2-Y5DYC0). Older servers omit
        /// it and get [`SCROLLBACK_BYTES`](crate::SCROLLBACK_BYTES); a reattach keeps the size the
        /// terminal was spawned with.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replay_bytes: Option<u64>,
        /// Machine-local session-push state retained for the lifetime of this PTY.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        push: Option<Box<BrokerPushState>>,
    },
    /// Retrieve push state on server reattachment. Never used on the client HTTP wire.
    PushInfo { id: String },
    /// Remember the resolved tool session after a successful message.
    SetPushSession { id: String, session_id: String },
    /// List all hosted terminals.
    List,
    /// The terminal's state + scrollback snapshot. `bytes` asks for the scrollback's encoding
    /// (HS2-9R751Y); brokers that predate it ignore the field and answer with an array.
    Read {
        id: String,
        #[serde(default, skip_serializing_if = "BytesEncoding::is_array")]
        bytes: BytesEncoding,
    },
    /// The terminal's state alone, answered with [`Response::Terminal`] (HS2-7RRAA8). Status
    /// pollers use it: a `read` carries the whole 256 KiB scrollback as a JSON number array, and
    /// two of those a second per terminal kept the broker and server busy while idle. Brokers
    /// that predate it answer `Err { "bad request: …" }`, which callers treat as "use `list`".
    Info { id: String },
    /// Resize replay retention for every running PTY in this broker. Older brokers reject this
    /// unknown op without losing their terminals, so a newer server may safely fall back.
    ResizeReplay { bytes: u64 },
    /// Write input bytes to the terminal's PTY. Input is small keystroke data, so it stays a
    /// number array that every broker parses.
    Input { id: String, data: Vec<u8> },
    /// Kill + forget the terminal.
    Kill { id: String },
    /// Clear the terminal for every viewer (HS2-HA0Z3A): the replay keeps only the cursor's line
    /// and every attached stream receives a replacement [`StreamOut::Scrollback`]. Answered with
    /// [`Response::Ok`] or [`Response::NotFound`]. Brokers that predate it answer
    /// `Err { "bad request: …" }`, which callers report as unsupported; the terminal is unchanged.
    ClearReplay { id: String },
    /// **Switch this connection into streaming mode** for terminal `id` (HS2-ERT00F item 4):
    /// the broker replays the scrollback then streams live output + size decisions as
    /// [`StreamOut`] frames, and reads [`StreamIn`] frames (input + size claims) until the
    /// connection closes. No further request/response ops happen on this connection.
    /// `bytes` asks for the streamed payloads' encoding (HS2-9R751Y); brokers that predate it
    /// ignore the field and stream arrays.
    Attach {
        id: String,
        #[serde(default, skip_serializing_if = "BytesEncoding::is_array")]
        bytes: BytesEncoding,
    },
}

/// A frame the broker streams to an attached client (one JSON line each), after an
/// [`Request::Attach`]. The stream ends when the connection closes: once, after the last
/// output, when the terminal's output ends (its child exited and the PTY drained, or `kill`
/// removed it; HS2-QWT94V), or when the viewer went away. Attaching to an exited terminal still
/// replays it and reports its size, then ends.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum StreamOut {
    /// The initial scrollback replay (and a re-sync snapshot after a lag). `stream` and
    /// `end_offset` give the output-stream position just past its last byte (HS2-K93QHA);
    /// brokers that predate them omit both, and servers that predate them ignore both.
    Scrollback {
        data: WireBytes,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_offset: Option<u64>,
    },
    /// A live PTY output chunk as it arrives.
    Output { data: WireBytes },
    /// The size arbiter's applied PTY size: sent once right after the initial replay
    /// (HS2-7Y1BQ2) and again whenever it changes.
    Size {
        cols: u16,
        rows: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        driven_by: Option<String>,
        /// The one viewer that answers the program's terminal queries (HS2-0GZZHV); brokers
        /// that predate it omit it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answered_by: Option<String>,
    },
    /// No terminal with that id (attach failed).
    NotFound,
    /// The attach failed.
    Err { message: String },
}

/// A frame an attached client streams to the broker (one JSON line each).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum StreamIn {
    /// Raw bytes to write to the PTY (keystrokes / a command). A client sends base64 only
    /// after the broker streamed base64 on this connection (see [`BrokerStream::send_input`]).
    Input { data: WireBytes },
    /// This viewport's leased size claim (fed to the arbiter, HS2-BD7Q74).
    Resize {
        viewer_id: String,
        cols: u16,
        rows: u16,
        #[serde(default)]
        focus: bool,
        #[serde(default = "stream_default_true")]
        visible: bool,
        /// This claim was driven by a genuine user interaction rather than a heartbeat; only
        /// interacting claims advance the size-arbiter recency (HS2-3ZBQDG).
        #[serde(default)]
        interacting: bool,
        /// This viewport's emulator can answer the program's terminal queries (HS2-0GZZHV);
        /// clients that predate it are assumed to.
        #[serde(default = "stream_default_true")]
        answers_queries: bool,
    },
}

fn stream_default_true() -> bool {
    true
}

/// The broker's reply (one JSON line).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Response {
    /// Reply to [`Request::Ping`].
    Pong,
    /// Reply to [`Request::Health`].
    Health {
        bootstrap: crate::bootstrap::BootstrapHealth,
    },
    /// Reply to [`Request::Identity`].
    Identity {
        identity: BrokerIdentity,
    },
    /// Reply to [`Request::RetireIfIdle`]: the broker stops accepting and exits.
    Retired,
    /// Reply to [`Request::RetireIfIdle`]: the broker keeps running because it hosts
    /// terminals or serves other clients.
    Busy {
        terminals: usize,
        clients: usize,
    },
    PushInfo {
        push: BrokerPushState,
    },
    /// One terminal's state (for `open`).
    Terminal {
        info: BrokerTermInfo,
    },
    /// All terminals (for `list`).
    List {
        terminals: Vec<BrokerTermInfo>,
    },
    /// State + scrollback (for `read`).
    Read {
        info: BrokerTermInfo,
        scrollback: WireBytes,
    },
    /// A successful side-effecting op (`input` / `kill`).
    Ok,
    /// No terminal with that id.
    NotFound,
    /// The op failed.
    Err {
        message: String,
    },
}

/// The reply prefix every broker sends for a request line it cannot parse, including an op
/// it predates (HS2-FW64Z1). Brokers outlive the servers that start them, so this text is the
/// wire contract for "unsupported" and never a new [`Response`] variant an older server could
/// not decode. Callers classify with [`Response::is_unsupported_request`], never by text.
pub const UNSUPPORTED_REQUEST_PREFIX: &str = "bad request";

impl Response {
    /// Whether the broker rejected the request as one it cannot parse: a broker that predates
    /// the op answers this way, so callers fall back or report the op as unsupported
    /// (HS2-FW64Z1). It is the one place that reads the [`UNSUPPORTED_REQUEST_PREFIX`] text.
    pub fn is_unsupported_request(&self) -> bool {
        matches!(self, Self::Err { message } if message.starts_with(UNSUPPORTED_REQUEST_PREFIX))
    }
}

/// The build a broker process runs (HS2-H0WFJG). A broker outlives the server that started
/// it, so a server compares this with its own broker build before adopting it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerIdentity {
    pub pid: u32,
    /// The broker process's own executable, when the platform reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    /// The build revision compiled into the broker, when the build stamped one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Terminals hosted right now, exited ones not yet reaped included.
    pub terminals: usize,
}

impl BrokerIdentity {
    /// This process's identity, hosting `terminals`.
    pub fn current(terminals: usize) -> Self {
        Self {
            pid: std::process::id(),
            executable: std::env::current_exe()
                .ok()
                .map(|path| path.display().to_string()),
            revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
            terminals,
        }
    }
}

/// Sensitive launch details kept only in the detached broker and its Unix socket protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerPushState {
    pub mechanism: String,
    pub port: u16,
    pub password: SecretString,
    pub directory: String,
    pub launched_at_ms: u64,
    pub model: Option<String>,
    pub session_id: Option<String>,
}

#[cfg(unix)]
struct RetainedPush {
    terminal: Weak<crate::terminal::Terminal>,
    state: BrokerPushState,
}

#[cfg(unix)]
type Pushes = Arc<Mutex<std::collections::HashMap<String, RetainedPush>>>;

#[cfg(unix)]
fn prune_exited_pushes(pushes: &Pushes) {
    pushes
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|_, push| {
            push.terminal
                .upgrade()
                .is_some_and(|terminal| terminal.is_alive())
        });
}

/// A terminal's state on the broker wire (mirrors the server's `TerminalInfo`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokerTermInfo {
    pub id: String,
    /// Present on an Open reply: whether that request spawned a PTY. Older brokers omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned: Option<bool>,
    /// Immutable creation kind. Older brokers report shell when this field is absent.
    #[serde(default)]
    pub kind: TerminalKind,
    pub alive: bool,
    /// Present after a nonzero startup exit; old brokers omit it (HS2-JRQG1T).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<u32>,
    pub busy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Immutable directory supplied when the PTY was opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// The session worker id from the terminal's launch environment. Older brokers omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// HS2-62M866: internal immutable profile proof, omitted by older brokers and ordinary launches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_profile: Option<NativeProfileLaunch>,
    /// Whether a command the user started holds the PTY foreground; absent where unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground_command: Option<bool>,
    /// HS2-RG91SK: since when the terminal has been idle; absent while busy, or from an
    /// older broker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_since_ms: Option<u64>,
}

#[cfg(unix)]
fn info_of(term: &crate::terminal::Terminal, id: &str) -> BrokerTermInfo {
    let osc = term.term_state();
    let (alive, exit_code) = term.process_status();
    BrokerTermInfo {
        id: id.to_string(),
        spawned: None,
        kind: term.kind(),
        alive,
        exit_code,
        busy: term.activity() == crate::busy::Activity::Busy,
        cwd: osc.cwd,
        launch_cwd: term.launch_cwd().map(str::to_string),
        link: osc.link,
        progress: osc.progress,
        worker: term.worker_id().map(str::to_string),
        native_profile: term.native_profile().cloned(),
        foreground_command: term.foreground_command_running(),
        idle_since_ms: term.idle_since_ms(),
    }
}

/// Serve a broker on `listener`, hosting `project`'s terminals in `manager` for the process's
/// lifetime. Each connection is handled concurrently; the shared `manager` (and its PTYs)
/// outlive any one connection — the whole point of the broker.
#[cfg(unix)]
pub async fn serve_broker(listener: UnixListener, project: String, manager: Arc<TerminalManager>) {
    serve_broker_with_idle(listener, project, manager, None).await;
}

/// Bind and run the detached broker process, removing its socket after idle shutdown.
#[cfg(unix)]
pub async fn run_broker_process(
    socket: impl AsRef<std::path::Path>,
    project: String,
) -> std::io::Result<()> {
    let socket = socket.as_ref();
    let (listener, _ownership) = crate::broker_socket::bind(socket)?;
    // Once per broker start, off the serving path: remove namespaces idle for a day
    // (HS2-RHJ221). Each prune takes the namespace's own locks, so live ones are kept.
    let _ = std::thread::Builder::new()
        .name("broker-namespace-prune".to_owned())
        .spawn(|| {
            let _ = crate::broker_socket::prune_stale_namespaces(
                crate::broker_socket::STALE_NAMESPACE_AGE,
            );
        });
    let owner_pid =
        crate::broker_socket::step("read the test server owner pid", test_server_owner_pid())?;
    crate::broker_socket::step("detach startup stderr", disconnect_startup_stderr())?;
    let serve = serve_broker_with_idle(
        listener,
        project,
        Arc::new(TerminalManager::new()),
        Some(DEFAULT_IDLE_GRACE),
    );
    if let Some(owner_pid) = owner_pid {
        tokio::select! {
            () = serve => {},
            () = wait_for_test_server_owner_exit(owner_pid) => {},
        }
    } else {
        serve.await;
    }
    Ok(())
}

/// A detached broker child lost the advisory ownership lock before binding.
#[cfg(unix)]
pub const BROKER_OWNERSHIP_CONTENDED_EXIT: i32 = 86;

/// Keep the same process exit contract in the dedicated and self-hosted broker entry points.
pub async fn run_broker_entrypoint(
    socket: impl AsRef<Path>,
    project: String,
) -> std::io::Result<()> {
    let result = run_broker_process(socket, project).await;
    #[cfg(unix)]
    if let Err(error) = &result
        && error
            .get_ref()
            .is_some_and(|inner| inner.is::<crate::broker_socket::OwnershipContended>())
    {
        eprintln!("Error: {error}");
        std::process::exit(BROKER_OWNERSHIP_CONTENDED_EXIT);
    }
    result
}

#[cfg(unix)]
fn disconnect_startup_stderr() -> std::io::Result<()> {
    use std::os::fd::AsRawFd;

    if std::env::var_os(STARTUP_STDERR_ENV).is_none() {
        return Ok(());
    }
    // The server already observed a successful bind. Restore detached behavior now so
    // the temporary startup capture cannot grow for the broker's long lifetime.
    let null = std::fs::OpenOptions::new().write(true).open("/dev/null")?;
    // SAFETY: null owns a valid descriptor throughout dup2; stderr is process-local.
    if unsafe { libc::dup2(null.as_raw_fd(), libc::STDERR_FILENO) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Test-launched brokers inherit the runner's owner PID from their detached server
/// (HS2-BNGHKM). Production brokers keep their normal idle/terminal lifetime.
#[cfg(unix)]
pub(crate) fn test_server_owner_pid() -> std::io::Result<Option<i32>> {
    match std::env::var("HOTSHEET_TEST_SERVER_OWNER_PID") {
        Ok(value) => {
            let pid = value
                .parse::<i32>()
                .map_err(|_| std::io::ErrorKind::InvalidInput)?;
            if pid <= 1 || pid == std::process::id() as i32 {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            Ok(Some(pid))
        }
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(std::io::ErrorKind::InvalidInput.into()),
    }
}

#[cfg(unix)]
pub(crate) async fn wait_for_test_server_owner_exit(owner_pid: i32) {
    while (unsafe { libc::kill(owner_pid, 0) }) == 0 {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Serve with an optional shutdown-when-empty grace period. `None` keeps the historical
/// run-until-killed behavior used by embedded callers; the detached binary supplies a grace.
#[cfg(unix)]
pub async fn serve_broker_with_idle(
    listener: UnixListener,
    project: String,
    manager: Arc<TerminalManager>,
    idle_grace: Option<Duration>,
) {
    let clients = Arc::new(AtomicUsize::new(0));
    let pushes: Pushes = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let mut empty_since = tokio::time::Instant::now();
    let tick = idle_grace
        .map(|grace| grace.min(Duration::from_millis(250)))
        .unwrap_or(Duration::from_millis(250));
    let mut housekeeping = tokio::time::interval(tick);
    // HS2-H0WFJG: retire requests are decided here, where the client count is exact: every
    // connection is counted on accept in this loop, so "only the requester" leaves no other
    // connection that could be opening a terminal.
    let (retire_tx, mut retire_rx) = tokio::sync::mpsc::channel::<RetireReply>(4);
    let mut retiring: Option<tokio::time::Instant> = None;
    loop {
        if let Some(deadline) = retiring {
            // Draining: accept nothing; exit once the requester has read its reply.
            if clients.load(Ordering::SeqCst) == 0 || tokio::time::Instant::now() >= deadline {
                break;
            }
        }
        tokio::select! {
            accepted = listener.accept(), if retiring.is_none() => {
                let Ok((stream, _addr)) = accepted else { continue };
                clients.fetch_add(1, Ordering::SeqCst);
                let (manager, project, clients, pushes) =
                    (manager.clone(), project.clone(), clients.clone(), pushes.clone());
                let retire = idle_grace.is_some().then(|| retire_tx.clone());
                tokio::spawn(async move {
                    let handled = handle_connection(stream, &project, &manager, &pushes, retire);
                    if let Err(error) = handled.await {
                        tracing::warn!(error = %error, "Hot Sheet terminal broker connection failed");
                    }
                    clients.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Some(reply) = retire_rx.recv(), if retiring.is_none() => {
                manager.reap();
                let (terminals, connected) = (manager.count(), clients.load(Ordering::SeqCst));
                if terminals == 0 && connected <= 1 {
                    retiring = Some(tokio::time::Instant::now() + Duration::from_secs(2));
                    let _ = reply.send(Response::Retired); // the requester may have dropped the receiver
                } else {
                    let _ = reply.send(Response::Busy {
                        terminals,
                        clients: connected.saturating_sub(1),
                    }); // the requester may have dropped the receiver
                }
            }
            _ = housekeeping.tick(), if idle_grace.is_some() => {
                if retiring.is_some() {
                    // Wake to re-check the drain above.
                    continue;
                }
                manager.reap();
                prune_exited_pushes(&pushes);
                if manager.count() == 0 && clients.load(Ordering::SeqCst) == 0 {
                    if empty_since.elapsed() >= idle_grace.unwrap() {
                        break;
                    }
                } else {
                    empty_since = tokio::time::Instant::now();
                }
            }
        }
    }
}

/// The serve loop's answer to one [`Request::RetireIfIdle`].
#[cfg(unix)]
type RetireReply = tokio::sync::oneshot::Sender<Response>;

#[cfg(unix)]
async fn handle_connection(
    stream: UnixStream,
    project: &str,
    manager: &Arc<TerminalManager>,
    pushes: &Pushes,
    retire: Option<tokio::sync::mpsc::Sender<RetireReply>>,
) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Request>(&line) {
            // Attach switches this connection into streaming mode for the rest of its life.
            Ok(Request::Attach { id, bytes }) => {
                return stream_terminal(lines, write, project, manager, id, bytes).await;
            }
            Ok(Request::RetireIfIdle) => {
                // A broker without an idle lifetime (embedded) never retires on request.
                let (reply, answer) = tokio::sync::oneshot::channel();
                let resp = match &retire {
                    Some(retire) if retire.send(reply).await.is_ok() => {
                        answer.await.unwrap_or(Response::Busy {
                            terminals: manager.count(),
                            clients: 0,
                        })
                    }
                    _ => Response::Busy {
                        terminals: manager.count(),
                        clients: 0,
                    },
                };
                let retired = matches!(resp, Response::Retired);
                write_line(&mut write, &resp).await?;
                if retired {
                    return Ok(());
                }
            }
            Ok(req) => {
                let resp = handle_request(project, manager, pushes, req).await;
                write_line(&mut write, &resp).await?;
            }
            Err(e) => {
                write_line(
                    &mut write,
                    &Response::Err {
                        message: format!("{UNSUPPORTED_REQUEST_PREFIX}: {e}"),
                    },
                )
                .await?;
            }
        }
    }
    Ok(())
}

/// Serialize `frame` as one JSON line and flush it.
#[cfg(unix)]
async fn write_line<T: Serialize>(write: &mut OwnedWriteHalf, frame: &T) -> std::io::Result<()> {
    let mut out = serde_json::to_string(frame).map_err(std::io::Error::other)?;
    out.push('\n');
    write.write_all(out.as_bytes()).await?;
    write.flush().await
}

/// Write an attached client's queued frames as [`StreamOut`] lines until the queue closes
/// (the terminal ended) or the client stops accepting writes.
#[cfg(unix)]
async fn write_stream_frames(
    mut write: OwnedWriteHalf,
    mut frames: tokio::sync::mpsc::Receiver<ViewerFrame>,
    encoding: BytesEncoding,
) {
    while let Some(frame) = frames.recv().await {
        let line = match frame {
            ViewerFrame::Output(data) => StreamOut::Output {
                data: WireBytes::new(data, encoding),
            },
            ViewerFrame::Replace { data, position } => StreamOut::Scrollback {
                data: WireBytes::new(data, encoding),
                stream: position.map(|at| at.stream),
                end_offset: position.map(|at| at.end_offset),
            },
            ViewerFrame::Size(d) => StreamOut::Size {
                cols: d.cols,
                rows: d.rows,
                driven_by: d.driven_by,
                answered_by: d.answered_by,
            },
        };
        if write_line(&mut write, &line).await.is_err() {
            return;
        }
    }
}

/// Stream a terminal's live output + size decisions to an attached client, and apply the
/// input + size claims it sends back, until the connection closes (HS2-ERT00F item 4). On
/// disconnect the viewport's size claim is dropped so the PTY size self-heals for the rest —
/// broker-side, so it holds even across a server restart.
#[cfg(unix)]
async fn stream_terminal(
    mut lines: tokio::io::Lines<BufReader<OwnedReadHalf>>,
    mut write: OwnedWriteHalf,
    project: &str,
    manager: &Arc<TerminalManager>,
    id: String,
    encoding: BytesEncoding,
) -> std::io::Result<()> {
    let wire = |data: Vec<u8>| WireBytes::new(data, encoding);

    let Some(term) = manager.get(&(project.to_string(), id.clone())) else {
        return write_line(&mut write, &StreamOut::NotFound).await;
    };

    // Snapshot and subscribe under one output boundary so concurrent PTY output lands exactly
    // once in either the replay or the live stream (HS2-5W0V9M).
    let (snapshot, out_rx) = term.subscribe_with_replay();
    let size_rx = term.subscribe_size();
    // This connection's claims, released when it ends. A client that reconnected under the
    // same viewer id keeps its newer claim (HS2-CCNRVW).
    let owner = SizeClaimOwner::next();

    write_line(
        &mut write,
        &StreamOut::Scrollback {
            data: wire(snapshot.data),
            stream: Some(snapshot.position.stream),
            end_offset: Some(snapshot.position.end_offset),
        },
    )
    .await?;
    // Size frames only report changes, so tell a new viewer the applied size right after the
    // replay; otherwise a stable-size terminal never reports its grid (HS2-7Y1BQ2).
    if let Some(current) = term.current_size() {
        write_line(
            &mut write,
            &StreamOut::Size {
                cols: current.cols,
                rows: current.rows,
                driven_by: current.driven_by,
                answered_by: current.answered_by,
            },
        )
        .await?;
    }

    // Output and input run on separate tasks joined by a bounded queue, so a server viewer
    // that is slow to read output never delays its input reaching the PTY (HS2-J52ZJ7).
    let (frames_tx, frames_rx) = tokio::sync::mpsc::channel(VIEWER_QUEUE_FRAMES);
    let pump = tokio::spawn(pump_viewer_output(term.clone(), out_rx, size_rx, frames_tx));
    let mut writer = tokio::spawn(write_stream_frames(write, frames_rx, encoding));

    loop {
        tokio::select! {
            // The writer ends when the terminal ended (its queue closed) or the client is gone.
            _ = &mut writer => break,
            line = lines.next_line() => match line {
                // Once the terminal's output ended its stream is ending too: a late claim or
                // keystroke reaches nothing (HS2-QWT94V).
                Ok(Some(_)) if term.output_ended() => {}
                Ok(Some(l)) if !l.trim().is_empty() => {
                    if let Ok(inbound) = serde_json::from_str::<StreamIn>(&l) {
                        match inbound {
                            StreamIn::Input { data } => { let _ = term.queue_input(data.into_vec()).await; }
                            StreamIn::Resize { viewer_id, cols, rows, focus, visible, interacting, answers_queries } => {
                                let now = now_ms();
                                term.claim_size_owned(
                                    ViewportClaim { viewer_id, cols, rows, focus, visible, interacting, answers_queries, activity_at_ms: now },
                                    owner,
                                    now,
                                );
                            }
                        }
                    }
                }
                Ok(Some(_)) => {} // empty keep-alive line
                Ok(None) | Err(_) => break, // client (server viewer) closed
            },
        }
    }
    pump.abort();
    writer.abort();

    // Self-heal: drop the claims this connection still owns so the PTY size recomputes for the
    // rest.
    term.release_owner(owner, now_ms());
    Ok(())
}

/// Run one request against the manager (synchronous — PTY ops are quick, non-blocking).
/// Answer one request. Only `Input` awaits (the PTY write runs on the terminal's writer
/// thread, HS2-FERD7N); the other requests are immediate.
#[cfg(unix)]
async fn handle_request(
    project: &str,
    manager: &Arc<TerminalManager>,
    pushes: &Pushes,
    req: Request,
) -> Response {
    let key = |id: &str| (project.to_string(), id.to_string());
    match req {
        Request::Ping => Response::Pong,
        Request::Health => Response::Health {
            bootstrap: crate::bootstrap::probe(),
        },
        Request::Identity => {
            manager.reap();
            Response::Identity {
                identity: BrokerIdentity::current(manager.count()),
            }
        }
        // Answered in `handle_connection`, where the serve loop decides it.
        Request::RetireIfIdle => Response::Busy {
            terminals: manager.count(),
            clients: 0,
        },
        Request::Open {
            id,
            kind,
            command,
            args,
            cwd,
            env,
            replay_bytes,
            push,
        } => {
            let spec = TermSpec {
                kind,
                command,
                args,
                cwd: cwd.map(std::path::PathBuf::from),
                env,
                rows: 24,
                cols: 80,
                replay_bytes: replay_bytes.map_or(crate::SCROLLBACK_BYTES, |bytes| {
                    usize::try_from(bytes).unwrap_or(usize::MAX)
                }),
                provenance: resolve_process_journal_home(std::env::var_os(
                    PROCESS_JOURNAL_HOME_ENV,
                ))
                .map(|machine_home| crate::ProcessProvenance {
                    machine_home,
                    supervisor: "terminal-broker".into(),
                    project_id: project.to_string(),
                    session_id: id.clone(),
                    binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
                }),
            };
            // A new PTY would inherit this broker's dead bootstrap namespace and fail in
            // confusing ways; reattaching to a live terminal stays allowed (HS2-CY01TZ).
            let reattach = manager.get(&key(&id)).is_some_and(|term| term.is_alive());
            if !reattach && crate::bootstrap::probe().is_dead() {
                return Response::Err {
                    message: crate::bootstrap::DEAD_BOOTSTRAP_MESSAGE.to_owned(),
                };
            }
            match manager.get_or_spawn_with_status(key(&id), spec) {
                Ok((term, spawned)) => {
                    if spawned {
                        let mut retained = pushes.lock().unwrap_or_else(|e| e.into_inner());
                        retained.remove(&id);
                        if let Some(push) = push {
                            retained.insert(
                                id.clone(),
                                RetainedPush {
                                    terminal: Arc::downgrade(&term),
                                    state: *push,
                                },
                            );
                        }
                    }
                    Response::Terminal {
                        info: BrokerTermInfo {
                            spawned: Some(spawned),
                            ..info_of(&term, &id)
                        },
                    }
                }
                Err(e) => Response::Err {
                    message: e.to_string(),
                },
            }
        }
        Request::PushInfo { id } => {
            let Some(term) = manager.get(&key(&id)).filter(|term| term.is_alive()) else {
                return Response::NotFound;
            };
            pushes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .filter(|push| {
                    push.terminal
                        .upgrade()
                        .is_some_and(|held| Arc::ptr_eq(&held, &term))
                })
                .map(|push| Response::PushInfo {
                    push: push.state.clone(),
                })
                .unwrap_or(Response::NotFound)
        }
        Request::SetPushSession { id, session_id } => {
            let Some(term) = manager.get(&key(&id)).filter(|term| term.is_alive()) else {
                return Response::NotFound;
            };
            match pushes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&id)
            {
                Some(push)
                    if push
                        .terminal
                        .upgrade()
                        .is_some_and(|held| Arc::ptr_eq(&held, &term)) =>
                {
                    push.state.session_id = Some(session_id);
                    Response::Ok
                }
                _ => Response::NotFound,
            }
        }
        Request::List => {
            let terminals = manager
                .list()
                .into_iter()
                .filter_map(|k| manager.get(&k).map(|t| info_of(&t, &k.1)))
                .collect();
            Response::List { terminals }
        }
        Request::Info { id } => match manager.get(&key(&id)) {
            Some(term) => Response::Terminal {
                info: info_of(&term, &id),
            },
            None => Response::NotFound,
        },
        Request::ResizeReplay { bytes } => {
            let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
            for key in manager.list() {
                if let Some(term) = manager.get(&key).filter(|term| term.is_alive()) {
                    term.resize_replay(bytes);
                }
            }
            Response::Ok
        }
        Request::Read { id, bytes } => match manager.get(&key(&id)) {
            Some(term) => Response::Read {
                info: info_of(&term, &id),
                scrollback: WireBytes::new(term.scrollback(), bytes),
            },
            None => Response::NotFound,
        },
        Request::Input { id, data } => match manager.get(&key(&id)) {
            Some(term) => match term.write_async(data).await {
                Ok(()) => Response::Ok,
                Err(e) => Response::Err {
                    message: e.to_string(),
                },
            },
            None => Response::NotFound,
        },
        Request::ClearReplay { id } => match manager.get(&key(&id)) {
            Some(term) => {
                term.clear_replay();
                Response::Ok
            }
            None => Response::NotFound,
        },
        Request::Kill { id } => match manager.kill(&key(&id)) {
            Ok(true) => {
                pushes.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                Response::Ok
            }
            Ok(false) => Response::NotFound,
            Err(e) => Response::Err {
                message: e.to_string(),
            },
        },
        // Attach is intercepted in `handle_connection` (it switches the connection into
        // streaming mode); it never reaches the request/response dispatch.
        Request::Attach { .. } => Response::Err {
            message: "attach is a streaming op, not a request/response op".into(),
        },
    }
}

/// A client to a running broker over its Unix socket.
#[cfg(unix)]
pub struct BrokerClient {
    reader: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
    writer: tokio::net::unix::OwnedWriteHalf,
}

#[cfg(unix)]
impl BrokerClient {
    /// Connect to the broker at `socket_path`.
    pub async fn connect(socket_path: &Path) -> std::io::Result<Self> {
        let stream = UnixStream::connect(socket_path).await?;
        let (read, writer) = stream.into_split();
        Ok(Self {
            reader: BufReader::new(read).lines(),
            writer,
        })
    }

    /// Send one request and read the reply.
    pub async fn request(&mut self, req: &Request) -> std::io::Result<Response> {
        let mut line = serde_json::to_string(req).map_err(std::io::Error::other)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await?;
        self.writer.flush().await?;
        match self.reader.next_line().await? {
            // A reply this client cannot decode is typed as `InvalidData`, so callers tell a
            // malformed reply from an unreachable broker (HS2-FW64Z1).
            Some(l) => serde_json::from_str(&l)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "broker closed the connection",
            )),
        }
    }
}

/// A **streaming** attach connection to a running broker (HS2-ERT00F item 4): after
/// [`open`](Self::open) sends the attach request, the broker streams [`StreamOut`] frames
/// (scrollback replay, then live output + size decisions), and [`send`](Self::send) forwards
/// [`StreamIn`] frames (input + size claims). The server bridges this to a WebSocket viewer.
#[cfg(unix)]
pub struct BrokerStream {
    reader: BrokerStreamReader,
    writer: BrokerStreamWriter,
}

/// The receiving half of a [`BrokerStream`] (HS2-J52ZJ7): read it on one task while another
/// forwards input through the [`BrokerStreamWriter`], so input never waits behind output.
#[cfg(unix)]
pub struct BrokerStreamReader {
    reader: tokio::io::Lines<BufReader<OwnedReadHalf>>,
    /// Set once the broker streamed a base64 payload on this connection, proving it
    /// understands the encoding (HS2-9R751Y). Shared with the writer half.
    base64_proven: Arc<AtomicBool>,
}

/// The sending half of a [`BrokerStream`] (HS2-J52ZJ7).
#[cfg(unix)]
pub struct BrokerStreamWriter {
    writer: OwnedWriteHalf,
    base64_proven: Arc<AtomicBool>,
}

#[cfg(unix)]
impl BrokerStream {
    /// Connect to the broker at `socket_path` and attach to terminal `id`. The first
    /// [`next`](Self::next) frame is the scrollback replay (or [`StreamOut::NotFound`]).
    /// Payloads are requested as base64; a broker that predates the encoding streams arrays,
    /// which decode the same way.
    pub async fn open(socket_path: &Path, id: &str) -> std::io::Result<Self> {
        Self::open_with(socket_path, id, BytesEncoding::Base64).await
    }

    /// [`open`](Self::open) asking for an explicit payload encoding.
    pub async fn open_with(
        socket_path: &Path,
        id: &str,
        bytes: BytesEncoding,
    ) -> std::io::Result<Self> {
        let stream = UnixStream::connect(socket_path).await?;
        let (read, mut writer) = stream.into_split();
        let mut line = serde_json::to_string(&Request::Attach {
            id: id.to_string(),
            bytes,
        })
        .map_err(std::io::Error::other)?;
        line.push('\n');
        writer.write_all(line.as_bytes()).await?;
        writer.flush().await?;
        let base64_proven = Arc::new(AtomicBool::new(false));
        Ok(Self {
            reader: BrokerStreamReader {
                reader: BufReader::new(read).lines(),
                base64_proven: base64_proven.clone(),
            },
            writer: BrokerStreamWriter {
                writer,
                base64_proven,
            },
        })
    }

    /// Split into independently usable receiving and sending halves (HS2-J52ZJ7).
    pub fn into_split(self) -> (BrokerStreamReader, BrokerStreamWriter) {
        (self.reader, self.writer)
    }

    /// The next streamed frame, or `None` when the broker closed the stream (terminal ended /
    /// broker gone).
    pub async fn next(&mut self) -> std::io::Result<Option<StreamOut>> {
        self.reader.next().await
    }

    /// The encoding [`send_input`](Self::send_input) uses right now.
    pub fn input_encoding(&self) -> BytesEncoding {
        self.writer.input_encoding()
    }

    /// Forward PTY input, as base64 once the broker proved it speaks it and as a number
    /// array before that (so a broker older than the encoding never sees a string).
    pub async fn send_input(&mut self, data: Vec<u8>) -> std::io::Result<()> {
        self.writer.send_input(data).await
    }

    /// Forward one input / size-claim frame to the broker.
    pub async fn send(&mut self, frame: &StreamIn) -> std::io::Result<()> {
        self.writer.send(frame).await
    }
}

#[cfg(unix)]
impl BrokerStreamReader {
    /// The next streamed frame, or `None` when the broker closed the stream. Cancel-safe, so
    /// it can sit in a `select!`.
    pub async fn next(&mut self) -> std::io::Result<Option<StreamOut>> {
        loop {
            match self.reader.next_line().await? {
                Some(l) if l.trim().is_empty() => continue,
                Some(l) => {
                    let frame: StreamOut =
                        serde_json::from_str(&l).map_err(std::io::Error::other)?;
                    if let StreamOut::Scrollback { data, .. } | StreamOut::Output { data } = &frame
                        && data.encoding() == BytesEncoding::Base64
                    {
                        self.base64_proven.store(true, Ordering::Release);
                    }
                    return Ok(Some(frame));
                }
                None => return Ok(None),
            }
        }
    }
}

#[cfg(unix)]
impl BrokerStreamWriter {
    /// The encoding [`send_input`](Self::send_input) uses right now.
    pub fn input_encoding(&self) -> BytesEncoding {
        if self.base64_proven.load(Ordering::Acquire) {
            BytesEncoding::Base64
        } else {
            BytesEncoding::Array
        }
    }

    /// Forward PTY input, as base64 once the broker proved it speaks it and as a number
    /// array before that (so a broker older than the encoding never sees a string).
    pub async fn send_input(&mut self, data: Vec<u8>) -> std::io::Result<()> {
        let frame = StreamIn::Input {
            data: WireBytes::new(data, self.input_encoding()),
        };
        self.send(&frame).await
    }

    /// Forward one input / size-claim frame to the broker.
    pub async fn send(&mut self, frame: &StreamIn) -> std::io::Result<()> {
        let mut line = serde_json::to_string(frame).map_err(std::io::Error::other)?;
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await?;
        self.writer.flush().await
    }
}

// HS2-2TD7M7: Windows keeps terminals in the server process until an authenticated
// native broker transport exists. These types preserve the protocol-facing API so
// dormant broker branches still compile, and reject accidental use explicitly.
#[cfg(not(unix))]
fn unsupported() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "detached terminal broker is unavailable on this platform",
    )
}

#[cfg(not(unix))]
pub async fn run_broker_process(
    _socket: impl AsRef<Path>,
    _project: String,
) -> std::io::Result<()> {
    Err(unsupported())
}

#[cfg(not(unix))]
pub struct BrokerClient;

#[cfg(not(unix))]
impl BrokerClient {
    pub async fn connect(_socket: &Path) -> std::io::Result<Self> {
        Err(unsupported())
    }

    pub async fn request(&mut self, _req: &Request) -> std::io::Result<Response> {
        Err(unsupported())
    }
}

#[cfg(not(unix))]
pub struct BrokerStream;
#[cfg(not(unix))]
pub struct BrokerStreamReader;
#[cfg(not(unix))]
pub struct BrokerStreamWriter;

#[cfg(not(unix))]
impl BrokerStream {
    pub async fn open(_socket: &Path, _id: &str) -> std::io::Result<Self> {
        Err(unsupported())
    }

    pub async fn open_with(
        _socket: &Path,
        _id: &str,
        _bytes: BytesEncoding,
    ) -> std::io::Result<Self> {
        Err(unsupported())
    }

    pub fn into_split(self) -> (BrokerStreamReader, BrokerStreamWriter) {
        (BrokerStreamReader, BrokerStreamWriter)
    }

    pub async fn next(&mut self) -> std::io::Result<Option<StreamOut>> {
        Err(unsupported())
    }

    pub fn input_encoding(&self) -> BytesEncoding {
        BytesEncoding::Array
    }

    pub async fn send_input(&mut self, _data: Vec<u8>) -> std::io::Result<()> {
        Err(unsupported())
    }

    pub async fn send(&mut self, _frame: &StreamIn) -> std::io::Result<()> {
        Err(unsupported())
    }
}

#[cfg(not(unix))]
impl BrokerStreamReader {
    pub async fn next(&mut self) -> std::io::Result<Option<StreamOut>> {
        Err(unsupported())
    }
}

#[cfg(not(unix))]
impl BrokerStreamWriter {
    pub fn input_encoding(&self) -> BytesEncoding {
        BytesEncoding::Array
    }

    pub async fn send_input(&mut self, _data: Vec<u8>) -> std::io::Result<()> {
        Err(unsupported())
    }

    pub async fn send(&mut self, _frame: &StreamIn) -> std::io::Result<()> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod journal_home_tests {
    use super::resolve_process_journal_home;
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn hs2_15zn8e_process_journal_home_treats_blank_as_unset() {
        assert_eq!(resolve_process_journal_home(None), None);
        for blank in ["", " ", "\t", " \n "] {
            assert_eq!(
                resolve_process_journal_home(Some(OsString::from(blank))),
                None,
                "{blank:?}"
            );
        }
        assert_eq!(
            resolve_process_journal_home(Some(OsString::from("rel/home"))),
            Some(PathBuf::from("rel/home"))
        );
        assert_eq!(
            resolve_process_journal_home(Some(OsString::from("/abs/home"))),
            Some(PathBuf::from("/abs/home"))
        );
    }
}

#[cfg(test)]
mod hs2_9zmc7n_tests {
    use super::BrokerPushState;

    /// HS2-9ZMC7N: the launched tool's password is redacted under `Debug`, and the broker
    /// socket protocol still carries it as the same plain JSON string.
    #[test]
    fn hs2_9zmc7n_push_password_is_redacted_and_the_socket_json_is_unchanged() {
        let json = r#"{"mechanism":"opencode-http","port":4096,"password":"synthetic-pw","directory":"/work","launched_at_ms":1,"model":null,"session_id":"ses_1"}"#;
        let state: BrokerPushState = serde_json::from_str(json).unwrap();
        assert_eq!(state.password.expose(), "synthetic-pw");
        assert_eq!(serde_json::to_string(&state).unwrap(), json);
        let printed = format!("{state:?} {state:#?}");
        assert!(!printed.contains("synthetic-pw"), "{printed}");
        assert!(printed.contains("password: <redacted>"), "{printed}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn hs2_vbfgxr_broker_reports_one_process_state_across_startup_exit() {
        let terminal = crate::terminal::terminal_exits_after_one_probe();
        let running = info_of(&terminal, "launch");
        assert_eq!((running.alive, running.exit_code), (true, None));

        for _ in 0..2 {
            let exited = info_of(&terminal, "launch");
            assert_eq!((exited.alive, exited.exit_code), (false, Some(17)));
        }
    }

    /// HS2-FW64Z1: an op the broker cannot parse comes back as a reply the typed predicate
    /// classifies as unsupported, and every other reply, including an ordinary op failure,
    /// does not. The text an older broker sends is classified the same way.
    #[tokio::test]
    async fn hs2_fw64z1_unparseable_op_is_classified_unsupported_not_by_callers_text() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(serve_broker(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
        ));
        let (read, mut write) = UnixStream::connect(&sock).await.unwrap().into_split();
        write
            .write_all(b"{\"op\":\"op_from_a_newer_server\"}\n")
            .await
            .unwrap();
        let mut reply = String::new();
        BufReader::new(read).read_line(&mut reply).await.unwrap();
        let reply: Response = serde_json::from_str(&reply).unwrap();
        assert!(reply.is_unsupported_request(), "{reply:?}");

        let older = r#"{"result":"err","message":"bad request: unknown variant `info`"}"#;
        let older: Response = serde_json::from_str(older).unwrap();
        assert!(older.is_unsupported_request());
        for other in [
            Response::Err {
                message: "spawn failed: no such file".into(),
            },
            Response::NotFound,
            Response::Ok,
        ] {
            assert!(!other.is_unsupported_request(), "{other:?}");
        }
    }

    /// HS2-FW64Z1: a reply line the client cannot decode is `InvalidData`, distinct from a
    /// connection the broker closed (`UnexpectedEof`).
    #[tokio::test]
    async fn hs2_fw64z1_malformed_reply_is_invalid_data() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let broker = tokio::spawn(async move {
            for reply in [&b"not json\n"[..], &b""[..]] {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                let mut request = String::new();
                BufReader::new(read).read_line(&mut request).await.unwrap();
                write.write_all(reply).await.unwrap();
            }
        });
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        let error = client.request(&Request::Ping).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        let error = client.request(&Request::Ping).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
        broker.await.unwrap();
    }

    #[tokio::test]
    async fn hs2_62m866_broker_preserves_the_actual_native_profile_launch_across_reattachment() {
        use crate::native_profile::{PROFILE_ALIAS_ENV, PROFILE_GENERATION_ENV, PROFILE_TOKEN_ENV};
        let manager = Arc::new(TerminalManager::new());
        let pushes = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let open = |alias: &str, token: &str| Request::Open {
            id: "ai".into(),
            kind: TerminalKind::Ai,
            command: "cat".into(),
            args: vec![],
            cwd: None,
            env: vec![
                (PROFILE_ALIAS_ENV.into(), alias.into()),
                (PROFILE_GENERATION_ENV.into(), "generation".into()),
                (PROFILE_TOKEN_ENV.into(), token.into()),
            ],
            replay_bytes: None,
            push: None,
        };
        for (alias, token, spawned) in [
            ("team", "first-proof", true),
            ("another", "second-proof", false),
        ] {
            let response = handle_request("p", &manager, &pushes, open(alias, token)).await;
            let wire = serde_json::to_string(&response).unwrap();
            assert!(!wire.contains("first-proof"));
            assert!(!wire.contains("second-proof"));
            let Response::Terminal { info } = serde_json::from_str(&wire).unwrap() else {
                panic!("expected terminal response")
            };
            assert_eq!(info.spawned, Some(spawned));
            let profile = info.native_profile.unwrap();
            assert_eq!(profile.alias, "team");
            assert!(profile.matches("first-proof"));
            assert!(!profile.matches("second-proof"));
        }
        manager.kill(&("p".into(), "ai".into())).unwrap();
        let legacy: BrokerTermInfo =
            serde_json::from_str(r#"{"id":"old","alive":true,"busy":false}"#).unwrap();
        assert!(legacy.native_profile.is_none());
    }

    #[tokio::test]
    async fn push_state_follows_the_live_terminal_and_remembers_its_session() {
        let manager = Arc::new(TerminalManager::new());
        let pushes = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let state = BrokerPushState {
            mechanism: "opencode-http".into(),
            port: 12345,
            password: "secret".into(),
            directory: "/test".into(),
            launched_at_ms: 1,
            model: Some("p/m".into()),
            session_id: None,
        };
        let open = |push: Option<BrokerPushState>| Request::Open {
            id: "ai".into(),
            kind: TerminalKind::Ai,
            command: "cat".into(),
            args: vec![],
            cwd: None,
            env: vec![],
            replay_bytes: None,
            push: push.map(Box::new),
        };
        assert!(matches!(
            handle_request("p", &manager, &pushes, open(Some(state.clone()))).await,
            Response::Terminal {
                info: BrokerTermInfo {
                    spawned: Some(true),
                    ..
                }
            }
        ));
        assert!(matches!(
            handle_request(
                "p",
                &manager,
                &pushes,
                Request::SetPushSession {
                    id: "ai".into(),
                    session_id: "ses_one".into()
                }
            )
            .await,
            Response::Ok
        ));
        assert!(matches!(
            handle_request(
                "p",
                &manager,
                &pushes,
                open(Some(BrokerPushState {
                    password: "new-secret".into(),
                    ..state.clone()
                }))
            )
            .await,
            Response::Terminal {
                info: BrokerTermInfo {
                    spawned: Some(false),
                    ..
                }
            }
        ));
        let Response::PushInfo { push } = handle_request(
            "p",
            &manager,
            &pushes,
            Request::PushInfo { id: "ai".into() },
        )
        .await
        else {
            panic!("missing push state")
        };
        assert_eq!(push.password.expose(), "secret");
        assert_eq!(push.session_id.as_deref(), Some("ses_one"));
        assert!(matches!(
            handle_request("p", &manager, &pushes, Request::Kill { id: "ai".into() }).await,
            Response::Ok
        ));
        assert!(matches!(
            handle_request(
                "p",
                &manager,
                &pushes,
                Request::PushInfo { id: "ai".into() }
            )
            .await,
            Response::NotFound
        ));
        assert!(matches!(
            handle_request("p", &manager, &pushes, open(None)).await,
            Response::Terminal {
                info: BrokerTermInfo {
                    spawned: Some(true),
                    ..
                }
            }
        ));
        assert!(matches!(
            handle_request(
                "p",
                &manager,
                &pushes,
                Request::PushInfo { id: "ai".into() }
            )
            .await,
            Response::NotFound
        ));
        manager.kill(&("p".into(), "ai".into())).unwrap();

        // A child that exits by itself must not leave its password behind while the
        // detached broker continues hosting other terminals.
        let ended = Request::Open {
            id: "ended".into(),
            kind: TerminalKind::Ai,
            command: "sh".into(),
            args: vec!["-c".into(), "exit 0".into()],
            cwd: None,
            env: vec![],
            replay_bytes: None,
            push: Some(Box::new(state)),
        };
        assert!(matches!(
            handle_request("p", &manager, &pushes, ended).await,
            Response::Terminal { .. }
        ));
        assert!(
            wait_until(
                || !manager
                    .get(&("p".into(), "ended".into()))
                    .unwrap()
                    .is_alive(),
                5
            )
            .await
        );
        prune_exited_pushes(&pushes);
        assert!(!pushes.lock().unwrap().contains_key("ended"));
    }

    /// HS2-K93QHA: the scrollback end offset is optional on the wire both ways, so an older
    /// broker's frame still parses (no resume) and an older server ignores the new field.
    #[test]
    fn hs2_k93qha_scrollback_end_offset_is_backward_compatible() {
        let old: StreamOut =
            serde_json::from_str(r#"{"frame":"scrollback","data":[104,105]}"#).unwrap();
        assert!(
            matches!(old, StreamOut::Scrollback { ref data, stream: None, end_offset: None } if data.len() == 2)
        );
        let new = StreamOut::Scrollback {
            data: WireBytes::new(b"hi".to_vec(), BytesEncoding::Array),
            stream: Some(7),
            end_offset: Some(42),
        };
        let line = serde_json::to_string(&new).unwrap();
        assert_eq!(
            line,
            r#"{"frame":"scrollback","data":[104,105],"stream":7,"end_offset":42}"#
        );
        let unknown = StreamOut::Scrollback {
            data: WireBytes::new(Vec::new(), BytesEncoding::Array),
            stream: None,
            end_offset: None,
        };
        assert_eq!(
            serde_json::to_string(&unknown).unwrap(),
            r#"{"frame":"scrollback","data":[]}"#
        );
        // An older reader models the frame without the field and must still accept it.
        #[derive(serde::Deserialize)]
        #[serde(tag = "frame", rename_all = "snake_case")]
        enum OldStreamOut {
            Scrollback { data: Vec<u8> },
        }
        let OldStreamOut::Scrollback { data } = serde_json::from_str(&line).unwrap();
        assert_eq!(data, b"hi");
    }

    #[test]
    fn replay_size_is_optional_on_open_and_live_resize_reaches_the_terminal() {
        // HS2-Y5DYC0: an older server omits the size (the broker keeps 256 KiB); a newer one
        // omits it only when unset, so an older broker never sees an unknown field.
        let legacy: Request =
            serde_json::from_str(r#"{"op":"open","id":"t","command":"cat"}"#).unwrap();
        assert!(matches!(
            legacy,
            Request::Open {
                replay_bytes: None,
                push: None,
                ..
            }
        ));
        let open = |replay_bytes| Request::Open {
            id: "sized".into(),
            kind: TerminalKind::Shell,
            command: "cat".into(),
            args: vec![],
            cwd: None,
            env: vec![],
            replay_bytes,
            push: None,
        };
        assert!(
            serde_json::to_value(open(None))
                .unwrap()
                .get("replay_bytes")
                .is_none()
        );
        let sized = serde_json::to_value(open(Some(512 * 1024))).unwrap();
        assert_eq!(sized["replay_bytes"], 512 * 1024);
        let manager = Arc::new(TerminalManager::new());
        // `handle_request` is async since input awaits the terminal's writer thread (HS2-FERD7N).
        let response = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(handle_request(
                "proj",
                &manager,
                &Arc::new(Mutex::new(std::collections::HashMap::new())),
                serde_json::from_value(sized).unwrap(),
            ));
        assert!(matches!(response, Response::Terminal { .. }));
        let term = manager.get(&("proj".into(), "sized".into())).unwrap();
        assert_eq!(term.replay_capacity(), 512 * 1024);
        let resize: Request =
            serde_json::from_str(r#"{"op":"resize_replay","bytes":65536}"#).unwrap();
        assert_eq!(serde_json::to_value(&resize).unwrap()["bytes"], 65536);
        let response = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(handle_request(
                "proj",
                &manager,
                &Arc::new(Mutex::new(std::collections::HashMap::new())),
                resize,
            ));
        assert!(matches!(response, Response::Ok));
        assert_eq!(term.replay_capacity(), 64 * 1024);
        term.kill().unwrap();
    }

    #[test]
    fn creation_kind_round_trips_and_legacy_broker_messages_default_to_shell() {
        let legacy: Request =
            serde_json::from_str(r#"{"op":"open","id":"legacy","command":"claude"}"#).unwrap();
        assert!(matches!(
            legacy,
            Request::Open {
                kind: TerminalKind::Shell,
                ..
            }
        ));
        let legacy: BrokerTermInfo = serde_json::from_str(
            r#"{"id":"legacy","alive":true,"busy":false,"link":"https://ai.example"}"#,
        )
        .unwrap();
        assert_eq!(legacy.kind, TerminalKind::Shell);
        assert_eq!(serde_json::to_value(legacy).unwrap()["kind"], "shell");
        let ai: Request =
            serde_json::from_str(r#"{"op":"open","id":"ai","command":"cat","kind":"ai"}"#).unwrap();
        assert!(matches!(
            ai,
            Request::Open {
                kind: TerminalKind::Ai,
                ..
            }
        ));
        assert_eq!(serde_json::to_value(ai).unwrap()["kind"], "ai");
        assert!(
            serde_json::from_str::<Request>(
                r#"{"op":"open","id":"bad","command":"cat","kind":"link"}"#,
            )
            .is_err()
        );
    }

    async fn wait_until(mut cond: impl FnMut() -> bool, secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cond()
    }

    #[tokio::test]
    async fn broker_hosts_a_pty_reachable_over_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let manager = Arc::new(TerminalManager::new());
        // The broker (a stand-in for the separate process) owns the manager + PTYs.
        tokio::spawn(serve_broker(listener, "proj".into(), manager.clone()));

        // A client opens a `cat` terminal, writes to it, and reads the echo back — all over
        // the socket, with the PTY living on the broker side.
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        let opened = client
            .request(&Request::Open {
                id: "t1".into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();
        assert!(matches!(opened, Response::Terminal { info } if info.alive && info.id == "t1"));

        // list sees it.
        let list = client.request(&Request::List).await.unwrap();
        assert!(matches!(list, Response::List { terminals } if terminals.len() == 1));

        // Write input; `cat` echoes it into the scrollback (readable over the socket).
        let ok = client
            .request(&Request::Input {
                id: "t1".into(),
                data: b"broker-echo\n".to_vec(),
            })
            .await
            .unwrap();
        assert!(matches!(ok, Response::Ok));

        // The PTY + its scrollback live in the broker's manager, independent of this client.
        assert!(
            wait_until(
                || {
                    manager
                        .get(&("proj".into(), "t1".into()))
                        .map(|t| String::from_utf8_lossy(&t.scrollback()).contains("broker-echo"))
                        .unwrap_or(false)
                },
                5,
            )
            .await,
            "cat's echo reaches the broker-hosted scrollback"
        );
        let read = client
            .request(&Request::Read {
                id: "t1".into(),
                bytes: BytesEncoding::Base64,
            })
            .await
            .unwrap();
        match read {
            Response::Read { scrollback, .. } => {
                assert_eq!(scrollback.encoding(), BytesEncoding::Base64);
                assert!(String::from_utf8_lossy(&scrollback).contains("broker-echo"));
            }
            other => panic!("expected Read, got {other:?}"),
        }

        // Kill over the socket; a later read is NotFound.
        assert!(matches!(
            client
                .request(&Request::Kill { id: "t1".into() })
                .await
                .unwrap(),
            Response::Ok
        ));
        assert!(matches!(
            client
                .request(&Request::Read {
                    id: "t1".into(),
                    bytes: BytesEncoding::Array,
                })
                .await
                .unwrap(),
            Response::NotFound
        ));
        assert!(matches!(
            client
                .request(&Request::Info { id: "t1".into() })
                .await
                .unwrap(),
            Response::NotFound
        ));
    }

    /// The status op a poller sends twice a second stays a few hundred bytes however full the
    /// scrollback is, unlike `read`, which re-encodes the whole ring each time (HS2-7RRAA8).
    #[tokio::test]
    async fn info_reports_state_without_shipping_the_scrollback() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let manager = Arc::new(TerminalManager::new());
        tokio::spawn(serve_broker(listener, "proj".into(), manager.clone()));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        client
            .request(&Request::Open {
                id: "big".into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();
        // Short lines: a canonical-mode PTY caps one input line (1 KiB on macOS).
        for _ in 0..200 {
            let mut line = vec![b'x'; 200];
            line.push(b'\n');
            client
                .request(&Request::Input {
                    id: "big".into(),
                    data: line,
                })
                .await
                .unwrap();
        }
        assert!(
            wait_until(
                || {
                    manager
                        .get(&("proj".into(), "big".into()))
                        .is_some_and(|t| t.scrollback().len() > 32 * 1024)
                },
                10,
            )
            .await,
            "the echo fills the scrollback"
        );
        // Measure the raw reply lines: the cost is in their encoded size.
        let reply = |op: &'static str| {
            let sock = sock.clone();
            async move {
                let stream = tokio::net::UnixStream::connect(&sock).await.unwrap();
                let (read, mut write) = stream.into_split();
                let request = serde_json::json!({ "op": op, "id": "big" }).to_string() + "\n";
                write.write_all(request.as_bytes()).await.unwrap();
                let mut line = String::new();
                tokio::io::BufReader::new(read)
                    .read_line(&mut line)
                    .await
                    .unwrap();
                line
            }
        };
        let info = reply("info").await;
        let read = reply("read").await;
        assert!(info.len() < 1024, "info stays small: {} bytes", info.len());
        assert!(read.len() > 32 * 1024, "read carries the scrollback");
        match serde_json::from_str::<Response>(&info).unwrap() {
            Response::Terminal { info } => assert!(info.alive && info.id == "big"),
            other => panic!("expected Terminal, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn attach_streams_scrollback_then_live_output_and_forwards_input() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let manager = Arc::new(TerminalManager::new());
        tokio::spawn(serve_broker(listener, "proj".into(), manager));

        // Open a `cat` terminal via the request/response client, and seed some scrollback.
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        client
            .request(&Request::Open {
                id: "s1".into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();
        client
            .request(&Request::Input {
                id: "s1".into(),
                data: b"seed-line\n".to_vec(),
            })
            .await
            .unwrap();

        // Attach a streaming client. The first frame(s) replay the scrollback.
        let mut stream = BrokerStream::open(&sock, "s1").await.unwrap();
        let mut seen = Vec::new();
        // Drain frames for up to a few seconds, collecting output, until we've seen the seed.
        let saw_seed = wait_until_stream(&mut stream, &mut seen, "seed-line", 5).await;
        assert!(saw_seed, "the attach replays the scrollback (seed-line)");

        // Now stream NEW input through the attach connection; `cat` echoes it back as live output.
        stream
            .send(&StreamIn::Input {
                data: b"live-echo\n".to_vec().into(),
            })
            .await
            .unwrap();
        let saw_live = wait_until_stream(&mut stream, &mut seen, "live-echo", 5).await;
        assert!(
            saw_live,
            "input sent over the attach reaches the PTY and streams back as live output"
        );
    }

    /// A viewer that attaches to a terminal whose size is stable still learns the applied PTY
    /// size: the stream sends it right after the replay, and a second viewer sees the size the
    /// first viewer's claim drove without making a claim of its own (HS2-7Y1BQ2).
    #[tokio::test]
    async fn attach_reports_the_applied_size_right_after_the_replay() {
        async fn next(stream: &mut BrokerStream) -> StreamOut {
            tokio::time::timeout(Duration::from_secs(5), stream.next())
                .await
                .expect("frame in time")
                .expect("stream read")
                .expect("stream open")
        }
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(serve_broker(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
        ));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        client
            .request(&Request::Open {
                id: "sized".into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();

        // First viewer: the replay, then the spawn size with no driver.
        let mut first = BrokerStream::open(&sock, "sized").await.unwrap();
        assert!(matches!(
            next(&mut first).await,
            StreamOut::Scrollback { .. }
        ));
        match next(&mut first).await {
            StreamOut::Size {
                cols,
                rows,
                driven_by,
                answered_by,
            } => {
                assert_eq!((cols, rows, driven_by, answered_by), (80, 24, None, None))
            }
            other => panic!("expected the applied size after the replay, got {other:?}"),
        }

        // The first viewer drives the PTY to 132x40 and sees the change.
        first
            .send(&StreamIn::Resize {
                viewer_id: "wide".into(),
                cols: 132,
                rows: 40,
                focus: true,
                visible: true,
                interacting: true,
                answers_queries: true,
            })
            .await
            .unwrap();
        loop {
            if let StreamOut::Size { cols, .. } = next(&mut first).await {
                assert_eq!(cols, 132);
                break;
            }
        }

        // A second, non-claiming viewer gets the driven size and its driver on attach.
        let mut second = BrokerStream::open(&sock, "sized").await.unwrap();
        assert!(matches!(
            next(&mut second).await,
            StreamOut::Scrollback { .. }
        ));
        match next(&mut second).await {
            StreamOut::Size {
                cols,
                rows,
                driven_by,
                answered_by,
            } => {
                assert_eq!(
                    (cols, rows, driven_by.as_deref(), answered_by.as_deref()),
                    (132, 40, Some("wide"), Some("wide"))
                )
            }
            other => panic!("expected the applied size after the replay, got {other:?}"),
        }
    }

    /// HS2-0GZZHV: the query-answerer fields are optional on the wire both ways, so a broker
    /// and a server from either side of the change still interoperate.
    #[test]
    fn query_answerer_fields_default_for_older_peers() {
        let resize: StreamIn = serde_json::from_str(
            r#"{"frame":"resize","viewer_id":"v","cols":80,"rows":24,"focus":true}"#,
        )
        .unwrap();
        assert!(matches!(
            resize,
            StreamIn::Resize {
                answers_queries: true,
                ..
            }
        ));
        let size: StreamOut =
            serde_json::from_str(r#"{"frame":"size","cols":80,"rows":24,"driven_by":"v"}"#)
                .unwrap();
        assert!(matches!(
            size,
            StreamOut::Size {
                answered_by: None,
                ..
            }
        ));
        let line = serde_json::to_string(&StreamOut::Size {
            cols: 80,
            rows: 24,
            driven_by: None,
            answered_by: Some("v".into()),
        })
        .unwrap();
        assert_eq!(
            line,
            r#"{"frame":"size","cols":80,"rows":24,"answered_by":"v"}"#
        );
    }

    #[tokio::test]
    async fn attach_to_a_missing_terminal_yields_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(serve_broker(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
        ));

        let mut stream = BrokerStream::open(&sock, "ghost").await.unwrap();
        let first = stream.next().await.unwrap();
        assert!(
            matches!(first, Some(StreamOut::NotFound)),
            "attaching to a missing terminal streams NotFound, got {first:?}"
        );
    }

    /// Poll a stream for frames, accumulating output text, until `needle` appears or `secs`
    /// elapse. Reads with a short timeout so it doesn't block forever on a quiet stream.
    async fn wait_until_stream(
        stream: &mut BrokerStream,
        acc: &mut Vec<u8>,
        needle: &str,
        secs: u64,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if String::from_utf8_lossy(acc).contains(needle) {
                return true;
            }
            match tokio::time::timeout(Duration::from_millis(200), stream.next()).await {
                Ok(Ok(Some(StreamOut::Scrollback { data, .. })))
                | Ok(Ok(Some(StreamOut::Output { data }))) => acc.extend_from_slice(&data),
                Ok(Ok(Some(_))) => {} // size/other frames — ignore
                Ok(Ok(None)) | Ok(Err(_)) => return false, // stream closed
                Err(_) => {}          // read timeout — loop and re-check
            }
        }
        String::from_utf8_lossy(acc).contains(needle)
    }

    #[tokio::test]
    async fn a_second_client_shares_the_brokers_terminals_across_reconnects() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let manager = Arc::new(TerminalManager::new());
        tokio::spawn(serve_broker(listener, "proj".into(), manager));

        // Client A opens a long-lived terminal, then disconnects (drops).
        {
            let mut a = BrokerClient::connect(&sock).await.unwrap();
            let opened = a
                .request(&Request::Open {
                    id: "shared".into(),
                    kind: TerminalKind::Ai,
                    command: "cat".into(),
                    args: vec![],
                    cwd: None,
                    env: vec![],
                    replay_bytes: None,
                    push: None,
                })
                .await
                .unwrap();
            assert!(matches!(opened, Response::Terminal { info } if info.spawned == Some(true)));
        } // A's connection drops here — simulating the server going away.

        // Client B (a fresh "server") reconnects and finds the terminal still alive — the
        // broker outlived the first connection. This is the survive-a-restart property.
        let mut b = BrokerClient::connect(&sock).await.unwrap();
        let list = b.request(&Request::List).await.unwrap();
        match list {
            Response::List { terminals } => {
                assert_eq!(terminals.len(), 1);
                assert_eq!(terminals[0].id, "shared");
                assert_eq!(terminals[0].kind, TerminalKind::Ai);
                assert!(terminals[0].alive);
            }
            other => panic!("expected List, got {other:?}"),
        }
        // A restarted server's ordinary reattach cannot turn the AI terminal into a shell.
        let reopened = b
            .request(&Request::Open {
                id: "shared".into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();
        assert!(
            matches!(reopened, Response::Terminal { info } if info.kind == TerminalKind::Ai && info.spawned == Some(false))
        );
        b.request(&Request::Kill {
            id: "shared".into(),
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn ping_pong_is_a_real_protocol_health_check() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(serve_broker(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
        ));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        assert!(matches!(
            client.request(&Request::Ping).await.unwrap(),
            Response::Pong
        ));
    }

    #[tokio::test]
    async fn idle_gc_waits_for_clients_then_exits_when_empty() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let task = tokio::spawn(serve_broker_with_idle(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
            Some(Duration::from_millis(80)),
        ));
        let client = BrokerClient::connect(&sock).await.unwrap();
        tokio::time::sleep(Duration::from_millis(180)).await;
        assert!(
            !task.is_finished(),
            "a connected client keeps the broker alive"
        );
        drop(client);
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("empty broker exits after the grace")
            .unwrap();
    }

    #[tokio::test]
    async fn idle_gc_resets_while_a_terminal_exists_then_exits_after_kill() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let task = tokio::spawn(serve_broker_with_idle(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
            Some(Duration::from_millis(80)),
        ));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        client
            .request(&Request::Open {
                id: "keeps-alive".into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();
        drop(client);
        tokio::time::sleep(Duration::from_millis(180)).await;
        assert!(!task.is_finished(), "a hosted terminal resets idle GC");

        let mut client = BrokerClient::connect(&sock).await.unwrap();
        assert!(matches!(
            client
                .request(&Request::Kill {
                    id: "keeps-alive".into()
                })
                .await
                .unwrap(),
            Response::Ok
        ));
        drop(client);
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("broker exits after its final terminal is killed")
            .unwrap();
    }

    fn open_cat(id: &str) -> Request {
        Request::Open {
            id: id.into(),
            kind: TerminalKind::Shell,
            command: "cat".into(),
            args: vec![],
            cwd: None,
            env: vec![],
            replay_bytes: None,
            push: None,
        }
    }

    /// HS2-H0WFJG: `retire_if_idle` never ends a terminal and never races another client.
    /// Long idle grace, so only an explicit retirement can end the serve task.
    #[tokio::test]
    async fn hs2_h0wfjg_retire_only_when_no_terminal_and_no_other_client() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let manager = Arc::new(TerminalManager::new());
        let task = tokio::spawn(serve_broker_with_idle(
            listener,
            "proj".into(),
            manager.clone(),
            Some(Duration::from_secs(3600)),
        ));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        // The identity names this process's build and counts hosted terminals.
        let Response::Identity { identity } = client.request(&Request::Identity).await.unwrap()
        else {
            panic!("identity reply expected");
        };
        assert_eq!(identity.pid, std::process::id());
        assert_eq!(
            identity.executable.as_deref(),
            std::env::current_exe()
                .ok()
                .map(|path| path.display().to_string())
                .as_deref()
        );
        assert_eq!(identity.terminals, 0);

        // A live terminal: refused, and the terminal keeps running.
        client.request(&open_cat("live")).await.unwrap();
        assert!(matches!(
            client.request(&Request::RetireIfIdle).await.unwrap(),
            Response::Busy { terminals: 1, .. }
        ));
        let Response::Identity { identity } = client.request(&Request::Identity).await.unwrap()
        else {
            panic!("identity reply expected");
        };
        assert_eq!(identity.terminals, 1);
        assert!(
            manager
                .get(&("proj".to_string(), "live".to_string()))
                .is_some_and(|t| t.is_alive())
        );
        assert!(!task.is_finished());

        // The terminal is gone, but another client is connected: still refused.
        assert!(matches!(
            client
                .request(&Request::Kill { id: "live".into() })
                .await
                .unwrap(),
            Response::Ok
        ));
        let other = BrokerClient::connect(&sock).await.unwrap();
        // The other connection is counted as soon as the serve loop accepts it.
        let mut refused = None;
        for _ in 0..40 {
            match client.request(&Request::RetireIfIdle).await.unwrap() {
                Response::Busy {
                    terminals: 0,
                    clients,
                } if clients >= 1 => {
                    refused = Some(clients);
                    break;
                }
                Response::Retired => panic!("retired while another client was connected"),
                _ => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
        assert_eq!(refused, Some(1));
        assert!(!task.is_finished());

        // Empty, refilled, then emptied again: only now does it retire.
        drop(other);
        let mut retired = false;
        for _ in 0..40 {
            match client.request(&Request::RetireIfIdle).await.unwrap() {
                Response::Retired => {
                    retired = true;
                    break;
                }
                Response::Busy { terminals: 0, .. } => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                other => panic!("unexpected reply {other:?}"),
            }
        }
        assert!(retired);
        drop(client);
        tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .expect("a retired broker stops serving")
            .unwrap();
    }

    #[tokio::test]
    async fn hs2_h0wfjg_an_embedded_broker_without_an_idle_lifetime_never_retires() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let task = tokio::spawn(serve_broker(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
        ));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        assert!(matches!(
            client.request(&Request::RetireIfIdle).await.unwrap(),
            Response::Busy { terminals: 0, .. }
        ));
        // The connection still serves requests afterwards.
        assert!(matches!(
            client.request(&Request::Ping).await.unwrap(),
            Response::Pong
        ));
        assert!(!task.is_finished());
        task.abort();
    }

    #[test]
    fn socket_cleanup_removes_the_socket_path_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("broker.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        drop(SocketCleanup::new(&socket));
        assert!(!socket.exists());
    }

    // ---- HS2-9R751Y: byte-encoding version skew ---------------------------------------

    async fn broker_with_cat(id: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(serve_broker(
            listener,
            "proj".into(),
            Arc::new(TerminalManager::new()),
        ));
        let mut client = BrokerClient::connect(&sock).await.unwrap();
        client
            .request(&Request::Open {
                id: id.into(),
                kind: TerminalKind::Shell,
                command: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
                replay_bytes: None,
                push: None,
            })
            .await
            .unwrap();
        client
            .request(&Request::Input {
                id: id.into(),
                data: b"seed\n".to_vec(),
            })
            .await
            .unwrap();
        (dir, sock)
    }

    /// A raw JSON-line peer: what a server older than the encoding sends and reads.
    struct RawPeer {
        lines: tokio::io::Lines<BufReader<OwnedReadHalf>>,
        writer: OwnedWriteHalf,
    }

    impl RawPeer {
        async fn connect(sock: &Path) -> Self {
            let (read, writer) = UnixStream::connect(sock).await.unwrap().into_split();
            Self {
                lines: BufReader::new(read).lines(),
                writer,
            }
        }

        async fn send(&mut self, line: &str) {
            self.writer.write_all(line.as_bytes()).await.unwrap();
            self.writer.write_all(b"\n").await.unwrap();
        }

        async fn next(&mut self) -> serde_json::Value {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
                .await
                .expect("line in time")
                .unwrap()
                .expect("open");
            serde_json::from_str(&line).unwrap()
        }

        /// Collect array-encoded output until `needle` appears.
        async fn read_array_output_until(&mut self, needle: &str) -> Vec<u8> {
            let mut acc = Vec::new();
            while !String::from_utf8_lossy(&acc).contains(needle) {
                let frame = self.next().await;
                if let Some(data) = frame.get("data") {
                    let bytes = data.as_array().expect("an old peer only ever sees arrays");
                    acc.extend(bytes.iter().map(|b| b.as_u64().unwrap() as u8));
                }
            }
            acc
        }
    }

    #[tokio::test]
    async fn an_old_server_without_an_encoding_gets_arrays_and_its_array_input_works() {
        let (_dir, sock) = broker_with_cat("legacy").await;
        let mut old = RawPeer::connect(&sock).await;
        old.send(r#"{"op":"read","id":"legacy"}"#).await;
        let read = old.next().await;
        assert!(read["scrollback"].is_array(), "{read}");

        let mut old = RawPeer::connect(&sock).await;
        old.send(r#"{"op":"attach","id":"legacy"}"#).await;
        old.read_array_output_until("seed").await;
        let input: Vec<u8> = b"old-input\n".to_vec();
        old.send(&format!(
            r#"{{"frame":"input","data":{}}}"#,
            serde_json::to_string(&input).unwrap()
        ))
        .await;
        old.read_array_output_until("old-input").await;
    }

    #[tokio::test]
    async fn a_new_server_streams_base64_and_switches_input_after_the_first_base64_frame() {
        let (_dir, sock) = broker_with_cat("compact").await;
        let mut stream = BrokerStream::open(&sock, "compact").await.unwrap();
        assert_eq!(stream.input_encoding(), BytesEncoding::Array);
        match stream.next().await.unwrap() {
            Some(StreamOut::Scrollback { data, .. }) => {
                assert_eq!(data.encoding(), BytesEncoding::Base64)
            }
            other => panic!("expected the replay first, got {other:?}"),
        }
        assert_eq!(stream.input_encoding(), BytesEncoding::Base64);
        stream.send_input(b"new-input\n".to_vec()).await.unwrap();
        let mut seen = Vec::new();
        assert!(wait_until_stream(&mut stream, &mut seen, "new-input", 5).await);

        // A new broker still decodes array input mid-stream (a peer that has not switched).
        stream
            .send(&StreamIn::Input {
                data: b"array-input\n".to_vec().into(),
            })
            .await
            .unwrap();
        assert!(wait_until_stream(&mut stream, &mut seen, "array-input", 5).await);
    }

    /// An old broker ignores the requested encoding and streams arrays. The new client
    /// decodes them and never sends it a base64 string it could not parse.
    #[tokio::test]
    async fn a_new_server_against_an_old_array_only_broker_keeps_input_as_arrays() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("old-broker.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let old_broker = tokio::spawn(async move {
            let (conn, _) = listener.accept().await.unwrap();
            let (read, mut write) = conn.into_split();
            let mut lines = BufReader::new(read).lines();
            let attach = lines.next_line().await.unwrap().unwrap();
            // The old broker's Request::Attach has only `id`; serde ignores the new field.
            #[derive(Deserialize)]
            #[serde(tag = "op", rename_all = "snake_case")]
            enum OldRequest {
                Attach { id: String },
            }
            let OldRequest::Attach { id } = serde_json::from_str(&attach).unwrap();
            assert_eq!(id, "t");
            write
                .write_all(b"{\"frame\":\"scrollback\",\"data\":[104,105]}\n")
                .await
                .unwrap();
            lines.next_line().await.unwrap().unwrap()
        });

        let mut stream = BrokerStream::open(&sock, "t").await.unwrap();
        match stream.next().await.unwrap() {
            Some(StreamOut::Scrollback { data, .. }) => {
                assert_eq!(
                    (&*data, data.encoding()),
                    (&b"hi"[..], BytesEncoding::Array)
                );
            }
            other => panic!("expected the replay, got {other:?}"),
        }
        assert_eq!(stream.input_encoding(), BytesEncoding::Array);
        stream.send_input(b"x".to_vec()).await.unwrap();
        let input: serde_json::Value = serde_json::from_str(&old_broker.await.unwrap()).unwrap();
        assert_eq!(input, serde_json::json!({"frame": "input", "data": [120]}));
    }
}

/// Kill, input, clear and size-claim transitions after Kill and while exiting (HS2-582G8R).
#[cfg(all(test, unix))]
#[path = "broker_transition_tests.rs"]
mod transition_tests;
