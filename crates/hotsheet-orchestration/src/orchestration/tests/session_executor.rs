//! HS2-95SWQ4: the scheduler placing real orchestrator-owned sessions through the
//! shared runtime, with a scripted terminal host and a clock the test moves. No AI
//! tool is launched: the host only remembers what it was asked. Synthetic tickets,
//! tools and identities only.
use std::cell::Cell;

use hotsheet_model::Ticket;
use hotsheet_ticketing::orchestration::PlanUpdateState;
use hotsheet_ticketing::orchestration::{
    AuditOutcome, MachineLimits, NewSession, OrchestratedSession, PermissionAction,
    PermissionAnswer, PermissionState, PlacementAction, PlacementPolicy, PolicyBody,
    ReadinessLevel, RunState, ScheduledSession, SchedulerStore, SessionActivity, SessionIdleStore,
    SessionLoad, SessionOwner, SessionRegistry, SessionRole, SessionState, SetPolicy, TargetAction,
    TargetPolicy, ToolPolicy, ToolScope, WindDown,
};
use hotsheet_ticketing::{NewTicket, ops};
use serde_json::json;

use super::sessions::{Probe, ScriptedHost, roomy};
use super::tickets::{Machine, NOW, bind_and_allow, human, machine, unsupported, worker};
use super::*;

const MINUTE: u64 = 60_000;
const START: u64 = 1_000;

/// A clock the test moves.
struct At(Cell<u64>);
impl hotsheet_ticketing::Clock for At {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}

fn scope(tool: &str) -> ToolScope {
    ToolScope {
        tool: tool.into(),
        models: Vec::new(),
    }
}

/// Target 1 takes two `codex` sessions. Placement is automatic as `worker-1`, with no
/// cooldown and the shortest idle time, so a test decides every wait itself. Role
/// sessions are off for target 1 (an entry with no roles, HS2-R2N33M), so
/// only worker sessions are started.
fn policy() -> PolicyBody {
    PolicyBody {
        machine: MachineLimits {
            max_sessions: 4,
            ..MachineLimits::default()
        },
        tools: vec![ToolPolicy {
            tool: "codex".into(),
            max_sessions: Some(4),
            weight: Some(50),
            accounts: Vec::new(),
        }],
        targets: vec![TargetPolicy {
            target_id: id(1),
            enabled: true,
            actions: None,
            tools: vec![scope("codex")],
            max_sessions: Some(2),
            machine: None,
            speculation: None,
        }],
        wind_down: WindDown {
            idle_minutes: 1,
            keep_warm: 0,
        },
        placement: PlacementPolicy {
            automatic: Some(true),
            actor: Some("worker-1".into()),
            cooldown_minutes: 0,
            role_sessions: [1]
                .into_iter()
                .map(|n| hotsheet_ticketing::orchestration::TargetRoleSessions {
                    target_id: id(n),
                    roles: Vec::new(),
                })
                .collect(),
            ..PlacementPolicy::default()
        },
        ..PolicyBody::default()
    }
}

/// Session starts and dispatch remembered: the scheduler asks nobody.
const BOTH: [TargetAction; 2] = [TargetAction::SessionsManage, TargetAction::WorkStart];

struct Placed {
    m: Machine,
    host: Arc<ScriptedHost>,
    probe: Arc<Probe>,
    orchestration: Ticket,
}

impl Placed {
    /// One machine that hosts target 1 in a clean git checkout, a roomy probe, a
    /// scripted terminal host and the real executor. HS2-XHQ1EH: a person remembered
    /// rules for `remembered` (codex for session starts), so the scheduler asks
    /// nobody about them.
    fn new(remembered: &[TargetAction], tx: &mut Transaction<'_>) -> Self {
        let mut m = machine(10, false, unsupported);
        let host = Arc::new(ScriptedHost::default());
        let probe = Arc::new(Probe::default());
        probe.set(|observation| *observation = roomy());
        m.runtime = m
            .runtime
            .clone()
            .with_capacity_probe(probe.clone())
            .with_session_host(host.clone())
            .with_session_executor(Arc::new(OwnedSessions));
        bind_and_allow(&m, 1, &[], tx);
        allow_on(&m.runtime, &m.owner.id, &id(1), remembered, &["codex"], tx);
        let orchestration = m.orchestration_ticket("Coordinate");
        let placed = Self {
            m,
            host,
            probe,
            orchestration,
        };
        // Whether work is uncommitted can only be established in a git checkout.
        placed.git(&["init", "-q"]);
        placed.set_policy(policy(), tx);
        placed
    }
    fn owner(&self) -> String {
        self.m.owner.id.clone()
    }
    fn git(&self, args: &[&str]) {
        let status = hotsheet_ticketing::git::launch("git")
            .arg("-C")
            .arg(&self.m.target.root)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }
    fn set_policy(&self, body: PolicyBody, tx: &mut Transaction<'_>) {
        let expected_revision = self.m.runtime.policy(&self.owner()).unwrap().revision;
        self.m
            .runtime
            .set_policy(
                &self.owner(),
                SetPolicy {
                    expected_revision,
                    policy: body,
                },
                Some(&human()),
                tx,
            )
            .unwrap();
    }
    /// Move the clock, and the probe's reading with it so capacity stays fresh.
    fn at(&self, clock: &At, now_ms: u64) {
        clock.0.set(now_ms);
        self.probe
            .set(|observation| observation.sampled_at_ms = Some(now_ms));
    }
    /// A new target ticket planned as a step with no prerequisite: confirmed work.
    fn ready(&self, title: &str, tx: &mut Transaction<'_>) -> String {
        let ticket = ops::create(
            &self.m.target_store,
            ulid::Ulid::new(),
            "TGT",
            NOW.into(),
            NewTicket {
                title: title.into(),
                ..Default::default()
            },
        )
        .unwrap();
        self.m
            .runtime
            .readiness_define(
                &self.owner(),
                serde_json::from_value(json!({
                    "ticket": {"connection_id": self.m.owner_connection(),
                        "native_id": self.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": self.m.target_connection(),
                    "native_id": ticket.slug, "prerequisites": [],
                }))
                .unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
            .readiness
            .step
            .step_id
    }
    /// HS2-YC2P7K: the latest run the scheduler dispatched for a step.
    fn run_of(&self, step_id: &str) -> hotsheet_ticketing::orchestration::Run {
        self.m
            .runtime
            .run_list(&self.owner(), false)
            .unwrap()
            .into_iter()
            .filter(|run| {
                run.operation_id
                    .starts_with(&format!("sched-run-{step_id}"))
            })
            .max_by_key(|run| {
                (
                    run.created_at_ms,
                    run.operation_id.len(),
                    run.operation_id.clone(),
                )
            })
            .unwrap_or_else(|| panic!("no run for {step_id}"))
    }
    /// The work is withdrawn: its run is cancelled (HS2-YC2P7K) and its step removed
    /// from the plan.
    fn gone(&self, step_id: &str, tx: &mut Transaction<'_>) {
        for run in self.m.runtime.run_list(&self.owner(), true).unwrap() {
            if run
                .operation_id
                .starts_with(&format!("sched-run-{step_id}"))
            {
                self.m
                    .runtime
                    .run_cancel(&self.owner(), &run.run_id, Some(&worker()), tx)
                    .unwrap();
            }
        }
        self.m
            .runtime
            .readiness_remove(
                &self.owner(),
                &serde_json::from_value(json!({"step_id": step_id})).unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap();
    }
    fn tick(&self, tx: &mut Transaction<'_>) -> TickView {
        self.m
            .runtime
            .scheduler_tick(&self.owner(), &TickRequest::default(), Some(&worker()), tx)
            .unwrap()
    }
    fn records(&self) -> Vec<OrchestratedSession> {
        self.m.runtime.session_list(&self.owner(), false).unwrap()
    }
    fn record(&self, operation: &str) -> OrchestratedSession {
        self.records()
            .into_iter()
            .find(|session| session.operation_id == operation)
            .unwrap_or_else(|| panic!("no session for {operation}"))
    }
    fn listed(&self, tx: &mut Transaction<'_>) -> Vec<ScheduledSession> {
        OwnedSessions
            .list(&self.m.runtime, &self.owner(), tx)
            .unwrap()
    }
    fn start_request(&self, step_id: &str, load: SessionLoad) -> PlacementStart {
        PlacementStart {
            owner_id: self.owner(),
            target_id: id(1),
            tool: "codex".into(),
            account: None,
            model: None,
            operation_id: format!("sched-start-{step_id}"),
            actor_id: "worker-1".into(),
            steps: vec![step_id.into()],
            load,
            limits: MachineLimits::default(),
            probe: false,
            resources: Vec::new(),
            role: None,
        }
    }
    fn stop_request(&self, session_id: &str) -> WindDownSession {
        WindDownSession {
            owner_id: self.owner(),
            target_id: id(1),
            session_id: session_id.into(),
            tool: "codex".into(),
            model: None,
            operation_id: format!("sched-stop-{session_id}"),
            actor_id: "worker-1".into(),
            reason: "idle".into(),
        }
    }
    fn terminal(&self, session: &OrchestratedSession) -> String {
        session.hosted.as_ref().unwrap().session_id.clone()
    }
    fn wake_token(&self) -> Option<String> {
        std::fs::read_to_string(self.m.home.join("orchestration-scheduler-wake/token")).ok()
    }
    fn audited(&self, action: &str) -> Vec<(AuditOutcome, Option<String>, Option<String>)> {
        self.m
            .runtime
            .audit(&self.owner(), 0, 500)
            .unwrap()
            .entries
            .into_iter()
            .filter(|entry| entry.record.action == action)
            .map(|entry| {
                (
                    entry.record.outcome,
                    entry.record.reason,
                    entry.record.operation_id,
                )
            })
            .collect()
    }
}

fn no_load() -> SessionLoad {
    SessionLoad {
        target_sessions: 0,
        machine_sessions: 0,
        tool_sessions: 0,
        account: None,
        account_sessions: 0,
        integrator: false,
    }
}

fn outcomes(view: &TickView) -> Vec<(&str, Option<&str>)> {
    view.outcomes
        .iter()
        .map(|outcome| (outcome.outcome.as_str(), outcome.detail.as_deref()))
        .collect()
}

/// `(action, reason)` of the placement that names the session.
fn placement(view: &TickView, session_id: &str) -> (PlacementAction, &'static str) {
    let found = view
        .view
        .schedule
        .placements
        .iter()
        .find(|placement| placement.session_id.as_deref() == Some(session_id))
        .unwrap_or_else(|| panic!("no placement for {session_id}"));
    (found.action, found.reason.code())
}

macro_rules! clocked {
    ($clock:ident, $tx:ident) => {
        let $clock = At(Cell::new(START));
        let mut rng = Rng(100);
        let mut $tx = Transaction {
            clock: &$clock,
            rng: &mut rng,
        };
    };
}

#[test]
fn hs2_95swq4_an_automatic_pass_starts_one_session_and_later_passes_keep_it() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    // Nothing runs yet: the executor answers, with nothing to list.
    assert!(f.listed(&mut tx).is_empty());
    let before = f.wake_token();

    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(tick.view.inputs.executor, "available");
    let session = f.record(&operation);
    assert_eq!(
        tick.outcomes[0].session_id.as_deref(),
        Some(session.session_id.as_str())
    );
    // HS2-YC2P7K: the step's run was dispatched for the target's dispatcher and the
    // session works it.
    let run = f.run_of(&step);
    assert_eq!(run.operation_id, format!("sched-run-{step}"));
    assert_eq!(
        (run.mode, run.state),
        (
            hotsheet_ticketing::orchestration::DispatchMode::Dispatcher,
            hotsheet_ticketing::orchestration::RunState::Queued
        )
    );
    assert_eq!(
        tick.outcomes[0].run_id.as_deref(),
        Some(run.run_id.as_str())
    );
    assert_eq!(
        (
            session.state,
            session.role,
            session.tool.as_str(),
            &session.run_id
        ),
        (
            SessionState::Running,
            SessionRole::Worker,
            "codex",
            &Some(run.run_id.clone())
        )
    );
    assert_eq!(f.host.launches().len(), 1);
    // The gate was passed under the scheduler's operation id, as the system acting
    // for the policy's actor.
    assert!(f.audited("sessions_manage").contains(&(
        AuditOutcome::Allowed,
        Some("remembered_rule".into()),
        Some(operation.clone())
    )));
    assert_eq!(
        f.audited("scheduler_start"),
        [(
            AuditOutcome::Succeeded,
            Some("started".into()),
            Some(operation.clone())
        )]
    );
    // The step is in progress: it left the ready work.
    let _ = before;
    assert_eq!(
        f.m.runtime
            .readiness(&f.owner(), &step, &mut tx)
            .unwrap()
            .readiness
            .level,
        hotsheet_ticketing::orchestration::ReadinessLevel::InProgress
    );

    // Later passes find the session working its run and start nothing more.
    for _ in 0..3 {
        let again = f.tick(&mut tx);
        assert!(again.outcomes.is_empty());
        assert!(again.view.schedule.unplaced.is_empty());
        assert_eq!(
            placement(&again, &session.session_id),
            (PlacementAction::Keep, "busy")
        );
    }
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 1);
    let listed = f.listed(&mut tx);
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (
            listed[0].session_id.as_str(),
            &listed[0].run_id,
            listed[0].owner_id.as_deref(),
            listed[0].activity,
            listed[0].safe_point,
            listed[0].human_takeover,
            listed[0].winding_down,
            listed[0].started_at_ms,
        ),
        (
            session.session_id.as_str(),
            &Some(run.run_id.clone()),
            Some(f.owner().as_str()),
            // Between turns, but its run is unfinished: it is working.
            SessionActivity::Busy,
            true,
            false,
            false,
            START
        )
    );
    assert!(listed[0].validate().is_ok());
}

#[test]
fn hs2_95swq4_a_repeated_operation_id_is_the_same_start() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    // HS2-NPTKS8: the session never joins its role; it is given longer than this
    // test runs, so it is not replaced.
    let mut patient = policy();
    patient.placement.join_minutes = 60;
    f.set_policy(patient, &mut tx);
    let step = f.ready("First", &mut tx);
    let request = f.start_request(&step, no_load());
    let first = OwnedSessions.start(&f.m.runtime, &request, &mut tx);
    let StartOutcome::Started { session_id, .. } = &first else {
        panic!("{first:?}");
    };
    // Asked again, twice, and after time has passed: the same session, one launch.
    for now in [START, START + 5, START + 10 * MINUTE] {
        f.at(&clock, now);
        assert_eq!(OwnedSessions.start(&f.m.runtime, &request, &mut tx), first);
    }
    assert_eq!(f.host.launches().len(), 1);
    assert_eq!(f.records().len(), 1);
    assert_eq!(&f.records()[0].session_id, session_id);

    // A start left unconfirmed by a process that died is repeated under its own id.
    let other = f.ready("Second", &mut tx);
    let (planted, _) = SessionRegistry::new(&f.m.home)
        .begin(
            &f.owner(),
            NewSession {
                operation_id: format!("sched-start-{other}"),
                target_id: id(1),
                role: SessionRole::Worker,
                tool: "codex".into(),
                model: None,
                effort: None,
                account: None,
                run_id: None,
                replaces: None,
            },
            Some("worker-1".into()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(planted.state, SessionState::Requested);
    // It is not a session yet, so it is not listed.
    assert_eq!(f.listed(&mut tx).len(), 1);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(
        tick.outcomes[0].session_id.as_deref(),
        Some(planted.session_id.as_str())
    );
    assert_eq!(f.records().len(), 2);
    assert_eq!(f.host.launches().len(), 2);

    // An actor that cannot be identified is not acted for.
    let mut anonymous = f.start_request(&step, no_load());
    anonymous.actor_id = " ".into();
    assert_eq!(
        OwnedSessions.start(&f.m.runtime, &anonymous, &mut tx),
        StartOutcome::Unavailable
    );
}

#[test]
fn hs2_95swq4_the_gate_sees_the_larger_of_the_decided_and_the_recorded_load() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    // The scheduler counted two sessions on the target that these records do not
    // hold (a person's, another owner's): the target's cap of two refuses the start.
    let crowded = SessionLoad {
        target_sessions: 2,
        machine_sessions: 2,
        tool_sessions: 2,
        account: None,
        account_sessions: 0,
        integrator: false,
    };
    assert_eq!(
        OwnedSessions.start(&f.m.runtime, &f.start_request(&step, crowded), &mut tx),
        StartOutcome::Refused {
            reason: "policy_denied".into()
        }
    );
    assert!(f.records().is_empty() && f.host.launches().is_empty());
    assert!(f.audited("sessions_manage").contains(&(
        AuditOutcome::Denied,
        Some("policy_target_cap".into()),
        Some(format!("sched-start-{step}"))
    )));

    // The records hold two sessions the scheduler did not count: started since its
    // listing, here directly. Its stale count of none does not undercut them.
    for operation in ["direct-1", "direct-2"] {
        f.m.runtime
            .session_start(
                &f.owner(),
                serde_json::from_value(
                    json!({"target_id": id(1), "operation_id": operation, "tool": "codex"}),
                )
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    }
    assert_eq!(
        OwnedSessions.start(&f.m.runtime, &f.start_request(&step, no_load()), &mut tx),
        StartOutcome::Refused {
            reason: "policy_denied".into()
        }
    );
    assert_eq!(f.host.launches().len(), 2);
    // And the pass itself, counting from the list, starts nothing for the step: a
    // free session of the target takes it, and with it the step's run (HS2-YC2P7K).
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("assigned", None)]);
    assert_eq!(f.host.launches().len(), 2);
    let run = f.run_of(&step);
    assert_eq!(
        tick.outcomes[0].run_id.as_deref(),
        Some(run.run_id.as_str())
    );
    assert_eq!(
        f.records()
            .iter()
            .filter(|session| session.run_id.as_deref() == Some(run.run_id.as_str()))
            .count(),
        1
    );
    // Repeated passes assign nothing more: the session works its run now.
    assert!(f.tick(&mut tx).outcomes.is_empty());
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    let _ = clock;
}

#[test]
fn hs2_95swq4_a_refused_start_is_typed_backed_off_and_then_replaced() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    // The host will not launch the tool.
    f.host.refusing.store(true, Ordering::SeqCst);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("refused", Some("session_start_failed"))]);
    let failed = f.record(&operation);
    assert_eq!(failed.state, SessionState::Failed);
    assert!(f.listed(&mut tx).is_empty());
    let memory = SchedulerStore::new(&f.m.home).memory(&f.owner()).unwrap();
    assert_eq!(
        (memory[0].refusals, memory[0].refusal_reason.as_deref()),
        (1, Some("session_start_failed"))
    );
    // While the refusal is waited out nothing is asked, however often a pass runs.
    f.host.refusing.store(false, Ordering::SeqCst);
    for _ in 0..2 {
        let waiting = f.tick(&mut tx);
        assert!(waiting.outcomes.is_empty());
        assert_eq!(
            waiting.view.schedule.unplaced[0].reason.code(),
            "refusal_backoff"
        );
    }
    assert!(f.host.launches().is_empty());

    // After the backoff the work gets a new session that replaces the failed one;
    // the failed one is never restarted.
    f.at(&clock, START + 2 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let replacement = f.record(&format!("{operation}.2"));
    assert_eq!(replacement.state, SessionState::Running);
    assert_eq!(
        replacement.replaces.as_deref(),
        Some(failed.session_id.as_str())
    );
    assert_eq!(f.record(&operation).state, SessionState::Failed);
    assert_eq!(f.host.launches().len(), 1);
    assert_eq!(
        f.audited("scheduler_start")
            .into_iter()
            .map(|(outcome, reason, _)| (outcome, reason))
            .collect::<Vec<_>>(),
        [
            (AuditOutcome::Failed, Some("refused".into())),
            (AuditOutcome::Succeeded, Some("started".into()))
        ]
    );

    // A terminal host that cannot be reached is a refusal with its own code.
    let other = f.ready("Second", &mut tx);
    f.host.down.store(true, Ordering::SeqCst);
    let outcome = OwnedSessions.start(&f.m.runtime, &f.start_request(&other, no_load()), &mut tx);
    assert_eq!(
        outcome,
        StartOutcome::Refused {
            reason: "session_host_unavailable".into()
        }
    );
}

#[test]
fn hs2_95swq4_an_answer_given_for_the_schedulers_operation_lets_the_act_through() {
    clocked!(clock, tx);
    // HS2-XHQ1EH: session starts are not remembered, so a person is asked.
    let f = Placed::new(&[TargetAction::WorkStart], &mut tx);
    let owner = f.owner();
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    let requests = |tx: &mut Transaction<'_>| {
        f.m.runtime
            .permission_list(&owner, tx)
            .unwrap()
            .requests
            .into_iter()
            .map(|view| view.request)
            .collect::<Vec<_>>()
    };
    // Asked once, however often a pass runs; nothing starts meanwhile, and the
    // decision names the request to answer.
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert_eq!(tick.outcomes.len(), 1);
        assert_eq!(tick.outcomes[0].outcome, "permission_required");
    }
    assert!(f.records().is_empty() && f.host.launches().is_empty());
    let asked = requests(&mut tx);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].operation_id, operation);
    assert_eq!(asked[0].key.action, PermissionAction::SessionStart);
    answer(
        &f.m.runtime,
        &owner,
        &asked[0].request_id,
        PermissionAnswer::AllowOnce,
        &mut tx,
    );
    // The executor's own gate uses the answer the person gave for that id.
    assert_eq!(outcomes(&f.tick(&mut tx)), [("started", None)]);
    let session = f.record(&operation);
    let asked = requests(&mut tx);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].state, PermissionState::Used);

    // HS2-48H57C: the work goes away and the session idles out. Winding it down only
    // reduces activity, so it asks nobody.
    f.gone(&step, &mut tx);
    f.tick(&mut tx);
    f.at(&clock, START + 2 * MINUTE);
    assert_eq!(outcomes(&f.tick(&mut tx)), [("wind_down_requested", None)]);
    assert_eq!(f.record(&operation).state, SessionState::Stopped);
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 1);
    let _ = session;
    // One request was ever filed.
    assert_eq!(requests(&mut tx).len(), 1);
}

