//! The host side of `ai_drive` (HS2-8Q4K4S): run a live trigger through an `ai_drive`
//! plugin process. The host keeps its connection registry, busy heartbeats, activity
//! mapping and interrupt control; the plugin starts the tool and streams the turn.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hotsheet_plugin_host::{CallStream, PluginHost};
use hotsheet_plugin_protocol::PluginError;
use hotsheet_plugin_protocol::ai_drive::method;
use hotsheet_plugin_protocol::v1::{self, ai_drive_run_item::Event};
use hotsheet_plugins::Plugin;

use super::wire;
use crate::drive::{DoneReason, TurnControl, TurnEvent, TurnHandle};
use crate::live::{
    ActivityMapping, LiveError, LiveTrigger, TurnDone, map_activity, permission_project,
    permission_timeout, pump_turn,
};
use crate::permission::{Decision, PermissionAsk, SharedPermissionBridge};
use crate::registry::{Connection, ConnectionRegistry};
use hotsheet_sync::LockExt;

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
/// A trigger's shared permission bridge stays in the host: each approval the plugin
/// streams is asked through it, blocking as in process, and answered with
/// `AnswerPermission` (HS2-MP8ZRQ). Without a bridge the plugin declines approvals itself.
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
    // A Codex approval can be raised as soon as the turn is sent, so it may arrive before
    // `started` (HS2-MP8ZRQ).
    let asks = HostAsks::new(host, drive_plugin, t);
    // Until the turn is under way, the only other items are `started` or a launch failure.
    let first = loop {
        match stream.next() {
            Some(Ok(v1::AiDriveRunItem {
                event: Some(Event::PermissionRequest(request)),
            })) => asks.ask(request),
            Some(Ok(v1::AiDriveRunItem {
                event: Some(Event::PermissionWithdrawn(withdrawn)),
            })) => asks.withdraw(withdrawn.request_id),
            item => break item,
        }
    };
    match first {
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
        asks,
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
    asks: HostAsks,
}

/// The host's side of a plugin turn's approvals (HS2-MP8ZRQ). Each request is asked
/// through the host's shared permission bridge on its own thread, so the turn's stream
/// keeps flowing while a person decides, and the decision goes back with
/// `AnswerPermission`. The host scopes every ask to its own project and connection.
struct HostAsks {
    host: Arc<PluginHost>,
    drive_plugin: String,
    connection_id: String,
    policy: Option<AskPolicy>,
    /// The plugin's request ids still being decided.
    pending: Arc<Mutex<HashMap<u64, AskState>>>,
}

#[derive(Clone)]
struct AskPolicy {
    bridge: Arc<SharedPermissionBridge>,
    project: String,
    timeout: std::time::Duration,
}

#[derive(Default)]
struct AskState {
    /// The host bridge's id once the ask is waiting for a person.
    host_id: Option<u64>,
    /// The tool stopped waiting: the ask is withdrawn and gets no answer.
    withdrawn: bool,
}

impl HostAsks {
    fn new(host: &Arc<PluginHost>, drive_plugin: &str, t: &LiveTrigger) -> Self {
        Self {
            host: Arc::clone(host),
            drive_plugin: drive_plugin.to_string(),
            connection_id: t.conn_id.clone(),
            policy: t.permission_bridge.as_ref().map(|bridge| AskPolicy {
                bridge: Arc::clone(bridge),
                project: permission_project(t),
                timeout: permission_timeout(t),
            }),
            pending: Arc::default(),
        }
    }

