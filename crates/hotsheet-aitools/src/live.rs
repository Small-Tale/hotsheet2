//! Wire a plugin's declared drive to a **real** running tool and drive one turn,
//! streaming its events (HS2-109 — the reachability behind `hotsheet-cli trigger`). The
//! transport/protocol logic is fake-tested in each drive module (`docs/05` §5.10), so
//! this file is only the effectful glue: spawn the real process (with HS2-103 isolation),
//! build the [`DriveCtx`], run [`trigger`], and stream to completion.

use std::path::PathBuf;

use hotsheet_plugins::{DriveSpec, Plugin};

use crate::acp::{AcpSession, AcpStdio};
use crate::claude::{ClaudeChannel, ClaudeStreamSpawnOptions, ClaudeStreamTransport};
use crate::codex::{
    CodexAppServer, StdioTransport, UdsWsTransport, codex_control_socket_path,
    ensure_codex_daemon_in,
};
use crate::drive::{DoneReason, DriveCtx, TurnControl, TurnEvent};
use crate::host::{TriggerError, TriggerRequest, trigger_declared};
use crate::registry::{ConnectionRegistry, Role};
use crate::system::TrackedSystemSpawner;

/// What to launch, and how to keep it from reaching HS1 (HS2-103 safety).
pub struct LiveTrigger {
    /// The project directory the tool runs in.
    pub cwd: PathBuf,
    /// The prompt/turn content (e.g. "work the top Up Next ticket").
    pub prompt: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub role: Role,
    /// Caller-minted connection id (session id).
    pub conn_id: String,
    /// Resume a prior session, if any: the Claude channel's `--resume`, else the drive's
    /// [`Target`](crate::drive::Target) (Codex thread, ACP session, spawn `resume_flag`;
    /// HS2-C70D93).
    pub resume: Option<String>,
    /// The resumed session's cumulative cost after its previous turn ([`TurnDone::session_cost_usd`]),
    /// so a resumed Claude turn reports only its own cost (HS2-4JPDJA). Ignored without `resume`.
    pub session_cost_baseline_usd: Option<f64>,
    /// Restrict a channel tool to only this MCP config (`--strict-mcp-config`), so it can
    /// reach the Hot Sheet shim but nothing else (ignored by other transports).
    pub mcp_config: Option<PathBuf>,
    /// The selected permission mode (HS2-NHRDMW): Claude's `--permission-mode` value (e.g.
    /// `"acceptEdits"`) or Codex's `approvalPolicy` (e.g. `"on-request"`).
    pub permission_mode: Option<String>,
    /// Extra env for the launched process (e.g. an isolated `CODEX_HOME`).
    pub env: Vec<(String, String)>,
    /// Explicit machine home for child-process diagnostics; absent in isolated tests.
    pub journal_home: Option<PathBuf>,
    /// Store identity matching the server instance registration (HS2-GDCMXE).
    pub project_id: String,
    /// For an app-server tool: drive the **shared daemon** for this connection's
    /// `CODEX_HOME` (one codex instance reused across turns) instead of spawning a fresh
    /// `app-server` process per connection (HS2-B7C66H). Requires `CODEX_HOME` in `env`.
    pub shared_daemon: bool,
    /// A live permission bridge to **block approvals on a human** (HS2-Q1F6HV). `None` =
    /// a bare headless run with no human UI: Codex approvals are declined (HS2-0G1FP6) and
    /// ACP asks refused (HS2-K6HH96), never granted. The app-server (codex) and ACP
    /// (OpenCode) transports consult it.
    pub permission_bridge: Option<std::sync::Arc<crate::permission::SharedPermissionBridge>>,
    /// How long an approval waits for a person before it is denied; `None` is
    /// [`DEFAULT_PERMISSION_TIMEOUT`](crate::permission::DEFAULT_PERMISSION_TIMEOUT).
    pub permission_timeout: Option<std::time::Duration>,
    /// Set when this process's own environment is not the one launched tools inherit: an
    /// `ai_drive` plugin runs with a cleared environment (HS2-MP8ZRQ). `None` in the host.
    pub plugin_launch: Option<PluginLaunch>,
    /// Injected clock.
    pub now_ms: u64,
}