#[test]
fn hs2_95swq4_an_idle_session_is_wound_down_only_at_a_safe_point() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let session = f.record(&operation);
    let sid = session.session_id.clone();
    let terminal = f.terminal(&session);

    // The work is gone. The session was first seen idle now, so its idle time starts.
    f.gone(&step, &mut tx);
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty());
    assert_eq!(
        placement(&tick, &sid),
        (PlacementAction::Keep, "idle_grace")
    );
    assert_eq!(
        tick.view.schedule.retry_at_ms,
        Some(START + MINUTE),
        "the pass names when the idle time ends"
    );
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START));

    // Past the idle time, in the middle of a turn: busy, and nothing is asked.
    f.at(&clock, START + 2 * MINUTE);
    f.host.set_busy(&terminal, true);
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty());
    assert_eq!(placement(&tick, &sid), (PlacementAction::Keep, "busy"));
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, None);
    // A wind-down that arrives then is refused by the host and stops nothing.
    assert_eq!(
        OwnedSessions.wind_down(&f.m.runtime, &f.stop_request(&sid), &mut tx),
        WindDownOutcome::NotAtSafePoint
    );
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 0);
    assert_eq!(f.record(&operation).state, SessionState::Running);

    // Between turns again: the idle time starts afresh from this sighting.
    f.host.set_busy(&terminal, false);
    let tick = f.tick(&mut tx);
    assert_eq!(
        placement(&tick, &sid),
        (PlacementAction::Keep, "idle_grace")
    );
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START + 2 * MINUTE));

    // Idle long enough. HS2-TRP2MJ: a person's uncommitted edits in the main checkout
    // are not this worker's work, so they do not hold it: it is at a safe point and is
    // wound down, once. (Its own worktree's work holding it is in tests/sessions.rs.)
    f.at(&clock, START + 4 * MINUTE);
    std::fs::write(Path::new(&f.m.target.root).join("draft.txt"), "synthetic").unwrap();
    let before = f.wake_token();
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    assert_eq!(placement(&tick, &sid), (PlacementAction::WindDown, "idle"));
    let stopped = f.record(&operation);
    assert_eq!(stopped.state, SessionState::Stopped);
    assert_eq!(
        stopped.history.last().unwrap().reason.as_deref(),
        Some("wound_down")
    );
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 1);
    // Its run was cancelled with the work; its stop is published on that run.
    let _ = before;
    let events =
        f.m.runtime
            .run_events(&f.owner(), 0, 200, session.run_id.as_deref(), 0)
            .unwrap();
    assert!(
        events
            .entries
            .iter()
            .any(|entry| entry.record.reason.as_deref() == Some("session_stopped")),
        "its exit is on its run's stream"
    );
    assert!(f.audited("sessions_manage").contains(&(
        AuditOutcome::Allowed,
        Some("reduces_activity".into()),
        Some(format!("sched-stop-{sid}"))
    )));
    // It is gone: nothing is listed, remembered or asked again.
    assert!(f.listed(&mut tx).is_empty());
    assert!(
        SessionIdleStore::new(&f.m.home)
            .idle_since(&f.owner())
            .unwrap()
            .is_empty()
    );
    assert!(f.tick(&mut tx).outcomes.is_empty());
    assert_eq!(
        OwnedSessions.wind_down(&f.m.runtime, &f.stop_request(&sid), &mut tx),
        WindDownOutcome::NotFound
    );
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 1);
}

#[test]
fn hs2_95swq4_a_session_a_person_took_over_is_reported_and_never_wound_down() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let owner = f.owner();
    let first = f.ready("First", &mut tx);
    let second = f.ready("Second", &mut tx);
    assert_eq!(f.tick(&mut tx).outcomes.len(), 2);
    let here = f.record(&format!("sched-start-{first}"));
    let there = f.record(&format!("sched-start-{second}"));

    // One is taken over on the orchestrating machine, the other at its host.
    f.m.runtime
        .session_takeover(
            &owner,
            &here.session_id,
            TakeoverSession { pause: false },
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    f.m.runtime
        .hosted_session_control(
            &f.m.target.id,
            HostedSessionControl {
                loopback_proof: None,
                operation_id: there.operation_id.clone(),
                pause: true,
                hand_back: false,
                hand_back_operation_id: None,
                actor: Some(human()),
            },
            &mut tx,
        )
        .unwrap();
    let listed = f.listed(&mut tx);
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|session| session.human_takeover));
    // The listing learned the host-side takeover and recorded it.
    assert_eq!(
        f.record(&there.operation_id).owner,
        SessionOwner::Human,
        "learned from the host"
    );

    // No work, idle far past the idle time, at a safe point: both are left alone.
    f.gone(&first, &mut tx);
    f.gone(&second, &mut tx);
    f.tick(&mut tx);
    f.at(&clock, START + 30 * MINUTE);
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty());
        for session in [&here, &there] {
            assert_eq!(
                placement(&tick, &session.session_id),
                (PlacementAction::Keep, "human_takeover")
            );
        }
    }
    // Asked directly, the executor refuses without asking the host anything.
    for session in [&here, &there] {
        assert_eq!(
            OwnedSessions.wind_down(&f.m.runtime, &f.stop_request(&session.session_id), &mut tx),
            WindDownOutcome::Refused {
                reason: "session_human_owned".into()
            }
        );
    }
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 0);
    // They still occupy the target: with its cap of two, new work gets no session.
    f.ready("Third", &mut tx);
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty());
    assert_eq!(f.host.launches().len(), 2);
}

#[test]
fn hs2_95swq4_a_crashed_session_is_lost_and_replaced_each_time() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let mut previous = f.record(&operation);
    // Crash, twice over: each pass learns it from the host and starts a replacement
    // that names the session it replaces. Nothing is restarted in place.
    for generation in [2u32, 3] {
        f.at(&clock, START + u64::from(generation) * MINUTE);
        f.host.crash(&f.terminal(&previous));
        let before = f.wake_token();
        let tick = f.tick(&mut tx);
        assert_eq!(outcomes(&tick), [("started", None)]);
        let lost = f.record(&previous.operation_id);
        assert_eq!(lost.state, SessionState::Lost);
        assert_eq!(
            lost.history.last().unwrap().reason.as_deref(),
            Some("host_lost")
        );
        // HS2-YC2P7K: the loss is on the run's stream, and the replacement works
        // the same run: nothing is dispatched twice.
        let _ = before;
        let run = f.run_of(&step);
        assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
        assert!(
            f.m.runtime
                .run_events(&f.owner(), 0, 500, Some(&run.run_id), 0)
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.record.reason.as_deref() == Some("session_lost"))
        );
        let replacement = f.record(&format!("{operation}.{generation}"));
        assert_eq!(replacement.run_id.as_deref(), Some(run.run_id.as_str()));
        assert_eq!(replacement.state, SessionState::Running);
        assert_eq!(
            replacement.replaces.as_deref(),
            Some(previous.session_id.as_str())
        );
        assert_ne!(f.terminal(&replacement), f.terminal(&previous));
        let listed = f.listed(&mut tx);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].session_id, replacement.session_id);
        previous = replacement;
    }
    assert_eq!(f.host.launches().len(), 3);
    assert_eq!(f.records().len(), 3);

    // A crash with the work gone is only recorded: nothing replaces it.
    f.gone(&step, &mut tx);
    f.host.crash(&f.terminal(&previous));
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty());
    assert!(tick.view.schedule.placements.is_empty());
    assert_eq!(f.record(&previous.operation_id).state, SessionState::Lost);
    assert_eq!(f.host.launches().len(), 3);
    // A wind-down for a session that is gone finds nothing.
    assert_eq!(
        OwnedSessions.wind_down(&f.m.runtime, &f.stop_request(&previous.session_id), &mut tx),
        WindDownOutcome::NotFound
    );
}

#[test]
fn hs2_95swq4_an_unreachable_host_concludes_nothing_and_stale_starts_are_ended() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let session = f.record(&operation);
    f.gone(&step, &mut tx);
    f.tick(&mut tx);
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START));

    // The terminal host cannot be asked: the session still counts, reads as busy and
    // unsafe, keeps the idle time already seen, and is not wound down on a guess.
    f.host.down.store(true, Ordering::SeqCst);
    f.at(&clock, START + 10 * MINUTE);
    let listed = f.listed(&mut tx);
    assert_eq!(
        (listed[0].activity, listed[0].safe_point),
        (SessionActivity::Busy, false)
    );
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty());
    assert_eq!(
        placement(&tick, &session.session_id),
        (PlacementAction::Keep, "busy")
    );
    assert_eq!(f.record(&operation).state, SessionState::Running);
    assert_eq!(
        OwnedSessions.wind_down(&f.m.runtime, &f.stop_request(&session.session_id), &mut tx),
        WindDownOutcome::NotAtSafePoint
    );
    // Reachable again: the idle time it was first seen with still stands.
    f.host.down.store(false, Ordering::SeqCst);
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START));
    assert_eq!(outcomes(&f.tick(&mut tx)), [("wind_down_requested", None)]);

    // A start nobody confirmed and nothing asks for any more: left alone while it
    // may still be on its way, then ended as never started. It never ran.
    let begun = clock.0.get();
    let (orphan, _) = SessionRegistry::new(&f.m.home)
        .begin(
            &f.owner(),
            NewSession {
                operation_id: "sched-start-orphan".into(),
                target_id: id(1),
                role: SessionRole::Worker,
                tool: "codex".into(),
                model: None,
                effort: None,
                account: None,
                run_id: None,
                replaces: None,
            },
            Some("worker-1".into()),
            &mut tx,
        )
        .unwrap();
    f.at(&clock, begun + UNCONFIRMED_START_MS - 1);
    assert!(f.listed(&mut tx).is_empty());
    assert_eq!(
        f.record("sched-start-orphan").state,
        SessionState::Requested
    );
    f.at(&clock, begun + UNCONFIRMED_START_MS);
    assert!(f.listed(&mut tx).is_empty());
    let ended = f.record("sched-start-orphan");
    assert_eq!(ended.session_id, orphan.session_id);
    assert_eq!(ended.state, SessionState::Stopped);
    assert_eq!(
        ended.history.last().unwrap().reason.as_deref(),
        Some("never_started")
    );
    assert_eq!(f.host.launches().len(), 1, "it was never launched");
}

/// HS2-XYAHB4 (replacing the HS2-95SWQ4 rule that a policy without a placement actor
/// read no host): the orchestrator acts as the orchestration project, so hosts are
/// read as it, a crash is learned, and a dry-run policy still starts and stops nothing.
#[test]
fn hs2_xyahb4_without_a_placement_actor_hosts_are_read_as_the_orchestration_project() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    // The policy no longer enables placement and names no actor.
    let mut manual = policy();
    manual.placement = PlacementPolicy::default();
    f.set_policy(manual, &mut tx);
    f.gone(&step, &mut tx);
    f.host.crash(&f.terminal(&session));
    f.at(&clock, START + 30 * MINUTE);
    let reads = f.audited("sessions_manage").len();
    let listed = f.listed(&mut tx);
    // The host was asked, as the project's orchestrator, and the crash is learned.
    assert!(f.audited("sessions_manage").len() > reads);
    let actor = format!("orchestrator.{}", f.owner());
    let journal = f.m.runtime.audit(&f.owner(), 0, 500).unwrap().entries;
    assert!(
        journal
            .iter()
            .rev()
            .take_while(|entry| entry.record.action == "sessions_manage")
            .all(|entry| entry.record.actor_id.as_deref() == Some(actor.as_str()))
    );
    assert!(listed.is_empty(), "a lost session is not capacity");
    assert_eq!(f.record(&session.operation_id).state, SessionState::Lost);
    // Every pass is a dry run, and it starts and stops nothing.
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty());
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 0);
}

#[test]
fn hs2_48h57c_a_session_the_policy_no_longer_permits_can_always_be_wound_down() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    // HS2-48H57C, HS2-XHQ1EH: the policy disables the target. That limits starting
    // there, never reading a session's safe point or winding it down: the stop is
    // never refused on policy grounds.
    let mut disabled = policy();
    disabled.targets[0].enabled = false;
    f.set_policy(disabled, &mut tx);
    let tick = f.tick(&mut tx);
    assert!(
        tick.outcomes
            .iter()
            .all(|outcome| outcome.outcome != "policy_denied"),
        "{:?}",
        tick.outcomes
    );
    let answer =
        OwnedSessions.wind_down(&f.m.runtime, &f.stop_request(&session.session_id), &mut tx);
    assert!(
        !matches!(&answer, WindDownOutcome::Refused { reason } if reason == "policy_denied"),
        "{answer:?}"
    );
    // A person can stop it.
    let _ = f.m.runtime.session_stop(
        &f.owner(),
        &session.session_id,
        StopSession { force: false },
        Some(&human()),
        &mut tx,
    );
    assert!(f.host.stops.load(Ordering::SeqCst) >= 1);
    let _ = clock;
}

impl Placed {
    /// HS2-YC2P7K: the target ticket of a step is finished, and its run learns it.
    fn finish(&self, step_id: &str, tx: &mut Transaction<'_>) {
        let run = self.run_of(step_id);
        let ticket = ops::resolve(&self.m.target_store, &run.target.native_id)
            .unwrap()
            .unwrap();
        ops::update(
            &self.m.target_store,
            &ticket.id,
            NOW.into(),
            hotsheet_ticketing::TicketPatch {
                status: Some(hotsheet_model::Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        self.m
            .runtime
            .run_sync(&self.owner(), &run.run_id, Some(&worker()), tx)
            .unwrap();
    }
    fn level(&self, step_id: &str, tx: &mut Transaction<'_>) -> ReadinessLevel {
        self.m
            .runtime
            .readiness(&self.owner(), step_id, tx)
            .unwrap()
            .readiness
            .level
    }
}

/// HS2-YC2P7K: a start whose session is refused leaves its run queued. The step is
/// in progress, so nothing new is dispatched; once the refusal is waited out a
/// session starts for that same run.
#[test]
fn hs2_yc2p7k_a_refused_session_leaves_its_run_and_a_later_session_takes_it() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.host.refusing.store(true, Ordering::SeqCst);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("refused", Some("session_start_failed"))]);
    let run = f.run_of(&step);
    assert_eq!(run.state, RunState::Queued);
    assert_eq!(f.level(&step, &mut tx), ReadinessLevel::InProgress);
    // Waiting out the refusal: the orphaned run is work, deferred like any other.
    f.host.refusing.store(false, Ordering::SeqCst);
    let waiting = f.tick(&mut tx);
    assert!(waiting.outcomes.is_empty());
    assert_eq!(waiting.view.schedule.unplaced[0].step_id, step);
    assert_eq!(
        waiting.view.schedule.unplaced[0].reason.code(),
        "refusal_backoff"
    );
    f.at(&clock, START + 2 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(
        tick.outcomes[0].run_id.as_deref(),
        Some(run.run_id.as_str())
    );
    let session = f.record(&format!("sched-start-{step}.2"));
    assert_eq!(session.run_id.as_deref(), Some(run.run_id.as_str()));
    // One run in all, and repeated passes add nothing.
    for _ in 0..3 {
        assert!(f.tick(&mut tx).outcomes.is_empty());
    }
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 1);
}

/// HS2-YC2P7K: placing work is starting work. HS2-XHQ1EH: without a remembered
/// `work_start` rule a person is asked, and nothing is dispatched and no session
/// starts meanwhile.
#[test]
fn hs2_yc2p7k_placing_work_needs_work_start() {
    clocked!(clock, tx);
    let f = Placed::new(&[TargetAction::SessionsManage], &mut tx);
    let owner = f.owner();
    let step = f.ready("First", &mut tx);
    let requests = |tx: &mut Transaction<'_>| {
        f.m.runtime
            .permission_list(&owner, tx)
            .unwrap()
            .requests
            .into_iter()
            .map(|view| view.request)
            .collect::<Vec<_>>()
    };
    // The decision log names the request exactly as a start the scheduler's own gate
    // turned into one: `permission_required` and the request id (HS2-XHQ1EH).
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        let asked = requests(&mut tx);
        assert_eq!(asked.len(), 1);
        assert_eq!(
            (asked[0].key.action, asked[0].operation_id.clone()),
            (PermissionAction::WorkStart, format!("sched-run-{step}"))
        );
        assert_eq!(
            outcomes(&tick),
            [("permission_required", Some(asked[0].request_id.as_str()))]
        );
    }
    assert!(f.m.runtime.run_list(&owner, false).unwrap().is_empty());
    assert!(f.records().is_empty() && f.host.launches().is_empty());
    assert_eq!(f.level(&step, &mut tx), ReadinessLevel::Confirmed);
    // Not backed off: once a person allows it, the next pass dispatches and starts.
    let asked = requests(&mut tx);
    answer(
        &f.m.runtime,
        &owner,
        &asked[0].request_id,
        PermissionAnswer::AllowOnce,
        &mut tx,
    );
    assert_eq!(outcomes(&f.tick(&mut tx)), [("started", None)]);
    assert_eq!(f.m.runtime.run_list(&owner, false).unwrap().len(), 1);
    assert_eq!(requests(&mut tx)[0].state, PermissionState::Used);
    let _ = clock;
}

/// HS2-YC2P7K: when a step's run finishes, its session is free: it is given the next
/// ready step's run, and the finished step is never dispatched again. A run that
/// failed is replaced by the next generation.
#[test]
fn hs2_yc2p7k_a_free_session_is_given_the_next_run_and_a_failed_run_is_replaced() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let first = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{first}"));
    let first_run = f.run_of(&first);
    f.finish(&first, &mut tx);
    assert_eq!(f.run_of(&first).state, RunState::Completed);
    assert_eq!(f.level(&first, &mut tx), ReadinessLevel::Finished);
    // Free now: listed without a run and idle between turns.
    let listed = f.listed(&mut tx);
    assert_eq!(
        (listed[0].run_id.as_ref(), listed[0].activity),
        (None, SessionActivity::Idle)
    );

    // New work: the free session takes it, with its run; no session starts.
    let second = f.ready("Second", &mut tx);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("assigned", None)]);
    let second_run = f.run_of(&second);
    assert_eq!(
        tick.outcomes[0].run_id.as_deref(),
        Some(second_run.run_id.as_str())
    );
    assert_eq!(tick.outcomes[0].operation_id, format!("sched-run-{second}"));
    let relinked = f.record(&format!("sched-start-{first}"));
    assert_eq!(relinked.session_id, session.session_id);
    assert_eq!(relinked.run_id.as_deref(), Some(second_run.run_id.as_str()));
    assert_eq!(f.host.launches().len(), 1);
    // The link is published on the new run's stream.
    assert!(
        f.m.runtime
            .run_events(&f.owner(), 0, 500, Some(&second_run.run_id), 0)
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.record.reason.as_deref() == Some("session_assigned"))
    );
    assert!(f.tick(&mut tx).outcomes.is_empty());
    assert_eq!(
        f.audited("scheduler_assign"),
        [(
            AuditOutcome::Succeeded,
            Some("assigned".into()),
            Some(format!("sched-run-{second}"))
        )]
    );

    // The second run fails at its target (cancelled): the step is ready again and
    // its next run is a new generation; the finished first step never is.
    f.m.runtime
        .run_cancel(&f.owner(), &second_run.run_id, Some(&worker()), &mut tx)
        .unwrap();
    assert_eq!(f.level(&second, &mut tx), ReadinessLevel::Confirmed);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("assigned", None)]);
    let third_run = f.run_of(&second);
    assert_eq!(third_run.operation_id, format!("sched-run-{second}.2"));
    assert_ne!(third_run.run_id, second_run.run_id);
    let runs = f.m.runtime.run_list(&f.owner(), false).unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(
        runs.iter()
            .filter(|run| run.run_id == first_run.run_id)
            .count(),
        1
    );
}

/// HS2-DG0YPA: the scheduler's start for a step whose run another live session
/// already works adopts that session and launches nothing; a person's holder refuses
/// the start; a refill of a held run is refused; once the holder is gone the next
/// pass replaces it on the same run.
#[test]
fn hs2_dg0ypa_the_executor_adopts_a_live_holder_and_never_doubles_a_run() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let first = f.record(&operation);
    let run = f.run_of(&step);
    // The scheduler's session crashes and, before any pass, someone starts a session
    // for the run by hand: the crash is learned from the host and the manual start
    // takes the run.
    f.host.crash(&f.terminal(&first));
    let manual =
        f.m.runtime
            .session_start(
                &f.owner(),
                serde_json::from_value(json!({"target_id": id(1), "operation_id": "manual-1",
                "tool": "codex", "run_id": run.run_id}))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .session;
    assert_eq!(f.record(&operation).state, SessionState::Lost);
    assert_eq!(f.host.launches().len(), 2);
    // A start placed for the step now adopts it, however often it is asked.
    for _ in 0..2 {
        assert_eq!(
            OwnedSessions.start(&f.m.runtime, &f.start_request(&step, no_load()), &mut tx),
            StartOutcome::Adopted {
                session_id: manual.session_id.clone(),
                run_id: run.run_id.clone(),
            }
        );
    }
    assert_eq!(f.host.launches().len(), 2);
    assert_eq!(f.records().len(), 2);
    // Passes see the run worked and start nothing.
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty());
        assert_eq!(
            placement(&tick, &manual.session_id),
            (PlacementAction::Keep, "busy")
        );
    }
    // A refill of the held run is refused, and links nothing.
    let free =
        f.m.runtime
            .session_start(
                &f.owner(),
                serde_json::from_value(
                    json!({"target_id": id(1), "operation_id": "free-1", "tool": "codex"}),
                )
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .session;
    assert_eq!(
        OwnedSessions.assign(
            &f.m.runtime,
            &PlacementAssign {
                owner_id: f.owner(),
                target_id: id(1),
                session_id: free.session_id.clone(),
                step_id: step.clone(),
                actor_id: "worker-1".into(),
            },
            &mut tx,
        ),
        AssignOutcome::Refused {
            reason: "session_run_held".into()
        }
    );
    assert_eq!(f.record("free-1").run_id, None);
    // A person takes the holder over: the start is refused, typed, not adopted.
    f.m.runtime
        .session_takeover(
            &f.owner(),
            &manual.session_id,
            TakeoverSession { pause: false },
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        OwnedSessions.start(&f.m.runtime, &f.start_request(&step, no_load()), &mut tx),
        StartOutcome::Refused {
            reason: "session_run_held".into()
        }
    );
    // The person's session ends: the run is empty again, and the next pass gives it
    // to the free session, on the same run; nothing launches or is dispatched twice.
    f.host.crash(&f.terminal(&f.record("manual-1")));
    f.at(&clock, START + MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("assigned", None)]);
    assert_eq!(
        (
            tick.outcomes[0].session_id.as_deref(),
            tick.outcomes[0].run_id.as_deref()
        ),
        (Some(free.session_id.as_str()), Some(run.run_id.as_str()))
    );
    assert_eq!(
        f.record("free-1").run_id.as_deref(),
        Some(run.run_id.as_str())
    );
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 3);
    assert!(f.tick(&mut tx).outcomes.is_empty());
}

impl Placed {
    /// HS2-T16SK0: write the target's coordination pool, as role sessions leave it.
    fn pool(&self, change: impl FnOnce(&mut crate::coordination::State)) {
        let mut state = crate::coordination::State::new("project".into(), "source".into());
        change(&mut state);
        let directory = std::path::Path::new(&self.m.target.root)
            .join(".git")
            .join("hotsheet-coordination");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("state.json"),
            serde_json::to_vec(&state).unwrap(),
        )
        .unwrap();
    }
    fn assignment_log(&self) -> Vec<(Option<String>, Option<String>, Option<u64>)> {
        self.m
            .runtime
            .scheduler_decisions(&self.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries
            .into_iter()
            .filter(|entry| {
                entry.record.kind == hotsheet_ticketing::orchestration::DecisionKind::Assignment
            })
            .map(|entry| {
                (
                    entry.record.reason,
                    entry.record.outcome,
                    entry.record.retry_at_ms,
                )
            })
            .collect()
    }
    fn explain(&self, step_id: &str, tx: &mut Transaction<'_>) -> Explanation {
        self.m
            .runtime
            .scheduler_explain(
                &self.owner(),
                &ExplainRequest {
                    step_id: Some(step_id.into()),
                    ..ExplainRequest::default()
                },
                Some(&worker()),
                tx,
            )
            .unwrap()
    }
}

fn role(id: &str, expires_at: i64) -> crate::coordination::Session {
    serde_json::from_value(
        json!({"id": id, "generation": "g1", "expires_at": expires_at,
        "return_route": {"kind": "human_relay"}}),
    )
    .unwrap()
}

