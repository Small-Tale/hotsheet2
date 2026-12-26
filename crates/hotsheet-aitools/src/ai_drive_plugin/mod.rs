//! The `ai_drive` plugin capability (docs/38 §38.9, HS2-8Q4K4S).
//!
//! A tool's drive runs in a separate, runtime-loaded plugin process. The plugin side, and
//! the first-party `hs-ai-drive` executable, live in `hotsheet-ai-drive` (HS2-45SNE9).
//! [`run_plugin_trigger`] is the host side: it runs a live trigger
//! through the plugin host's supervisor, with the same events, outcome, connection registry
//! effects and interrupt behavior as the in-process
//! [`run_trigger_controlled`](crate::run_trigger_controlled).
//!
//! [`AiDriveRoute`] selects this path for `claude-channel` turns (HS2-FDNC72) and Codex
//! `app-server` turns (HS2-MP8ZRQ) once the packaged `ai-drive` plugin is approved; every
//! other turn keeps the native drive. A turn's approvals are decided by the host's shared
//! permission bridge over `AnswerPermission`.
//!
//! The usage readers (HS2-K6GW4E) route through the same approved package; their host-side
//! routing lives with the readers in `hotsheet-ai-drive`.

mod client;
mod route;
/// The wire conversions both sides share (HS2-45SNE9: the plugin side is another crate).
#[doc(hidden)]
pub mod wire;

pub use client::{Routed, launch_inherited_env, route_plugin_trigger, run_plugin_trigger};
pub use route::AiDriveRoute;

/// The variables a plugin supervisor adds for its plugin (docs/38 §38.6). A drive plugin
/// removes them before it launches a tool, which never saw them in process.
pub const PLUGIN_ONLY_ENV: &[&str] = &[
    "HOTSHEET_PLUGIN_DATA_DIR",
    "HOTSHEET_PROVIDER_RATE_LIMIT_HOME",
];