/// What an `ai_drive` plugin launches helpers with outside a turn's own tool, so they see
/// what a host launch would have given them (HS2-MP8ZRQ).
#[derive(Clone, Debug, Default)]
pub struct PluginLaunch {
    /// The environment a host-launched process would inherit, without the turn's explicit
    /// pairs.
    pub inherited_env: Vec<(String, String)>,
    /// The host's machine home, for the process journal.
    pub machine_home: Option<PathBuf>,
}

/// The result of one driven turn: why it ended, plus the tool's session/thread id (when it
/// reports one) so the next turn can resume the same session (HS2-3C1XK3).
#[derive(Debug, Clone)]
pub struct TurnDone {
    pub reason: DoneReason,
    pub session_id: Option<String>,
    /// The session's cumulative cost after this turn (Claude's `total_cost_usd`), for the
    /// caller to pass back as [`LiveTrigger::session_cost_baseline_usd`] when it resumes the
    /// session (HS2-4JPDJA). `None` for tools that do not report one.
    pub session_cost_usd: Option<f64>,
}

/// A failed live trigger.
#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error("'{0}' is not drivable (no [drive], or its transport isn't built yet)")]
    NotDrivable(String),
    #[error("launching '{program}': {source}")]
    Launch {
        program: String,
        source: std::io::Error,
    },
    #[error("connecting to '{0}': {1}")]
    Connect(String, String),
    #[error(transparent)]
    Drive(#[from] crate::drive::DriveError),
}

/// Drive one real turn of `plugin` for the project, invoking `on_event` for each streamed
/// event (including the terminal `Done`), and return why it finished. The connection is
/// registered busy in `registry` and set idle when the turn ends.
pub fn run_trigger(
    plugin: &Plugin,
    t: &LiveTrigger,
    registry: &mut ConnectionRegistry,
    on_event: &mut dyn FnMut(&TurnEvent),
) -> Result<TurnDone, LiveError> {
    run_trigger_controlled(plugin, t, registry, None, on_event)
}

/// Drive a real turn with an optional external interrupt request. The concrete turn
/// handle remains owned by this thread; only the atomic request crosses threads.
pub fn run_trigger_controlled(
    plugin: &Plugin,
    t: &LiveTrigger,
    registry: &mut ConnectionRegistry,
    control: Option<&TurnControl>,
    on_event: &mut dyn FnMut(&TurnEvent),
) -> Result<TurnDone, LiveError> {
    let spec = plugin
        .manifest
        .drive
        .as_ref()
        .ok_or_else(|| LiveError::NotDrivable(plugin.id().to_string()))?;
    let activity = plugin
        .manifest
        .activity
        .as_ref()
        .map(|spec| spec.source.as_str());
    run_declared(
        plugin.id(),
        spec,
        ActivityMapping::Declared(activity),
        t,
        registry,
        control,
        &mut || {},
        on_event,
    )
}

/// How native activity events leave a driven turn (HS2-8Q4K4S).
#[derive(Clone, Copy)]
pub(crate) enum ActivityMapping<'a> {
    /// The host's mapping: observable only under the AI-tool plugin's declared source.
    Declared(Option<&'a str>),
    /// An `ai_drive` plugin passes each event through; its host applies the mapping.
    Unmapped,
}