/// HS2-T16SK0: a placed step's run that no target dispatcher will assign is reported
/// in the tick, the decision log and `explain`, with the time its session claims it;
/// a dispatcher that comes up in time prevents the claim, one that leaves brings it
/// back; at the named time the ticket is claimed for the session's own worker id, and
/// later passes have nothing left to report.
#[test]
fn hs2_t16sk0_a_run_nobody_assigns_is_reported_then_claimed_for_its_session() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    // No pool at all in the target: neither a dispatcher nor an integrator.
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let session = f.record(&format!("sched-start-{step}"));
    let run = f.run_of(&step);
    let due = START + 2 * MINUTE;
    let [waiting] = &tick.view.assignments[..] else {
        panic!("one waiting run: {:?}", tick.view.assignments);
    };
    assert_eq!(
        (
            waiting.run_id.as_str(),
            waiting.session_id.as_str(),
            waiting.step_id.as_deref(),
            waiting.state.code(),
            waiting.dispatcher_live,
            waiting.integrator_live,
            waiting.claim_at_ms,
            waiting.outcome.as_deref(),
        ),
        (
            run.run_id.as_str(),
            session.session_id.as_str(),
            Some(step.as_str()),
            "no_live_dispatcher",
            Some(false),
            Some(false),
            Some(due),
            None
        )
    );
    // The loop wakes at the end of the wait, not before and not on a timer.
    assert_eq!(tick.view.schedule.retry_at_ms, Some(due));
    assert_eq!(
        f.assignment_log(),
        [(Some("no_live_dispatcher".into()), None, Some(due))]
    );
    let explained = f.explain(&step, &mut tx);
    assert_eq!(
        (
            explained.standing.as_str(),
            explained.reason.as_str(),
            explained.retry_at_ms
        ),
        ("running", "no_live_dispatcher", Some(due))
    );
    // Repeated passes before the time claim nothing.
    f.at(&clock, START + MINUTE);
    for _ in 0..2 {
        assert!(f.tick(&mut tx).outcomes.is_empty());
    }
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Queued
    );

    // At the time, a session that never took up its role in the pool is given no
    // claim and no time is named: its joining is the event that lets it go ahead.
    f.at(&clock, due);
    let tick = f.tick(&mut tx);
    let waiting = &tick.view.assignments[0];
    assert_eq!(
        (
            waiting.state.code(),
            waiting.joined,
            waiting.outcome.as_deref()
        ),
        ("no_live_dispatcher", false, None)
    );
    assert_ne!(tick.view.schedule.retry_at_ms, Some(due));
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Queued
    );

    // The session joins as a worker and a dispatcher comes up with it: the ticket is
    // left to the dispatcher.
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    let now_s = |ms: u64| i64::try_from(ms / 1000).unwrap();
    let joined = |state: &mut crate::coordination::State| {
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, now_s(due) + 3600));
    };
    f.pool(|state| {
        joined(state);
        state.dispatcher = Some(role("dispatcher-1", now_s(due) + 60));
    });
    let tick = f.tick(&mut tx);
    assert!(tick.view.assignments[0].joined);
    assert_eq!(tick.view.assignments[0].state.code(), "awaiting_dispatcher");
    assert_eq!(tick.view.assignments[0].claim_at_ms, None);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Queued
    );
    assert_eq!(f.explain(&step, &mut tx).reason, "in_progress");
    // A legacy integrator assigns too.
    f.pool(|state| {
        joined(state);
        state.integrator = Some(role("integrator-1", now_s(due) + 60));
    });
    assert_eq!(
        f.tick(&mut tx).view.assignments[0].state.code(),
        "awaiting_dispatcher"
    );
    // A pool that cannot be read concludes nothing and names no time.
    let state =
        std::path::Path::new(&f.m.target.root).join(".git/hotsheet-coordination/state.json");
    std::fs::write(&state, b"not a pool").unwrap();
    let tick = f.tick(&mut tx);
    assert_eq!(
        (
            tick.view.assignments[0].state.code(),
            tick.view.assignments[0].claim_at_ms
        ),
        ("pool_unknown", None)
    );
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Queued
    );

    // The roles lapse: nobody will assign it, and the wait is long over. The ticket
    // is claimed for the session's own worker id.
    f.pool(|state| {
        joined(state);
        state.dispatcher = Some(role("dispatcher-1", now_s(START)));
    });
    f.at(&clock, due + MINUTE);
    let tick = f.tick(&mut tx);
    let claimed = &tick.view.assignments[0];
    assert_eq!(
        (claimed.state.code(), claimed.outcome.as_deref()),
        ("no_live_dispatcher", Some("claimed"))
    );
    let after = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_eq!(
        (
            after.state,
            after.worker_id.as_deref(),
            after.history.last().unwrap().reason.as_deref()
        ),
        (
            RunState::Dispatched,
            Some(worker_id.as_str()),
            Some("claimed_for_session")
        )
    );
    let ticket = ops::resolve(&f.m.target_store, &run.target.native_id)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.claimed_by.as_deref(), Some(worker_id.as_str()));
    assert_eq!(
        f.audited("scheduler_assignment"),
        [(
            AuditOutcome::Succeeded,
            Some("claimed".into()),
            Some(run.run_id.clone())
        )]
    );
    assert!(f.assignment_log().contains(&(
        Some("no_live_dispatcher".into()),
        Some("claimed".into()),
        Some(due)
    )));
    // Nothing is left waiting: later passes report and claim nothing more.
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.view.assignments.is_empty());
        assert!(tick.outcomes.is_empty());
    }
    assert_eq!(f.host.launches().len(), 1);
}

/// HS2-T16SK0: a dry run reports and never claims; a ticket someone else claimed
/// first is a typed refusal the run's sync then learns, so nothing is retried; and a
/// restarted runtime over the same records names the same claim time.
#[test]
fn hs2_t16sk0_a_dry_run_claims_nothing_a_taken_ticket_is_learned_and_a_restart_agrees() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let run = f.run_of(&step);
    let due = START + 2 * MINUTE;
    // A restart: a new runtime over the same home sees the same wait.
    let restarted = OrchestrationRuntime::new(
        f.m.home.clone(),
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(f.m.home.join("checkouts.json")),
        hotsheet_ticketing::ProviderConfigRegistry::new(f.m._root.path().join("providers.json")),
        Arc::new(super::Memory::default()),
        Arc::new(super::Peer::default()),
        id(10),
    )
    .unwrap()
    .with_capacity_probe(f.probe.clone())
    .with_session_host(f.host.clone())
    .with_session_executor(Arc::new(OwnedSessions));
    let view = restarted
        .scheduler_plan(&f.owner(), Some(&worker()), &mut tx)
        .unwrap();
    assert_eq!(view.assignments[0].claim_at_ms, Some(due));
    assert_eq!(view.schedule.retry_at_ms, Some(due));
    // Automatic placement off: past the time, a pass only reports.
    let mut manual = policy();
    manual.placement.automatic = Some(false);
    f.set_policy(manual, &mut tx);
    f.at(&clock, due + MINUTE);
    let dry = f.tick(&mut tx);
    assert_eq!(dry.view.assignments[0].state.code(), "no_live_dispatcher");
    assert_eq!(dry.view.assignments[0].outcome, None);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Queued
    );
    // Someone else claims the ticket before the loop does.
    let ticket = ops::resolve(&f.m.target_store, &run.target.native_id)
        .unwrap()
        .unwrap();
    ops::claim_with_eta(
        &f.m.target_store,
        &ticket.id,
        &hotsheet_model::Timestamp::from(NOW),
        hotsheet_model::Timestamp::from("2030-01-01T00:00:00Z"),
        "someone-else",
        None,
        None,
    )
    .unwrap();
    // The session takes up its role, so the loop would claim for it now.
    let worker_id = f
        .record(&format!("sched-start-{step}"))
        .hosted
        .unwrap()
        .worker_id;
    f.pool(|state| {
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, 4_000_000_000));
    });
    f.set_policy(policy(), &mut tx);
    let tick = f.tick(&mut tx);
    let refused = &tick.view.assignments[0];
    assert_eq!(refused.outcome.as_deref(), Some("refused"));
    assert!(refused.outcome_detail.is_some());
    // The run learned who holds it, so nothing waits and nothing backs the target off.
    let after = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_ne!(after.state, RunState::Queued);
    assert_eq!(after.worker_id.as_deref(), Some("someone-else"));
    assert!(f.tick(&mut tx).view.assignments.is_empty());
    assert!(
        SchedulerStore::new(&f.m.home)
            .memory(&f.owner())
            .unwrap()
            .iter()
            .all(|entry| entry.refusals == 0)
    );
}

/// HS2-S5RH57: the worker id another machine's dispatcher gives the ticket to.
const ELSEWHERE: &str = "home-worker-synthetic";

/// HS2-S5RH57: a step's session waits on the bounded wait; meanwhile a worker that
/// is none of this machine's takes the ticket (a project's home assigned it on its
/// side). The session's claim is refused and its run learns the other worker. Returns
/// the session, its terminal, and the run.
fn taken_elsewhere(
    f: &Placed,
    clock: &At,
    tx: &mut Transaction<'_>,
) -> (
    OrchestratedSession,
    String,
    hotsheet_ticketing::orchestration::Run,
) {
    let step = f.ready("First", tx);
    assert_eq!(outcomes(&f.tick(tx)), [("started", None)]);
    let session = f.record(&format!("sched-start-{step}"));
    let terminal = f.terminal(&session);
    let run = f.run_of(&step);
    let ticket = ops::resolve(&f.m.target_store, &run.target.native_id)
        .unwrap()
        .unwrap();
    ops::claim_with_eta(
        &f.m.target_store,
        &ticket.id,
        &hotsheet_model::Timestamp::from(NOW),
        hotsheet_model::Timestamp::from("2030-01-01T00:00:00Z"),
        ELSEWHERE,
        None,
        None,
    )
    .unwrap();
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    f.pool(|state| {
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, 4_000_000_000));
    });
    f.at(clock, START + 2 * MINUTE);
    let tick = f.tick(tx);
    assert_eq!(tick.view.assignments[0].outcome.as_deref(), Some("refused"));
    assert_eq!(
        tick.view.assignments[0].outcome_detail.as_deref(),
        Some("target_conflict")
    );
    // The pass listed the session before the refusal: it was busy with its run then.
    assert_eq!(
        placement(&tick, &session.session_id),
        (PlacementAction::Keep, "busy")
    );
    let run = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_eq!(
        (run.state, run.worker_id.as_deref()),
        (RunState::Dispatched, Some(ELSEWHERE))
    );
    (session, terminal, run)
}

/// HS2-S5RH57: with nothing else ready, the session is free and idle, kept for the
/// idle time, never stopped mid-turn, then wound down at its host's safe point. Its
/// run is the other worker's: no session starts for it, then or later, and the other
/// worker's claim is left alone.
#[test]
fn hs2_s5rh57_a_session_whose_ticket_another_worker_was_given_is_wound_down_at_a_safe_point() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let (session, terminal, run) = taken_elsewhere(&f, &clock, &mut tx);
    let sid = session.session_id.as_str();
    let listed = f.listed(&mut tx);
    assert_eq!(
        (listed[0].run_id.as_ref(), listed[0].activity),
        (None, SessionActivity::Idle)
    );
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
    assert_eq!(placement(&tick, sid), (PlacementAction::Keep, "idle_grace"));

    // Past the idle time, in the middle of a turn: kept, nothing is asked.
    f.at(&clock, START + 4 * MINUTE);
    f.host.set_busy(&terminal, true);
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
    assert_eq!(placement(&tick, sid), (PlacementAction::Keep, "busy"));
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 0);

    // Between turns again: the idle time starts afresh, then it is wound down once.
    f.host.set_busy(&terminal, false);
    let tick = f.tick(&mut tx);
    assert_eq!(placement(&tick, sid), (PlacementAction::Keep, "idle_grace"));
    f.at(&clock, START + 6 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    assert_eq!(placement(&tick, sid), (PlacementAction::WindDown, "idle"));
    let stopped = f.record(&session.operation_id);
    assert_eq!(stopped.state, SessionState::Stopped);
    assert_eq!(
        stopped.history.last().unwrap().reason.as_deref(),
        Some("wound_down")
    );
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 1);

    // Repeated passes start nothing for the run the other worker holds.
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
        assert!(tick.view.schedule.placements.is_empty());
    }
    assert_eq!(f.host.launches().len(), 1);
    let after = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_eq!(
        (after.state, after.worker_id.as_deref()),
        (RunState::Dispatched, Some(ELSEWHERE))
    );
    let ticket = ops::resolve(&f.m.target_store, &run.target.native_id)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.claimed_by.as_deref(), Some(ELSEWHERE));
}

/// HS2-S5RH57: with other work ready, the freed session takes it (a refill, not a
/// second launch); the other worker's run is never placed again.
#[test]
fn hs2_s5rh57_a_session_whose_ticket_another_worker_was_given_is_refilled_with_ready_work() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let (session, _, run) = taken_elsewhere(&f, &clock, &mut tx);
    let second = f.ready("Second", &mut tx);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("assigned", None)]);
    let second_run = f.run_of(&second);
    assert_eq!(
        (
            tick.outcomes[0].session_id.as_deref(),
            tick.outcomes[0].run_id.as_deref()
        ),
        (
            Some(session.session_id.as_str()),
            Some(second_run.run_id.as_str())
        )
    );
    assert_eq!(
        f.record(&session.operation_id).run_id.as_deref(),
        Some(second_run.run_id.as_str())
    );
    assert_eq!(f.host.launches().len(), 1);
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 0);
    // Busy with its new run; the first run stays the other worker's.
    assert_eq!(
        placement(&f.tick(&mut tx), &session.session_id),
        (PlacementAction::Keep, "busy")
    );
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 2);
    assert_eq!(
        f.m.runtime
            .run(&f.owner(), &run.run_id)
            .unwrap()
            .worker_id
            .as_deref(),
        Some(ELSEWHERE)
    );
}

/// `(action, reason, detail)` of the placement that names the session.
fn placed(view: &TickView, session_id: &str) -> (PlacementAction, &'static str, Option<String>) {
    let found = view
        .view
        .schedule
        .placements
        .iter()
        .find(|placement| placement.session_id.as_deref() == Some(session_id))
        .unwrap_or_else(|| panic!("no placement for {session_id}"));
    (found.action, found.reason.code(), found.detail.clone())
}

/// HS2-NPTKS8: a session that never joins its role is wound down when its time is up
/// and its step's run is placed again; a replacement whose role prompt fails is wound
/// down at once; after two replacements the next is kept and reported; a session that
/// joins is never acted on.
#[test]
fn hs2_nptks8_a_session_that_never_joins_is_replaced_a_bounded_number_of_times() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let first = f.record(&operation);
    let run = f.run_of(&step);
    let deadline = START + 10 * MINUTE;
    // Waiting: kept busy, and the loop wakes when its time is up.
    f.at(&clock, START + 5 * MINUTE);
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty());
        assert_eq!(
            placed(&tick, &first.session_id),
            (PlacementAction::Keep, "busy", None)
        );
        assert_eq!(tick.view.schedule.retry_at_ms, Some(deadline));
    }
    // Its time is up: wound down at its safe point, without a cooldown.
    f.at(&clock, deadline);
    // The replacement's role prompt will be refused by its tool.
    f.host
        .push_answers
        .lock()
        .unwrap()
        .extend([PushAttempt::Rejected]);
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &first.session_id),
        (PlacementAction::WindDown, "never_joined", None)
    );
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    assert_eq!(f.record(&operation).state, SessionState::Stopped);
    assert!(
        SchedulerStore::new(&f.m.home)
            .memory(&f.owner())
            .unwrap()
            .iter()
            .all(|entry| entry.last_wound_down_at_ms.is_none())
    );
    // The next pass places the run again, through the ordinary start.
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let second = f.record(&format!("{operation}.2"));
    assert_eq!(
        (second.replaces.as_deref(), second.run_id.as_deref()),
        (Some(first.session_id.as_str()), Some(run.run_id.as_str()))
    );
    // Its prompt failed: it is learned on the next read and acted on at once.
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &second.session_id),
        (PlacementAction::WindDown, "role_prompt_failed", None)
    );
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let third = f.record(&format!("{operation}.3"));
    // The third never joins either: its run had its replacements, so it is kept.
    f.at(&clock, deadline + 10 * MINUTE);
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
        assert_eq!(
            placed(&tick, &third.session_id),
            (
                PlacementAction::Keep,
                "never_joined",
                Some("replacements_exhausted".into())
            )
        );
    }
    let log =
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries;
    assert!(log.iter().any(|entry| {
        entry.record.reason.as_deref() == Some("never_joined")
            && entry.record.outcome.as_deref() == Some("wind_down_requested")
    }));
    // It joins late: never acted on again.
    let worker_id = third.hosted.as_ref().unwrap().worker_id.clone();
    f.pool(|state| {
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, 4_000_000_000));
    });
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &third.session_id),
        (PlacementAction::Keep, "busy", None)
    );
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 3);
}

/// HS2-NPTKS8: a person's session and a session started by hand are never acted on,
/// and a dry run only shows the wind-down.
#[test]
fn hs2_nptks8_a_persons_session_is_left_and_a_dry_run_only_shows_it() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let first = f.ready("First", &mut tx);
    let second = f.ready("Second", &mut tx);
    f.tick(&mut tx);
    let mine = f.record(&format!("sched-start-{first}"));
    let theirs = f.record(&format!("sched-start-{second}"));
    f.m.runtime
        .session_takeover(
            &f.owner(),
            &theirs.session_id,
            TakeoverSession { pause: false },
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    let mut manual_policy = policy();
    manual_policy.placement.automatic = Some(false);
    manual_policy.targets[0].max_sessions = Some(3);
    f.set_policy(manual_policy, &mut tx);
    let manual =
        f.m.runtime
            .session_start(
                &f.owner(),
                serde_json::from_value(
                    json!({"target_id": id(1), "operation_id": "manual-1", "tool": "codex"}),
                )
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .session;
    f.at(&clock, START + 10 * MINUTE);
    let dry = f.tick(&mut tx);
    assert!(dry.outcomes.is_empty());
    assert_eq!(
        placed(&dry, &mine.session_id),
        (PlacementAction::WindDown, "never_joined", None)
    );
    assert_eq!(placed(&dry, &theirs.session_id).1, "human_takeover");
    assert_ne!(placed(&dry, &manual.session_id).1, "never_joined");
    assert_eq!(f.record(&mine.operation_id).state, SessionState::Running);
}

impl Placed {
    /// HS2-R7QH35: the texts pushed into one terminal that name a request.
    fn requests(&self, terminal: &str) -> Vec<String> {
        self.host
            .pushes()
            .into_iter()
            .filter(|(id, text)| id == terminal && !text.contains("started this session"))
            .map(|(_, text)| text)
            .collect()
    }
    fn slug(&self, run: &hotsheet_ticketing::orchestration::Run) -> String {
        ops::resolve(&self.m.target_store, &run.target.native_id)
            .unwrap()
            .unwrap()
            .slug
    }
}

/// HS2-R7QH35: a refilled session is told its new ticket through its host's session
/// push; a tool that is not ready gets it on its next readiness event, after its
/// role, and only once; the same request again is not pushed twice; a person's
/// session is never sent one.
#[test]
fn hs2_r7qh35_a_refilled_session_is_told_its_ticket_once_when_its_tool_is_ready() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let first = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{first}"));
    let terminal = f.terminal(&session);
    f.finish(&first, &mut tx);
    assert!(
        f.requests(&terminal).is_empty(),
        "a start's role prompt names it"
    );
    // The tool is busy elsewhere when the refill comes: the push is not ready.
    f.host
        .push_answers
        .lock()
        .unwrap()
        .extend([PushAttempt::NotReady]);
    let second = f.ready("Second", &mut tx);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("assigned", None)]);
    let run = f.run_of(&second);
    let slug = f.slug(&run);
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    let tried = f.requests(&terminal);
    assert_eq!(tried.len(), 1);
    assert!(tried[0].contains(&format!("`{slug}`")), "{tried:?}");
    assert!(tried[0].contains("from the dispatcher"), "{tried:?}");
    assert!(tried[0].contains(&worker_id), "{tried:?}");
    let listing =
        f.m.runtime
            .hosted_sessions(&f.m.target.id, Some(&session.operation_id), false, &mut tx)
            .unwrap();
    assert_eq!(
        listing.sessions[0].request_prompt,
        Some(RolePrompt::Pending)
    );
    assert!(
        f.m.runtime
            .run_events(&f.owner(), 0, 500, Some(&run.run_id), 0)
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.record.reason.as_deref() == Some("session_request_pending"))
    );
    // The tool becomes ready: the readiness event delivers it, once; the role prompt,
    // delivered long ago, is not pushed again.
    let before = f.host.pushes().len();
    f.m.runtime.hosted_role_retry(&terminal, &mut tx).unwrap();
    assert_eq!(f.host.pushes().len(), before + 1);
    assert_eq!(f.requests(&terminal).len(), 2);
    f.m.runtime.hosted_role_retry(&terminal, &mut tx).unwrap();
    assert_eq!(f.host.pushes().len(), before + 1);
    let listing =
        f.m.runtime
            .hosted_sessions(&f.m.target.id, Some(&session.operation_id), false, &mut tx)
            .unwrap();
    assert_eq!(
        listing.sessions[0].request_prompt,
        Some(RolePrompt::Delivered)
    );
    // Telling it again changes nothing at the host.
    let told =
        f.m.runtime
            .session_tell_ticket(&f.owner(), &session.session_id, Some(&worker()), &mut tx)
            .unwrap();
    assert_eq!(told.request_prompt, Some(RolePrompt::Delivered));
    assert_eq!(f.requests(&terminal).len(), 2);
    // A person takes it over: nothing is sent to their session.
    f.m.runtime
        .session_takeover(
            &f.owner(),
            &session.session_id,
            TakeoverSession { pause: false },
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        f.m.runtime
            .session_tell_ticket(&f.owner(), &session.session_id, Some(&worker()), &mut tx)
            .unwrap_err()
            .code(),
        "session_human_owned"
    );
    assert_eq!(f.requests(&terminal).len(), 2);
}

/// HS2-R7QH35: after HS2-T16SK0 claims a ticket for a session because no dispatcher
/// is live, the session is told the ticket is its own.
#[test]
fn hs2_r7qh35_a_session_given_a_claim_is_told_to_work_it() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let mut at_once = policy();
    at_once.placement.dispatcher_wait_minutes = 0;
    f.set_policy(at_once, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    f.pool(|state| {
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, 4_000_000_000));
    });
    let tick = f.tick(&mut tx);
    assert_eq!(tick.view.assignments[0].outcome.as_deref(), Some("claimed"));
    let run = f.run_of(&step);
    let told = f.requests(&f.terminal(&session));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(&format!("`{}`", f.slug(&run))), "{told:?}");
    assert!(told[0].contains("claimed for you"), "{told:?}");
    assert!(told[0].contains(&worker_id), "{told:?}");
}

