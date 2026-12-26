//! The host side of `ai_drive` (HS2-8Q4K4S): run a live trigger through an `ai_drive`
//! plugin process. The host keeps its connection registry, busy heartbeats, activity
//! mapping and interrupt control; the plugin starts the tool and streams the turn.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hotsheet_plugin_host::{CallStream, PluginHost};
use hotsheet_plugin_protocol::PluginError;
use hotsheet_plugin_protocol::ai_drive::method;
use hotsheet_plugin_protocol::v1::{self, ai_drive_run_item::Event};
use hotsheet_plugins::Plugin;

use super::wire;
use crate::drive::{DoneReason, TurnControl, TurnEvent, TurnHandle};
use crate::live::{ActivityMapping, LiveError, LiveTrigger, TurnDone, map_activity, pump_turn};
use crate::registry::{Connection, ConnectionRegistry};

type RunStream = CallStream<v1::AiDriveRunItem, v1::Empty>;

/// The environment a tool launched by this process would inherit: this process's own,
/// without the repository-locating and build-pin variables every launch removes
/// (HS2-J79CZF, HS2-CGVHTM). Variables whose name or value is not UTF-8 are left out.
pub fn launch_inherited_env() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| {
            !hotsheet_ticketing::git::REPOSITORY_ENV_VARS.contains(&name.as_str())
                && !name.starts_with(hotsheet_ticketing::git::BUILD_PIN_PREFIX)
        })
        .collect()
}

fn plugin_failure(drive_plugin: &str, error: &PluginError) -> LiveError {
    LiveError::Connect(drive_plugin.to_string(), error.message.clone())
}

/// How [`route_plugin_trigger`] ended.
#[derive(Debug)]
pub enum Routed {
    /// The plugin ran the turn, or reported why the turn could not start.
    Ran(Result<TurnDone, LiveError>),
    /// The plugin could not take the turn before anything started (it would not launch,
    /// or does not drive this declaration). Nothing was launched or registered, so the
    /// caller may run the turn another way (HS2-FDNC72).
    Unavailable(LiveError),
}

/// Drive one turn of `plugin` (an AI-tool plugin) through the registered `ai_drive` plugin
/// `drive_plugin`, with the same result, events and registry effects as
/// [`run_trigger_controlled`](crate::run_trigger_controlled) in process.
///
/// The shared permission bridge does not cross the plugin boundary yet: a trigger that
/// carries one for a transport that consults it is refused before anything starts.
pub fn run_plugin_trigger(
    host: &Arc<PluginHost>,
    drive_plugin: &str,
    plugin: &Plugin,
    t: &LiveTrigger,
    registry: &mut ConnectionRegistry,
    control: Option<&TurnControl>,
    on_event: &mut dyn FnMut(&TurnEvent),
) -> Result<TurnDone, LiveError> {
    match route_plugin_trigger(host, drive_plugin, plugin, t, registry, control, on_event) {
        Routed::Ran(result) => result,
        Routed::Unavailable(error) => Err(error),
    }
}