/// Drive one real turn of the tool `tool` from its `[drive]` declaration, as
/// [`run_trigger_controlled`] does for a whole plugin. `on_started` runs once the turn has
/// been sent and its connection registered busy (HS2-8Q4K4S).
#[allow(
    clippy::too_many_arguments,
    reason = "HS2-8Q4K4S: the plugin-side entry shares the in-process trigger's inputs"
)]
pub(crate) fn run_declared(
    tool: &str,
    spec: &DriveSpec,
    activity: ActivityMapping<'_>,
    t: &LiveTrigger,
    registry: &mut ConnectionRegistry,
    control: Option<&TurnControl>,
    on_started: &mut dyn FnMut(),
    on_event: &mut dyn FnMut(&TurnEvent),
) -> Result<TurnDone, LiveError> {
    let program = spec.program.clone();
    let process_context = |purpose| {
        t.journal_home
            .as_ref()
            .map(|home| crate::procio::ProcessContext {
                journal: hotsheet_process_journal::ProcessJournal::at(home),
                project_id: t.project_id.clone(),
                session_id: t.conn_id.clone(),
                purpose,
            })
    };
    let spawner = TrackedSystemSpawner(process_context(hotsheet_process_journal::Purpose::AiSpawn));

    // Build the tool-specific live connection, then a DriveCtx, then drive within scope so
    // the connection outlives the turn.
    match spec.transport.as_str() {
        "claude-channel" => {
            let transport = ClaudeStreamTransport::spawn_with_context(
                &program,
                &t.cwd,
                ClaudeStreamSpawnOptions {
                    resume: t.resume.as_deref(),
                    mcp_config: t.mcp_config.as_deref(),
                    permission_mode: t.permission_mode.as_deref(),
                    model: t.model.as_deref(),
                    effort: t.effort.as_deref(),
                    env: &t.env,
                },
                process_context(hotsheet_process_journal::Purpose::AiChannel),
            )
            .map_err(|source| LiveError::Launch {
                program: program.clone(),
                source,
            })?;
            // One process per turn: drain it to exit so nothing runs unobserved (HS2-M5GN19).
            let channel = ClaudeChannel::connect_single_turn(transport);
            if t.resume.is_some() {
                channel.set_session_cost_baseline(t.session_cost_baseline_usd);
            }
            // Stop ends the process even while the turn waits for Claude (HS2-V0SWSM).
            if let Some(control) = control {
                channel.wake_on_interrupt(control);
            }
            let ctx = DriveCtx {
                cwd: t.cwd.clone(),
                model: t.model.clone(),
                effort: t.effort.clone(),
                spawner: &spawner,
                env: t.env.clone(),
                app_server: None,
                channel: Some(&channel),
                acp: None,
            };
            drive_and_stream(
                tool, spec, activity, t, &ctx, registry, control, on_started, on_event,
            )
        }
        "app-server" => {
            // Two shapes of the persistent app-server (docs/13 §13.5):
            //  - default: spawn `codex app-server` direct — one process for this connection;
            //  - shared_daemon: attach to the daemon for this connection's CODEX_HOME over a
            //    WebSocket, so many connections/turns reuse ONE codex instance (HS2-B7C66H).
            let app = if t.shared_daemon {
                connect_shared_daemon(&program, &t.env, t.plugin_launch.as_ref())?
            } else {
                let transport = StdioTransport::spawn_with_context(
                    &program,
                    &t.cwd,
                    &t.env,
                    process_context(hotsheet_process_journal::Purpose::AiAppServer),
                )
                .map_err(|source| LiveError::Launch {
                    program: program.clone(),
                    source,
                })?;
                CodexAppServer::connect(transport)
                    .map_err(|e| LiveError::Connect(program.clone(), e.to_string()))?
            };
            // Attach the live permission bridge (if any): approvals now BLOCK the turn for a
            // human answering over the server route-back instead of auto-approving
            // (HS2-Q1F6HV). Without one, every approval is declined, never granted
            // (HS2-0G1FP6).
            // The chat's selected approval policy (HS2-NHRDMW); the sandbox stays
            // workspace-write whatever the policy.
            app.set_approval_policy(t.permission_mode.as_deref());
            if let Some(policy) = permission_policy(t) {
                app.set_permission_policy(policy);
            }
            let ctx = DriveCtx {
                cwd: t.cwd.clone(),
                model: t.model.clone(),
                effort: t.effort.clone(),
                spawner: &spawner,
                env: t.env.clone(),
                app_server: Some(&app),
                channel: None,
                acp: None,
            };
            drive_and_stream(
                tool, spec, activity, t, &ctx, registry, control, on_started, on_event,
            )
        }
        "acp" => {
            let transport = AcpStdio::spawn_with_context(
                &program,
                &t.cwd,
                &t.env,
                process_context(hotsheet_process_journal::Purpose::AiAcp),
            )
            .map_err(|source| LiveError::Launch {
                program: program.clone(),
                source,
            })?;
            let acp = AcpSession::connect(transport).map_err(LiveError::Drive)?;
            // ACP permission asks reach the same bridge and popup as Codex approvals
            // (HS2-K6HH96); without a bridge they are refused, never granted.
            if let Some(policy) = permission_policy(t) {
                acp.set_permission_policy(policy, tool.to_string());
            }
            // Stop reaches a turn parked on a permission ask, which streams nothing.
            if let Some(control) = control {
                acp.wake_on_interrupt(control);
            }
            let ctx = DriveCtx {
                cwd: t.cwd.clone(),
                model: t.model.clone(),
                effort: t.effort.clone(),
                spawner: &spawner,
                env: t.env.clone(),
                app_server: None,
                channel: None,
                acp: Some(&acp),
            };
            drive_and_stream(
                tool, spec, activity, t, &ctx, registry, control, on_started, on_event,
            )
        }
        "spawn" => {
            let ctx = DriveCtx {
                cwd: t.cwd.clone(),
                model: t.model.clone(),
                effort: t.effort.clone(),
                spawner: &spawner,
                env: t.env.clone(),
                app_server: None,
                channel: None,
                acp: None,
            };
            drive_and_stream(
                tool, spec, activity, t, &ctx, registry, control, on_started, on_event,
            )
        }
        _ => Err(LiveError::NotDrivable(tool.to_string())),
    }
}