/// HS2-2K0DM8: a session working at-risk provisional work is told the fix commit to
/// rebase onto, once per fix; a new fix is told again, and a person's session never.
#[test]
fn hs2_2k0dm8_a_session_is_told_to_rebase_onto_the_fix_once_per_commit() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    let terminal = f.terminal(&session);
    let run = f.run_of(&step);
    let fix = "f".repeat(40);
    let told =
        f.m.runtime
            .session_tell_rebase(
                &f.owner(),
                &session.session_id,
                &fix,
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert!(told.request_prompt.is_some());
    let pushed = f.requests(&terminal);
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert!(
        pushed[0].contains(&fix) && pushed[0].contains("Rebase"),
        "{pushed:?}"
    );
    assert!(
        pushed[0].contains(&format!("`{}`", f.slug(&run))),
        "{pushed:?}"
    );
    // The same fix again is the same request: nothing more is pushed.
    f.m.runtime
        .session_tell_rebase(
            &f.owner(),
            &session.session_id,
            &fix,
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(f.requests(&terminal).len(), 1);
    // A newer fix is a new request.
    let newer = "e".repeat(40);
    f.m.runtime
        .session_tell_rebase(
            &f.owner(),
            &session.session_id,
            &newer,
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let pushed = f.requests(&terminal);
    assert_eq!(pushed.len(), 2);
    assert!(pushed[1].contains(&newer));
    // A person's session is never sent anything.
    f.m.runtime
        .session_takeover(
            &f.owner(),
            &session.session_id,
            TakeoverSession { pause: false },
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(
        f.m.runtime
            .session_tell_rebase(
                &f.owner(),
                &session.session_id,
                &fix,
                Some(&worker()),
                &mut tx
            )
            .unwrap_err()
            .code(),
        "session_human_owned"
    );
}

impl Placed {
    /// HS2-3REXQ7: the target ticket of a step, as its session's worker works it:
    /// claimed under `worker` in `phase`, and the run synced from the target.
    fn worked(
        &self,
        step_id: &str,
        holder: &str,
        phase: hotsheet_model::StartedPhase,
        tx: &mut Transaction<'_>,
    ) -> hotsheet_ticketing::orchestration::Run {
        let run = self.run_of(step_id);
        let ticket = ops::resolve(&self.m.target_store, &run.target.native_id)
            .unwrap()
            .unwrap();
        if ticket.claimed_by.as_deref() != Some(holder) {
            ops::claim_with_eta(
                &self.m.target_store,
                &ticket.id,
                &hotsheet_model::Timestamp::from(NOW),
                hotsheet_model::Timestamp::from("2030-01-01T00:00:00Z"),
                holder,
                None,
                None,
            )
            .unwrap();
        }
        ops::update(
            &self.m.target_store,
            &ticket.id,
            NOW.into(),
            hotsheet_ticketing::TicketPatch {
                started_phase: Some(Some(phase)),
                ..Default::default()
            },
        )
        .unwrap();
        self.m
            .runtime
            .run_sync(&self.owner(), &run.run_id, Some(&worker()), tx)
            .unwrap()
            .run
    }
}

/// HS2-3REXQ7: a session lost while its run waits (its ticket in `final_testing`)
/// is not replaced, as reconciliation finds no lost work, however often a pass runs;
/// once the run needs work again the next pass replaces it on the same run. A session
/// is never refilled with the run it holds.
#[test]
fn hs2_3rexq7_a_run_that_waits_needs_no_session_and_no_refill_with_itself() {
    use hotsheet_model::StartedPhase;
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let session = f.record(&operation);
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    let run = f.worked(&step, &worker_id, StartedPhase::FinalTesting, &mut tx);
    assert_eq!(run.state, RunState::Dispatched);
    // Refilling it with the run it holds is refused, and links nothing new.
    assert_eq!(
        OwnedSessions.assign(
            &f.m.runtime,
            &PlacementAssign {
                owner_id: f.owner(),
                target_id: id(1),
                session_id: session.session_id.clone(),
                step_id: step.clone(),
                actor_id: "worker-1".into(),
            },
            &mut tx,
        ),
        AssignOutcome::Refused {
            reason: "session_holds_run".into()
        }
    );
    // The session dies while the run waits.
    f.host.crash(&f.terminal(&session));
    for minutes in [1, 2, 3] {
        f.at(&clock, START + minutes * MINUTE);
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
        assert!(tick.view.schedule.unplaced.is_empty());
    }
    assert_eq!(f.record(&operation).state, SessionState::Lost);
    assert_eq!(f.host.launches().len(), 1);
    // Reconciliation agrees: no work was lost.
    let view =
        f.m.runtime
            .run_reconcile(&f.owner(), &run.run_id, Some(&worker()), &mut tx)
            .unwrap();
    assert_eq!(
        super::recovery::finding(
            &view,
            hotsheet_ticketing::orchestration::ExternalSource::Session
        ),
        (
            hotsheet_ticketing::orchestration::Verification::Verified,
            Some("waiting_on_gate".into())
        )
    );
    // The run needs work again: the next pass replaces the session on the same run.
    f.worked(&step, &worker_id, StartedPhase::Working, &mut tx);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let replacement = f.record(&format!("{operation}.2"));
    assert_eq!(replacement.run_id.as_deref(), Some(run.run_id.as_str()));
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
}

/// HS2-7Q428Z: passes of one owner run one at a time, so concurrent applied passes
/// start, and log as started, one session for a step, and the later passes see it
/// busy; repeated rounds start nothing more.
#[test]
fn hs2_7q428z_concurrent_passes_start_and_log_one_session_once() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let owner = f.owner();
    for round in 0..2u128 {
        std::thread::scope(|scope| {
            for n in 0..6u128 {
                let (runtime, owner) = (&f.m.runtime, owner.clone());
                scope.spawn(move || {
                    let clock = At(Cell::new(START));
                    let mut rng = Rng(1_000_000 * (round * 10 + n + 1));
                    let mut tx = Transaction {
                        clock: &clock,
                        rng: &mut rng,
                    };
                    runtime
                        .scheduler_tick(&owner, &TickRequest::default(), Some(&worker()), &mut tx)
                        .unwrap();
                });
            }
        });
    }
    let log =
        f.m.runtime
            .scheduler_decisions(
                &owner,
                &DecisionsRequest {
                    after: 0,
                    limit: Some(200),
                    ..DecisionsRequest::default()
                },
            )
            .unwrap()
            .entries;
    let started: Vec<_> = log
        .iter()
        .filter(|entry| entry.record.outcome.as_deref() == Some("started"))
        .collect();
    assert_eq!(started.len(), 1, "{started:#?}");
    assert_eq!(
        started[0].record.operation_id.as_deref(),
        Some(format!("sched-start-{step}").as_str())
    );
    assert_eq!(
        log.iter()
            .filter(
                |entry| entry.record.kind == hotsheet_ticketing::orchestration::DecisionKind::Tick
            )
            .count(),
        12
    );
    assert_eq!(f.records().len(), 1);
    assert_eq!(f.host.launches().len(), 1);
    assert_eq!(f.m.runtime.run_list(&owner, false).unwrap().len(), 1);
}

/// HS2-HV9ED3: a person's cancel of a scheduler run holds its step: passes dispatch
/// nothing for it and `explain` says `cancelled_by_person`; the session working it
/// is told once and wound down at its next safe point; removing and planning the
/// step again releases the hold. An AI actor's cancel is dispatched again.
#[test]
fn hs2_hv9ed3_a_persons_cancel_holds_the_step_and_winds_its_session_down() {
    use hotsheet_model::StartedPhase;
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    let terminal = f.terminal(&session);
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    let run = f.worked(&step, &worker_id, StartedPhase::Working, &mut tx);
    let slug = f.slug(&run);
    // A person cancels the run.
    let cancelled =
        f.m.runtime
            .run_cancel(&f.owner(), &run.run_id, Some(&human()), &mut tx)
            .unwrap()
            .run;
    assert_eq!(
        (
            cancelled.state,
            cancelled.history.last().unwrap().reason.as_deref()
        ),
        (RunState::Cancelled, Some("cancelled_by_person"))
    );
    // The session still holds its claim: told, and kept until its safe point.
    for _ in 0..3 {
        let tick = f.tick(&mut tx);
        assert_eq!(
            placed(&tick, &session.session_id),
            (PlacementAction::WindDown, "run_cancelled", None)
        );
        assert_eq!(outcomes(&tick), [("not_at_safe_point", None)]);
    }
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    let told = f.requests(&terminal);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains(&format!("`{slug}`")) && told[0].contains("cancelled"),
        "{told:?}"
    );
    let explained = f.explain(&step, &mut tx);
    assert_eq!(
        (explained.standing.as_str(), explained.reason.as_str()),
        ("not_placed", "cancelled_by_person")
    );
    // Its worker lets go: the next pass winds it down; still nothing is dispatched.
    let ticket = ops::resolve(&f.m.target_store, &run.target.native_id)
        .unwrap()
        .unwrap();
    ops::release(
        &f.m.target_store,
        &ticket.id,
        hotsheet_model::Timestamp::from(NOW),
        &worker_id,
        false,
    )
    .unwrap();
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    assert_eq!(f.record(&session.operation_id).state, SessionState::Stopped);
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
    }
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 1);

    // A person plans the work again: the hold is gone and a new step is placed.
    f.m.runtime
        .readiness_remove(
            &f.owner(),
            &serde_json::from_value(json!({"step_id": step})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let again =
        f.m.runtime
            .readiness_define(
                &f.owner(),
                serde_json::from_value(json!({
                    "ticket": {"connection_id": f.m.owner_connection(),
                        "native_id": f.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": f.m.target_connection(),
                    "native_id": slug, "prerequisites": [],
                }))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .readiness
            .step
            .step_id;
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let second = f.run_of(&again);
    // An AI actor's cancel is not a hold: the step is dispatched again.
    let ai =
        f.m.runtime
            .run_cancel(&f.owner(), &second.run_id, Some(&worker()), &mut tx)
            .unwrap()
            .run;
    assert_eq!(
        ai.history.last().unwrap().reason.as_deref(),
        Some("cancelled")
    );
    let tick = f.tick(&mut tx);
    assert!(
        tick.outcomes.iter().any(|outcome| outcome.run_id.as_deref()
            != Some(second.run_id.as_str())
            && outcome.run_id.is_some()),
        "{:?}",
        tick.outcomes
    );
    assert_eq!(
        f.run_of(&again).operation_id,
        format!("sched-run-{again}.2")
    );
}

impl Placed {
    /// HS2-YFPZFP: remove a step from the plan as `actor`.
    fn remove(
        &self,
        step_id: &str,
        actor: &hotsheet_ticketing::actor::MutationActor,
        tx: &mut Transaction<'_>,
    ) -> Result<hotsheet_ticketing::orchestration::PlanStep, OrchestrationError> {
        self.m.runtime.readiness_remove(
            &self.owner(),
            &serde_json::from_value(json!({ "step_id": step_id })).unwrap(),
            Some(actor),
            tx,
        )
    }
    /// HS2-YFPZFP: plan an existing target ticket again.
    fn plan_again(&self, slug: &str, tx: &mut Transaction<'_>) -> String {
        self.m
            .runtime
            .readiness_define(
                &self.owner(),
                serde_json::from_value(json!({
                    "ticket": {"connection_id": self.m.owner_connection(),
                        "native_id": self.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": self.m.target_connection(),
                    "native_id": slug, "prerequisites": [],
                }))
                .unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
            .readiness
            .step
            .step_id
    }
    fn up_next(&self, slug: &str) -> bool {
        ops::resolve(&self.m.target_store, slug)
            .unwrap()
            .unwrap()
            .up_next
    }
}

/// HS2-YFPZFP: removing a planned step withdraws its work. Its scheduler run is
/// cancelled as `step_removed` (the Up Next mark withdrawn), its session is told and
/// wound down at its safe point, and nothing is dispatched for it again. A refused
/// removal changes nothing; removing again is `step_not_found`; planning the
/// ticket again is new work; a run already cancelled keeps its own reason.
#[test]
fn hs2_yfpzfp_removing_a_step_cancels_its_run_and_winds_its_session_down() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    assert_eq!(outcomes(&f.tick(&mut tx)), [("started", None)]);
    let session = f.record(&format!("sched-start-{step}"));
    let terminal = f.terminal(&session);
    let run = f.run_of(&step);
    let slug = f.slug(&run);
    assert_eq!(run.state, RunState::Queued);
    assert!(f.up_next(&slug));

    // HS2-XHQ1EH: cancelling only reduces activity, so the gate never refuses an
    // identified actor; an unidentified one cannot withdraw the work: nothing changes.
    let anonymous = hotsheet_ticketing::actor::MutationActor::parse("ai", None).unwrap();
    assert!(matches!(
        f.remove(&step, &anonymous, &mut tx),
        Err(OrchestrationError::Invalid(_))
    ));
    assert_eq!(f.run_of(&step).state, RunState::Queued);
    assert!(f.up_next(&slug));
    assert!(f.m.runtime.plan_step(&f.owner(), &step).is_ok());

    // Removed: the run is cancelled as the step's removal and its mark withdrawn.
    f.remove(&step, &worker(), &mut tx).unwrap();
    let cancelled = f.run_of(&step);
    assert_eq!(
        (
            cancelled.state,
            cancelled.history.last().unwrap().reason.as_deref()
        ),
        (RunState::Cancelled, Some("step_removed"))
    );
    assert!(!f.up_next(&slug));
    // The session is still busy with it, told once, and wound down at its safe point.
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &session.session_id),
        (PlacementAction::WindDown, "run_cancelled", None)
    );
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    assert_eq!(f.record(&session.operation_id).state, SessionState::Stopped);
    let told = f.requests(&terminal);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains(&format!("`{slug}`")) && told[0].contains("cancelled"),
        "{told:?}"
    );
    // Nothing is dispatched or started for it again, however often a pass runs.
    for _ in 0..2 {
        assert!(f.tick(&mut tx).outcomes.is_empty());
    }
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 1);
    // Removing it again: there is no such step, and nothing more is cancelled.
    assert!(matches!(
        f.remove(&step, &worker(), &mut tx),
        Err(OrchestrationError::Readiness(
            hotsheet_ticketing::orchestration::ReadinessError::StepNotFound
        ))
    ));

    // Planned again into the emptied plan: new work, a new run and session.
    let again = f.plan_again(&slug, &mut tx);
    assert_ne!(again, step);
    assert_eq!(outcomes(&f.tick(&mut tx)), [("started", None)]);
    let second = f.run_of(&again);
    assert_eq!(second.operation_id, format!("sched-run-{again}"));
    assert!(f.up_next(&slug));
    assert_eq!(f.host.launches().len(), 2);
    // Out of order: an AI actor cancelled the run before the step is removed. The
    // removal withdraws nothing more and the run keeps its own reason.
    f.m.runtime
        .run_cancel(&f.owner(), &second.run_id, Some(&worker()), &mut tx)
        .unwrap();
    f.remove(&again, &worker(), &mut tx).unwrap();
    assert_eq!(
        f.run_of(&again).history.last().unwrap().reason.as_deref(),
        Some("cancelled")
    );
    assert!(
        f.m.runtime
            .readiness_plan(&f.owner(), &mut tx)
            .unwrap()
            .steps
            .is_empty()
    );
}

/// HS2-7VV79Q: a start its host never confirmed is repeated while the scheduler's
/// choice stands; once the choice changes it is ended at once through its host as
/// `never_started` (no five-minute wait) and the new choice starts under the next
/// operation, replacing it. A confirmed session is never ended this way: a changed
/// choice for it is refused.
#[test]
fn hs2_7vv79q_a_changed_choice_ends_an_unconfirmed_start_at_once() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let start = |request: &PlacementStart, tx: &mut Transaction<'_>| {
        OwnedSessions.start(&f.m.runtime, request, tx)
    };
    // A start recorded here whose request never reached its host.
    let unconfirmed = |step: &str, tx: &mut Transaction<'_>| {
        SessionRegistry::new(&f.m.home)
            .begin(
                &f.owner(),
                NewSession {
                    operation_id: format!("sched-start-{step}"),
                    target_id: id(1),
                    role: SessionRole::Worker,
                    tool: "codex".into(),
                    model: None,
                    effort: None,
                    account: None,
                    run_id: None,
                    replaces: None,
                },
                Some("worker-1".into()),
                tx,
            )
            .unwrap()
            .0
    };

    // The same choice: the start is asked again under its own operation id.
    let same = f.ready("Same", &mut tx);
    let begun = unconfirmed(&same, &mut tx);
    let StartOutcome::Started { session_id, .. } =
        start(&f.start_request(&same, no_load()), &mut tx)
    else {
        panic!("the same start");
    };
    assert_eq!(session_id, begun.session_id);
    assert_eq!(f.host.launches().len(), 1);

    // A changed choice (another model), well within five minutes: the unconfirmed
    // start is ended through its host and the new choice starts at once.
    let step = f.ready("Changed", &mut tx);
    let operation = format!("sched-start-{step}");
    let earlier = unconfirmed(&step, &mut tx);
    f.at(&clock, START + 1_000);
    let first = f.start_request(&step, no_load());
    let changed = PlacementStart {
        model: Some("fast-1".into()),
        ..first.clone()
    };
    let StartOutcome::Started { session_id, run_id } = start(&changed, &mut tx) else {
        panic!("the changed choice starts");
    };
    let ended = f.record(&operation);
    assert_eq!(
        (ended.state, ended.history.last().unwrap().reason.as_deref()),
        (SessionState::Stopped, Some("never_started"))
    );
    let replacement = f.record(&format!("{operation}.2"));
    assert_eq!(replacement.session_id, session_id);
    assert_eq!(
        (
            replacement.state,
            replacement.model.as_deref(),
            replacement.replaces.as_deref(),
            replacement.run_id.as_deref()
        ),
        (
            SessionState::Running,
            Some("fast-1"),
            Some(earlier.session_id.as_str()),
            run_id.as_deref()
        )
    );
    assert_eq!(run_id, Some(f.run_of(&step).run_id));
    assert_eq!(f.host.launches().len(), 2);
    // Asked again: the same session.
    assert_eq!(
        start(&changed, &mut tx),
        StartOutcome::Started {
            session_id: session_id.clone(),
            run_id: run_id.clone()
        }
    );
    // The earlier choice again, now that a confirmed session runs: it is refused and
    // nothing is stopped or launched.
    assert!(matches!(
        start(&first, &mut tx),
        StartOutcome::Refused { .. }
    ));
    assert_eq!(
        f.record(&format!("{operation}.2")).state,
        SessionState::Running
    );
    assert_eq!(f.host.launches().len(), 2);
    assert_eq!(f.host.stops.load(Ordering::SeqCst), 0);
    assert_eq!(f.records().len(), 3);
}

/// HS2-VRC0CQ: a server that begins stopping places nothing more, not even from a step
/// of its loop that was already waiting. That step is woken by writes to the shared
/// home (a successor's, or new work) and once ran one last pass, whose start its own
/// stopping host refused and which failed the start in the successor's place. A loop
/// over a host that is not stopping (the successor) places the work as usual.
#[test]
fn hs2_vrc0cq_a_stopping_hosts_scheduler_runs_no_pass() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let owner = f.owner();
    f.ready("First", &mut tx);
    let mut state = SchedulerFollowState::default();
    let started =
        f.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!(started.trigger, Some("start"));
    assert_eq!(f.host.launches().len(), 1);
    let decided = |f: &Placed| {
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries
            .len()
    };
    // HS2-XS8WAE: the start pass wrote run events after the step read the journal. Let the
    // loop read them now, so the step below waits instead of finding them at once and
    // racing the stop flag set on this thread.
    let mut settled = false;
    for _ in 0..5 {
        let step =
            f.m.runtime
                .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
        if step.trigger.is_none() {
            settled = true;
            break;
        }
    }
    assert!(
        settled,
        "the scheduler loop settles before the server stops"
    );
    let logged = decided(&f);
    let sessions = f.records().len();

    // The loop waits; the server begins stopping; new work arrives in the home.
    let stepped = std::thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            let mut rng = Rng(900);
            let mut tx = Transaction {
                clock: &Clock,
                rng: &mut rng,
            };
            f.m.runtime
                .scheduler_follow_step(&owner, &mut state, 20_000, &mut tx)
        });
        f.host.stopping.store(true, Ordering::SeqCst);
        f.ready("Second", &mut tx);
        waiting.join().unwrap()
    });
    assert_eq!((stepped.active, stepped.trigger), (false, None));
    // Its next step ends at once, too.
    let again =
        f.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!((again.active, again.trigger), (false, None));
    assert_eq!(f.host.launches().len(), 1, "nothing was launched");
    assert_eq!(f.records().len(), sessions, "no start was recorded");
    assert_eq!(decided(&f), logged, "no pass was logged");

    // A loop over a host that is not stopping places the new work.
    f.host.stopping.store(false, Ordering::SeqCst);
    let mut successor = SchedulerFollowState::default();
    let placed =
        f.m.runtime
            .scheduler_follow_step(&owner, &mut successor, 0, &mut tx);
    assert_eq!(placed.trigger, Some("start"));
    assert_eq!(f.host.launches().len(), 2);
    let _ = &clock;
}

/// HS2-RG91SK: the host says since when a session has been idle, so a turn that began
/// and ended between two passes restarts the idle time, which the orchestrator's own
/// first sighting would miss.
#[test]
fn hs2_rg91sk_the_hosts_idle_time_is_used_and_an_older_host_falls_back() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    let operation = format!("sched-start-{step}");
    f.tick(&mut tx);
    let session = f.record(&operation);
    let sid = session.session_id.clone();
    let terminal = f.terminal(&session);
    f.gone(&step, &mut tx);
    // An older host says nothing: the first sighting here is the idle time.
    f.tick(&mut tx);
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START));
    // The host now reports a turn that finished later, unseen by any pass: the idle
    // time is the host's, so no wind-down comes sooner than the policy allows.
    f.at(&clock, START + 2 * MINUTE);
    f.host.set_idle_since(&terminal, Some(START + 90 * 1000));
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START + 90 * 1000));
    let tick = f.tick(&mut tx);
    assert_eq!(
        placement(&tick, &sid),
        (PlacementAction::Keep, "idle_grace")
    );
    assert_eq!(tick.view.schedule.retry_at_ms, Some(START + 150 * 1000));
    // Busy: no idle time, whatever was reported before.
    f.host.set_busy(&terminal, true);
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, None);
    f.host.set_busy(&terminal, false);
    // The host's time stands even against an earlier first sighting here.
    assert_eq!(f.listed(&mut tx)[0].idle_since_ms, Some(START + 90 * 1000));
    // The host forgets (an older host again): back to this machine's memory.
    f.host.set_idle_since(&terminal, None);
    assert!(f.listed(&mut tx)[0].idle_since_ms.is_some());
}

