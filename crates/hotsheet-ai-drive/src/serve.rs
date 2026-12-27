//! The plugin side of `ai_drive` (HS2-8Q4K4S): serve a turn with the same drive code the
//! host runs in process, streaming each event and the outcome over the plugin protocol.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hotsheet_plugin_protocol::ai_drive::{self, method};
use hotsheet_plugin_protocol::serve::{CallContext, Handler};
use hotsheet_plugin_protocol::{Payload, PluginError, v1};
use hotsheet_sync::LockExt;

use crate::reader_wire;
use hotsheet_aitools::ai_drive_plugin::wire;
use hotsheet_aitools::drive::TurnControl;
use hotsheet_aitools::host::drive_for_spec;
use hotsheet_aitools::live::{ActivityMapping, permission_timeout, run_declared};
use hotsheet_aitools::permission::{Scope, SharedPermissionBridge};
use hotsheet_aitools::registry::ConnectionRegistry;

/// How long a plugin-local connection counts as busy after its last event. The host keeps
/// the authoritative registry; this one only lets the shared trigger code run unchanged.
const LOCAL_BUSY_WINDOW_MS: u64 = 30_000;

/// How much longer than the host a plugin-side approval waits (HS2-MP8ZRQ). The host's
/// answer decides; this only ends a wait whose host has gone silent.
const HOST_ANSWER_GRACE: Duration = Duration::from_secs(60);

/// Answers `ai_drive.Info`, `ai_drive.Run`, `ai_drive.Interrupt` and
/// `ai_drive.AnswerPermission` with the built-in drive transports.
pub struct AiDriveHandler {
    /// The running turns, by connection id.
    turns: Mutex<HashMap<String, RunningTurn>>,
}

impl Default for AiDriveHandler {
    /// A handler whose process can drive this crate's transports (HS2-45SNE9).
    fn default() -> Self {
        crate::install();
        Self {
            turns: Mutex::default(),
        }
    }
}

struct RunningTurn {
    control: TurnControl,
    /// The turn's forwarding bridge when the host has a real one (HS2-MP8ZRQ).
    permissions: Option<Arc<SharedPermissionBridge>>,
}

/// A bridge with no rules of its own, so every approval of the turn waits: its pending
/// hook streams the request to the host, and its removed hook (a cancel or an expiry)
/// tells the host the tool no longer waits. `AnswerPermission` resolves it.
fn forwarding_bridge(ctx: &CallContext) -> Arc<SharedPermissionBridge> {
    let bridge = Arc::new(SharedPermissionBridge::default());
    let sender = ctx.item_sender();
    bridge.set_on_pending(move |request| {
        // A send fails only once the host has gone; the call's cancel then ends the turn.
        let _ = sender.send_item(&wire::permission_request_item(request));
    });
    let sender = ctx.item_sender();
    bridge.set_on_removed(move |request| {
        // As above: a host that has gone needs no withdrawal.
        let _ = sender.send_item(&wire::permission_withdrawn_item(request.id));
    });
    bridge
}

impl AiDriveHandler {
    fn info(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::AiDriveInfoRequest = ai_drive::decode(request)?;
        let declaration = request
            .drive
            .ok_or_else(|| PluginError::invalid_argument("missing drive declaration"))?;
        let spec = wire::drive_spec(&declaration).map_err(PluginError::invalid_argument)?;
        let drive = drive_for_spec(&spec)
            .ok_or_else(|| PluginError::unsupported(&declaration.transport))?;
        Ok(ctx.reply(&v1::AiDriveInfo {
            transport: wire::transport_name(drive.info().transport).to_string(),
            supports_interrupt: drive.supports_interrupt(),
        }))
    }

    fn run(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::AiDriveRunRequest = ai_drive::decode(request)?;
        let declaration = request
            .drive
            .clone()
            .ok_or_else(|| PluginError::invalid_argument("missing drive declaration"))?;
        let spec = wire::drive_spec(&declaration).map_err(PluginError::invalid_argument)?;
        let mut trigger = wire::live_trigger(&request).map_err(PluginError::invalid_argument)?;
        let control = TurnControl::default();
        // Without a host bridge the drive declines every approval itself (HS2-0G1FP6).
        let permissions = request.permission_bridge.then(|| forwarding_bridge(ctx));
        if permissions.is_some() {
            trigger.permission_timeout =
                Some(permission_timeout(&trigger).saturating_add(HOST_ANSWER_GRACE));
        }
        trigger.permission_bridge = permissions.clone();
        {
            let mut turns = self.turns.lock_or_recover();
            if turns.contains_key(&trigger.conn_id) {
                return Err(PluginError::new(
                    hotsheet_plugin_protocol::code::CONFLICT,
                    "a turn of this connection is already running",
                ));
            }
            turns.insert(
                trigger.conn_id.clone(),
                RunningTurn {
                    control: control.clone(),
                    permissions,
                },
            );
        }
        // A host that abandons the call (its own stop, or its process ending) still stops
        // the tool when the drive can be interrupted.
        let abandoned = control.clone();
        ctx.on_cancel(move || abandoned.request_interrupt());
        let mut registry = ConnectionRegistry::new(LOCAL_BUSY_WINDOW_MS);
        // A send fails only once the host has gone; the cancel above then ends the turn.
        let send = |item: &v1::AiDriveRunItem| {
            let _ = ctx.send_item(item); // the host has gone; the cancel ends the turn
        };
        // The control is always present: a cancel or an Interrupt must reach the turn.
        let outcome = run_declared(
            &declaration.tool_id,
            &spec,
            ActivityMapping::Unmapped,
            &trigger,
            &mut registry,
            Some(&control),
            &mut || {
                send(&v1::AiDriveRunItem {
                    event: Some(v1::ai_drive_run_item::Event::Started(v1::Empty {})),
                });
            },
            &mut |event| {
                if let Some(item) = wire::event_item(event) {
                    send(&item);
                }
            },
        );
        self.turns.lock_or_recover().remove(&trigger.conn_id);
        match outcome {
            Ok(done) => send(&wire::finished_item(&done)),
            Err(error) => send(&wire::failure_item(
                &error,
                registry.get(&trigger.conn_id).is_some(),
            )),
        }
        Ok(ctx.reply(&v1::Empty {}))
    }