/// [`run_plugin_trigger`], telling apart a plugin that never took the turn
/// ([`Routed::Unavailable`]) from a turn it ran or refused (HS2-FDNC72).
pub fn route_plugin_trigger(
    host: &Arc<PluginHost>,
    drive_plugin: &str,
    plugin: &Plugin,
    t: &LiveTrigger,
    registry: &mut ConnectionRegistry,
    control: Option<&TurnControl>,
    on_event: &mut dyn FnMut(&TurnEvent),
) -> Routed {
    let Some(spec) = plugin.manifest.drive.as_ref() else {
        return Routed::Ran(Err(LiveError::NotDrivable(plugin.id().to_string())));
    };
    if t.permission_bridge.is_some() && matches!(spec.transport.as_str(), "app-server" | "acp") {
        return Routed::Unavailable(LiveError::Connect(
            drive_plugin.to_string(),
            "the permission bridge cannot reach an ai_drive plugin".to_string(),
        ));
    }
    let declaration = wire::declaration(plugin.id(), spec);
    let info = match host.call::<_, v1::AiDriveInfo>(
        drive_plugin,
        method::INFO.name(),
        &v1::AiDriveInfoRequest {
            drive: Some(declaration.clone()),
        },
        None,
    ) {
        Ok(info) => info,
        Err(error) if error.code == hotsheet_plugin_protocol::code::UNSUPPORTED => {
            return Routed::Unavailable(LiveError::NotDrivable(plugin.id().to_string()));
        }
        Err(error) => return Routed::Unavailable(plugin_failure(drive_plugin, &error)),
    };
    let Some(transport) = wire::parse_transport(&info.transport) else {
        return Routed::Unavailable(LiveError::Connect(
            drive_plugin.to_string(),
            format!("unknown drive transport {:?}", info.transport),
        ));
    };
    Routed::Ran(run_started(
        host,
        drive_plugin,
        plugin,
        t,
        registry,
        control,
        on_event,
        declaration,
        transport,
    ))
}

#[allow(
    clippy::too_many_arguments,
    reason = "HS2-FDNC72: the routed turn's inputs plus the plugin's Info answer"
)]
fn run_started(
    host: &Arc<PluginHost>,
    drive_plugin: &str,
    plugin: &Plugin,
    t: &LiveTrigger,
    registry: &mut ConnectionRegistry,
    control: Option<&TurnControl>,
    on_event: &mut dyn FnMut(&TurnEvent),
    declaration: v1::AiDriveDeclaration,
    transport: crate::drive::Transport,
) -> Result<TurnDone, LiveError> {
    let request = wire::run_request(declaration, t, &launch_inherited_env());
    let mut stream: RunStream = host
        .stream(drive_plugin, method::RUN.name(), &request, None)
        .map_err(|error| plugin_failure(drive_plugin, &error))?;

    let connection = || Connection {
        id: t.conn_id.clone(),
        project: t.cwd.display().to_string(),
        tool: plugin.id().to_string(),
        role: t.role,
        transport,
        pid: None,
        started_at_ms: t.now_ms,
    };
    // Until the turn is under way, the only items are `started` or a launch failure.
    match stream.next() {
        Some(Ok(v1::AiDriveRunItem {
            event: Some(Event::Started(_)),
        })) => {}
        Some(Ok(v1::AiDriveRunItem {
            event: Some(Event::Failed(failure)),
        })) => {
            if failure.registered {
                registry.register(connection());
            }
            let _ = stream.finish(); // the failure item already carries the outcome
            return Err(wire::live_error(failure));
        }
        Some(Ok(_)) => {
            return Err(LiveError::Connect(
                drive_plugin.to_string(),
                "the ai_drive plugin streamed an event before its turn started".to_string(),
            ));
        }
        Some(Err(error)) => return Err(plugin_failure(drive_plugin, &error)),
        None => {
            let error = stream
                .finish()
                .err()
                .unwrap_or_else(|| PluginError::internal("the turn ended before it started"));
            return Err(plugin_failure(drive_plugin, &error));
        }
    }
    let conn_id = registry.register(connection());
    registry.note_activity(&conn_id, t.now_ms);

    // A Stop reaches the plugin at once, from the requesting thread's side; the plugin's
    // own pump interrupts the tool and reports how the turn ended.
    let active = Arc::new(AtomicBool::new(true));
    if let Some(control) = control {
        let host = Arc::clone(host);
        let drive_plugin = drive_plugin.to_string();
        let connection_id = t.conn_id.clone();
        let active = Arc::clone(&active);
        control.on_interrupt(move || {
            if !active.load(Ordering::SeqCst) {
                return;
            }
            let host = Arc::clone(&host);
            let drive_plugin = drive_plugin.clone();
            let request = v1::AiDriveInterruptRequest {
                connection_id: connection_id.clone(),
            };
            // The wake must not block the requesting thread.
            std::thread::spawn(move || {
                // A lost plugin ends the turn on its own; the failure is only diagnostic.
                if let Err(error) = host.call::<_, v1::AiDriveInterruptReply>(
                    &drive_plugin,
                    method::INTERRUPT.name(),
                    &request,
                    None,
                ) {
                    tracing::debug!(plugin = %drive_plugin, code = %error.code, "ai_drive interrupt was not delivered");
                }
            });
        });
    }

    let mut turn = PluginTurn {
        stream: Some(stream),
        drive_plugin: drive_plugin.to_string(),
        done: None,
        finished: None,
    };
    let start = std::time::Instant::now();
    let base = t.now_ms;
    let mut clock = move || base + start.elapsed().as_millis() as u64;
    let activity = ActivityMapping::Declared(
        plugin
            .manifest
            .activity
            .as_ref()
            .map(|spec| spec.source.as_str()),
    );
    let mut capability_event = |event: &TurnEvent| map_activity(activity, event, on_event);
    let reason = pump_turn(
        &mut turn,
        &conn_id,
        registry,
        &mut clock,
        control,
        &mut capability_event,
    );
    active.store(false, Ordering::SeqCst);
    let finished = turn.finished.take();
    Ok(TurnDone {
        reason,
        session_id: finished.as_ref().and_then(|done| done.session_id.clone()),
        session_cost_usd: finished.and_then(|done| done.session_cost_usd),
    })
}