/// HS2-7YSKXE: the scheduler places work that needs a resource; the session it starts
/// is told to acquire the resource itself, and does: acquire, renew with its own
/// token, release, on the local claim backend. The scheduler claims nothing.
#[test]
fn hs2_7yskxe_a_started_session_is_told_its_resources_and_claims_them_itself() {
    use hotsheet_resource_claims::{ClaimService, Namespace, ResourceRef};
    clocked!(clock, tx);
    let _ = &clock;
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("Needs the VM", &mut tx);
    // The step declares the resource its work must hold.
    let defined = f.m.runtime.readiness(&f.owner(), &step, &mut tx).unwrap();
    let target_ticket = defined.readiness.step.target.native_id.clone();
    f.m.runtime
        .readiness_define(
            &f.owner(),
            serde_json::from_value(json!({
                "ticket": {"connection_id": f.m.owner_connection(),
                    "native_id": f.orchestration.id.to_string()},
                "target_id": id(1), "connection_id": f.m.target_connection(),
                "native_id": target_ticket, "prerequisites": [],
                "resources": [{"namespace": "vm", "resource": "macos-vm"}],
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let claims = |home: &Path| {
        ClaimService::new(home)
            .list(&Namespace::parse("vm").unwrap())
            .unwrap()
            .len()
    };
    f.tick(&mut tx);
    // The session was launched with the resource in its prompt; nothing is claimed.
    let launches = f.host.launches();
    assert_eq!(launches.len(), 1, "{launches:?}");
    let prompt = &launches[0].role_prompt;
    assert!(prompt.contains("`vm/macos-vm`"), "{prompt}");
    assert!(prompt.contains("hotsheet-cli resource acquire"), "{prompt}");
    assert!(
        prompt.contains("Nobody else claims them for you"),
        "{prompt}"
    );
    assert_eq!(claims(&f.m.home), 0, "the scheduler never claims");
    // The host keeps what the session was told, for a later retry of its prompt.
    let operation = format!("sched-start-{step}");
    let hosted = hotsheet_ticketing::orchestration::HostedSessionRegistry::new(&f.m.home)
        .get(&f.m.target.id, &operation)
        .unwrap()
        .unwrap();
    assert_eq!(hosted.resources.len(), 1);
    assert_eq!(hosted.resources[0].namespace, "vm");
    // The session does what it was told, with its own token.
    let service = ClaimService::new(&f.m.home);
    let target = ResourceRef::parse("vm/macos-vm").unwrap();
    let grant = service
        .acquire(
            &target,
            std::time::Duration::from_secs(45 * 60),
            Some(std::time::Duration::from_secs(1)),
            &std::collections::BTreeMap::new(),
        )
        .unwrap();
    assert_eq!(claims(&f.m.home), 1);
    let renewed = service
        .renew(
            grant.renewal_token.expose(),
            std::time::Duration::from_secs(90 * 60),
            Some(&target),
        )
        .unwrap();
    assert!(renewed.expires_at_ms >= grant.claim.expires_at_ms);
    service
        .release(grant.renewal_token.expose(), Some(&target))
        .unwrap();
    assert_eq!(claims(&f.m.home), 0);
    // A start of the same operation with other resources conflicts at the host.
    let other = hotsheet_ticketing::orchestration::NewHostedSession {
        account: None,
        operation_id: operation.clone(),
        tool: hosted.tool.clone(),
        model: hosted.model.clone(),
        effort: hosted.effort.clone(),
        role: hosted.role,
        origin: hosted.origin.clone(),
    };
    assert!(matches!(
        hotsheet_ticketing::orchestration::HostedSessionRegistry::new(&f.m.home).reserve(
            &f.m.target.id,
            &other,
            &mut tx
        ),
        Err(OrchestrationError::Conflict)
    ));
}

/// HS2-TK9ADC: a role start through the real executor dispatches no run, launches
/// the session in its role, lists it with that role so it is never given work, and
/// is the same start when asked again.
#[test]
fn hs2_tk9adc_a_role_start_launches_its_role_without_a_run_and_is_listed_as_it() {
    clocked!(clock, tx);
    let _ = &clock;
    let f = Placed::new(&BOTH, &mut tx);
    let mut patient = policy();
    patient.placement.join_minutes = 60;
    f.set_policy(patient, &mut tx);
    let operation = format!("sched-role-dispatcher-{}", id(1));
    let request = PlacementStart {
        operation_id: operation.clone(),
        steps: Vec::new(),
        role: Some(SessionRole::Dispatcher),
        ..f.start_request("unused", no_load())
    };
    let first = OwnedSessions.start(&f.m.runtime, &request, &mut tx);
    let StartOutcome::Started { run_id, .. } = &first else {
        panic!("{first:?}");
    };
    assert_eq!(run_id, &None);
    assert!(f.m.runtime.run_list(&f.owner(), false).unwrap().is_empty());
    let record = f.record(&operation);
    assert_eq!(
        (record.role, record.run_id.clone()),
        (SessionRole::Dispatcher, None)
    );
    assert_eq!(f.host.launches()[0].role, SessionRole::Dispatcher);
    let listed = f.listed(&mut tx);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].role, Some(SessionRole::Dispatcher));
    // Asked again: the same start, one launch.
    assert_eq!(OwnedSessions.start(&f.m.runtime, &request, &mut tx), first);
    assert_eq!(f.host.launches().len(), 1);
    // A worker's start lists as a worker.
    let step = f.ready("Work", &mut tx);
    let worker = OwnedSessions.start(&f.m.runtime, &f.start_request(&step, no_load()), &mut tx);
    assert!(matches!(worker, StartOutcome::Started { .. }), "{worker:?}");
    let roles: Vec<_> = f
        .listed(&mut tx)
        .into_iter()
        .map(|session| session.role)
        .collect();
    assert!(
        roles.contains(&None) && roles.contains(&Some(SessionRole::Dispatcher)),
        "{roles:?}"
    );
}

/// HS2-9FKTB3: target 2 is another site of target 1's project on this machine, and
/// target 1's own machine limits leave it no room. A step named on target 1 is
/// planned on target 2 with why target 1 was passed over, dispatched there, logged
/// so, and a refused start leaves its run on that site rather than moving it.
#[test]
fn hs2_9fktb3_a_step_is_placed_and_dispatched_on_the_qualifying_site() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    bind_and_allow(&f.m, 2, &[], &mut tx);
    allow_on(
        &f.m.runtime,
        &f.m.owner.id,
        &id(2),
        &BOTH,
        &["codex"],
        &mut tx,
    );
    let revision = f.m.runtime.declarations(&f.owner()).unwrap().revision;
    f.m.runtime
        .request(
            "PATCH",
            &format!("/checkouts/{}/orchestration/targets/{}", f.owner(), id(2)),
            &json!({"expected_revision": revision, "label": "Target", "site_of": id(1)}),
            &mut tx,
        )
        .unwrap();
    let mut body = policy();
    let site = TargetPolicy {
        target_id: id(2),
        ..body.targets[0].clone()
    };
    body.targets[0].machine = Some(MachineLimits {
        min_free_ram_mb: 1_000_000,
        ..MachineLimits::default()
    });
    body.targets.push(site);
    f.set_policy(body.clone(), &mut tx);
    let step = f.ready("Either site", &mut tx);
    let passed = |sites: &[hotsheet_ticketing::orchestration::SitePass]| {
        sites
            .iter()
            .map(|pass| {
                (
                    pass.target_id.clone(),
                    pass.reason.clone(),
                    pass.detail.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let expected = vec![(
        id(1),
        "machine_refused".to_owned(),
        Some("below_ram_floor".to_owned()),
    )];

    // The dry run names the chosen site and why the named one was passed over.
    let plan =
        f.m.runtime
            .scheduler_plan(&f.owner(), Some(&worker()), &mut tx)
            .unwrap();
    let start = &plan.schedule.placements[0];
    assert_eq!(
        (start.action, start.target_id.as_str()),
        (PlacementAction::Start, id(2).as_str())
    );
    assert_eq!(passed(&start.sites), expected);
    let explained =
        f.m.runtime
            .scheduler_explain(
                &f.owner(),
                &serde_json::from_value(json!({"step_id": step})).unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert_eq!(explained.standing, "start");
    assert_eq!(passed(&explained.sites), expected);
    let wire = serde_json::to_value(&explained).unwrap();
    assert_eq!(wire["placement"]["target_id"], id(2));
    assert_eq!(wire["sites"][0]["reason"], "machine_refused");
    assert!(f.m.runtime.run_list(&f.owner(), false).unwrap().is_empty());

    // A refused start: the step's run is dispatched on the chosen site and stays there.
    f.host.refusing.store(true, Ordering::SeqCst);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("refused", Some("session_start_failed"))]);
    let run = f.run_of(&step);
    assert_eq!(run.target.target_id, id(2));
    let logged =
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.record)
            .find(|record| record.kind == hotsheet_ticketing::orchestration::DecisionKind::Start)
            .unwrap();
    assert_eq!(logged.target_id.as_deref(), Some(id(2).as_str()));
    assert_eq!(passed(&logged.sites), expected);

    // Target 1 qualifies now, but the run is on target 2: its step waits for target 2
    // and then starts there, on the same run.
    body.targets[0].machine = None;
    f.set_policy(body, &mut tx);
    f.host.refusing.store(false, Ordering::SeqCst);
    let waiting = f.tick(&mut tx);
    assert!(waiting.outcomes.is_empty());
    let unplaced = &waiting.view.schedule.unplaced[0];
    assert_eq!(
        (unplaced.target_id.as_str(), unplaced.reason.code()),
        (id(2).as_str(), "refusal_backoff")
    );
    assert!(unplaced.sites.is_empty());
    f.at(&clock, START + 2 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(
        tick.outcomes[0].run_id.as_deref(),
        Some(run.run_id.as_str())
    );
    assert_eq!(tick.outcomes[0].target_id, id(2));
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
}

/// HS2-6NQKP9: target 2 is another site of target 1's project, and the policy
/// requires a different resource of each site. With target 1's resource held, a step
/// named on target 1 runs on target 2, is judged and explained by target 2's own
/// requirement, and its session is told to acquire only that one.
#[test]
fn hs2_6nqkp9_a_step_on_another_site_needs_that_sites_own_policy_resources() {
    use hotsheet_resource_claims::{ClaimService, ResourceRef};
    use hotsheet_ticketing::orchestration::{ResourceNeed, TargetResources};
    clocked!(clock, tx);
    let _ = &clock;
    let f = Placed::new(&BOTH, &mut tx);
    bind_and_allow(&f.m, 2, &[], &mut tx);
    allow_on(
        &f.m.runtime,
        &f.m.owner.id,
        &id(2),
        &BOTH,
        &["codex"],
        &mut tx,
    );
    let revision = f.m.runtime.declarations(&f.owner()).unwrap().revision;
    f.m.runtime
        .request(
            "PATCH",
            &format!("/checkouts/{}/orchestration/targets/{}", f.owner(), id(2)),
            &json!({"expected_revision": revision, "label": "Target", "site_of": id(1)}),
            &mut tx,
        )
        .unwrap();
    let need = |text: &str| ResourceNeed::parse(text).unwrap();
    let mut body = policy();
    body.targets.push(TargetPolicy {
        target_id: id(2),
        ..body.targets[0].clone()
    });
    body.placement.resources = vec![
        TargetResources {
            target_id: id(1),
            resources: vec![need("vm/macos-vm")],
        },
        TargetResources {
            target_id: id(2),
            resources: vec![need("vm/windows-vm")],
        },
    ];
    f.set_policy(body, &mut tx);
    let step = f.ready("Either site", &mut tx);
    // Both sites are on this machine; only target 1 needs the held VM.
    let grant = ClaimService::new(&f.m.home)
        .acquire(
            &ResourceRef::parse("vm/macos-vm").unwrap(),
            std::time::Duration::from_secs(30 * 60),
            None,
            &std::collections::BTreeMap::new(),
        )
        .unwrap();

    let plan =
        f.m.runtime
            .scheduler_plan(&f.owner(), Some(&worker()), &mut tx)
            .unwrap();
    let start = &plan.schedule.placements[0];
    assert_eq!(start.target_id, id(2), "{plan:#?}");
    assert_eq!(
        (
            start.sites[0].target_id.as_str(),
            start.sites[0].reason.as_str()
        ),
        (id(1).as_str(), "resource_held")
    );
    let explained = serde_json::to_value(
        f.m.runtime
            .scheduler_explain(
                &f.owner(),
                &serde_json::from_value(json!({"step_id": step})).unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        explained["resources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| (
                entry["resource"].as_str().unwrap(),
                entry["declared_by"].as_str().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("windows-vm", "target")]
    );

    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(tick.outcomes[0].target_id, id(2));
    let prompt = &f.host.launches()[0].role_prompt;
    assert!(prompt.contains("`vm/windows-vm`"), "{prompt}");
    assert!(!prompt.contains("macos-vm"), "{prompt}");
    ClaimService::new(&f.m.home)
        .release(grant.renewal_token.expose(), None)
        .unwrap();
}

/// HS2-5P112Z: a step placed on a site that is not its project's home runs a session
/// that waits on the home's pool, not its own: each applied pass joins it to that pool
/// (renewing its availability there), and once the home's authority offers it the
/// run's exact ticket, the session is told so once. Both sites are bound to one
/// checkout here, so the home's pool is real and readable; HS2-RCR4A6 runs the same
/// across two servers.
/// HS2-5P112Z: a fixture whose target 2 is a site of target 1, the project's home,
/// with one step planned on the site and the home's pool holding a live legacy
/// integrator. Returns the fixture, the step, its target ticket and the home's pool.
fn on_a_site(
    tx: &mut Transaction<'_>,
) -> (Placed, String, Ticket, crate::coordination::Coordinator) {
    use crate::coordination::{Coordinator, ReturnRoute, Role};
    let f = Placed::new(&BOTH, tx);
    // Target 2 is a site of target 1, the project's home.
    bind_and_allow(&f.m, 2, &[], tx);
    allow_on(&f.m.runtime, &f.m.owner.id, &id(2), &BOTH, &["codex"], tx);
    let revision = f.m.runtime.declarations(&f.owner()).unwrap().revision;
    f.m.runtime
        .request(
            "PATCH",
            &format!("/checkouts/{}/orchestration/targets/{}", f.owner(), id(2)),
            &json!({"expected_revision": revision, "label": "Target", "site_of": id(1)}),
            tx,
        )
        .unwrap();
    let mut body = policy();
    body.targets.push(TargetPolicy {
        target_id: id(2),
        ..body.targets[0].clone()
    });
    f.set_policy(body, tx);
    // A step named on the site: placed there, its run queued for a dispatcher.
    let ticket = ops::create(
        &f.m.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: "On the site".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let step =
        f.m.runtime
            .readiness_define(
                &f.owner(),
                serde_json::from_value(json!({
                    "ticket": {"connection_id": f.m.owner_connection(),
                        "native_id": f.orchestration.id.to_string()},
                    "target_id": id(2), "connection_id": f.m.target_connection(),
                    "native_id": ticket.slug, "prerequisites": [],
                }))
                .unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
            .readiness
            .step
            .step_id;
    // The home's pool, set up by its dispatcher, with a live legacy integrator.
    let now_s = i64::try_from(START / 1000).unwrap();
    let pool = Coordinator::open_with_registry_home(
        Path::new(&f.m.target.root),
        f.m.target_store.root(),
        f.m.home.clone(),
    )
    .unwrap();
    pool.register(
        Role::Integrator,
        "integrator-1",
        "ig1",
        now_s,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    (f, step, ticket, pool)
}

#[test]
fn hs2_5p112z_a_session_on_another_site_joins_the_homes_pool_and_is_told_its_assignment() {
    use crate::coordination::{Assignment, Phase, ReturnRoute};
    clocked!(clock, tx);
    let (f, step, ticket, pool) = on_a_site(&mut tx);
    let now_s = i64::try_from(START / 1000).unwrap();

    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let session = f.record(&format!("sched-start-{step}"));
    assert_eq!(session.target_id, id(2));
    let run = f.run_of(&step);
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    // The pass after the start joined the session's worker to the home's pool, under
    // the session as its generation.
    let joined = pool.state().unwrap();
    assert_eq!(
        joined
            .workers
            .get(&worker_id)
            .map(|w| w.generation.as_str()),
        Some(session.session_id.as_str())
    );
    // It waits on the home's pool, whose integrator assigns: no claim for itself.
    let tick = f.tick(&mut tx);
    let [waiting] = &tick.view.assignments[..] else {
        panic!("one waiting run: {:?}", tick.view.assignments);
    };
    assert_eq!(
        (
            waiting.home_target_id.as_deref(),
            waiting.state.code(),
            waiting.integrator_live
        ),
        (Some(id(1).as_str()), "awaiting_dispatcher", Some(true))
    );
    let told = |f: &Placed| {
        f.host
            .pushes()
            .iter()
            .filter(|(_, text)| text.contains("home site assigned you"))
            .count()
    };
    assert_eq!(told(&f), 0);

    // The home's authority offers the run's exact ticket to the session's worker: the
    // next pass tells the session, and later passes do not tell it again.
    pool.assign(
        "integrator-1",
        "ig1",
        now_s,
        Assignment {
            id: "home-assignment-1".into(),
            worker: worker_id.clone(),
            generation: session.session_id.clone(),
            ticket: hotsheet_ticketing::TicketRef {
                connection_id: run.target.connection_id.clone(),
                native_id: run.target.native_id.clone(),
            },
            slug: ticket.slug.clone(),
            base: "0".repeat(40),
            phase: Phase::Offered,
            commit: None,
            handoff: None,
            return_route: ReturnRoute::HumanRelay,
            recovery_note: None,
            suspension: None,
            suspension_history: Vec::new(),
            scope: Vec::new(),
            transitions: Vec::new(),
            retirement_note: None,
            worktree: None,
        },
    )
    .unwrap();
    f.at(&clock, START + MINUTE);
    f.tick(&mut tx);
    assert_eq!(told(&f), 1);
    for _ in 0..2 {
        f.tick(&mut tx);
    }
    assert_eq!(told(&f), 1);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Queued
    );
    // Its claim of the ticket in the shared store is what the home records as accepted.
    ops::claim_with_eta(
        &f.m.target_store,
        &ticket.id,
        &hotsheet_model::Timestamp::new(NOW),
        hotsheet_model::Timestamp::new("2099-01-01T00:00:00Z"),
        &worker_id,
        None,
        None,
    )
    .unwrap();
    f.tick(&mut tx);
    assert_eq!(
        pool.state().unwrap().assignments["home-assignment-1"].phase,
        Phase::Accepted
    );
}

/// HS2-RQDH0Q: a site worker that released its claim without the handoff the home
/// waits for is asked about on a timer only for 30 minutes after the release: one
/// second after it, doubling to a minute apart, the last ask exactly at the cap. Then
/// the run needs a person: its stored outcome is `needs_attention` with the home's
/// waiting code, a person is asked once on the goal ticket, the explanation says so,
/// and no timed ask is scheduled. Later passes (woken by events) ask the home again but
/// never ask the person twice. Once the home no longer waits for the site's evidence,
/// the pass the worker's note wakes reconciles the outcome away.
#[test]
fn hs2_rqdh0q_a_site_handoff_that_never_arrives_asks_a_person_once() {
    use crate::coordination::{Assignment, Phase, ReturnRoute};
    use crate::orchestration::assignment::SITE_HANDOFF_GIVE_UP_MS;
    clocked!(clock, tx);
    let (f, step, ticket, pool) = on_a_site(&mut tx);
    let owner = f.owner();
    let now_s = i64::try_from(START / 1000).unwrap();
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    let run = f.run_of(&step);
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    pool.assign(
        "integrator-1",
        "ig1",
        now_s,
        Assignment {
            id: "home-assignment-1".into(),
            worker: worker_id.clone(),
            generation: session.session_id.clone(),
            ticket: hotsheet_ticketing::TicketRef {
                connection_id: run.target.connection_id.clone(),
                native_id: run.target.native_id.clone(),
            },
            slug: ticket.slug.clone(),
            base: "0".repeat(40),
            phase: Phase::Offered,
            commit: None,
            handoff: None,
            return_route: ReturnRoute::HumanRelay,
            recovery_note: None,
            suspension: None,
            suspension_history: Vec::new(),
            scope: Vec::new(),
            transitions: Vec::new(),
            retirement_note: None,
            worktree: None,
        },
    )
    .unwrap();
    let claim = |f: &Placed| {
        ops::claim_with_eta(
            &f.m.target_store,
            &ticket.id,
            &hotsheet_model::Timestamp::new(NOW),
            hotsheet_model::Timestamp::new("2099-01-01T00:00:00Z"),
            &worker_id,
            None,
            None,
        )
        .unwrap();
    };
    let release = |f: &Placed, tx: &mut Transaction<'_>| {
        ops::release(&f.m.target_store, &ticket.id, NOW.into(), &worker_id, false).unwrap();
        let synced =
            f.m.runtime
                .run_sync(&owner, &run.run_id, Some(&worker()), tx)
                .unwrap()
                .run;
        assert_eq!(synced.state, RunState::Intervened);
        synced
            .history
            .iter()
            .rev()
            .find(|entry| entry.to == RunState::Intervened)
            .unwrap()
            .at_ms
    };
    let asked = |f: &Placed| {
        f.m.owner_store
            .read_ticket(&f.orchestration.id)
            .unwrap()
            .notes
            .into_iter()
            .filter(|note| note.kind == hotsheet_model::NoteKind::FeedbackNeeded)
            .map(|note| note.text)
            .collect::<Vec<_>>()
    };
    let stored = |f: &Placed| {
        let run = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
        crate::orchestration::assignment::site_handoff_waiting(&run).map(str::to_owned)
    };
    claim(&f);
    f.at(&clock, START + MINUTE);
    f.tick(&mut tx);
    f.m.runtime
        .run_sync(&owner, &run.run_id, Some(&worker()), &mut tx)
        .unwrap();
    // The worker releases without its handoff note.
    let released = release(&f, &mut tx);
    // Asked again one second after the release, then at doubling intervals.
    for (now, due) in [
        (released, released + 1_000),
        (released + 1_000, released + 3_000),
        (released + 3_000, released + 7_000),
    ] {
        f.at(&clock, now);
        let tick = f.tick(&mut tx);
        assert_eq!(tick.view.schedule.retry_at_ms, Some(due), "at {now}");
        assert_eq!(stored(&f), None);
    }
    // The last timed ask is the cap itself.
    let give_up = released + SITE_HANDOFF_GIVE_UP_MS;
    f.at(&clock, give_up - 1);
    let tick = f.tick(&mut tx);
    assert_eq!(tick.view.schedule.retry_at_ms, Some(give_up));
    assert!(asked(&f).is_empty());
    // At the cap: no timed ask, the run needs a person, who is asked once.
    f.at(&clock, give_up);
    let tick = f.tick(&mut tx);
    assert_eq!(tick.view.schedule.retry_at_ms, None);
    assert_eq!(stored(&f).as_deref(), Some("handoff_note_missing"));
    let notes = asked(&f);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(&run.run_id) && notes[0].contains("handoff_note_missing"));
    assert!(!notes[0].contains("On the site"), "no ticket content");
    let explained = f.explain(&step, &mut tx);
    assert_eq!(
        (explained.reason.as_str(), explained.detail.as_deref()),
        ("needs_attention", Some("handoff_note_missing"))
    );
    assert_eq!(explained.retry_at_ms, None);
    // Later passes, woken by events, ask the home again but not the person.
    for later in [give_up + MINUTE, give_up + 10 * MINUTE] {
        f.at(&clock, later);
        let tick = f.tick(&mut tx);
        assert_eq!(tick.view.schedule.retry_at_ms, None);
        assert_eq!(asked(&f).len(), 1);
        assert_eq!(stored(&f).as_deref(), Some("handoff_note_missing"));
    }
    // The worker's note arrives (here with a branch the home refuses, so the home no
    // longer waits for evidence): the pass it wakes reconciles the outcome away.
    ops::add_note(
        &f.m.target_store,
        &ticket.id,
        ulid::Ulid::new(),
        NOW.into(),
        hotsheet_model::NoteKind::Regular,
        format!(
            "## Integration handoff\nBranch: -x\nCommit: {}",
            "a".repeat(40)
        ),
    )
    .unwrap();
    f.at(&clock, give_up + 11 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(stored(&f), None);
    assert_eq!(tick.view.schedule.retry_at_ms, None);
    assert_ne!(
        f.explain(&step, &mut tx).detail.as_deref(),
        Some("handoff_note_missing")
    );
    // Whatever reconciliation now finds is its own outcome; the handoff was asked once.
    let handoff = asked(&f)
        .into_iter()
        .filter(|text| text.contains("still has not seen its handoff"))
        .count();
    assert_eq!(handoff, 1);
}

impl Placed {
    /// HS2-190RDX: press Update Plan as `worker-1`.
    fn update_plan(&self, tx: &mut Transaction<'_>) -> PlanUpdateView {
        self.m
            .runtime
            .plan_update(
                &self.owner(),
                serde_json::from_value(json!({"tool": "claude"})).unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
    }
    /// HS2-190RDX: define a ticket's step in the update's draft.
    fn draft_define(&self, update: &str, slug: &str, tool: Option<&str>, tx: &mut Transaction<'_>) {
        self.m
            .runtime
            .readiness_define(
                &self.owner(),
                serde_json::from_value(json!({
                    "ticket": {"connection_id": self.m.owner_connection(),
                        "native_id": self.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": self.m.target_connection(),
                    "native_id": slug, "prerequisites": [], "tool": tool,
                    "plan_update": update,
                }))
                .unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap();
    }
    fn live_steps(&self, tx: &mut Transaction<'_>) -> Vec<String> {
        self.m
            .runtime
            .readiness_plan(&self.owner(), tx)
            .unwrap()
            .steps
            .into_iter()
            .map(|view| view.readiness.step.step_id)
            .collect()
    }
    fn reason(&self, step_id: &str) -> (RunState, Option<String>) {
        let run = self.run_of(step_id);
        (run.state, run.history.last().unwrap().reason.clone())
    }
}

/// HS2-190RDX: an Update Plan drafts beside the live plan while placement keeps
/// working it, with no pause. Finishing swaps the plan at once: an unchanged step's
/// work keeps running, a removed step's run is withdrawn (`step_removed`) and a
/// changed step's run (`step_replanned`), each session wound down at its safe point
/// and the changed step dispatched again from its new definition; a step that had
/// not started follows the new plan. The swap is audited.
#[test]
fn hs2_190rdx_a_plan_update_swaps_while_work_runs_and_winds_down_only_withdrawn_work() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let keep = f.ready("Keep", &mut tx);
    let drop = f.ready("Drop", &mut tx);
    let waiting = f.ready("Waiting", &mut tx);
    // The target takes two sessions: two steps start, the third waits.
    assert_eq!(
        outcomes(&f.tick(&mut tx)),
        [("started", None), ("started", None)]
    );
    let started: Vec<String> = [&keep, &drop, &waiting]
        .into_iter()
        .filter(|step| {
            f.m.runtime
                .run_list(&f.owner(), false)
                .unwrap()
                .iter()
                .any(|run| run.operation_id.starts_with(&format!("sched-run-{step}")))
        })
        .cloned()
        .collect();
    assert_eq!(started, [keep.clone(), drop.clone()]);
    let keep_slug = f.slug(&f.run_of(&keep));
    let drop_session = f.record(&format!("sched-start-{drop}"));
    let keep_session = f.record(&format!("sched-start-{keep}"));
    let waiting_slug = ops::resolve(
        &f.m.target_store,
        &f.m.runtime
            .plan_step(&f.owner(), &waiting)
            .unwrap()
            .target
            .native_id,
    )
    .unwrap()
    .unwrap()
    .slug;

    // Update Plan: no pause, the policy still places.
    let update = f.update_plan(&mut tx);
    assert_eq!(update.state, PlanUpdateState::Drafting);
    assert_eq!(update.outcome, Some(UpdateOutcome::Started));
    assert_eq!(update.draft_steps, 3);
    assert!(
        update.session.is_some(),
        "the planner shows as Propose Plan's does"
    );
    let status = f.m.runtime.plan_status(&f.owner(), &mut tx).unwrap();
    assert_eq!(status.update.as_ref().unwrap().update_id, update.update_id);
    assert!(status.placement_automatic);

    // The planner drafts: drop is removed, waiting prefers another tool, new work.
    f.m.runtime
        .readiness_remove(
            &f.owner(),
            &serde_json::from_value(json!({"step_id": drop, "plan_update": update.update_id}))
                .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    f.draft_define(&update.update_id, &waiting_slug, Some("codex"), &mut tx);
    let added = ops::create(
        &f.m.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: "Added".into(),
            ..Default::default()
        },
    )
    .unwrap();
    f.draft_define(&update.update_id, &added.slug, None, &mut tx);
    // Meanwhile the live plan and its work are untouched, and a pass keeps both.
    assert_eq!(f.live_steps(&mut tx).len(), 3);
    assert_eq!(f.reason(&drop).0, RunState::Queued);
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &drop_session.session_id).0,
        PlacementAction::Keep
    );

    // Finished: the plan swaps at once.
    let applied =
        f.m.runtime
            .plan_update_finish(
                &f.owner(),
                &serde_json::from_value(json!({"update_id": update.update_id})).unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert_eq!(applied.state, PlanUpdateState::Applied);
    let swap = applied.swap.unwrap();
    assert_eq!(swap.kept, std::slice::from_ref(&keep));
    assert_eq!(swap.removed, std::slice::from_ref(&drop));
    assert_eq!(swap.changed, std::slice::from_ref(&waiting));
    assert_eq!(swap.added.len(), 1);
    assert!(applied.unwithdrawn.is_empty());
    let live = f.live_steps(&mut tx);
    assert!(live.contains(&keep) && live.contains(&waiting) && !live.contains(&drop));
    assert_eq!(
        f.reason(&keep).0,
        RunState::Queued,
        "unchanged work keeps running"
    );
    assert_eq!(
        f.reason(&drop),
        (RunState::Cancelled, Some("step_removed".into()))
    );
    // The removed step's session is wound down at its safe point; the kept one stays.
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &drop_session.session_id),
        (PlacementAction::WindDown, "run_cancelled", None)
    );
    assert_eq!(
        placed(&tick, &keep_session.session_id).0,
        PlacementAction::Keep
    );
    assert_eq!(
        f.record(&drop_session.operation_id).state,
        SessionState::Stopped
    );
    assert!(f.up_next(&keep_slug));
    assert!(
        f.audited("plan_update_apply")
            .iter()
            .any(|(outcome, reason, _)| *outcome == AuditOutcome::Changed
                && reason.as_deref() == Some("plan_update_applied"))
    );

    // A second update changes the running kept step: its run is withdrawn as
    // replanned, and the step stays planned for its new definition.
    let second = f.update_plan(&mut tx);
    assert_ne!(second.update_id, update.update_id);
    f.draft_define(&second.update_id, &keep_slug, Some("codex"), &mut tx);
    let applied =
        f.m.runtime
            .plan_update_finish(
                &f.owner(),
                &PlanUpdateRef::default(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert_eq!(applied.swap.unwrap().changed, std::slice::from_ref(&keep));
    assert_eq!(
        f.reason(&keep),
        (RunState::Cancelled, Some("step_replanned".into()))
    );
    assert!(f.live_steps(&mut tx).contains(&keep));
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &keep_session.session_id),
        (PlacementAction::WindDown, "run_cancelled", None)
    );
}

/// HS2-TCXKEM: a scheduler-started dispatcher whose role prompt fails gets the same bounded
/// replacement as an integrator: wound down and replaced, the last wound down too once its
/// replacements are exhausted, and the project reports `dispatcher_unavailable` with no new
/// dispatcher until the hour is up. The step's worker is not held back.
#[test]
fn hs2_tcxkem_a_dispatcher_that_never_takes_its_role_is_replaced_then_reported() {
    use hotsheet_ticketing::orchestration::{DecisionKind, RoleBlocker, RoleSessionKind};
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let mut body = policy();
    body.placement.role_sessions[0].roles = vec![RoleSessionKind::Dispatcher];
    f.set_policy(body, &mut tx);
    // More ready work than workers take, so a dispatcher stays wanted throughout.
    for n in 0..8 {
        f.ready(&format!("Work {n}"), &mut tx);
    }
    let base = format!("sched-role-dispatcher-{}", id(1));
    let unavailable = |tick: &TickView| {
        tick.view
            .schedule
            .roles_unplaced
            .iter()
            .find(|item| item.reason == RoleBlocker::DispatcherUnavailable)
            .map(|item| (item.role, item.detail.clone(), item.retry_at_ms))
    };
    let dispatcher_starts = |tick: &TickView| {
        tick.outcomes
            .iter()
            .filter(|outcome| {
                outcome.outcome == "started" && outcome.operation_id.starts_with(&base)
            })
            .count()
    };
    for generation in 1..=3 {
        // Each dispatcher's role prompt is refused by its tool.
        f.host
            .push_answers
            .lock()
            .unwrap()
            .extend([PushAttempt::Rejected]);
        let tick = f.tick(&mut tx);
        assert_eq!(
            dispatcher_starts(&tick),
            1,
            "generation {generation}: {:?}",
            tick.outcomes
        );
        let operation = if generation == 1 {
            base.clone()
        } else {
            format!("{base}.{generation}")
        };
        let started = f.record(&operation);
        assert_eq!(started.role, SessionRole::Dispatcher);
        // Its prompt failed: learned on the next read, wound down at once.
        let tick = f.tick(&mut tx);
        let expected = if generation < 3 {
            Some("dispatcher".to_owned())
        } else {
            Some("replacements_exhausted".to_owned())
        };
        assert_eq!(
            placed(&tick, &started.session_id),
            (PlacementAction::WindDown, "role_prompt_failed", expected),
            "generation {generation}"
        );
        assert_eq!(f.record(&operation).state, SessionState::Stopped);
        assert_eq!(unavailable(&tick).is_some(), generation == 3);
    }
    // Exhausted: no fourth dispatcher while the hour runs, and the reason is surfaced.
    let stopped_at = START;
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert_eq!(dispatcher_starts(&tick), 0, "{:?}", tick.outcomes);
        let (role, detail, retry) = unavailable(&tick).expect("dispatcher_unavailable");
        assert_eq!(role, SessionRole::Dispatcher);
        assert_eq!(detail.as_deref(), Some("replacements_exhausted"));
        assert_eq!(retry, Some(stopped_at + 60 * MINUTE));
    }
    let log =
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries;
    assert!(log.iter().any(|entry| {
        entry.record.kind == DecisionKind::RoleUnplaced
            && entry.record.reason.as_deref() == Some("dispatcher_unavailable")
            && entry.record.target_id.as_deref() == Some(id(1).as_str())
    }));
    // The hour is up: a new dispatcher starts.
    f.at(&clock, stopped_at + 60 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(dispatcher_starts(&tick), 1, "{:?}", tick.outcomes);
    assert_eq!(f.record(&format!("{base}.4")).role, SessionRole::Dispatcher);
    assert!(unavailable(&tick).is_none());
}

/// HS2-4JQ41V: a scheduler-started integrator whose role prompt fails is wound down
/// and replaced; once its replacements are exhausted the last is wound down too (never
/// kept in its slot), the project reports `integrator_unavailable` in the plan, the
/// decision log and no start follows until the hour is up, after which one starts.
#[test]
fn hs2_4jq41v_an_integrator_that_never_takes_its_role_is_replaced_then_reported() {
    use hotsheet_ticketing::orchestration::{DecisionKind, RoleBlocker, RoleSessionKind};
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let mut body = policy();
    body.placement.role_sessions[0].roles = vec![RoleSessionKind::Integrator];
    f.set_policy(body, &mut tx);
    f.pool(|state| {
        let handed = super::sessions::assignment("someone", crate::coordination::Phase::Handoff);
        state.assignments.insert(handed.id.clone(), handed);
    });
    let base = format!("sched-role-integrator-{}", id(1));
    let unavailable = |tick: &TickView| {
        tick.view
            .schedule
            .roles_unplaced
            .iter()
            .find(|item| item.reason == RoleBlocker::IntegratorUnavailable)
            .map(|item| (item.detail.clone(), item.retry_at_ms))
    };
    for generation in 1..=3 {
        // Each integrator's role prompt is refused by its tool.
        f.host
            .push_answers
            .lock()
            .unwrap()
            .extend([PushAttempt::Rejected]);
        let tick = f.tick(&mut tx);
        assert_eq!(
            outcomes(&tick),
            [("started", None)],
            "generation {generation}"
        );
        let operation = if generation == 1 {
            base.clone()
        } else {
            format!("{base}.{generation}")
        };
        let started = f.record(&operation);
        assert_eq!(started.role, SessionRole::Integrator);
        // Its prompt failed: learned on the next read, wound down at once.
        let tick = f.tick(&mut tx);
        let expected = if generation < 3 {
            Some("integrator".to_owned())
        } else {
            Some("replacements_exhausted".to_owned())
        };
        assert_eq!(
            placed(&tick, &started.session_id),
            (PlacementAction::WindDown, "role_prompt_failed", expected),
            "generation {generation}"
        );
        assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
        assert_eq!(f.record(&operation).state, SessionState::Stopped);
        assert_eq!(unavailable(&tick).is_some(), generation == 3);
    }
    // Exhausted: no fourth start while the hour runs, and the reason is surfaced.
    let stopped_at = START;
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
        let (detail, retry) = unavailable(&tick).expect("integrator_unavailable");
        assert_eq!(detail.as_deref(), Some("replacements_exhausted"));
        assert_eq!(retry, Some(stopped_at + 60 * MINUTE));
        assert!(tick.view.schedule.retry_at_ms <= retry);
    }
    let log =
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries;
    assert!(log.iter().any(|entry| {
        entry.record.kind == DecisionKind::RoleUnplaced
            && entry.record.reason.as_deref() == Some("integrator_unavailable")
            && entry.record.target_id.as_deref() == Some(id(1).as_str())
    }));
    // The hour is up: a new integrator starts.
    f.at(&clock, stopped_at + 60 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(f.record(&format!("{base}.4")).role, SessionRole::Integrator);
    assert!(unavailable(&tick).is_none());
}

/// HS2-D1W59D: a placed target whose integrator is wanted (a handoff waits in its pool)
/// and the operation base of its scheduler-started integrators.
fn integrator_wanted(tx: &mut Transaction<'_>) -> (Placed, String) {
    use hotsheet_ticketing::orchestration::RoleSessionKind;
    let f = Placed::new(&BOTH, tx);
    let mut body = policy();
    body.placement.role_sessions[0].roles = vec![RoleSessionKind::Integrator];
    f.set_policy(body, tx);
    f.handoff_pool(None);
    (f, format!("sched-role-integrator-{}", id(1)))
}

impl Placed {
    /// HS2-D1W59D: the target's pool with a handoff waiting, and `integrator` (a worker
    /// id) registered as its live integrator when given.
    fn handoff_pool(&self, integrator: Option<&str>) {
        self.pool(|state| {
            let handed =
                super::sessions::assignment("someone", crate::coordination::Phase::Handoff);
            state.assignments.insert(handed.id.clone(), handed);
            state.integrator = integrator.map(|worker_id| role(worker_id, 1_000_000));
        });
    }
}

/// The operation id of generation `n` of a role session.
fn generation_of(base: &str, n: u32) -> String {
    if n == 1 {
        base.to_owned()
    } else {
        format!("{base}.{n}")
    }
}

/// How many sessions of `base` the pass started.
fn role_starts(tick: &TickView, base: &str) -> usize {
    tick.outcomes
        .iter()
        .filter(|outcome| outcome.outcome == "started" && outcome.operation_id.starts_with(base))
        .count()
}

/// `(detail, retry_at_ms)` of the pass's `blocker` entry, if it reports one.
fn role_blocked(
    tick: &TickView,
    blocker: hotsheet_ticketing::orchestration::RoleBlocker,
) -> Option<(Option<String>, Option<u64>)> {
    tick.view
        .schedule
        .roles_unplaced
        .iter()
        .find(|item| item.reason == blocker)
        .map(|item| (item.detail.clone(), item.retry_at_ms))
}

/// HS2-D1W59D: the pass that starts generation `n` of a role session. A generation
/// lost before the previous pass ended may be replaced in the pass that learns of the
/// loss, so this ticks at most twice, and fails if no start follows.
fn starts_generation(f: &Placed, base: &str, n: u32, tx: &mut Transaction<'_>) -> TickView {
    for _ in 0..2 {
        let tick = f.tick(tx);
        if role_starts(&tick, base) > 0 {
            assert_eq!(role_starts(&tick, base), 1, "{:?}", tick.outcomes);
            assert_eq!(
                f.record(&generation_of(base, n)).state,
                SessionState::Running
            );
            return tick;
        }
    }
    panic!("generation {n} of {base} was not started");
}

/// HS2-D1W59D: a scheduler-started integrator whose AI tool crashes at launch, before it
/// ever joins, is a failed attempt like one wound down for not joining. After three
/// generations in a row are lost that way the project reports `integrator_unavailable`
/// and no fourth integrator starts until the hour is up; the start after it is the
/// fourth generation, once.
#[test]
fn hs2_d1w59d_an_integrator_that_crashes_before_joining_is_bounded_then_reported() {
    use hotsheet_ticketing::orchestration::{DecisionKind, RoleBlocker};
    clocked!(clock, tx);
    let (f, base) = integrator_wanted(&mut tx);
    let mut lost_at = START;
    for generation in 1..=3 {
        f.at(&clock, START + u64::from(generation) * MINUTE);
        starts_generation(&f, &base, generation, &mut tx);
        let started = f.record(&generation_of(&base, generation));
        assert_eq!(started.role, SessionRole::Integrator);
        // The tool crashes at launch: the host no longer has the terminal.
        f.host.crash(&f.terminal(&started));
        lost_at = START + u64::from(generation) * MINUTE;
    }
    // The pass that learns of the third loss starts nothing and says why.
    let tick = f.tick(&mut tx);
    for generation in 1..=3 {
        let record = f.record(&generation_of(&base, generation));
        assert_eq!(record.state, SessionState::Lost, "generation {generation}");
        assert_eq!(record.joined_at_ms, None);
    }
    for _ in 0..3 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        let (detail, retry) =
            role_blocked(&tick, RoleBlocker::IntegratorUnavailable).expect("unavailable");
        assert_eq!(detail.as_deref(), Some("replacements_exhausted"));
        assert_eq!(retry, Some(lost_at + 60 * MINUTE));
    }
    assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
    assert_eq!(f.host.launches().len(), 3, "no fourth launch");
    let log =
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries;
    assert!(log.iter().any(|entry| {
        entry.record.kind == DecisionKind::RoleUnplaced
            && entry.record.reason.as_deref() == Some("integrator_unavailable")
    }));
    // Just before the hour: still held back. At the hour: the fourth generation, once.
    f.at(&clock, lost_at + 60 * MINUTE - 1);
    assert_eq!(role_starts(&f.tick(&mut tx), &base), 0);
    f.at(&clock, lost_at + 60 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(role_starts(&tick, &base), 1, "{:?}", tick.outcomes);
    assert!(role_blocked(&tick, RoleBlocker::IntegratorUnavailable).is_none());
    assert_eq!(
        f.record(&generation_of(&base, 4)).state,
        SessionState::Running
    );
    assert_eq!(role_starts(&f.tick(&mut tx), &base), 0);
}

/// HS2-D1W59D: wound down for a refused role prompt (`Stopped`) and lost before joining
/// (`Lost`) count together, in either order: a dispatcher that alternates between them
/// is exhausted on its third generation and the project reports
/// `dispatcher_unavailable`.
#[test]
fn hs2_d1w59d_stopped_and_lost_dispatchers_that_never_joined_count_together() {
    use hotsheet_ticketing::orchestration::{RoleBlocker, RoleSessionKind};
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let mut body = policy();
    body.placement.role_sessions[0].roles = vec![RoleSessionKind::Dispatcher];
    f.set_policy(body, &mut tx);
    for n in 0..8 {
        f.ready(&format!("Work {n}"), &mut tx);
    }
    let base = format!("sched-role-dispatcher-{}", id(1));
    // Generation 1 is lost before joining.
    starts_generation(&f, &base, 1, &mut tx);
    f.host.crash(&f.terminal(&f.record(&base)));
    // Generation 2's role prompt is refused: wound down, with one replacement left.
    f.host
        .push_answers
        .lock()
        .unwrap()
        .extend([PushAttempt::Rejected]);
    let tick = starts_generation(&f, &base, 2, &mut tx);
    assert!(role_blocked(&tick, RoleBlocker::DispatcherUnavailable).is_none());
    let second = f.record(&generation_of(&base, 2));
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &second.session_id),
        (
            PlacementAction::WindDown,
            "role_prompt_failed",
            Some("dispatcher".into())
        )
    );
    assert_eq!(f.record(&second.operation_id).state, SessionState::Stopped);
    // Generation 3 is lost before joining: the third failure in a row.
    let tick = if role_starts(&tick, &base) == 1 {
        tick
    } else {
        starts_generation(&f, &base, 3, &mut tx)
    };
    assert!(role_blocked(&tick, RoleBlocker::DispatcherUnavailable).is_none());
    let third = f.record(&generation_of(&base, 3));
    f.at(&clock, START + MINUTE);
    f.host.crash(&f.terminal(&third));
    for _ in 0..3 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        let (detail, retry) =
            role_blocked(&tick, RoleBlocker::DispatcherUnavailable).expect("unavailable");
        assert_eq!(detail.as_deref(), Some("replacements_exhausted"));
        assert_eq!(retry, Some(START + 61 * MINUTE));
    }
    assert_eq!(f.record(&third.operation_id).state, SessionState::Lost);
}

/// HS2-D1W59D: an integrator that joined its pool and was lost later did take up its
/// role: it is replaced as before, however many lost-before-joining generations came
/// first, and the failures in a row start over from it.
#[test]
fn hs2_d1w59d_an_integrator_lost_after_joining_is_replaced_and_resets_the_count() {
    use hotsheet_ticketing::orchestration::RoleBlocker;
    clocked!(clock, tx);
    let (f, base) = integrator_wanted(&mut tx);
    // Two generations crash at launch: one replacement left.
    for generation in 1..=2 {
        starts_generation(&f, &base, generation, &mut tx);
        f.host
            .crash(&f.terminal(&f.record(&generation_of(&base, generation))));
    }
    // The third joins, then its terminal dies (its pool lease lapses with it).
    starts_generation(&f, &base, 3, &mut tx);
    let third = f.record(&generation_of(&base, 3));
    f.handoff_pool(Some(&third.hosted.as_ref().unwrap().worker_id));
    let tick = f.tick(&mut tx);
    assert_eq!(placed(&tick, &third.session_id).0, PlacementAction::Keep);
    assert!(f.record(&third.operation_id).joined_at_ms.is_some());
    f.at(&clock, START + MINUTE);
    f.host.crash(&f.terminal(&third));
    f.handoff_pool(None);
    // Replaced, though two failures came before it.
    let tick = starts_generation(&f, &base, 4, &mut tx);
    assert!(role_blocked(&tick, RoleBlocker::IntegratorUnavailable).is_none());
    assert_eq!(f.record(&third.operation_id).state, SessionState::Lost);
    // The count starts over: two more crashes are replaced, the third is reported.
    for generation in 4..=5 {
        f.host
            .crash(&f.terminal(&f.record(&generation_of(&base, generation))));
        let tick = starts_generation(&f, &base, generation + 1, &mut tx);
        assert!(role_blocked(&tick, RoleBlocker::IntegratorUnavailable).is_none());
    }
    f.host
        .crash(&f.terminal(&f.record(&generation_of(&base, 6))));
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        assert!(role_blocked(&tick, RoleBlocker::IntegratorUnavailable).is_some());
    }
    assert_eq!(f.host.launches().len(), 6);
}

/// HS2-D1W59D: an integrator that joined and later stopped is not a failure either: a
/// generation lost before joining after it is replaced, not reported.
#[test]
fn hs2_d1w59d_a_joined_integrator_that_stopped_does_not_count_as_failed() {
    use hotsheet_ticketing::orchestration::RoleBlocker;
    clocked!(clock, tx);
    let (f, base) = integrator_wanted(&mut tx);
    starts_generation(&f, &base, 1, &mut tx);
    let first = f.record(&base);
    f.handoff_pool(Some(&first.hosted.as_ref().unwrap().worker_id));
    f.tick(&mut tx);
    assert!(f.record(&base).joined_at_ms.is_some());
    // A person stops it; its lease lapses.
    f.at(&clock, START + MINUTE);
    f.m.runtime
        .session_stop(
            &f.owner(),
            &first.session_id,
            StopSession { force: true },
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    f.handoff_pool(None);
    assert_eq!(f.record(&base).state, SessionState::Stopped);
    for generation in 2..=3 {
        let tick = starts_generation(&f, &base, generation, &mut tx);
        assert!(role_blocked(&tick, RoleBlocker::IntegratorUnavailable).is_none());
        f.host
            .crash(&f.terminal(&f.record(&generation_of(&base, generation))));
    }
    // Two lost in a row after a joined one: one more replacement is due.
    let tick = starts_generation(&f, &base, 4, &mut tx);
    assert!(role_blocked(&tick, RoleBlocker::IntegratorUnavailable).is_none());
}

/// HS2-0VTQFF: under a pattern-only Models list the real executor launches the tool
/// on the newest model the machine reports that matches, and the session record
/// names that model.
#[test]
fn hs2_0vtqff_a_started_session_records_the_resolved_model() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let mut body = policy();
    body.targets[0].tools[0].models = vec!["syn-codex-*".into()];
    f.set_policy(body, &mut tx);
    f.probe.set(|observation| {
        observation.tools.as_mut().unwrap()[0].models =
            Some(vec!["syn-codex-4".into(), "syn-codex-3".into()]);
    });
    let step = f.ready("Pattern", &mut tx);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let session = f.record(&format!("sched-start-{step}"));
    assert_eq!(session.model.as_deref(), Some("syn-codex-4"));
    let launches = f.host.launches();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].model.as_deref(), Some("syn-codex-4"));
    let _ = &clock;
}