/// The live permission policy for a trigger that carries a bridge: unanswered asks block
/// the turn for a human and fall back to a one-time denial (HS2-Q1F6HV, HS2-K6HH96).
fn permission_policy(t: &LiveTrigger) -> Option<crate::codex::PermissionPolicy> {
    let bridge = t.permission_bridge.as_ref()?;
    Some(crate::codex::PermissionPolicy {
        bridge: bridge.clone(),
        project: permission_project(t),
        connection: t.conn_id.clone(),
        default: crate::permission::Decision::Deny,
        timeout: permission_timeout(t),
    })
}

/// How long an approval of `t` waits for a person (HS2-MP8ZRQ).
pub(crate) fn permission_timeout(t: &LiveTrigger) -> std::time::Duration {
    t.permission_timeout
        .unwrap_or(crate::permission::DEFAULT_PERMISSION_TIMEOUT)
}

/// The rule scope of `t`'s approvals: its permission project, else its directory.
pub(crate) fn permission_project(t: &LiveTrigger) -> String {
    t.env
        .iter()
        .find_map(|(name, value)| (name == "HOTSHEET_PERMISSION_PROJECT").then_some(value.as_str()))
        .unwrap_or_else(|| t.cwd.to_str().unwrap_or_default())
        .to_string()
}