    /// Decide `request` off the stream's thread and answer the plugin.
    fn ask(&self, request: v1::AiDrivePermissionRequest) {
        let answer = AnswerTo {
            host: Arc::clone(&self.host),
            drive_plugin: self.drive_plugin.clone(),
            connection_id: self.connection_id.clone(),
            request_id: request.request_id,
        };
        let Some(policy) = self.policy.clone() else {
            // The plugin was told there is no bridge; never grant what nobody was asked.
            std::thread::spawn(move || answer.send(Decision::Deny));
            return;
        };
        if self
            .pending
            .lock_or_recover()
            .insert(request.request_id, AskState::default())
            .is_some()
        {
            tracing::debug!(plugin = %answer.drive_plugin, "ai_drive repeated a permission request id");
            return;
        }
        let pending = Arc::clone(&self.pending);
        let connection = self.connection_id.clone();
        std::thread::spawn(move || {
            let decision = policy.bridge.request_blocking_timeout_with_pending(
                PermissionAsk {
                    project: policy.project.clone(),
                    connection,
                    tool: request.tool,
                    action: request.action,
                    agent: request.agent,
                },
                policy.timeout,
                Decision::Deny,
                |host_id| {
                    let withdrawn = {
                        let mut pending = pending.lock_or_recover();
                        let state = pending.entry(request.request_id).or_default();
                        state.host_id = Some(host_id);
                        state.withdrawn
                    };
                    if withdrawn {
                        policy.bridge.cancel(host_id);
                    }
                },
                |_| {},
            );
            let withdrawn = pending
                .lock_or_recover()
                .remove(&request.request_id)
                .is_some_and(|state| state.withdrawn);
            if !withdrawn {
                answer.send(decision);
            }
        });
    }

    /// The tool no longer waits on `request_id`: withdraw the host's ask.
    fn withdraw(&self, request_id: u64) {
        let host_id = {
            let mut pending = self.pending.lock_or_recover();
            let Some(state) = pending.get_mut(&request_id) else {
                return; // already decided and answered
            };
            state.withdrawn = true;
            state.host_id
        };
        if let (Some(policy), Some(host_id)) = (&self.policy, host_id) {
            policy.bridge.cancel(host_id);
        }
    }

    /// The turn ended: nothing waits on its asks any more.
    fn withdraw_all(&self) {
        let ids: Vec<u64> = self.pending.lock_or_recover().keys().copied().collect();
        for id in ids {
            self.withdraw(id);
        }
    }
}

impl Drop for HostAsks {
    fn drop(&mut self) {
        self.withdraw_all();
    }
}

/// Where one decision goes back to.
struct AnswerTo {
    host: Arc<PluginHost>,
    drive_plugin: String,
    connection_id: String,
    request_id: u64,
}

impl AnswerTo {
    fn send(self, decision: Decision) {
        let answer = v1::AiDrivePermissionAnswer {
            connection_id: self.connection_id,
            request_id: self.request_id,
            decision: wire::decision_name(decision).to_string(),
        };
        // A turn that ended or a lost plugin no longer waits; the failure is diagnostic.
        match self.host.call::<_, v1::AiDrivePermissionAnswerReply>(
            &self.drive_plugin,
            method::ANSWER_PERMISSION.name(),
            &answer,
            None,
        ) {
            Ok(reply) if !reply.found => {
                tracing::debug!(plugin = %self.drive_plugin, "ai_drive permission answer arrived after the tool stopped waiting");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(plugin = %self.drive_plugin, code = %error.code, "ai_drive permission answer was not delivered");
            }
        }
    }
}

impl PluginTurn {
    fn end(&mut self, reason: DoneReason) -> Option<TurnEvent> {
        self.asks.withdraw_all();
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
        loop {
            let item = self.stream.as_mut()?.next();
            match item {
                Some(Ok(v1::AiDriveRunItem {
                    event: Some(Event::PermissionRequest(request)),
                })) => self.asks.ask(request),
                Some(Ok(v1::AiDriveRunItem {
                    event: Some(Event::PermissionWithdrawn(withdrawn)),
                })) => self.asks.withdraw(withdrawn.request_id),
                item => return self.on_item(item),
            }
        }
    }
}