/// Claims a test holds by hand: each with its expiry, never a holder or token. A
/// release wait never blocks, since a one-shot pass never waits.
#[derive(Default)]
struct HandHeld(std::sync::Mutex<Vec<hotsheet_ticketing::orchestration::HeldClaim>>);
impl ClaimSource for HandHeld {
    fn held(
        &self,
        namespace: &str,
        _: Option<&Path>,
    ) -> Result<Vec<hotsheet_ticketing::orchestration::HeldClaim>, ClaimsUnreachable> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|claim| claim.namespace == namespace)
            .cloned()
            .collect())
    }
    fn wait_free(&self, _: &str, _: &str, _: std::time::Duration, _: Option<&Path>) -> bool {
        false
    }
}

/// HS2-AK75HT (HS2-YADH9C): a step's own session claiming its resource never defers
/// that step, which is in progress and out of the ready work. When the session is
/// lost while its claim is still live, the step is placed again only once that claim
/// expires, and then on the same run: the lost session's claim is waited out like any
/// other holder's, and nothing is dispatched twice.
#[test]
fn hs2_ak75ht_a_lost_sessions_live_claim_holds_its_step_until_the_claim_expires() {
    clocked!(clock, tx);
    let mut f = Placed::new(&BOTH, &mut tx);
    let claims = Arc::new(HandHeld::default());
    f.m.runtime = f.m.runtime.clone().with_claim_source(claims.clone());
    let step = f.ready("Needs the VM", &mut tx);
    let target_ticket =
        f.m.runtime
            .readiness(&f.owner(), &step, &mut tx)
            .unwrap()
            .readiness
            .step
            .target
            .native_id;
    f.m.runtime
        .readiness_define(
            &f.owner(),
            serde_json::from_value(json!({
                "ticket": {"connection_id": f.m.owner_connection(),
                    "native_id": f.orchestration.id.to_string()},
                "target_id": id(1), "connection_id": f.m.target_connection(),
                "native_id": target_ticket, "prerequisites": [],
                "resources": [{"namespace": "vm", "resource": "macos-vm"}],
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(outcomes(&f.tick(&mut tx)), [("started", None)]);
    let first = f.record(&format!("sched-start-{step}"));
    let run = f.run_of(&step);

    // The session claims the resource for its work. Its own claim holds nothing back:
    // the step is running, so a pass neither defers it nor starts anything.
    let expires = START + 30 * MINUTE;
    *claims.0.lock().unwrap() = vec![hotsheet_ticketing::orchestration::HeldClaim {
        namespace: "vm".into(),
        resource: "macos-vm".into(),
        expires_at_ms: expires,
    }];
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", outcomes(&tick));
        assert!(
            tick.view.schedule.unplaced.is_empty(),
            "{:?}",
            tick.view.schedule.unplaced
        );
        assert!(tick.view.schedule.contention.is_empty());
    }

    // The session crashes with its claim still live: the step waits for the expiry.
    f.at(&clock, START + MINUTE);
    f.host.crash(&f.terminal(&first));
    let tick = f.tick(&mut tx);
    assert!(tick.outcomes.is_empty(), "{:?}", outcomes(&tick));
    assert_eq!(f.record(&first.operation_id).state, SessionState::Lost);
    let deferred = &tick.view.schedule.unplaced;
    assert_eq!(deferred.len(), 1, "{deferred:?}");
    assert_eq!(deferred[0].step_id, step);
    assert_eq!(
        (deferred[0].reason.code(), deferred[0].detail.as_deref()),
        ("resource_held", Some("vm/macos-vm"))
    );
    assert_eq!(tick.view.schedule.retry_at_ms, Some(expires));
    assert_eq!(f.host.launches().len(), 1);
    // Just before the expiry, however often it runs, nothing more happens.
    f.at(&clock, expires - 1);
    for _ in 0..2 {
        assert!(f.tick(&mut tx).outcomes.is_empty());
    }
    assert_eq!(f.host.launches().len(), 1);

    // At the expiry the claim is over: a replacement starts on the same run.
    f.at(&clock, expires);
    assert_eq!(outcomes(&f.tick(&mut tx)), [("started", None)]);
    assert_eq!(f.host.launches().len(), 2);
    let runs = f.m.runtime.run_list(&f.owner(), false).unwrap();
    assert_eq!(runs.len(), 1, "nothing is dispatched twice");
    assert_eq!(runs[0].run_id, run.run_id);
    let replacement = f
        .records()
        .into_iter()
        .find(|session| session.state == SessionState::Running)
        .unwrap();
    assert_eq!(replacement.run_id.as_deref(), Some(run.run_id.as_str()));
    assert_eq!(
        replacement.replaces.as_deref(),
        Some(first.session_id.as_str())
    );
    // The replacement is told the resource its work must hold, as the first was.
    let prompt = &f.host.launches()[1].role_prompt;
    assert!(prompt.contains("`vm/macos-vm`"), "{prompt}");
}

/// HS2-190RDX (HS2-YADH9C): a plan update whose draft and a person's live edit change
/// the same step differently is refused as a whole. The update fails with that step
/// named, the person's edit stands, the draft's other changes are not applied (the
/// step it removed keeps its running work and session), the draft is forgotten, and
/// a new update can open at once. No work is lost to a refused swap.
#[test]
fn hs2_yadh9c_a_conflicting_plan_update_is_refused_without_touching_running_work() {
    clocked!(clock, tx);
    let _ = &clock;
    let f = Placed::new(&BOTH, &mut tx);
    let keep = f.ready("Keep", &mut tx);
    let drop = f.ready("Drop", &mut tx);
    let waiting = f.ready("Waiting", &mut tx);
    assert_eq!(
        outcomes(&f.tick(&mut tx)),
        [("started", None), ("started", None)]
    );
    let drop_session = f.record(&format!("sched-start-{drop}"));
    let slug_of = |step: &str, tx: &mut Transaction<'_>| {
        ops::resolve(
            &f.m.target_store,
            &f.m.runtime
                .readiness(&f.owner(), step, tx)
                .unwrap()
                .readiness
                .step
                .target
                .native_id,
        )
        .unwrap()
        .unwrap()
        .slug
    };
    let waiting_slug = slug_of(&waiting, &mut tx);
    let tool_of = |step: &str, tx: &mut Transaction<'_>| {
        f.m.runtime
            .readiness(&f.owner(), step, tx)
            .unwrap()
            .readiness
            .step
            .tool
    };

    let update = f.update_plan(&mut tx);
    assert_eq!(update.state, PlanUpdateState::Drafting);
    // The planner drafts: drop is removed and waiting prefers codex.
    f.m.runtime
        .readiness_remove(
            &f.owner(),
            &serde_json::from_value(json!({"step_id": drop, "plan_update": update.update_id}))
                .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    f.draft_define(&update.update_id, &waiting_slug, Some("codex"), &mut tx);
    // Meanwhile a person changes the same live step another way.
    f.m.runtime
        .readiness_define(
            &f.owner(),
            serde_json::from_value(json!({
                "ticket": {"connection_id": f.m.owner_connection(),
                    "native_id": f.orchestration.id.to_string()},
                "target_id": id(1), "connection_id": f.m.target_connection(),
                "native_id": waiting_slug, "prerequisites": [], "tool": "claude",
            }))
            .unwrap(),
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(tool_of(&waiting, &mut tx).as_deref(), Some("claude"));

    // Finishing is refused as a conflict naming that step.
    let refused = f.m.runtime.plan_update_finish(
        &f.owner(),
        &serde_json::from_value(json!({"update_id": update.update_id})).unwrap(),
        Some(&worker()),
        &mut tx,
    );
    assert_eq!(
        refused.as_ref().err().map(OrchestrationError::code),
        Some("plan_update_conflict"),
        "{refused:?}"
    );
    let status = f.m.runtime.plan_status(&f.owner(), &mut tx).unwrap();
    let failed = status.update.unwrap();
    assert_eq!(failed.update_id, update.update_id);
    assert_eq!(failed.state, PlanUpdateState::Failed);
    assert_eq!(failed.reason.as_deref(), Some("plan_update_conflict"));
    assert_eq!(failed.conflicts, std::slice::from_ref(&waiting));
    assert_eq!(failed.draft_steps, 0, "the draft is forgotten");
    assert!(failed.swap.is_none());
    // The live plan is the person's: every step stands and the person's edit holds.
    let live = f.live_steps(&mut tx);
    assert!(live.contains(&keep) && live.contains(&drop) && live.contains(&waiting));
    assert_eq!(tool_of(&waiting, &mut tx).as_deref(), Some("claude"));
    // The step the draft removed keeps its run and its session.
    assert!(!f.run_of(&drop).state.is_terminal());
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &drop_session.session_id).0,
        PlacementAction::Keep
    );
    assert_eq!(
        f.record(&drop_session.operation_id).state,
        SessionState::Running
    );
    assert!(
        f.audited("plan_update_apply")
            .iter()
            .any(|(outcome, reason, _)| *outcome == AuditOutcome::Failed
                && reason.as_deref() == Some("plan_update_conflict"))
    );
    // Its later draft writes are refused, and a new update opens at once.
    let late = f.m.runtime.readiness_remove(
        &f.owner(),
        &serde_json::from_value(json!({"step_id": keep, "plan_update": update.update_id})).unwrap(),
        Some(&worker()),
        &mut tx,
    );
    assert_eq!(
        late.as_ref().err().map(OrchestrationError::code),
        Some("plan_update_not_open")
    );
    let next = f.update_plan(&mut tx);
    assert_ne!(next.update_id, update.update_id);
    assert_eq!(next.state, PlanUpdateState::Drafting);
    assert_eq!(next.draft_steps, 3);
}

/// HS2-ESVYQH: an RFC 3339 instant of the test clock, as the pool records it.
fn rfc3339(ms: u64) -> String {
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

/// HS2-ESVYQH: one pool assignment of the run's ticket in `phase`; a `returned_at`
/// makes it a review return with its own `## Review return` note.
fn handed(
    id: &str,
    worker: &str,
    run: &hotsheet_ticketing::orchestration::Run,
    phase: &str,
    returned_at: Option<(u64, &str)>,
) -> crate::coordination::Assignment {
    let mut value = json!({
        "id": id, "worker": worker, "generation": "g1",
        "ticket": {"connection_id": run.target.connection_id, "native_id": run.target.native_id},
        "slug": "TGT-1", "base": "0".repeat(40), "phase": phase, "commit": "b".repeat(40),
        "handoff": {"kind": "code", "commit": "b".repeat(40)},
        "return_route": {"kind": "human_relay"}
    });
    if let Some((at, note)) = returned_at {
        value["phase"] = json!("blocked");
        value["recovery_note"] = json!(note);
        value["transitions"] = json!([{"kind": "review_return", "at": rfc3339(at)}]);
    }
    serde_json::from_value(value).unwrap()
}

impl Placed {
    /// HS2-ESVYQH: the worker claims (or releases) the step's ticket, and the run
    /// learns it from the target.
    fn claim_as(&self, step_id: &str, worker_id: &str, tx: &mut Transaction<'_>) {
        let run = self.run_of(step_id);
        let ticket = ops::resolve(&self.m.target_store, &run.target.native_id)
            .unwrap()
            .unwrap();
        ops::claim_with_eta(
            &self.m.target_store,
            &ticket.id,
            &hotsheet_model::Timestamp::from(NOW),
            hotsheet_model::Timestamp::from("2030-01-01T00:00:00Z"),
            worker_id,
            None,
            None,
        )
        .unwrap();
        self.m
            .runtime
            .run_sync(&self.owner(), &run.run_id, Some(&worker()), tx)
            .unwrap();
    }
    fn release_as(&self, step_id: &str, worker_id: &str, tx: &mut Transaction<'_>) {
        let run = self.run_of(step_id);
        let ticket = ops::resolve(&self.m.target_store, &run.target.native_id)
            .unwrap()
            .unwrap();
        ops::release(
            &self.m.target_store,
            &ticket.id,
            NOW.into(),
            worker_id,
            false,
        )
        .unwrap();
        self.m
            .runtime
            .run_sync(&self.owner(), &run.run_id, Some(&worker()), tx)
            .unwrap();
    }
    fn assignment_details(&self) -> Vec<(Option<String>, Option<String>, Option<String>)> {
        self.m
            .runtime
            .scheduler_decisions(&self.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries
            .into_iter()
            .filter(|entry| {
                entry.record.kind == hotsheet_ticketing::orchestration::DecisionKind::Assignment
            })
            .map(|entry| {
                (
                    entry.record.reason,
                    entry.record.detail,
                    entry.record.outcome,
                )
            })
            .collect()
    }
}

/// HS2-ESVYQH (docs/26 §26.24): a scheduler-placed worker hands off and its handoff
/// is returned for corrections. The run stays unfinished and the step in progress
/// through every round; while the pool's dispatcher is live it assigns the correction
/// and the loop only waits; with no live assigner (a dispatcher-authority pool whose
/// integrator alone is live) the session claims the correction after the wait and is
/// told about that exact return, once; a correction in flight and a return older than
/// the run's last dispatch claim nothing; a second return is claimed and told again;
/// only the ticket's completion finishes the run.
#[test]
fn hs2_esvyqh_a_returned_handoff_is_placed_again_each_round_and_never_finishes_the_run() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let session = f.record(&format!("sched-start-{step}"));
    let terminal = f.terminal(&session);
    let worker_id = session.hosted.as_ref().unwrap().worker_id.clone();
    let run = f.run_of(&step);
    let now_s = |ms: u64| i64::try_from(ms / 1000).unwrap();
    let far = now_s(START) + 100_000;
    // A dispatcher-authority pool: the session joined, the dispatcher and the
    // integrator are live.
    let base = |state: &mut crate::coordination::State, dispatcher_until: i64| {
        state.authority = crate::coordination::Authority::Dispatcher;
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, far));
        state.dispatcher = Some(role("dispatcher-1", dispatcher_until));
        state.integrator = Some(role("integrator-1", far));
    };
    f.pool(|state| base(state, far));
    // The dispatcher assigns it; the worker claims, works and hands off.
    f.claim_as(&step, &worker_id, &mut tx);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Dispatched
    );
    f.at(&clock, START + MINUTE);
    f.release_as(&step, &worker_id, &mut tx);
    f.pool(|state| {
        base(state, far);
        let original = handed("a-1", &worker_id, &run, "handoff", None);
        state.assignments.insert(original.id.clone(), original);
    });
    let after = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_eq!(
        (after.state, after.history.last().unwrap().reason.as_deref()),
        (RunState::Intervened, Some("claim_released"))
    );
    // Awaiting review: nothing to assign, the step is in progress, the session keeps
    // its run (busy, never refilled) and nothing is started for the step.
    let tick = f.tick(&mut tx);
    assert!(
        tick.view.assignments.is_empty(),
        "{:?}",
        tick.view.assignments
    );
    assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
    assert_eq!(f.level(&step, &mut tx), ReadinessLevel::InProgress);
    assert_eq!(
        placement(&tick, &session.session_id).0,
        PlacementAction::Keep
    );
    let listed = f.listed(&mut tx);
    assert_eq!(listed[0].run_id.as_deref(), Some(run.run_id.as_str()));
    assert_eq!(listed[0].activity, SessionActivity::Busy);

    // 1. Returned while the dispatcher is live: it assigns the correction, so the
    //    loop only reports that it waits on it.
    let returned_1 = START + 2 * MINUTE;
    f.at(&clock, returned_1);
    f.pool(|state| {
        base(state, far);
        let original = handed(
            "a-1",
            &worker_id,
            &run,
            "handoff",
            Some((returned_1, "01REVIEWRETURNNOTE0000001")),
        );
        state.assignments.insert(original.id.clone(), original);
    });
    let tick = f.tick(&mut tx);
    let [waiting] = &tick.view.assignments[..] else {
        panic!("one returned run: {:?}", tick.view.assignments);
    };
    assert_eq!(
        (
            waiting.run_id.as_str(),
            waiting.state.code(),
            waiting.returned_at_ms,
            waiting.claim_at_ms,
            waiting.outcome.as_deref()
        ),
        (
            run.run_id.as_str(),
            "awaiting_dispatcher",
            Some(returned_1),
            None,
            None
        )
    );
    assert_eq!(f.explain(&step, &mut tx).reason, "in_progress");
    // A correction the dispatcher assigned is in flight: nothing is reported.
    f.pool(|state| {
        base(state, far);
        let original = handed(
            "a-1",
            &worker_id,
            &run,
            "handoff",
            Some((returned_1, "01REVIEWRETURNNOTE0000001")),
        );
        let correction = handed("a-2", &worker_id, &run, "accepted", None);
        state.assignments.insert(original.id.clone(), original);
        state.assignments.insert(correction.id.clone(), correction);
    });
    assert!(f.tick(&mut tx).view.assignments.is_empty());

    // 2. That correction never happened and the dispatcher's lease lapses. The
    //    integrator is still live, but in a dispatcher-authority pool it assigns
    //    nothing: the wait counts from the return.
    f.pool(|state| {
        base(state, now_s(START));
        let original = handed(
            "a-1",
            &worker_id,
            &run,
            "handoff",
            Some((returned_1, "01REVIEWRETURNNOTE0000001")),
        );
        state.assignments.insert(original.id.clone(), original);
    });
    let due_1 = returned_1 + 2 * MINUTE;
    let tick = f.tick(&mut tx);
    let waiting = &tick.view.assignments[0];
    assert_eq!(
        (
            waiting.state.code(),
            waiting.dispatcher_live,
            waiting.integrator_live,
            waiting.claim_at_ms,
            waiting.outcome.as_deref()
        ),
        (
            "no_live_dispatcher",
            Some(false),
            Some(true),
            Some(due_1),
            None
        )
    );
    assert_eq!(tick.view.schedule.retry_at_ms, Some(due_1));
    let explained = f.explain(&step, &mut tx);
    assert_eq!(
        (explained.reason.as_str(), explained.retry_at_ms),
        ("no_live_dispatcher", Some(due_1))
    );
    assert!(f.assignment_details().contains(&(
        Some("no_live_dispatcher".into()),
        Some("review_returned".into()),
        None
    )));
    f.at(&clock, due_1 - 1);
    assert!(f.tick(&mut tx).outcomes.is_empty());
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Intervened
    );
    // At the time: claimed for the session, which is told to correct that return.
    f.at(&clock, due_1);
    let tick = f.tick(&mut tx);
    assert_eq!(tick.view.assignments[0].outcome.as_deref(), Some("claimed"));
    let claimed = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_eq!(
        (
            claimed.state,
            claimed.worker_id.as_deref(),
            claimed.history.last().unwrap().reason.as_deref()
        ),
        (
            RunState::Dispatched,
            Some(worker_id.as_str()),
            Some("claimed_for_session")
        )
    );
    let told = f.requests(&terminal);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("returned your handoff"), "{told:?}");
    assert!(told[0].contains("01REVIEWRETURNNOTE0000001"), "{told:?}");
    assert!(told[0].contains(&format!("`{}`", f.slug(&run))), "{told:?}");
    assert!(f.assignment_details().contains(&(
        Some("no_live_dispatcher".into()),
        Some("review_returned".into()),
        Some("claimed".into())
    )));
    assert_eq!(f.level(&step, &mut tx), ReadinessLevel::InProgress);
    for _ in 0..2 {
        assert!(f.tick(&mut tx).view.assignments.is_empty());
    }

    // 3. The corrected work is handed off again. The first return is older than the
    //    run's last dispatch, so it claims nothing more.
    f.at(&clock, due_1 + MINUTE);
    f.release_as(&step, &worker_id, &mut tx);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Intervened
    );
    f.at(&clock, due_1 + 10 * MINUTE);
    let tick = f.tick(&mut tx);
    assert!(
        tick.view.assignments.is_empty(),
        "{:?}",
        tick.view.assignments
    );
    assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);

    // 4. The correction is returned too: a second round, claimed and told once more.
    let returned_2 = due_1 + 11 * MINUTE;
    f.at(&clock, returned_2);
    f.pool(|state| {
        base(state, now_s(START));
        let original = handed(
            "a-1",
            &worker_id,
            &run,
            "handoff",
            Some((returned_1, "01REVIEWRETURNNOTE0000001")),
        );
        let correction = handed(
            "a-2",
            &worker_id,
            &run,
            "handoff",
            Some((returned_2, "01REVIEWRETURNNOTE0000002")),
        );
        state.assignments.insert(original.id.clone(), original);
        state.assignments.insert(correction.id.clone(), correction);
    });
    let tick = f.tick(&mut tx);
    assert_eq!(
        (
            tick.view.assignments[0].returned_at_ms,
            tick.view.assignments[0].claim_at_ms
        ),
        (Some(returned_2), Some(returned_2 + 2 * MINUTE))
    );
    f.at(&clock, returned_2 + 2 * MINUTE);
    assert_eq!(
        f.tick(&mut tx).view.assignments[0].outcome.as_deref(),
        Some("claimed")
    );
    let told = f.requests(&terminal);
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[1].contains("01REVIEWRETURNNOTE0000002"), "{told:?}");
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Dispatched
    );

    // 5. Only the ticket's completion finishes the run and the step; the returned
    //    records left in the pool are then nobody's business.
    f.finish(&step, &mut tx);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Completed
    );
    assert_eq!(f.level(&step, &mut tx), ReadinessLevel::Finished);
    assert!(f.tick(&mut tx).view.assignments.is_empty());
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    assert_eq!(f.host.launches().len(), 1);
}