/// Attach to the shared codex daemon for the `CODEX_HOME` in `env`: start it (idempotent)
/// and connect its WebSocket control socket. Requires `CODEX_HOME` to be set — the caller
/// (`hotsheet-cli`) points it at a **daemon-ready isolated home** so MCP isolation holds
/// while one instance is reused (HS2-B7C66H). In an `ai_drive` plugin, `launch` gives the
/// daemon start the host's environment and journal instead of the plugin's own
/// (HS2-MP8ZRQ).
fn connect_shared_daemon(
    program: &str,
    env: &[(String, String)],
    launch: Option<&PluginLaunch>,
) -> Result<CodexAppServer, LiveError> {
    let codex_home = env
        .iter()
        .find(|(k, _)| k == "CODEX_HOME")
        .map(|(_, v)| PathBuf::from(v))
        .ok_or_else(|| {
            LiveError::Connect(
                program.to_string(),
                "--shared-daemon needs a CODEX_HOME (none in env)".into(),
            )
        })?;
    let started = match launch {
        None => ensure_codex_daemon_in(program, &codex_home),
        Some(launch) => crate::codex::ensure_codex_daemon_launched(
            program,
            &codex_home,
            &launch.inherited_env,
            launch.machine_home.as_deref(),
        ),
    };
    started.map_err(|source| LiveError::Launch {
        program: program.to_string(),
        source,
    })?;
    let socket = codex_control_socket_path(&codex_home);
    let transport = UdsWsTransport::connect(&socket).map_err(|source| LiveError::Launch {
        program: program.to_string(),
        source,
    })?;
    CodexAppServer::connect(transport)
        .map_err(|e| LiveError::Connect(program.to_string(), e.to_string()))
}

#[allow(
    clippy::too_many_arguments,
    reason = "HS2-8Q4K4S: one turn's declaration, inputs, registry and observers"
)]
fn drive_and_stream(
    tool: &str,
    spec: &DriveSpec,
    activity: ActivityMapping<'_>,
    t: &LiveTrigger,
    ctx: &DriveCtx,
    registry: &mut ConnectionRegistry,
    control: Option<&TurnControl>,
    on_started: &mut dyn FnMut(),
    on_event: &mut dyn FnMut(&TurnEvent),
) -> Result<TurnDone, LiveError> {
    let project = t.cwd.display().to_string();
    let out = trigger_declared(
        tool,
        spec,
        TriggerRequest {
            project: &project,
            role: t.role,
            conn_id: t.conn_id.clone(),
            content: &t.prompt,
            resume: t.resume.as_deref(),
            now_ms: t.now_ms,
        },
        ctx,
        registry,
    )
    .map_err(|e| match e {
        TriggerError::NotDrivable(id) => LiveError::NotDrivable(id),
        TriggerError::Drive(d) => LiveError::Drive(d),
    })?;

    on_started();
    let conn_id = out.connection_id.clone();
    let mut turn = out.turn;
    // Heartbeat the connection's busy state at a **live** clock so an external observer
    // (the server drive loop / a UI) sees `is_busy` track the running turn, not a stamp
    // frozen at the turn's start (HS2-34X6BW). Anchored at `now_ms` (wall-clock epoch ms in
    // production) + elapsed, so it stays on the same time base an observer queries with.
    let start = std::time::Instant::now();
    let base = t.now_ms;
    let mut clock = move || base + start.elapsed().as_millis() as u64;
    // A native payload is observable only when the plugin declares the activity
    // capability. The manifest's source is authoritative, keeping custom plugins and
    // capability omission honest even when they reuse a built-in transport.
    let mut capability_event = |event: &TurnEvent| map_activity(activity, event, on_event);
    let reason = pump_turn(
        turn.as_mut(),
        &conn_id,
        registry,
        &mut clock,
        control,
        &mut capability_event,
    );
    // Surface the session/thread id so the caller can resume the same session next turn
    // (HS2-3C1XK3): claude reports it from `system/init`, codex from `thread/start|resume`.
    let session_id = ctx
        .channel
        .and_then(|c| c.session_id())
        .or_else(|| ctx.app_server.and_then(|a| a.session_id()));
    let session_cost_usd = ctx.channel.and_then(|c| c.session_cost_usd());
    Ok(TurnDone {
        reason,
        session_id,
        session_cost_usd,
    })
}