impl PluginTurn {
    fn on_item(
        &mut self,
        item: Option<Result<v1::AiDriveRunItem, PluginError>>,
    ) -> Option<TurnEvent> {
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use hotsheet_plugin_host::HostConfig;

    use super::*;
    use crate::permission::Request;
    use crate::registry::Role;

    const WAIT: Duration = Duration::from_secs(10);

    fn trigger(bridge: Option<Arc<SharedPermissionBridge>>) -> LiveTrigger {
        LiveTrigger {
            cwd: "/work".into(),
            prompt: String::new(),
            model: None,
            effort: None,
            role: Role::Main,
            conn_id: "conn-w".into(),
            resume: None,
            session_cost_baseline_usd: None,
            mcp_config: None,
            permission_mode: None,
            env: vec![("HOTSHEET_PERMISSION_PROJECT".into(), "proj-w".into())],
            journal_home: None,
            project_id: String::new(),
            shared_daemon: false,
            permission_bridge: bridge,
            permission_timeout: None,
            plugin_launch: None,
            now_ms: 0,
        }
    }

    /// A bridge that reports what it shows and removes.
    fn watched() -> (
        Arc<SharedPermissionBridge>,
        Receiver<Request>,
        Receiver<Request>,
    ) {
        let bridge = Arc::new(SharedPermissionBridge::default());
        let (shown_tx, shown) = channel();
        let (removed_tx, removed) = channel();
        bridge.set_on_pending(move |request| {
            // The test reads every request; a closed channel means it stopped watching.
            let _ = shown_tx.send(request.clone());
        });
        bridge.set_on_removed(move |request| {
            // As above.
            let _ = removed_tx.send(request.clone());
        });
        (bridge, shown, removed)
    }

    fn request(id: u64) -> v1::AiDrivePermissionRequest {
        v1::AiDrivePermissionRequest {
            request_id: id,
            tool: "item/commandExecution/requestApproval".into(),
            action: "rm -rf build".into(),
            agent: Some("codex".into()),
        }
    }

    /// The plugin withdraws an ask its tool stopped waiting on (a cancel or an expiry in
    /// the plugin): the host's prompt goes away and no answer is sent. A withdrawal that
    /// arrives before the host has shown the ask, and a turn that ends with asks still
    /// open, leave no prompt either.
    #[test]
    fn hs2_mp8zrq_withdrawn_and_abandoned_asks_leave_no_prompt() {
        let home = tempfile::tempdir().expect("home");
        let host = PluginHost::new(HostConfig::new(home.path().to_path_buf(), "test", "0"));
        let (bridge, shown, removed) = watched();
        let asks = HostAsks::new(&host, "no-such-plugin", &trigger(Some(Arc::clone(&bridge))));

        asks.ask(request(7));
        let first = shown.recv_timeout(WAIT).expect("shown");
        // The host scopes the ask itself; the plugin named only tool, action and agent.
        assert_eq!(
            (
                first.project.as_str(),
                first.connection.as_str(),
                first.action.as_str(),
                first.agent.as_deref()
            ),
            ("proj-w", "conn-w", "rm -rf build", Some("codex"))
        );
        asks.withdraw(7);
        assert_eq!(removed.recv_timeout(WAIT).expect("removed").id, first.id);

        // Withdrawn at once, possibly before the host thread showed it.
        asks.ask(request(8));
        asks.withdraw(8);
        let shown_late = shown.recv_timeout(WAIT).expect("shown");
        assert_eq!(
            removed.recv_timeout(WAIT).expect("removed").id,
            shown_late.id
        );

        // Still open when the turn ends.
        asks.ask(request(9));
        let open = shown.recv_timeout(WAIT).expect("shown");
        drop(asks);
        assert_eq!(removed.recv_timeout(WAIT).expect("removed").id, open.id);
        assert!(bridge.pending().is_empty());

        // A withdrawal of an unknown or settled request changes nothing.
        let asks = HostAsks::new(&host, "no-such-plugin", &trigger(Some(Arc::clone(&bridge))));
        asks.withdraw(42);
        assert!(removed.recv_timeout(Duration::from_millis(100)).is_err());
    }

    /// Without a host bridge an ask is denied without showing anyone anything.
    #[test]
    fn hs2_mp8zrq_an_ask_without_a_bridge_shows_nothing() {
        let home = tempfile::tempdir().expect("home");
        let host = PluginHost::new(HostConfig::new(home.path().to_path_buf(), "test", "0"));
        let asks = HostAsks::new(&host, "no-such-plugin", &trigger(None));
        asks.ask(request(1));
        assert!(asks.pending.lock_or_recover().is_empty());
    }

    #[test]
    fn hs2_mp8zrq_decisions_cross_by_name_and_never_grant_by_accident() {
        for decision in [Decision::Allow, Decision::Deny] {
            assert_eq!(
                wire::parse_decision(wire::decision_name(decision)),
                decision
            );
        }
        for name in ["", "Allow", "yes", "approve"] {
            assert_eq!(wire::parse_decision(name), Decision::Deny, "{name:?}");
        }
    }
}
