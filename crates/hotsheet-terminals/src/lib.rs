//! Hot Sheet 2 **terminal / PTY manager** (`docs/05` §5.4/§5.6, `docs/12` §12.2.1, HS2-10)
//! — nearly standalone (deps: `portable-pty`). Per-project PTYs with a scrollback ring,
//! multi-viewer sharing, environment scrubbing, and byte-stream **busy inference** (OSC 133
//! + a spinner hint) that feeds the connection registry.
//!
//! Built here: [`Terminal`] (one PTY session, with a live output fan-out via
//! [`Terminal::subscribe`]), [`TerminalManager`] (lazy per-project terminals),
//! [`BusyDetector`] + [`contains_spinner`], the [`OscScanner`] (OSC 7/8/9 cwd/hyperlink/
//! progress → [`TermState`]), the multi-viewer [`SizeArbiter`] (server-arbitrated,
//! focus-follows, leased — HS2-BD7Q74), and env [`scrub_env`]. The server wires the HTTP
//! routes (`/terminals` open/list, `/terminals/{id}` read/kill, `/terminals/{id}/input`) + the
//! live WS attach (`/terminals/{id}/attach`, which carries size claims + streams size
//! decisions) — HS2-A6R5QV/HS2-XTTTMV/HS2-BD7Q74. The detached broker keeps these sessions
//! alive across server stops/restarts and feeds busy state into the connection registry.

pub mod bootstrap;
pub mod broker;
#[cfg(unix)]
pub mod broker_socket;
pub mod busy;
pub mod env;
pub mod input_queue;
#[cfg(unix)]
pub mod launch_agent;
#[cfg(unix)]
pub mod launch_relay;
pub mod limits;
pub mod manager;
pub mod native_profile;
pub mod osc;
#[cfg(unix)]
mod pty_io;
pub mod sizing;
pub mod terminal;
pub mod viewer_output;
pub mod wire_bytes;

pub use bootstrap::BootstrapHealth;
pub use broker::{
    BrokerClient, BrokerIdentity, BrokerPushState, BrokerStream, BrokerStreamReader,
    BrokerStreamWriter, BrokerTermInfo, DEFAULT_IDLE_GRACE, Request as BrokerRequest,
    Response as BrokerResponse, STARTUP_STDERR_ENV, SocketCleanup, StreamIn, StreamOut,
    run_broker_process,
};
#[cfg(unix)]
pub use broker::{serve_broker, serve_broker_with_idle};
pub use busy::{Activity, BusyDetector, contains_spinner};
pub use env::scrub_env;
pub use input_queue::INPUT_BUDGET_BYTES;
pub use limits::{REPLAY_BYTES_BOUNDS, physical_memory_bytes};
pub use manager::{TermKey, TerminalManager};
pub use osc::{OscScanner, TermState};
pub use sizing::{Decision, SizeArbiter, SizeClaimOwner, SizePolicy, ViewportClaim};
pub use terminal::{
    PTY_BACKEND, ProcessProvenance, Replay, SCROLLBACK_BYTES, StreamPosition, TermError, TermSpec,
    Terminal, TerminalKind, is_replay_rewritten, replay_after, replay_suffix,
};
pub use viewer_output::{
    MAX_COALESCED_BYTES, PendingOutput, VIEWER_QUEUE_FRAMES, ViewerClosed, ViewerFrame,
    pump_viewer_output,
};
pub use wire_bytes::{BytesEncoding, WireBytes};