/// HS2-ESVYQH: a run whose session is lost while its handoff awaits review is not
/// placed again; once the handoff is returned it is, through the ordinary placement,
/// on the same run, and the new session's own claim is what the
/// fallback then gives the correction to; a dry run reports the return and claims
/// nothing; a pool that cannot be read concludes nothing.
#[test]
fn hs2_esvyqh_a_returned_run_whose_session_was_lost_is_placed_again_on_the_same_run() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("First", &mut tx);
    f.tick(&mut tx);
    let first = f.record(&format!("sched-start-{step}"));
    let first_worker = first.hosted.as_ref().unwrap().worker_id.clone();
    let run = f.run_of(&step);
    f.claim_as(&step, &first_worker, &mut tx);
    f.at(&clock, START + MINUTE);
    f.release_as(&step, &first_worker, &mut tx);
    let returned = START + 2 * MINUTE;
    let pool = |workers: &[&str]| {
        let workers: Vec<String> = workers.iter().map(|id| (*id).to_owned()).collect();
        let run = run.clone();
        let first_worker = first_worker.clone();
        move |state: &mut crate::coordination::State| {
            for id in &workers {
                state.workers.insert(id.clone(), role(id, 4_000_000_000));
            }
            let original = handed(
                "a-1",
                &first_worker,
                &run,
                "handoff",
                Some((returned, "01REVIEWRETURNNOTE0000001")),
            );
            state.assignments.insert(original.id.clone(), original);
        }
    };
    // The session crashes while its handoff awaits review: the run needs no session
    // then, so nothing is started for it.
    f.pool(|state| {
        state
            .workers
            .insert(first_worker.clone(), role(&first_worker, 4_000_000_000));
        let original = handed("a-1", &first_worker, &run, "handoff", None);
        state.assignments.insert(original.id.clone(), original);
    });
    f.host.crash(&f.terminal(&first));
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
        assert!(tick.view.assignments.is_empty());
    }
    assert_eq!(f.host.launches().len(), 1);
    // Returned for corrections: the step is placed again.
    f.pool(pool(&[&first_worker]));
    f.at(&clock, returned);
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)], "{:?}", tick.outcomes);
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
    let second = f
        .records()
        .into_iter()
        .find(|session| {
            session.state == SessionState::Running && session.session_id != first.session_id
        })
        .expect("a new session");
    assert_eq!(second.run_id.as_deref(), Some(run.run_id.as_str()));
    let second_worker = second.hosted.as_ref().unwrap().worker_id.clone();
    // The new session reads the same return; it has not joined, so it is not given
    // the claim yet.
    let waiting = &tick.view.assignments[0];
    assert_eq!(
        (
            waiting.session_id.as_str(),
            waiting.state.code(),
            waiting.joined
        ),
        (second.session_id.as_str(), "no_live_dispatcher", false)
    );
    // Automatic placement off: a pass past the time only reports.
    let mut manual = policy();
    manual.placement.automatic = Some(false);
    f.set_policy(manual, &mut tx);
    f.pool(pool(&[&first_worker, &second_worker]));
    f.at(&clock, returned + 3 * MINUTE);
    let dry = f.tick(&mut tx);
    assert_eq!(dry.view.assignments[0].outcome, None);
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Intervened
    );
    // An unreadable pool concludes nothing.
    let state =
        std::path::Path::new(&f.m.target.root).join(".git/hotsheet-coordination/state.json");
    std::fs::write(&state, b"not a pool").unwrap();
    f.set_policy(policy(), &mut tx);
    let tick = f.tick(&mut tx);
    assert!(
        tick.view.assignments.is_empty(),
        "{:?}",
        tick.view.assignments
    );
    assert_eq!(
        f.m.runtime.run(&f.owner(), &run.run_id).unwrap().state,
        RunState::Intervened
    );
    // Readable again, joined: the correction is claimed for the new session.
    f.pool(pool(&[&first_worker, &second_worker]));
    let tick = f.tick(&mut tx);
    assert_eq!(tick.view.assignments[0].outcome.as_deref(), Some("claimed"));
    let claimed = f.m.runtime.run(&f.owner(), &run.run_id).unwrap();
    assert_eq!(
        (claimed.state, claimed.worker_id.as_deref()),
        (RunState::Dispatched, Some(second_worker.as_str()))
    );
    assert_eq!(f.level(&step, &mut tx), ReadinessLevel::InProgress);
}

