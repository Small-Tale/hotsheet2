//! Where a tool's usage and transcript readers run (HS2-K6GW4E).
//!
//! The host follows a hosted terminal's Claude transcript and Codex rollout and reads the
//! Claude status line. Reading those files is tool-specific, so with the packaged
//! `ai-drive` plugin approved each read is one stateless `ai_drive` call: the host sends
//! its cursor (and the rollout's reader state) and gets typed rows or signals back. The
//! host keeps the file watchers, every cursor, pricing, metrics storage and attribution.
//! Without an approved package, and for any one call the plugin cannot answer, the same
//! read runs in process with the same inputs, so the result never differs and a follow
//! never ends because the plugin did.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hotsheet_plugin_protocol::ai_drive::method;
use hotsheet_plugin_protocol::v1;
use time::OffsetDateTime;

use crate::claude_status_line::{ClaudeStatusLineReport, parse_status_line};
use crate::claude_transcript_usage::{TranscriptRead, read_transcript_rows, subagent_transcripts};
use crate::codex_rollout_watch::{RolloutRead, RolloutState, read_rollout_signals};
use crate::codex_subagent_rollouts::{ThreadLinkRead, read_thread_links};
use crate::reader_wire as wire;
use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;

/// The readers a follow uses: in process, or the approved `ai-drive` plugin.
#[derive(Clone, Default)]
pub struct UsageReaders {
    plugin: Option<PluginReaders>,
}

#[derive(Clone)]
struct PluginReaders {
    route: AiDriveRoute,
    /// One warning per follow when the plugin cannot answer, not one per wake.
    warned: Arc<AtomicBool>,
}

impl std::fmt::Debug for UsageReaders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsageReaders")
            .field("plugin", &self.plugin.is_some())
            .finish()
    }
}

impl UsageReaders {
    /// Every read in process.
    pub fn native() -> Self {
        Self::default()
    }

    /// Reads through `route` when its package is runnable and matches a machine approval
    /// now ([`AiDriveRoute::admit_package`]); in process otherwise, with a debug diagnostic
    /// saying why. A follow decides once, when it starts.
    pub fn admitted(route: Option<&AiDriveRoute>) -> Self {
        let Some(route) = route else {
            return Self::native();
        };
        match route.admit_package() {
            Ok(()) => Self {
                plugin: Some(PluginReaders {
                    route: route.clone(),
                    warned: Arc::default(),
                }),
            },
            Err(why) => {
                tracing::debug!(%why, "usage readers stay in process");
                Self::native()
            }
        }
    }

    /// Whether reads go to the plugin.
    pub fn uses_plugin(&self) -> bool {
        self.plugin.is_some()
    }

    /// One read through the plugin; `None` (after a warning) when the plugin cannot
    /// answer, so the caller reads in process. `attempt` returns `None` when the request
    /// cannot be put on the wire (a path that is not UTF-8).
    fn call<T>(
        &self,
        name: &str,
        attempt: impl FnOnce(&AiDriveRoute) -> Option<Result<T, String>>,
    ) -> Option<T> {
        let plugin = self.plugin.as_ref()?;
        match attempt(&plugin.route)? {
            Ok(answer) => Some(answer),
            Err(why) => {
                if !plugin.warned.swap(true, Ordering::SeqCst) {
                    tracing::warn!(%why, method = name, "ai_drive reader failed; reading in process");
                }
                None
            }
        }
    }

    /// [`read_transcript_rows`], through the plugin when admitted.
    pub fn read_claude_transcript(
        &self,
        path: &Path,
        offset: u64,
        sidechain: bool,
    ) -> std::io::Result<TranscriptRead> {
        let name = method::READ_CLAUDE_TRANSCRIPT.name();
        self.call(name, |route| {
            let request = v1::AiDriveTranscriptRead {
                path: wire::path_text(path)?,
                offset,
                sidechain,
            };
            Some(
                route
                    .host()
                    .call::<_, v1::AiDriveTranscriptRows>(route.plugin_id(), name, &request, None)
                    .map_err(|error| error.to_string())
                    .and_then(wire::transcript_read),
            )
        })
        .unwrap_or_else(|| read_transcript_rows(path, offset, sidechain))
    }