/// Deliver `event` under `activity`'s mapping: a declared source replaces the transport's,
/// and a tool without one has no observable native activity.
pub(crate) fn map_activity(
    activity: ActivityMapping<'_>,
    event: &TurnEvent,
    on_event: &mut dyn FnMut(&TurnEvent),
) {
    match (activity, event) {
        (ActivityMapping::Declared(source), TurnEvent::NativeActivity { payload, .. }) => {
            if let Some(source) = source {
                on_event(&TurnEvent::NativeActivity {
                    source: source.to_string(),
                    payload: payload.clone(),
                });
            }
        }
        _ => on_event(event),
    }
}

/// Drain a turn's streaming events, heartbeating the connection busy at each one (via
/// `clock`, so an external observer's `is_busy` tracks the live turn) and setting it idle
/// on the terminal `Done` (`docs/13` §13.4, HS2-34X6BW). A non-streaming drive (spawn /
/// app-server: no events) falls back to the terminal wait — it registered busy at trigger
/// time and goes idle here. Pure over the injected `clock`, so the busy feed is testable
/// with a fake `TurnHandle` + a scripted clock, no real tool.
pub(crate) fn pump_turn(
    turn: &mut dyn crate::drive::TurnHandle,
    conn_id: &str,
    registry: &mut ConnectionRegistry,
    clock: &mut dyn FnMut() -> u64,
    control: Option<&TurnControl>,
    on_event: &mut dyn FnMut(&TurnEvent),
) -> DoneReason {
    let reason = loop {
        if control.is_some_and(TurnControl::interrupt_requested) && turn.interrupt() {
            break DoneReason::Interrupted;
        }
        match turn.next_event() {
            Some(TurnEvent::Done(r)) => break r,
            Some(ev) => {
                on_event(&ev);
                registry.note_activity(conn_id, clock());
            }
            // For a controlled non-streaming drive, poll busy so the owner can invoke its
            // concrete interrupt. Uncontrolled callers keep the historical blocking wait.
            None if control.is_some() => {
                while turn.is_busy() {
                    if control.is_some_and(TurnControl::interrupt_requested) && turn.interrupt() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                break turn.wait();
            }
            None => break turn.wait(),
        }
    };
    // Surface any usage the turn reported (codex), just before the terminal Done, so the
    // host can record a UsageEvent (HS2-0WCRZY).
    if let Some(usage) = turn.usage() {
        on_event(&TurnEvent::Usage(usage));
    }
    on_event(&TurnEvent::Done(reason.clone()));
    registry.set_idle(conn_id);
    reason
}

#[cfg(test)]
mod pump_tests {
    use super::*;
    use crate::drive::{DoneReason, Transport, TurnEvent, TurnHandle};
    use crate::registry::{Connection, ConnectionRegistry, Role};

    /// A streaming TurnHandle that yields a scripted queue of events (ending in `Done`).
    struct ScriptedTurn {
        events: std::collections::VecDeque<TurnEvent>,
    }
    impl TurnHandle for ScriptedTurn {
        fn is_busy(&mut self) -> bool {
            !self.events.is_empty()
        }
        fn wait(&mut self) -> DoneReason {
            DoneReason::Completed
        }
        fn next_event(&mut self) -> Option<TurnEvent> {
            self.events.pop_front()
        }
    }

    fn reg_with(conn: &str) -> ConnectionRegistry {
        let mut r = ConnectionRegistry::new(5_000);
        r.register(Connection {
            id: conn.into(),
            project: "/p".into(),
            tool: "fake".into(),
            role: Role::Main,
            transport: Transport::ClaudeChannel,
            pid: None,
            started_at_ms: 0,
        });
        r
    }

    #[test]
    fn pump_surfaces_turn_usage_just_before_done() {
        use crate::drive::Usage;
        // A non-streaming turn (spawn/app-server shape) that reports usage: pump falls back
        // to wait(), then emits a Usage event before the terminal Done (HS2-0WCRZY).
        struct UsageTurn {
            usage: Option<Usage>,
        }
        impl TurnHandle for UsageTurn {
            fn is_busy(&mut self) -> bool {
                false
            }
            fn wait(&mut self) -> DoneReason {
                DoneReason::Completed
            }
            fn usage(&mut self) -> Option<Usage> {
                self.usage.take()
            }
        }
        let mut turn = UsageTurn {
            usage: Some(Usage {
                model: Some("gpt".into()),
                tokens_in: 100,
                tokens_out: 20,
                cache_read_in: 0,
                cost_usd: None,
                context: None,
            }),
        };
        let mut reg = reg_with("c1");
        let mut clock = || 0u64;
        let mut seen = Vec::new();
        pump_turn(&mut turn, "c1", &mut reg, &mut clock, None, &mut |ev| {
            seen.push(format!("{ev:?}"))
        });
        // Usage is emitted, and it comes immediately before Done.
        let usage_idx = seen
            .iter()
            .position(|s| s.starts_with("Usage"))
            .expect("usage emitted");
        assert!(
            seen[usage_idx + 1].starts_with("Done"),
            "usage precedes Done"
        );
        assert!(seen[usage_idx].contains("100") && seen[usage_idx].contains("20"));
    }

    #[test]
    fn pump_heartbeats_once_per_streamed_event_at_the_live_clock() {
        // Three output events then Done. A live clock advances 1s per event; each streamed
        // (non-Done) event must heartbeat exactly once at the *current* time — not a frozen
        // start stamp — so an external observer's `is_busy` tracks the running turn.
        let mut turn = ScriptedTurn {
            events: [
                TurnEvent::Output("a".into()),
                TurnEvent::Output("b".into()),
                TurnEvent::Output("c".into()),
                TurnEvent::Done(DoneReason::Completed),
            ]
            .into_iter()
            .collect(),
        };
        let mut reg = reg_with("c1");
        // Record every clock read: proves one live-clock heartbeat per non-Done event.
        let reads = std::cell::RefCell::new(Vec::new());
        let ticks = std::cell::Cell::new(0u64);
        let mut clock = || {
            let t = 1_000 + ticks.get() * 1_000;
            ticks.set(ticks.get() + 1);
            reads.borrow_mut().push(t);
            t
        };
        let mut seen = Vec::new();

        let reason = pump_turn(&mut turn, "c1", &mut reg, &mut clock, None, &mut |ev| {
            seen.push(format!("{ev:?}"))
        });

        assert_eq!(reason, DoneReason::Completed);
        // Exactly one heartbeat per streamed output event, at the advancing clock (not a
        // single frozen `now_ms`); Done doesn't heartbeat.
        assert_eq!(reads.borrow().as_slice(), &[1_000, 2_000, 3_000]);
        // Every event (including the terminal Done) was surfaced to the observer, in order.
        assert_eq!(
            seen,
            vec![
                "Output(\"a\")",
                "Output(\"b\")",
                "Output(\"c\")",
                "Done(Completed)"
            ]
        );
        // Done idled the connection immediately (past the 3_000 heartbeat's window anyway).
        assert!(!reg.is_busy("c1", 3_100), "idle after Done");
    }

    #[test]
    fn done_sets_idle_immediately_even_inside_the_busy_window() {
        // One event heartbeat at 1_000, then Done — set_idle must win over the window.
        let mut turn = ScriptedTurn {
            events: [
                TurnEvent::Output("x".into()),
                TurnEvent::Done(DoneReason::Completed),
            ]
            .into_iter()
            .collect(),
        };
        let mut reg = reg_with("c1");
        let mut clock = || 1_000u64;
        let _ = pump_turn(&mut turn, "c1", &mut reg, &mut clock, None, &mut |_| {});
        // 1_100 is well inside the 5s window of the 1_000 heartbeat, yet Done idled it.
        assert!(!reg.is_busy("c1", 1_100), "Done drops busy immediately");
    }

    #[test]
    fn a_non_streaming_turn_falls_back_to_wait_and_idles() {
        // No events (spawn / app-server shape): pump waits, then idles. The clock is never
        // called (nothing to heartbeat) — the connection was marked busy at trigger time.
        struct SilentTurn;
        impl TurnHandle for SilentTurn {
            fn is_busy(&mut self) -> bool {
                false
            }
            fn wait(&mut self) -> DoneReason {
                DoneReason::Failed {
                    exit_code: 3,
                    message: None,
                    error_type: None,
                    provider_limit: None,
                }
            }
        }
        let mut reg = reg_with("c1");
        reg.note_activity("c1", 1_000); // trigger-time busy
        let reason = pump_turn(
            &mut SilentTurn,
            "c1",
            &mut reg,
            &mut || panic!("a non-streaming turn must not heartbeat"),
            None,
            &mut |_| {},
        );
        assert_eq!(
            reason,
            DoneReason::Failed {
                exit_code: 3,
                message: None,
                error_type: None,
                provider_limit: None,
            }
        );
        assert!(!reg.is_busy("c1", 1_100), "idled on the terminal wait");
    }

    #[test]
    fn controlled_non_streaming_turn_interrupts_on_its_owner_thread() {
        struct InterruptibleTurn {
            interrupted: bool,
        }
        impl TurnHandle for InterruptibleTurn {
            fn is_busy(&mut self) -> bool {
                !self.interrupted
            }
            fn wait(&mut self) -> DoneReason {
                if self.interrupted {
                    DoneReason::Interrupted
                } else {
                    DoneReason::Completed
                }
            }
            fn interrupt(&mut self) -> bool {
                self.interrupted = true;
                true
            }
        }

        let control = TurnControl::default();
        let request = control.clone();
        let requester = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(10));
            request.request_interrupt();
        });
        let mut turn = InterruptibleTurn { interrupted: false };
        let mut reg = reg_with("c1");
        let reason = pump_turn(
            &mut turn,
            "c1",
            &mut reg,
            &mut || 1_000,
            Some(&control),
            &mut |_| {},
        );
        requester.join().unwrap();

        assert_eq!(reason, DoneReason::Interrupted);
        assert!(!reg.is_busy("c1", 1_001));
    }

    /// The live Claude wiring (HS2-V0SWSM): a Stop request while the per-turn process is
    /// silent wakes the pump's blocked `next_event`, ends the process, and reports
    /// `Interrupted` — the same composition `run_trigger_controlled` builds.
    #[test]
    fn controlled_claude_turn_stops_its_process_while_waiting_for_events() {
        use crate::claude::scripted::{ClaudeMode, ScriptedClaude};
        use crate::claude::{ChannelTiming, ClaudeChannel};
        use crate::drive::ClaudeChannelClient;

        let claude = ScriptedClaude::new(ClaudeMode::Hang);
        let signals = claude.signal_log();
        let channel = ClaudeChannel::connect_single_turn_with(
            claude,
            ChannelTiming {
                turn_timeout: std::time::Duration::from_secs(30),
                background_turn_timeout: std::time::Duration::from_secs(90),
                terminate_grace: std::time::Duration::from_secs(5),
            },
        );
        let control = TurnControl::default();
        channel.wake_on_interrupt(&control);
        let mut turn = channel.start_turn("long job").unwrap();
        let request = control.clone();
        let requester = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            request.request_interrupt();
        });
        let mut reg = reg_with("c1");
        let mut seen = Vec::new();
        let reason = pump_turn(
            turn.as_mut(),
            "c1",
            &mut reg,
            &mut || 1_000,
            Some(&control),
            &mut |event| seen.push(event.clone()),
        );
        requester.join().unwrap();

        assert_eq!(reason, DoneReason::Interrupted);
        assert_eq!(*signals.lock().unwrap(), vec!["TERM"]);
        assert_eq!(
            seen,
            vec![
                TurnEvent::Output("working: long job".into()),
                TurnEvent::Done(DoneReason::Interrupted)
            ]
        );
        assert!(!reg.is_busy("c1", 1_001));
    }
}