/// `(reason, detail, retry_at_ms)` of the pass's unplaced entry for `step`, if any.
fn step_blocked(
    tick: &TickView,
    step: &str,
) -> Option<(&'static str, Option<String>, Option<u64>)> {
    tick.view
        .schedule
        .unplaced
        .iter()
        .find(|item| item.step_id == step)
        .map(|item| (item.reason.code(), item.detail.clone(), item.retry_at_ms))
}

/// HS2-ADASY5: the worker generation `n` of `step` lost at launch: started (by this
/// pass or the next), then its terminal is gone before it joined.
fn worker_crashes(f: &Placed, step: &str, n: u32, tx: &mut Transaction<'_>) {
    let base = format!("sched-start-{step}");
    starts_generation(f, &base, n, tx);
    let started = f.record(&generation_of(&base, n));
    assert_eq!(started.role, SessionRole::Worker);
    f.host.crash(&f.terminal(&started));
}

/// HS2-ADASY5: a scheduler-started worker whose AI tool crashes at launch, before it
/// ever joins, is a failed attempt of its run. After three such sessions in a row the
/// step is not started again: it reports `never_joined`, detail
/// `replacements_exhausted`, until an hour after the last loss, and then gets one
/// start, on the same run.
#[test]
fn hs2_adasy5_a_worker_that_crashes_before_joining_is_bounded_then_reported() {
    use hotsheet_ticketing::orchestration::DecisionKind;
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("Crashes at launch", &mut tx);
    let base = format!("sched-start-{step}");
    let mut lost_at = START;
    for n in 1..=3 {
        lost_at = START + u64::from(n) * MINUTE;
        f.at(&clock, lost_at);
        worker_crashes(&f, &step, n, &mut tx);
    }
    let run = f.run_of(&step);
    // The pass that learns of the third loss, and every pass after it, starts nothing
    // and says why, however often it runs.
    for _ in 0..3 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        assert_eq!(
            step_blocked(&tick, &step),
            Some((
                "never_joined",
                Some("replacements_exhausted".into()),
                Some(lost_at + 60 * MINUTE)
            ))
        );
        assert!(
            tick.view.schedule.retry_at_ms.unwrap() <= lost_at + 60 * MINUTE,
            "the loop wakes by then"
        );
    }
    for n in 1..=3 {
        let record = f.record(&generation_of(&base, n));
        assert_eq!(record.state, SessionState::Lost, "generation {n}");
        assert_eq!(record.joined_at_ms, None);
        assert_eq!(record.run_id.as_deref(), Some(run.run_id.as_str()));
    }
    assert_eq!(f.host.launches().len(), 3, "no fourth launch");
    // Explain says the same for the step.
    let explained = f.explain(&step, &mut tx);
    let explained = serde_json::to_value(&explained).unwrap();
    assert_eq!(explained["standing"], "not_placed", "{explained}");
    assert_eq!(explained["reason"], "never_joined");
    assert_eq!(explained["detail"], "replacements_exhausted");
    assert_eq!(explained["retry_at_ms"], json!(lost_at + 60 * MINUTE));
    let log =
        f.m.runtime
            .scheduler_decisions(&f.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries;
    assert!(log.iter().any(|entry| {
        entry.record.kind == DecisionKind::Unplaced
            && entry.record.reason.as_deref() == Some("never_joined")
            && entry.record.detail.as_deref() == Some("replacements_exhausted")
    }));
    // HS2-9FS7YX: the timeline card carries the hold, so it reads held, not working.
    let view =
        f.m.runtime
            .orchestration_timeline(&f.owner(), None, 0, &mut tx)
            .unwrap();
    let card = view
        .waves
        .iter()
        .flat_map(|wave| &wave.items)
        .find(|item| item.step_id == step)
        .expect("the held step is on the timeline");
    let hint = card.placement.as_ref().expect("the hold is logged");
    assert_eq!(
        (
            hint.decision.as_str(),
            hint.reason.as_deref(),
            hint.detail.as_deref(),
            hint.retry_at_ms
        ),
        (
            "unplaced",
            Some("never_joined"),
            Some("replacements_exhausted"),
            Some(lost_at + 60 * MINUTE)
        )
    );
    assert!(
        card.run
            .as_ref()
            .is_some_and(|run| hint.at_ms >= run.created_at_ms)
    );
    // Just before the hour: still held back. At the hour: the fourth generation, once,
    // on the same run.
    f.at(&clock, lost_at + 60 * MINUTE - 1);
    assert_eq!(role_starts(&f.tick(&mut tx), &base), 0);
    f.at(&clock, lost_at + 60 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(role_starts(&tick, &base), 1, "{:?}", tick.outcomes);
    assert!(step_blocked(&tick, &step).is_none());
    let fourth = f.record(&generation_of(&base, 4));
    assert_eq!(fourth.state, SessionState::Running);
    assert_eq!(fourth.run_id.as_deref(), Some(run.run_id.as_str()));
    assert_eq!(role_starts(&f.tick(&mut tx), &base), 0);
    // It crashes too: held back again at once, for another hour.
    let again = lost_at + 61 * MINUTE;
    f.at(&clock, again);
    f.host.crash(&f.terminal(&fourth));
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        assert_eq!(
            step_blocked(&tick, &step).map(|(.., retry)| retry),
            Some(Some(again + 60 * MINUTE))
        );
    }
    assert_eq!(f.host.launches().len(), 4);
    assert_eq!(f.m.runtime.run_list(&f.owner(), false).unwrap().len(), 1);
}

/// HS2-ADASY5: a worker that joined its pool and was lost later did take up its work:
/// it is replaced as before, however many lost-before-joining generations came first,
/// and the failures in a row start over from it.
#[test]
fn hs2_adasy5_a_worker_lost_after_joining_is_replaced_and_resets_the_count() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("Joins once", &mut tx);
    let base = format!("sched-start-{step}");
    for n in 1..=2 {
        worker_crashes(&f, &step, n, &mut tx);
    }
    // The third joins, then its terminal dies.
    starts_generation(&f, &base, 3, &mut tx);
    let third = f.record(&generation_of(&base, 3));
    let worker_id = third.hosted.as_ref().unwrap().worker_id.clone();
    f.pool(|state| {
        state
            .workers
            .insert(worker_id.clone(), role(&worker_id, 4_000_000_000));
    });
    let tick = f.tick(&mut tx);
    assert_eq!(placed(&tick, &third.session_id).0, PlacementAction::Keep);
    assert!(f.record(&third.operation_id).joined_at_ms.is_some());
    f.at(&clock, START + MINUTE);
    f.host.crash(&f.terminal(&third));
    f.pool(|_| {});
    // Replaced, though two failures came before it.
    let tick = starts_generation(&f, &base, 4, &mut tx);
    assert!(step_blocked(&tick, &step).is_none());
    assert_eq!(f.record(&third.operation_id).state, SessionState::Lost);
    // The count starts over: two more crashes are replaced, the third is held back.
    f.host
        .crash(&f.terminal(&f.record(&generation_of(&base, 4))));
    for n in 5..=6 {
        worker_crashes(&f, &step, n, &mut tx);
    }
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        assert_eq!(
            step_blocked(&tick, &step).map(|(reason, ..)| reason),
            Some("never_joined")
        );
    }
    assert_eq!(f.host.launches().len(), 6);
}

/// HS2-ADASY5: wound down for not joining (`Stopped`) and lost before joining (`Lost`)
/// count together for a worker's run. Two lost generations leave a third that never
/// joins kept with `replacements_exhausted` rather than wound down; once it is lost
/// too, the step is held back. Another step's failures never count toward this one.
#[test]
fn hs2_adasy5_stopped_and_lost_workers_that_never_joined_count_together() {
    clocked!(clock, tx);
    let f = Placed::new(&BOTH, &mut tx);
    let step = f.ready("Mixed", &mut tx);
    let base = format!("sched-start-{step}");
    // Generation 1 never joins: wound down when its time is up.
    f.tick(&mut tx);
    let first = f.record(&base);
    f.at(&clock, START + 10 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(
        placed(&tick, &first.session_id),
        (PlacementAction::WindDown, "never_joined", None)
    );
    assert_eq!(f.record(&base).state, SessionState::Stopped);
    // Generation 2 crashes at launch.
    worker_crashes(&f, &step, 2, &mut tx);
    // Generation 3 runs and never joins: two failures came before it, so it is kept
    // and reported rather than wound down.
    starts_generation(&f, &base, 3, &mut tx);
    let third = f.record(&generation_of(&base, 3));
    f.at(&clock, START + 30 * MINUTE);
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert!(tick.outcomes.is_empty(), "{:?}", tick.outcomes);
        assert_eq!(
            placed(&tick, &third.session_id),
            (
                PlacementAction::Keep,
                "never_joined",
                Some("replacements_exhausted".into())
            )
        );
    }
    // Another step's run starts and is unaffected by this one's failures.
    let other = f.ready("Unrelated", &mut tx);
    let tick = f.tick(&mut tx);
    assert_eq!(
        role_starts(&tick, &format!("sched-start-{other}")),
        1,
        "{:?}",
        tick.outcomes
    );
    // The kept third is lost: the step is held back for an hour.
    let lost_at = START + 31 * MINUTE;
    f.at(&clock, lost_at);
    f.host.crash(&f.terminal(&third));
    for _ in 0..2 {
        let tick = f.tick(&mut tx);
        assert_eq!(role_starts(&tick, &base), 0, "{:?}", tick.outcomes);
        assert_eq!(
            step_blocked(&tick, &step),
            Some((
                "never_joined",
                Some("replacements_exhausted".into()),
                Some(lost_at + 60 * MINUTE)
            ))
        );
        assert!(step_blocked(&tick, &other).is_none());
    }
    assert_eq!(f.host.launches().len(), 4);
}

/// HS2-EX594V: collects the home-outage notifications a runtime sends.
#[derive(Default)]
struct Notices(std::sync::Mutex<Vec<crate::orchestration::HomeNotification>>);

impl crate::orchestration::HomeNotices for Notices {
    fn notify(&self, notification: &crate::orchestration::HomeNotification) {
        self.0.lock().unwrap().push(notification.clone());
    }
}

impl Notices {
    fn kinds(&self) -> Vec<hotsheet_ticketing::orchestration::HomeNoticeKind> {
        self.0.lock().unwrap().iter().map(|n| n.kind).collect()
    }
}

/// HS2-EX594V: target 2 is another site of target 1's project and the policy disables
/// the home. No role session starts, the step still runs on the site, every surface
/// (plan, tick, explain, timeline) names the outage, and a person is notified once
/// after the delay and once when the home is back. A headless pass (no notifier)
/// records the outage and sends nothing.
#[test]
fn hs2_ex594v_a_disabled_home_is_shown_and_announced_once_each_way() {
    use hotsheet_ticketing::orchestration::{
        HOME_OUTAGE_NOTIFY_AFTER_MS as AFTER, HomeNoticeKind, HomeOutageReason,
    };
    clocked!(clock, tx);
    let mut f = Placed::new(&BOTH, &mut tx);
    bind_and_allow(&f.m, 2, &[], &mut tx);
    allow_on(
        &f.m.runtime,
        &f.m.owner.id,
        &id(2),
        &BOTH,
        &["codex"],
        &mut tx,
    );
    let revision = f.m.runtime.declarations(&f.owner()).unwrap().revision;
    f.m.runtime
        .request(
            "PATCH",
            &format!("/checkouts/{}/orchestration/targets/{}", f.owner(), id(2)),
            &json!({"expected_revision": revision, "label": "Site Two", "site_of": id(1)}),
            &mut tx,
        )
        .unwrap();
    let headless = f.m.runtime.clone();
    let notices = Arc::new(Notices::default());
    f.m.runtime = f.m.runtime.clone().with_home_notices(notices.clone());
    // The home is disabled; the project lists both roles, so only the outage stops them.
    let mut body = policy();
    let site = TargetPolicy {
        target_id: id(2),
        ..body.targets[0].clone()
    };
    body.targets[0].enabled = false;
    body.targets.push(site);
    body.placement.role_sessions = Vec::new();
    f.set_policy(body.clone(), &mut tx);
    let step = f.ready("Either site", &mut tx);

    // The dry run names the outage and records nothing.
    let plan =
        f.m.runtime
            .scheduler_plan(&f.owner(), Some(&worker()), &mut tx)
            .unwrap();
    assert_eq!(plan.home_outages.len(), 1, "{:?}", plan.home_outages);
    assert_eq!(plan.home_outages[0].home_target_id, id(1));
    assert_eq!(plan.home_outages[0].sites, vec![id(2)]);
    assert_eq!(
        plan.home_outages[0].reason,
        Some(HomeOutageReason::Disabled)
    );
    assert!(f.m.runtime.home_outages(&f.owner()).unwrap().is_empty());

    // The first applied pass places the step on the site, starts no role session,
    // records the outage and notifies nobody yet; it passes again at the delay.
    let tick = f.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(tick.outcomes[0].target_id, id(2));
    assert!(
        tick.view
            .schedule
            .placements
            .iter()
            .all(|placement| placement.role.is_none()),
        "{:?}",
        tick.view.schedule.placements
    );
    assert_eq!(tick.view.home_outages[0].since_ms, Some(START));
    assert!(
        tick.view
            .schedule
            .retry_at_ms
            .is_some_and(|at| at <= START + AFTER)
    );
    assert!(notices.kinds().is_empty());
    let wire = serde_json::to_value(&tick.view).unwrap();
    assert_eq!(wire["home_outages"][0]["reason"], "disabled");

    // Explain and the timeline say so as well.
    let explained =
        f.m.runtime
            .scheduler_explain(
                &f.owner(),
                &serde_json::from_value(json!({"step_id": step})).unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert_eq!(
        explained
            .home_outage
            .as_ref()
            .map(|o| o.home_target_id.clone()),
        Some(id(1))
    );
    let timeline =
        f.m.runtime
            .orchestration_timeline(&f.owner(), None, 0, &mut tx)
            .unwrap();
    assert_eq!(timeline.home_outages.len(), 1);
    assert_eq!(timeline.home_outages[0].since_ms, Some(START));

    // A headless pass at the delay records it and sends nothing.
    f.at(&clock, START + AFTER);
    headless
        .scheduler_tick(
            &f.owner(),
            &TickRequest::default(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert!(notices.kinds().is_empty());
    // The server's pass sends it, once.
    f.tick(&mut tx);
    assert_eq!(notices.kinds(), [HomeNoticeKind::Unavailable]);
    {
        let sent = notices.0.lock().unwrap();
        assert_eq!(sent[0].severity, "warning");
        assert_eq!(sent[0].title, "Home site Target is unavailable");
        assert!(sent[0].body.contains("Site Two"), "{}", sent[0].body);
        assert!(sent[0].body.contains("disables"), "{}", sent[0].body);
    }
    f.at(&clock, START + 3 * AFTER);
    f.tick(&mut tx);
    assert_eq!(notices.kinds(), [HomeNoticeKind::Unavailable]);

    // Enabled again: one "returned", and every surface is clear.
    body.targets[0].enabled = true;
    f.set_policy(body, &mut tx);
    f.at(&clock, START + 4 * AFTER);
    let tick = f.tick(&mut tx);
    assert_eq!(
        notices.kinds(),
        [HomeNoticeKind::Unavailable, HomeNoticeKind::Returned]
    );
    assert!(tick.view.home_outages.is_empty());
    assert!(f.m.runtime.home_outages(&f.owner()).unwrap().is_empty());
    let timeline =
        f.m.runtime
            .orchestration_timeline(&f.owner(), None, 0, &mut tx)
            .unwrap();
    assert!(timeline.home_outages.is_empty());
    f.tick(&mut tx);
    assert_eq!(notices.kinds().len(), 2);
}

/// HS2-1CC1TQ: target 2 is another site of target 1's project, which has no work and no
/// session. Its home is on record as out and announced (as a pass with work recorded
/// it). Every applied pass still reads the home, keeps the outage while it is out and
/// asks to pass again on a bounded backoff, so its return is seen and announced once
/// though nothing else would wake the loop.
#[test]
fn hs2_1cc1tq_an_idle_projects_home_is_read_until_it_is_back() {
    use hotsheet_ticketing::orchestration::{
        HOME_OUTAGE_NOTIFY_AFTER_MS as AFTER, HomeNoticeKind, HomeObservation, HomeOutageReason,
        HomeOutageStore,
    };
    clocked!(clock, tx);
    let mut f = Placed::new(&BOTH, &mut tx);
    bind_and_allow(&f.m, 2, &[], &mut tx);
    allow_on(
        &f.m.runtime,
        &f.m.owner.id,
        &id(2),
        &BOTH,
        &["codex"],
        &mut tx,
    );
    let revision = f.m.runtime.declarations(&f.owner()).unwrap().revision;
    f.m.runtime
        .request(
            "PATCH",
            &format!("/checkouts/{}/orchestration/targets/{}", f.owner(), id(2)),
            &json!({"expected_revision": revision, "label": "Site Two", "site_of": id(1)}),
            &mut tx,
        )
        .unwrap();
    let notices = Arc::new(Notices::default());
    f.m.runtime = f.m.runtime.clone().with_home_notices(notices.clone());
    let mut body = policy();
    let site = TargetPolicy {
        target_id: id(2),
        ..body.targets[0].clone()
    };
    body.targets.push(site);
    body.placement.role_sessions = Vec::new();
    f.set_policy(body, &mut tx);

    // The ledger as a pass with work left it: out since START, announced.
    let sites = f.m.runtime.active_project_sites(&f.owner());
    let store = HomeOutageStore::new(&f.m.home);
    let down = [HomeObservation {
        home_target_id: id(1),
        outage: Some((
            HomeOutageReason::Unreachable,
            Some("target_unavailable".into()),
        )),
    }];
    store
        .advance(&f.owner(), &down, &sites, START, None)
        .unwrap();
    let (_, told) = store
        .advance(&f.owner(), &down, &sites, START + AFTER, Some(AFTER))
        .unwrap();
    assert_eq!(told.len(), 1);

    // Still out (its binding is gone), and nothing to place: the pass reads the home
    // anyway, keeps the outage and its start, tells nobody again, and asks to pass
    // again after a wait as long as the outage's age so far.
    super::tickets::unbind(&f.m, 1, &mut tx);
    f.at(&clock, START + 10 * MINUTE);
    let tick = f.tick(&mut tx);
    assert!(tick.view.schedule.placements.is_empty(), "{tick:?}");
    assert_eq!(tick.view.inputs.targets, 1, "only the home is read");
    assert_eq!(tick.view.home_outages.len(), 1, "{tick:?}");
    assert_eq!(tick.view.home_outages[0].since_ms, Some(START));
    assert_eq!(
        tick.view.home_outages[0].reason,
        Some(HomeOutageReason::Unbound)
    );
    assert_eq!(
        tick.view.schedule.retry_at_ms,
        Some(START + 20 * MINUTE),
        "{:?}",
        tick.view.schedule
    );
    assert!(notices.kinds().is_empty());
    // The wait is bounded: an hour into the outage the next read is 30 minutes away.
    f.at(&clock, START + 60 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(tick.view.schedule.retry_at_ms, Some(START + 90 * MINUTE));
    assert!(notices.kinds().is_empty());

    // Back: the next pass, still with nothing to place, says so once and clears every
    // surface; nothing more is asked of the loop for the home.
    super::tickets::rebind(&f.m, 1, &mut tx);
    f.at(&clock, START + 90 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(notices.kinds(), [HomeNoticeKind::Returned]);
    assert!(tick.view.home_outages.is_empty());
    assert_eq!(tick.view.schedule.retry_at_ms, None, "{:?}", tick.view);
    assert!(store.outages(&f.owner()).unwrap().is_empty());
    let timeline =
        f.m.runtime
            .orchestration_timeline(&f.owner(), None, 0, &mut tx)
            .unwrap();
    assert!(timeline.home_outages.is_empty());
    // And an idle project's home is not read again once nothing is on record.
    f.at(&clock, START + 100 * MINUTE);
    let tick = f.tick(&mut tx);
    assert_eq!(notices.kinds(), [HomeNoticeKind::Returned]);
    assert_eq!(tick.view.inputs.targets, 0, "{:?}", tick.view.inputs);
}
