//! The `ai_drive` plugin capability (docs/38 §38.9, HS2-8Q4K4S).
//!
//! A tool's drive runs in a separate, runtime-loaded plugin process. [`AiDriveHandler`] is
//! the plugin side: the first-party `hs-ai-drive` executable serves the built-in drive
//! transports with it. [`run_plugin_trigger`] is the host side: it runs a live trigger
//! through the plugin host's supervisor, with the same events, outcome, connection registry
//! effects and interrupt behavior as the in-process
//! [`run_trigger_controlled`](crate::run_trigger_controlled).
//!
//! Nothing selects this path yet; route activation is the next extraction stage.

mod client;
mod serve;
mod wire;

pub use client::{launch_inherited_env, run_plugin_trigger};
pub use serve::AiDriveHandler;

/// The variables a plugin supervisor adds for its plugin (docs/38 §38.6). A drive plugin
/// removes them before it launches a tool, which never saw them in process.
pub const PLUGIN_ONLY_ENV: &[&str] = &[
    "HOTSHEET_PLUGIN_DATA_DIR",
    "HOTSHEET_PROVIDER_RATE_LIMIT_HOME",
];