/// A running plugin turn as a streaming [`TurnHandle`]. It never interrupts on its own:
/// the plugin reports `Interrupted` when its drive acted on a Stop.
struct PluginTurn {
    stream: Option<RunStream>,
    drive_plugin: String,
    done: Option<DoneReason>,
    finished: Option<TurnDone>,
}

impl PluginTurn {
    fn end(&mut self, reason: DoneReason) -> Option<TurnEvent> {
        // After `finished` the plugin answers at once; a lost process ends the call too.
        if let Some(stream) = self.stream.take() {
            let _ = stream.finish(); // the outcome is already known; this only settles the call
        }
        self.done = Some(reason.clone());
        Some(TurnEvent::Done(reason))
    }

    fn lost(&mut self, message: String) -> Option<TurnEvent> {
        let message = format!("ai_drive plugin {}: {message}", self.drive_plugin);
        self.end(DoneReason::failed(-1, message))
    }
}

impl TurnHandle for PluginTurn {
    fn is_busy(&mut self) -> bool {
        self.done.is_none()
    }

    fn wait(&mut self) -> DoneReason {
        loop {
            match self.next_event() {
                Some(TurnEvent::Done(reason)) => return reason,
                Some(_) => {}
                None => {
                    return self
                        .done
                        .clone()
                        .unwrap_or_else(|| DoneReason::failed(-1, "the turn ended"));
                }
            }
        }
    }

    fn next_event(&mut self) -> Option<TurnEvent> {
        if self.done.is_some() {
            return None;
        }
        let item = self.stream.as_mut()?.next();
        match item {
            Some(Ok(v1::AiDriveRunItem {
                event: Some(Event::Finished(finished)),
            })) => {
                let finished = wire::turn_done(finished);
                let reason = finished.reason.clone();
                self.finished = Some(finished);
                self.end(reason)
            }
            Some(Ok(v1::AiDriveRunItem { event: Some(event) })) => match wire::turn_event(event) {
                Some(event) => Some(event),
                None => self.lost("streamed an out-of-order item".to_string()),
            },
            Some(Ok(v1::AiDriveRunItem { event: None })) => {
                self.lost("streamed an empty item".to_string())
            }
            Some(Err(error)) => self.lost(error.message),
            None => {
                let message = self
                    .stream
                    .take()
                    .and_then(|stream| stream.finish().err())
                    .map_or_else(
                        || "ended the turn without an outcome".to_string(),
                        |e| e.message,
                    );
                self.lost(message)
            }
        }
    }
}