    /// [`subagent_transcripts`], through the plugin when admitted.
    pub fn claude_subagent_transcripts(&self, transcript: &Path) -> Vec<(String, PathBuf)> {
        let name = method::LIST_CLAUDE_SUBAGENTS.name();
        self.call(name, |route| {
            let request = v1::AiDriveSubagentList {
                transcript: wire::path_text(transcript)?,
            };
            Some(
                route
                    .host()
                    .call::<_, v1::AiDriveSubagents>(route.plugin_id(), name, &request, None)
                    .map(wire::subagents_from)
                    .map_err(|error| error.to_string()),
            )
        })
        .unwrap_or_else(|| subagent_transcripts(transcript))
    }

    /// [`read_rollout_signals`], through the plugin when admitted.
    pub fn read_codex_rollout(
        &self,
        path: &Path,
        session: &str,
        live_after: OffsetDateTime,
        offset: u64,
        state: &RolloutState,
    ) -> std::io::Result<RolloutRead> {
        let name = method::READ_CODEX_ROLLOUT.name();
        self.call(name, |route| {
            let request = v1::AiDriveRolloutRead {
                path: wire::path_text(path)?,
                session: session.to_owned(),
                live_after_unix_nanos: wire::unix_nanos(live_after)?,
                offset,
                state: Some(wire::rollout_state(state)),
            };
            Some(
                route
                    .host()
                    .call::<_, v1::AiDriveRolloutSignals>(route.plugin_id(), name, &request, None)
                    .map_err(|error| error.to_string())
                    .and_then(wire::rollout_read),
            )
        })
        .unwrap_or_else(|| read_rollout_signals(path, session, live_after, offset, state.clone()))
    }

    /// [`read_thread_links`], through the plugin when admitted (HS2-R3Y8Z7): one link per
    /// path, in order.
    pub fn read_codex_thread_links(&self, paths: &[PathBuf]) -> Vec<ThreadLinkRead> {
        let name = method::READ_CODEX_THREAD_LINKS.name();
        self.call(name, |route| {
            let request = v1::AiDriveThreadLinkRead {
                paths: paths
                    .iter()
                    .map(|path| wire::path_text(path))
                    .collect::<Option<_>>()?,
            };
            Some(
                route
                    .host()
                    .call::<_, v1::AiDriveThreadLinks>(route.plugin_id(), name, &request, None)
                    .map_err(|error| error.to_string())
                    .and_then(|links| wire::thread_links_from(links, paths.len())),
            )
        })
        .unwrap_or_else(|| read_thread_links(paths))
    }

    /// [`parse_status_line`], through the plugin when admitted.
    pub fn parse_claude_status_line(
        &self,
        input: &[u8],
        observed_at_ms: u64,
    ) -> Option<ClaudeStatusLineReport> {
        let name = method::PARSE_CLAUDE_STATUS_LINE.name();
        self.call(name, |route| {
            let request = v1::AiDriveStatusLine {
                input: input.to_vec(),
                observed_at_ms,
            };
            Some(
                route
                    .host()
                    .call::<_, v1::AiDriveStatusLineReading>(
                        route.plugin_id(),
                        name,
                        &request,
                        None,
                    )
                    .map_err(|error| error.to_string())
                    .and_then(|reading| {
                        reading
                            .report_json
                            .map(|json| {
                                serde_json::from_str::<ClaudeStatusLineReport>(&json)
                                    .map_err(|error| format!("bad status-line report: {error}"))
                            })
                            .transpose()
                    }),
            )
        })
        .unwrap_or_else(|| parse_status_line(input, observed_at_ms))
    }
}
