//! Drive transports the host does not build itself (HS2-45SNE9).
//!
//! The host builds the generic drive shapes: `spawn`, and `acp`, the open Agent Client
//! Protocol (docs/05 §5.5). A transport that only one tool speaks lives in a first-party
//! plugin crate, and that crate registers a [`ToolTransport`] here. The same code then
//! serves turns in the plugin executable and, as the in-process fallback, in a host
//! binary that links the crate and registers it (HS2-FDNC72's native fallback).
//!
//! This crate never names a tool. A transport that nothing registered is not drivable,
//! exactly like a transport that does not exist.

use std::any::Any;
use std::path::Path;
use std::sync::RwLock;

use hotsheet_plugins::{DriveSpec, Plugin};
use hotsheet_sync::RwLockExt;

use crate::drive::{Drive, DriveCtx, TurnControl};
use crate::live::{LiveError, LiveTrigger, TurnDone};
use crate::ports::ProcessSpawner;
use crate::procio::ProcessContext;

/// One live turn of a registered transport: the declaration, the trigger, and the host's
/// launch helpers.
pub struct LiveTurn<'a> {
    /// The AI-tool plugin id.
    pub tool: &'a str,
    /// The tool's `[drive]` declaration.
    pub spec: &'a DriveSpec,
    pub trigger: &'a LiveTrigger,
    /// The external Stop request, when the caller has one.
    pub control: Option<&'a TurnControl>,
    /// The tracked spawner a spawn-shaped launch goes through.
    pub spawner: &'a dyn ProcessSpawner,
    /// The process journal context for a process of `purpose`, when the trigger journals.
    pub process_context: &'a dyn Fn(hotsheet_process_journal::Purpose) -> Option<ProcessContext>,
}

/// Drives the connected turn: the host's registry, activity and event pump.
pub type DriveTurn<'a> = &'a mut dyn FnMut(&DriveCtx<'_>) -> Result<TurnDone, LiveError>;

/// What a transport may need to isolate a tool's own configuration home for a trigger.
pub struct LaunchHomeRequest<'a> {
    /// The tool name the trigger was prepared for; it is the MCP child's actor id.
    pub tool: &'a str,
    pub plugin: &'a Plugin,
    /// The store the tool works for, as the caller named it.
    pub store: &'a Path,
    /// The machine home the tool and its MCP child share (HS2-2KNVV0).
    pub hotsheet_home: &'a Path,
    /// The launch environment so far; a caller-pinned home wins.
    pub env: &'a [(String, String)],
    /// The trigger drives a shared daemon (HS2-B7C66H).
    pub shared_daemon: bool,
    /// A durable home for this trigger instead of a throwaway one.
    pub persistent_home: Option<&'a Path>,
    /// The signed-in home to copy credentials from; the tool's default when absent.
    pub source_home: Option<&'a Path>,
}

/// An isolated tool home: the environment that points the tool at it, and the value that
/// keeps it alive for every turn of the trigger.
pub struct LaunchHome {
    pub env: Vec<(String, String)>,
    pub guard: Box<dyn Any + Send + Sync>,
}

/// A drive transport served by a first-party plugin crate.
pub trait ToolTransport: Send + Sync {
    /// The `[drive] transport` name this serves.
    fn name(&self) -> &'static str;

    /// The drive for a declaration of this transport.
    fn drive(&self, spec: &DriveSpec) -> Box<dyn Drive>;

    /// Connect one live turn to the tool and drive it with `drive`, keeping the connection
    /// alive until the turn ends.
    fn run(&self, turn: LiveTurn<'_>, drive: DriveTurn<'_>) -> Result<TurnDone, LiveError>;

    /// The isolated home this transport's tool needs for a trigger, if any.
    fn launch_home(&self, _request: LaunchHomeRequest<'_>) -> anyhow::Result<Option<LaunchHome>> {
        Ok(None)
    }

    /// Whether the tool's MCP servers are isolated by [`Self::launch_home`] rather than by
    /// a project MCP config (`--mcp-config`).
    fn isolates_mcp(&self) -> bool {
        false
    }
}

static TRANSPORTS: RwLock<Vec<&'static dyn ToolTransport>> = RwLock::new(Vec::new());

/// Make `transport` drivable in this process. Registering a name again keeps the first.
pub fn register(transport: &'static dyn ToolTransport) {
    let mut transports = TRANSPORTS.write_or_recover();
    if !transports
        .iter()
        .any(|known| known.name() == transport.name())
    {
        transports.push(transport);
    }
}

/// The registered transport called `name`.
pub fn find(name: &str) -> Option<&'static dyn ToolTransport> {
    TRANSPORTS
        .read_or_recover()
        .iter()
        .copied()
        .find(|transport| transport.name() == name)
}

/// The names of the registered transports, in registration order.
pub fn registered() -> Vec<&'static str> {
    TRANSPORTS
        .read_or_recover()
        .iter()
        .map(|transport| transport.name())
        .collect()
}
