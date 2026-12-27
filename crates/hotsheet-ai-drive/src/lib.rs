//! Hot Sheet 2's first-party `ai_drive` plugin crate (docs/38 §38.9, docs/05 §5.5).
//!
//! The tool- and provider-specific code that HS2-45SNE9 moved out of the host crate
//! `hotsheet-aitools`:
//!
//! - the drives only one tool speaks: Claude's stream-json channel ([`claude`]) and the
//!   Codex app-server ([`codex`], [`appserver`]), with the isolated `CODEX_HOME`
//!   ([`codex_home`]);
//! - the readers of those tools' own session files ([`claude_transcript_usage`],
//!   [`codex_rollout_watch`], [`claude_status_line`]) and their host-side routing through
//!   the approved package ([`UsageReaders`]), which `install()` registers as the host's
//!   `hotsheet_aitools::session_follow` follows (HS2-9ZZ01R);
//! - session push into a running tool ([`session_push`]) and the provider billing clients
//!   ([`anthropic_billing`], [`openai_billing`]), which `install()` registers as the host's
//!   `hotsheet_aitools::billing_share` clients (HS2-RR7J5R), and the Codex account readings
//!   (`hotsheet_aitools::account_readings`, HS2-9ZZ01R);
//! - the plugin side of the `ai_drive` capability ([`AiDriveHandler`]), served by the
//!   `hs-ai-drive` executable.
//!
//! Both the plugin executable and the host binaries link it. A host binary calls
//! [`install`] to register the Claude-channel and app-server transports with the host's
//! generic [`hotsheet_aitools::tool_transport`] registry, which keeps FDNC72's native
//! in-process fallback. `hotsheet-aitools` itself never names a tool (HS2-WXBD02).

pub mod activity_sources;
pub mod anthropic_billing;
pub mod appserver;
mod billing;
pub mod claude;
pub mod claude_status_line;
pub mod claude_transcript_usage;
pub mod codex;
pub mod codex_home;
pub mod codex_rollout_watch;
pub mod codex_subagent_rollouts;
pub mod openai_billing;
mod reader_wire;
mod readers;
mod serve;
mod session_conversations;
mod session_follows;
pub mod session_push;
mod transports;

/// HS2-JP9ZBH (HS2-9GGNQQ): the FSEvents round-trip pre-flight of the real-stream smoke test.
#[cfg(test)]
#[path = "../../test-support/fsevents_preflight.rs"]
mod fsevents_preflight;

#[cfg(test)]
mod drive_tests;
#[cfg(test)]
mod safe_trigger_tests;

pub use appserver::AppServerDrive;
pub use claude::{
    ChannelTiming, ClaudeChannel, ClaudeChannelDrive, ClaudeStreamSpawnOptions,
    ClaudeStreamTransport, claude_result_usage, claude_stream_events,
};
pub use codex::{
    CodexAppServer, CodexDaemonService, ProxyTransport, StdioTransport, UdsWsTransport,
    codex_control_socket_path, ensure_codex_daemon, ensure_codex_daemon_in,
    ensure_codex_daemon_launched, notification_usage as codex_notification_usage,
    stop_codex_daemon_in, turn_usage as codex_turn_usage,
};
pub use readers::UsageReaders;
pub use serve::AiDriveHandler;
pub use transports::install;