    fn interrupt(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::AiDriveInterruptRequest = ai_drive::decode(request)?;
        let control = self
            .turns
            .lock_or_recover()
            .get(&request.connection_id)
            .map(|turn| turn.control.clone());
        if let Some(control) = &control {
            control.request_interrupt();
        }
        Ok(ctx.reply(&v1::AiDriveInterruptReply {
            found: control.is_some(),
        }))
    }
}

impl AiDriveHandler {
    fn answer_permission(
        &self,
        request: &Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        let answer: v1::AiDrivePermissionAnswer = ai_drive::decode(request)?;
        let bridge = self
            .turns
            .lock_or_recover()
            .get(&answer.connection_id)
            .and_then(|turn| turn.permissions.clone());
        // Once: the host decides scope and remembers rules; the tool sees one decision.
        let found = bridge.is_some_and(|bridge| {
            bridge
                .resolve(
                    answer.request_id,
                    wire::parse_decision(&answer.decision),
                    Scope::Once,
                )
                .is_some()
        });
        Ok(ctx.reply(&v1::AiDrivePermissionAnswerReply { found }))
    }
}

/// The usage and transcript readers (HS2-K6GW4E): stateless reads of the tool's own files
/// with the in-process code, from the cursor and state the host sends. `None` for any other
/// method.
fn read_usage(
    name: &str,
    request: &Payload,
    ctx: &CallContext,
) -> Option<Result<Payload, PluginError>> {
    use crate::claude_status_line::parse_status_line;
    use crate::claude_transcript_usage::{read_transcript_rows, subagent_transcripts};
    use crate::codex_rollout_watch::read_rollout_signals;
    use crate::codex_subagent_rollouts::read_thread_links;
    let reply = if name == method::READ_CLAUDE_TRANSCRIPT.name() {
        ai_drive::decode::<v1::AiDriveTranscriptRead>(request).map(|read| {
            ctx.reply(&reader_wire::transcript_rows(&read_transcript_rows(
                std::path::Path::new(&read.path),
                read.offset,
                read.sidechain,
            )))
        })
    } else if name == method::LIST_CLAUDE_SUBAGENTS.name() {
        ai_drive::decode::<v1::AiDriveSubagentList>(request).map(|list| {
            ctx.reply(&reader_wire::subagents(&subagent_transcripts(
                std::path::Path::new(&list.transcript),
            )))
        })
    } else if name == method::READ_CODEX_ROLLOUT.name() {
        ai_drive::decode::<v1::AiDriveRolloutRead>(request).and_then(|read| {
            let live_after = reader_wire::live_after(read.live_after_unix_nanos)
                .map_err(PluginError::invalid_argument)?;
            Ok(
                ctx.reply(&reader_wire::rollout_signals(&read_rollout_signals(
                    std::path::Path::new(&read.path),
                    &read.session,
                    live_after,
                    read.offset,
                    reader_wire::rollout_state_from(read.state),
                ))),
            )
        })
    } else if name == method::READ_CODEX_THREAD_LINKS.name() {
        ai_drive::decode::<v1::AiDriveThreadLinkRead>(request).map(|read| {
            let paths: Vec<std::path::PathBuf> =
                read.paths.iter().map(std::path::PathBuf::from).collect();
            ctx.reply(&reader_wire::thread_links(
                &read.paths,
                &read_thread_links(&paths),
            ))
        })
    } else if name == method::PARSE_CLAUDE_STATUS_LINE.name() {
        ai_drive::decode::<v1::AiDriveStatusLine>(request).and_then(|line| {
            let report_json = parse_status_line(&line.input, line.observed_at_ms)
                .map(|report| serde_json::to_string(&report))
                .transpose()
                .map_err(|_| PluginError::internal("the status-line report did not encode"))?;
            Ok(ctx.reply(&v1::AiDriveStatusLineReading { report_json }))
        })
    } else {
        return None;
    };
    Some(reply)
}

impl Handler for AiDriveHandler {
    fn call(
        &self,
        name: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::INFO.name() {
            self.info(&request, ctx)
        } else if name == method::RUN.name() {
            self.run(&request, ctx)
        } else if name == method::INTERRUPT.name() {
            self.interrupt(&request, ctx)
        } else if name == method::ANSWER_PERMISSION.name() {
            self.answer_permission(&request, ctx)
        } else if let Some(reply) = read_usage(name, &request, ctx) {
            reply
        } else {
            Err(PluginError::unsupported(name))
        }
    }
}
