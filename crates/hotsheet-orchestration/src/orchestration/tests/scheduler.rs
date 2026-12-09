//! HS2-ECWG50: the scheduler through the shared runtime against real git ticket
//! stores, a scripted capacity probe and a recording session executor. Synthetic
//! tickets and identities only.
use hotsheet_model::Ticket;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::orchestration::{
    AuditOutcome, CpuCapacity, DecisionKind, DecisionMode, DiskCapacity, GateKind, HostObservation,
    LimitSignal, MachineLimits, MemoryCapacity, PermissionAction, PermissionAnswer,
    PermissionState, PlacementAction, PlacementPolicy, PolicyBody, RunEvent, RunEventJournal,
    RunEventKind, RunEventSource, ScheduledSession, SchedulerStore, SessionActivity, SetPolicy,
    SignalKind, TargetAction, TargetPolicy, ToolAvailability, ToolPolicy, ToolScope,
};
use hotsheet_ticketing::{NewTicket, ops};
use serde_json::{Value, json};
use std::time::Duration;

use super::gates::{CI, Scripted as ScriptedGates, link, sha};
use super::tickets::{Machine, NOW, bind_and_allow, human, machine, unsupported, worker};
use super::*;

/// A probe whose answer the test sets, counting how often the runtime asked.
#[derive(Default)]
struct Probe {
    observation: Mutex<HostObservation>,
    asked: AtomicUsize,
}
impl Probe {
    fn set(&self, change: impl FnOnce(&mut HostObservation)) {
        change(
            &mut self
                .observation
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}
impl CapacityProbe for Probe {
    fn observe(&self, _: &Checkout) -> HostObservation {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.observation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// An idle machine with room and both tools installed.
fn roomy() -> HostObservation {
    HostObservation {
        capabilities: None,
        sampled_at_ms: Some(150),
        memory: MemoryCapacity {
            free_mb: Some(8192),
            total_mb: Some(16_384),
        },
        cpu: CpuCapacity {
            load_percent: Some(10),
            logical_cpus: Some(8),
        },
        disk: DiskCapacity {
            free_mb: Some(60_000),
            total_mb: Some(500_000),
        },
        tools: Some(
            ["codex", "claude"]
                .map(|tool| ToolAvailability {
                    tool: tool.into(),
                    installed: true,
                    configured: true,
                    models: None,
                })
                .into(),
        ),
        sessions: Some(Vec::new()),
    }
}

fn scope(tool: &str) -> ToolScope {
    ToolScope {
        tool: tool.into(),
        models: Vec::new(),
    }
}
/// Target 1 takes two sessions of `codex` (preferred) or `claude`.
fn policy(automatic: bool) -> PolicyBody {
    PolicyBody {
        machine: MachineLimits {
            max_sessions: 4,
            ..MachineLimits::default()
        },
        tools: [("codex", 60), ("claude", 50)]
            .map(|(tool, weight)| ToolPolicy {
                tool: tool.into(),
                max_sessions: Some(4),
                weight: Some(weight),
                accounts: Vec::new(),
            })
            .into(),
        targets: vec![TargetPolicy {
            target_id: id(1),
            enabled: true,
            actions: None,
            tools: vec![scope("codex"), scope("claude")],
            max_sessions: Some(2),
            machine: None,
            speculation: None,
        }],
        placement: PlacementPolicy {
            automatic: Some(automatic),
            actor: Some("worker-1".into()),
            ..PlacementPolicy::default()
        },
        ..PolicyBody::default()
    }
}
fn set_policy(m: &Machine, body: PolicyBody, tx: &mut Transaction<'_>) {
    let expected_revision = m.runtime.policy(&m.owner.id).unwrap().revision;
    m.runtime
        .set_policy(
            &m.owner.id,
            SetPolicy {
                expected_revision,
                policy: body,
            },
            Some(&human()),
            tx,
        )
        .unwrap();
}

struct Setup {
    m: Machine,
    probe: Arc<Probe>,
    sessions: Arc<RecordingSessions>,
    orchestration: Ticket,
}

/// A bound target with a roomy machine, a recording executor, and rules a person
/// remembered: dispatch, and (when `grant_sessions`) codex and claude session starts
/// (HS2-XHQ1EH).
fn setup(grant_sessions: bool, tx: &mut Transaction<'_>) -> Setup {
    let mut m = machine(10, false, unsupported);
    let probe = Arc::new(Probe::default());
    probe.set(|observation| *observation = roomy());
    let sessions = Arc::new(RecordingSessions::default());
    m.runtime = m
        .runtime
        .clone()
        .with_capacity_probe(probe.clone())
        .with_session_executor(sessions.clone());
    bind_and_allow(
        &m,
        1,
        &[
            TargetAction::TicketsRead,
            TargetAction::GatesObserve,
            TargetAction::WorkStart,
        ],
        tx,
    );
    if grant_sessions {
        allow_on(
            &m.runtime,
            &m.owner.id,
            &id(1),
            &[TargetAction::SessionsManage],
            &["codex", "claude"],
            tx,
        );
    }
    let orchestration = m.orchestration_ticket("Coordinate");
    Setup {
        m,
        probe,
        sessions,
        orchestration,
    }
}

impl Setup {
    fn owner(&self) -> String {
        self.m.owner.id.clone()
    }
    /// A new target ticket planned as a step with no prerequisite: confirmed work.
    fn ready(&self, title: &str, tx: &mut Transaction<'_>) -> (Ticket, String) {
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
        let step = self
            .m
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
            .step_id;
        (ticket, step)
    }
    fn tick(&self, tx: &mut Transaction<'_>) -> TickView {
        self.m
            .runtime
            .scheduler_tick(&self.owner(), &TickRequest::default(), Some(&worker()), tx)
            .unwrap()
    }
    fn log(&self) -> Vec<hotsheet_ticketing::orchestration::DecisionRecord> {
        self.m
            .runtime
            .scheduler_decisions(&self.owner(), &DecisionsRequest::default())
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.record)
            .collect()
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
    fn memory(&self) -> Vec<hotsheet_ticketing::orchestration::PlacementMemory> {
        SchedulerStore::new(&self.m.home)
            .memory(&self.owner())
            .unwrap()
    }
}

fn owned(name: &str, owner: &str, activity: SessionActivity) -> ScheduledSession {
    ScheduledSession {
        session_id: name.into(),
        target_id: id(1),
        tool: "codex".into(),
        account: None,
        model: None,
        run_id: None,
        owner_id: Some(owner.into()),
        activity,
        started_at_ms: 0,
        idle_since_ms: None,
        safe_point: activity == SessionActivity::Idle,
        human_takeover: false,
        winding_down: false,
        role: None,
    }
}

fn outcomes(view: &TickView) -> Vec<(&str, Option<&str>)> {
    view.outcomes
        .iter()
        .map(|outcome| (outcome.outcome.as_str(), outcome.detail.as_deref()))
        .collect()
}
fn unplaced(view: &ScheduleView) -> Vec<(&'static str, Option<&str>)> {
    view.schedule
        .unplaced
        .iter()
        .map(|item| (item.reason.code(), item.detail.as_deref()))
        .collect()
}

macro_rules! tx {
    ($tx:ident) => {
        let mut rng = Rng(100);
        let mut $tx = Transaction {
            clock: &Clock,
            rng: &mut rng,
        };
    };
}

#[test]
fn hs2_ecwg50_without_a_policy_nothing_is_scheduled_logged_or_contacted() {
    tx!(tx);
    let s = setup(true, &mut tx);
    s.ready("First", &mut tx);
    let owner = s.owner();
    let plan =
        s.m.runtime
            .scheduler_plan(&owner, Some(&worker()), &mut tx)
            .unwrap();
    assert!(!plan.enabled);
    assert_eq!(plan.mode, DecisionMode::DryRun);
    assert!(plan.schedule.placements.is_empty() && plan.schedule.ranking.is_empty());
    let tick = s.tick(&mut tx);
    assert!(!tick.view.enabled);
    assert_eq!((tick.logged, tick.outcomes.len()), (0, 0));
    assert!(s.log().is_empty());
    assert_eq!(s.probe.asked(), 0);
    assert!(s.sessions.calls().is_empty());
    for file in [
        "orchestration-scheduler.json",
        "orchestration-scheduler-decisions",
        "orchestration-scheduler-wake",
    ] {
        assert!(!s.m.home.join(file).exists(), "{file}");
    }
    assert!(s.m.runtime.scheduler_owners().is_empty());
    let explained =
        s.m.runtime
            .scheduler_explain(
                &owner,
                &serde_json::from_value(json!({"step_id": id(999)})).unwrap(),
                None,
                &mut tx,
            )
            .unwrap();
    assert_eq!(explained.standing, "not_planned");
}

#[test]
fn hs2_ecwg50_a_policy_without_automatic_placement_only_plans_and_logs() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    let (_, second) = s.ready("Second", &mut tx);
    let (_, third) = s.ready("Third", &mut tx);
    set_policy(&s.m, policy(false), &mut tx);
    let owner = s.owner();
    assert!(s.m.runtime.scheduler_owners().is_empty());

    // The plan is a read: it reads capacity through the gate and writes nothing.
    let plan =
        s.m.runtime
            .scheduler_plan(&owner, Some(&worker()), &mut tx)
            .unwrap();
    assert!(plan.enabled);
    assert_eq!(plan.mode, DecisionMode::DryRun);
    assert_eq!(s.probe.asked(), 1, "one target, one reading");
    let starts: Vec<(&str, &str)> = plan
        .schedule
        .placements
        .iter()
        .map(|placement| (placement.steps[0].as_str(), placement.tool.as_str()))
        .collect();
    assert_eq!(
        starts,
        [(first.as_str(), "codex"), (second.as_str(), "codex")]
    );
    assert!(
        plan.schedule
            .placements
            .iter()
            .all(|placement| { placement.action == PlacementAction::Start && placement.probe })
    );
    assert_eq!(unplaced(&plan), [("target_cap", None)]);
    assert_eq!(
        (plan.inputs.work, plan.inputs.confirmed, plan.inputs.targets),
        (3, 3, 1)
    );
    assert_eq!(plan.inputs.executor, "available");
    assert!(!plan.inputs.automatic);
    assert!(s.log().is_empty());

    // Without an actor no target is contacted, and the plan says so.
    let anonymous = s.m.runtime.scheduler_plan(&owner, None, &mut tx).unwrap();
    assert_eq!(s.probe.asked(), 1);
    assert_eq!(
        unplaced(&anonymous),
        [("target_unavailable", Some("actor_required")); 3]
    );

    // A tick computes and logs the same decisions and applies none of them.
    let tick = s.tick(&mut tx);
    assert_eq!(tick.view.mode, DecisionMode::DryRun);
    assert_eq!(tick.trigger, "manual");
    assert!(tick.outcomes.is_empty());
    assert!(s.sessions.calls().is_empty());
    assert!(s.memory().is_empty());
    assert!(!s.m.home.join("orchestration-scheduler.json").exists());
    assert_eq!(tick.logged, 4);
    let log = s.log();
    assert_eq!(
        log.iter().map(|record| record.kind).collect::<Vec<_>>(),
        [
            DecisionKind::Tick,
            DecisionKind::Start,
            DecisionKind::Start,
            DecisionKind::Unplaced
        ]
    );
    for record in &log {
        assert_eq!(record.mode, DecisionMode::DryRun);
        assert_eq!(record.tick_id, tick.tick_id);
        assert_eq!(record.actor_id.as_deref(), Some("worker-1"));
        assert!(record.outcome.is_none() && record.operation_id.is_none());
    }
    let summary = log[0].tick.as_ref().unwrap();
    assert_eq!((summary.starts, summary.unplaced, summary.work), (2, 1, 3));
    assert!(summary.policy_revision.is_some());
    // Each decision carries its reason and the figures it was decided on.
    assert_eq!(log[1].reason.as_deref(), Some("ready_work"));
    assert_eq!(log[1].step_id.as_deref(), Some(first.as_str()));
    let inputs = log[1].inputs.as_ref().unwrap();
    assert_eq!(
        (
            inputs.target_sessions,
            inputs.target_cap,
            inputs.free_ram_mb
        ),
        (1, Some(2), Some(8192))
    );
    assert_eq!(inputs.tool_state.as_deref(), Some("unknown"));
    assert!(log[1].score.is_some());
    assert_eq!(log[3].reason.as_deref(), Some("target_cap"));
    assert_eq!(log[3].step_id.as_deref(), Some(third.as_str()));

    // The log pages by cursor, and a bad page size is refused.
    let page =
        s.m.runtime
            .scheduler_decisions(
                &owner,
                &serde_json::from_value(json!({"limit": 3})).unwrap(),
            )
            .unwrap();
    assert_eq!((page.entries.len(), page.more), (3, true));
    let rest =
        s.m.runtime
            .scheduler_decisions(
                &owner,
                &serde_json::from_value(json!({"after": page.cursor})).unwrap(),
            )
            .unwrap();
    assert_eq!(rest.entries.len(), 1);
    // HS2-77SRHC: the newest first, paging back with `before`; mixing the two
    // directions is refused.
    let decide = |body: serde_json::Value| {
        s.m.runtime
            .scheduler_decisions(&owner, &serde_json::from_value(body).unwrap())
    };
    let newest = decide(json!({"newest": true, "limit": 3})).unwrap();
    let seqs = |page: &hotsheet_ticketing::orchestration::DecisionPage| {
        page.entries
            .iter()
            .map(|entry| entry.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(seqs(&newest), vec![4, 3, 2]);
    assert!(newest.more);
    let earlier = decide(json!({"newest": true, "before": newest.cursor, "limit": 3})).unwrap();
    assert_eq!((seqs(&earlier), earlier.more), (vec![1], false));
    assert!(decide(json!({"newest": true, "after": 1})).is_err());
    assert!(decide(json!({"before": 3})).is_err());
    for limit in [0, 201] {
        assert!(
            s.m.runtime
                .scheduler_decisions(
                    &owner,
                    &serde_json::from_value(json!({"limit": limit})).unwrap()
                )
                .is_err()
        );
    }
    // An explicit dry run of an automatic policy applies nothing either.
    set_policy(&s.m, policy(true), &mut tx);
    assert_eq!(s.m.runtime.scheduler_owners(), std::slice::from_ref(&owner));
    let dry =
        s.m.runtime
            .scheduler_tick(
                &owner,
                &serde_json::from_value(json!({"dry_run": true})).unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert_eq!(dry.view.mode, DecisionMode::DryRun);
    assert!(dry.outcomes.is_empty() && s.sessions.calls().is_empty());
    // Applying needs someone to act as.
    let error =
        s.m.runtime
            .scheduler_tick(&owner, &TickRequest::default(), None, &mut tx)
            .unwrap_err();
    assert_eq!(error.code(), "invalid_request");
}

#[test]
fn hs2_ecwg50_automatic_placement_starts_sessions_through_the_executor_once() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);

    let tick = s.tick(&mut tx);
    assert_eq!(tick.view.mode, DecisionMode::Applied);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(tick.outcomes[0].session_id.as_deref(), Some("session-1"));
    let operation = format!("sched-start-{first}");
    assert_eq!(tick.outcomes[0].operation_id, operation);
    let [SessionCall::Start(request)] = &s.sessions.calls()[..] else {
        panic!("one start");
    };
    assert_eq!(
        (
            request.target_id.clone(),
            request.tool.as_str(),
            request.actor_id.as_str(),
            request.steps.clone(),
            request.probe
        ),
        (id(1), "codex", "worker-1", vec![first.clone()], true)
    );
    assert_eq!(request.operation_id, operation);
    assert_eq!(
        (
            request.load.target_sessions,
            request.load.machine_sessions,
            request.load.tool_sessions
        ),
        (0, 0, 0)
    );
    assert_eq!(request.limits.max_sessions, 4);
    // Logged with its outcome, remembered, and audited.
    let log = s.log();
    assert_eq!(log[1].kind, DecisionKind::Start);
    assert_eq!(log[1].mode, DecisionMode::Applied);
    assert_eq!(log[1].outcome.as_deref(), Some("started"));
    assert_eq!(log[1].session_id.as_deref(), Some("session-1"));
    assert_eq!(log[1].operation_id.as_deref(), Some(operation.as_str()));
    assert_eq!(s.memory()[0].last_started_at_ms, Some(200));
    assert_eq!(
        s.audited("scheduler_start"),
        [(
            AuditOutcome::Succeeded,
            Some("started".into()),
            Some(operation)
        )]
    );

    // The step is still ready until the target's dispatcher assigns it. The session
    // just started takes it: however often a pass runs, nothing more starts.
    for _ in 0..3 {
        let again = s.tick(&mut tx);
        assert!(again.outcomes.is_empty());
        let placement = &again.view.schedule.placements[0];
        assert_eq!(
            (placement.action, placement.reason.code(), &placement.steps),
            (PlacementAction::Keep, "refill", &vec![first.clone()])
        );
    }
    assert_eq!(s.sessions.calls().len(), 1);
    // More work: one more session, to the target's cap of two, and no further.
    s.ready("Second", &mut tx);
    s.ready("Third", &mut tx);
    let more = s.tick(&mut tx);
    assert_eq!(outcomes(&more), [("started", None)]);
    assert_eq!(unplaced(&more.view), [("target_cap", None)]);
    let SessionCall::Start(second) = &s.sessions.calls()[1] else {
        panic!("a start");
    };
    assert_eq!(
        (second.load.target_sessions, second.load.tool_sessions),
        (1, 1)
    );
    assert!(s.tick(&mut tx).outcomes.is_empty());
    assert_eq!(s.sessions.calls().len(), 2);
}

#[test]
fn hs2_xhq1eh_a_start_no_rule_allows_files_a_permission_request_and_nothing_is_done() {
    tx!(tx);
    // HS2-XHQ1EH: no session start is remembered.
    let s = setup(false, &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    let requests = |tx: &mut Transaction<'_>| {
        s.m.runtime
            .permission_list(&owner, tx)
            .unwrap()
            .requests
            .into_iter()
            .map(|view| view.request)
            .collect::<Vec<_>>()
    };

    // A person is asked before a session starts: asked once, however often.
    for _ in 0..3 {
        let tick = s.tick(&mut tx);
        assert_eq!(tick.outcomes.len(), 1);
        assert_eq!(tick.outcomes[0].outcome, "permission_required");
    }
    assert!(s.sessions.calls().is_empty());
    assert!(s.memory().is_empty());
    let asked = requests(&mut tx);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (
            asked[0].key.action,
            asked[0].key.tool.as_deref(),
            asked[0].state,
            asked[0].operation_id.clone(),
            asked[0].actor_id.as_str()
        ),
        (
            PermissionAction::SessionStart,
            Some("codex"),
            PermissionState::Pending,
            format!("sched-start-{first}"),
            "worker-1"
        )
    );
    // The decision log names the request to answer.
    assert_eq!(
        s.log()
            .iter()
            .filter(|record| record.kind == DecisionKind::Start)
            .map(|record| (record.outcome.clone(), record.outcome_detail.clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                Some("permission_required".into()),
                Some(asked[0].request_id.clone())
            );
            3
        ]
    );

    // A person allows it once: the next pass hands the start to the executor. The
    // recording executor starts nothing through the gate, so the scheduler uses the
    // answer itself once the start is reported.
    answer(
        &s.m.runtime,
        &owner,
        &asked[0].request_id,
        PermissionAnswer::AllowOnce,
        &mut tx,
    );
    assert_eq!(outcomes(&s.tick(&mut tx)), [("started", None)]);
    assert_eq!(s.sessions.calls().len(), 1);
    assert_eq!(requests(&mut tx)[0].state, PermissionState::Used);
}

#[test]
fn hs2_xhq1eh_a_denied_start_is_a_typed_outcome_and_never_started() {
    tx!(tx);
    let s = setup(false, &mut tx);
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    s.tick(&mut tx);
    let asked =
        s.m.runtime
            .permission_list(&owner, &mut tx)
            .unwrap()
            .requests
            .remove(0)
            .request;
    answer(
        &s.m.runtime,
        &owner,
        &asked.request_id,
        PermissionAnswer::Deny,
        &mut tx,
    );
    for _ in 0..2 {
        let tick = s.tick(&mut tx);
        assert_eq!(tick.outcomes.len(), 1);
        assert_eq!(tick.outcomes[0].outcome, "permission_denied");
    }
    assert!(s.sessions.calls().is_empty());
    assert_eq!(
        s.m.runtime
            .permission_list(&owner, &mut tx)
            .unwrap()
            .requests
            .len(),
        1
    );
    assert_eq!(
        s.audited("sessions_manage").last().unwrap().0,
        AuditOutcome::Denied
    );
}

#[test]
fn hs2_ecwg50_without_an_executor_the_outcome_is_typed_and_logged() {
    tx!(tx);
    let mut s = setup(true, &mut tx);
    s.m.runtime =
        s.m.runtime
            .clone()
            .with_session_executor(Arc::new(ExecutorUnavailable));
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    for _ in 0..2 {
        let tick = s.tick(&mut tx);
        assert_eq!(tick.view.inputs.executor, "unavailable");
        assert_eq!(tick.view.mode, DecisionMode::Applied);
        assert_eq!(outcomes(&tick), [("executor_unavailable", None)]);
    }
    let log = s.log();
    assert_eq!(log[0].tick.as_ref().unwrap().executor, "unavailable");
    assert_eq!(log[1].outcome.as_deref(), Some("executor_unavailable"));
    // Nothing happened, so nothing is remembered or audited as done.
    assert!(s.memory().is_empty());
    assert!(s.audited("scheduler_start").is_empty());

    // An executor that cannot list its sessions: the pass is marked, nothing is
    // started on a guess, and the listing is not treated as empty.
    let failing = Arc::new(RecordingSessions::default());
    *failing.fail_list.lock().unwrap() = Some("session_store_unreadable".into());
    s.m.runtime = s.m.runtime.clone().with_session_executor(failing.clone());
    let tick = s.tick(&mut tx);
    assert_eq!(tick.view.inputs.executor, "failed");
    assert_eq!(outcomes(&tick), [("executor_failed", None)]);
    assert!(failing.calls().is_empty());
    // A listing that carries anything but identifiers is refused whole.
    *failing.fail_list.lock().unwrap() = None;
    let mut bad = owned("s 1", &s.owner(), SessionActivity::Idle);
    bad.tool = "a tool".into();
    failing.sessions.lock().unwrap().push(bad);
    assert_eq!(s.tick(&mut tx).view.inputs.executor, "failed");
}

#[test]
fn hs2_ecwg50_a_refused_start_backs_off_and_leaves_the_target_alone() {
    tx!(tx);
    let s = setup(true, &mut tx);
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    *s.sessions.refuse_starts.lock().unwrap() = Some("below_ram_floor".into());

    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("refused", Some("below_ram_floor"))]);
    let memory = s.memory();
    assert_eq!(
        (
            memory[0].refusals,
            memory[0].refused_at_ms,
            memory[0].refusal_reason.as_deref()
        ),
        (1, Some(200), Some("below_ram_floor"))
    );
    assert_eq!(
        s.audited("scheduler_start"),
        [(
            AuditOutcome::Failed,
            Some("refused".into()),
            Some(tick.outcomes[0].operation_id.clone())
        )]
    );
    // While the backoff runs the target is neither read nor asked again.
    let (asked, calls) = (s.probe.asked(), s.sessions.calls().len());
    for _ in 0..3 {
        let tick = s.tick(&mut tx);
        assert!(tick.outcomes.is_empty());
        assert_eq!(
            unplaced(&tick.view),
            [("refusal_backoff", Some("below_ram_floor"))]
        );
        assert_eq!(tick.view.schedule.retry_at_ms, Some(200 + 60_000));
    }
    assert_eq!((s.probe.asked(), s.sessions.calls().len()), (asked, calls));
    assert_eq!(s.memory()[0].refusals, 1, "waiting is not another refusal");
}

#[test]
fn hs2_ecwg50_a_machine_without_room_is_reported_and_backed_off() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    // 2500 MB free against a 2048 MB floor and a 1024 MB session.
    s.probe
        .set(|observation| observation.memory.free_mb = Some(2500));
    let explain = |tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_explain(
                &owner,
                &serde_json::from_value(json!({"step_id": first})).unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
    };
    let before = explain(&mut tx);
    assert_eq!(
        (
            before.running,
            before.standing.as_str(),
            before.reason.as_str(),
            before.detail.as_deref(),
            before.rank
        ),
        (
            false,
            "not_placed",
            "machine_refused",
            Some("below_ram_floor"),
            Some(1)
        )
    );
    assert!(s.memory().is_empty(), "explaining remembers nothing");

    let tick = s.tick(&mut tx);
    assert!(tick.outcomes.is_empty() && s.sessions.calls().is_empty());
    assert_eq!(
        unplaced(&tick.view),
        [("machine_refused", Some("below_ram_floor"))]
    );
    assert_eq!(s.memory()[0].refusals, 1);
    let asked = s.probe.asked();
    let after = explain(&mut tx);
    assert_eq!(
        (after.reason.as_str(), after.retry_at_ms),
        ("refusal_backoff", Some(60_200))
    );
    assert_eq!(s.probe.asked(), asked);
}

#[test]
fn hs2_ecwg50_explain_answers_for_every_standing_a_ticket_can_have() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let (first_ticket, first) = s.ready("First", &mut tx);
    let (second_ticket, second) = s.ready("Second", &mut tx);
    let (third_ticket, third) = s.ready("Third", &mut tx);
    set_policy(&s.m, policy(false), &mut tx);
    let owner = s.owner();
    let ask = |body: Value, tx: &mut Transaction<'_>| {
        s.m.runtime.scheduler_explain(
            &owner,
            &serde_json::from_value(body).unwrap(),
            Some(&worker()),
            tx,
        )
    };
    // Would start, by step and by exact ticket; a dry run says it would not be applied.
    let by_ticket = ask(
        json!({"target_id": id(1), "connection_id": s.m.target_connection(),
            "native_id": first_ticket.id.to_string()}),
        &mut tx,
    )
    .unwrap();
    assert_eq!(by_ticket.step_id.as_deref(), Some(first.as_str()));
    assert_eq!(
        (
            by_ticket.standing.as_str(),
            by_ticket.reason.as_str(),
            by_ticket.mode
        ),
        ("start", "ready_work", DecisionMode::DryRun)
    );
    assert_eq!(by_ticket.placement.unwrap().tool, "codex");
    assert_eq!(by_ticket.level.unwrap().code(), "confirmed");
    // Not placed, with the limit that stops it.
    let capped = ask(json!({"step_id": third}), &mut tx).unwrap();
    assert_eq!(
        (
            capped.standing.as_str(),
            capped.reason.as_str(),
            capped.rank
        ),
        ("not_placed", "target_cap", Some(3))
    );
    assert!(capped.score.is_some());

    // Not ready: a step whose prerequisite is unfinished names the readiness reason.
    let blocked =
        s.m.runtime
            .readiness_define(
                &owner,
                serde_json::from_value(json!({
                    "ticket": {"connection_id": s.m.owner_connection(),
                        "native_id": s.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": s.m.target_connection(),
                    "native_id": third_ticket.slug,
                    "prerequisites": [{"kind": "ticket", "target_id": id(1),
                        "connection_id": s.m.target_connection(),
                        "native_id": second_ticket.slug, "gates": "none"}],
                }))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    assert_eq!(blocked.readiness.step.step_id, third);
    let waiting = ask(json!({"step_id": third}), &mut tx).unwrap();
    assert_eq!(
        (
            waiting.standing.as_str(),
            waiting.reason.as_str(),
            waiting.readiness_reasons.clone()
        ),
        (
            "not_ready",
            "blocked",
            vec!["prerequisite_not_finished".to_owned()]
        )
    );
    // Running: an unfinished run stands on the ticket.
    s.m.runtime
        .run_dispatch(
            &owner,
            serde_json::from_value(json!({
                "ticket": {"connection_id": s.m.owner_connection(),
                    "native_id": s.orchestration.id.to_string()},
                "target_id": id(1), "connection_id": s.m.target_connection(),
                "native_id": second_ticket.slug, "operation_id": "op-second",
                "worker_id": "worker-a",
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let running = ask(json!({"step_id": second}), &mut tx).unwrap();
    assert_eq!(
        (
            running.running,
            running.standing.as_str(),
            running.reason.as_str()
        ),
        (true, "running", "in_progress")
    );
    // Not planned, and requests that name nothing or too much.
    let unknown = ask(
        json!({"target_id": id(1), "connection_id": "git", "native_id": "nothing"}),
        &mut tx,
    )
    .unwrap();
    assert_eq!(
        (unknown.standing.as_str(), unknown.reason.as_str()),
        ("not_planned", "no_plan_step")
    );
    for body in [
        json!({}),
        json!({"step_id": first, "target_id": id(1)}),
        json!({"target_id": id(1)}),
    ] {
        assert_eq!(ask(body, &mut tx).unwrap_err().code(), "invalid_request");
    }
}

#[test]
fn hs2_ecwg50_a_tool_limit_moves_the_next_start_to_another_tool_and_wakes_followers() {
    tx!(tx);
    let s = setup(true, &mut tx);
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(false), &mut tx);
    let owner = s.owner();
    let tool = |tx: &mut Transaction<'_>| {
        let plan =
            s.m.runtime
                .scheduler_plan(&owner, Some(&worker()), tx)
                .unwrap();
        (
            plan.schedule
                .placements
                .first()
                .map(|placement| placement.tool.clone()),
            plan.inputs.tools_limited,
        )
    };
    assert_eq!(tool(&mut tx), (Some("codex".into()), 0));
    let token = |m: &Machine| {
        std::fs::read_to_string(m.home.join("orchestration-scheduler-wake/token")).unwrap()
    };
    let before = token(&s.m);
    let limit = |tool: &str| LimitSignal {
        tool: tool.into(),
        account: None,
        kind: SignalKind::UsageLimit,
        at_ms: 150,
        resets_at_ms: Some(100_000),
        cost_cents: None,
        session: None,
    };
    s.m.runtime
        .tool_capacity_signal(&owner, limit("codex"), Some(&worker()), &mut tx)
        .unwrap();
    assert_ne!(token(&s.m), before, "a limit wakes the scheduler");
    assert_eq!(tool(&mut tx), (Some("claude".into()), 1));
    // The same signal again changes nothing and wakes nobody.
    let after = token(&s.m);
    s.m.runtime
        .tool_capacity_signal(&owner, limit("codex"), Some(&worker()), &mut tx)
        .unwrap();
    assert_eq!(token(&s.m), after);
    // Every allowed tool limited: nothing starts, until the first reset.
    OrchestrationRuntime::record_tool_signal_at(&s.m.home, &limit("claude"), 200).unwrap();
    assert_ne!(token(&s.m), after);
    let plan =
        s.m.runtime
            .scheduler_plan(&owner, Some(&worker()), &mut tx)
            .unwrap();
    assert_eq!(unplaced(&plan), [("no_tool_available", Some("limited"))]);
    assert_eq!(plan.schedule.retry_at_ms, Some(100_000));
}

#[test]
fn hs2_ecwg50_sessions_are_wound_down_through_the_gate_at_a_safe_point() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let owner = s.owner();
    set_policy(&s.m, policy(true), &mut tx);
    // Three idle sessions on a target whose cap is two; one a person took over.
    let mut taken = owned("taken", &owner, SessionActivity::Idle);
    taken.human_takeover = true;
    *s.sessions.sessions.lock().unwrap() = vec![
        owned("a", &owner, SessionActivity::Idle),
        owned("b", &owner, SessionActivity::Idle),
        taken,
    ];
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    let [SessionCall::WindDown(request)] = &s.sessions.calls()[..] else {
        panic!("one wind-down");
    };
    assert_eq!(
        (
            request.session_id.as_str(),
            request.reason.as_str(),
            request.operation_id.as_str(),
            request.actor_id.as_str()
        ),
        ("a", "over_cap", "sched-stop-a", "worker-1")
    );
    assert_eq!(s.memory()[0].last_wound_down_at_ms, Some(200));
    assert_eq!(
        s.audited("scheduler_wind_down"),
        [(
            AuditOutcome::Succeeded,
            Some("wind_down_requested".into()),
            Some("sched-stop-a".into())
        )]
    );
    // It is leaving: the next pass asks nothing more of it or of anyone.
    let again = s.tick(&mut tx);
    assert!(again.outcomes.is_empty());
    assert_eq!(s.sessions.calls().len(), 1);

    // The policy stops permitting the target: the remaining owned session is asked
    // to stop on the strength of the grant, and the taken-over one is left alone.
    let mut disabled = policy(true);
    disabled.targets[0].enabled = false;
    set_policy(&s.m, disabled, &mut tx);
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("wind_down_requested", None)]);
    let SessionCall::WindDown(request) = &s.sessions.calls()[1] else {
        panic!("a wind-down");
    };
    assert_eq!(
        (request.session_id.as_str(), request.reason.as_str()),
        ("b", "policy_not_permitted")
    );
    let log = s.log();
    let last = log
        .iter()
        .rev()
        .find(|record| record.kind == DecisionKind::WindDown)
        .unwrap();
    assert_eq!(last.detail.as_deref(), Some("policy_target_disabled"));
    assert_eq!(last.outcome.as_deref(), Some("wind_down_requested"));

    // Every other answer of the executor is a typed outcome.
    for (answer, expected) in [
        (WindDownOutcome::NotAtSafePoint, "not_at_safe_point"),
        (WindDownOutcome::NotFound, "session_not_found"),
        (
            WindDownOutcome::Refused {
                reason: "handoff_pending".into(),
            },
            "refused",
        ),
        (WindDownOutcome::Unavailable, "executor_unavailable"),
    ] {
        *s.sessions.sessions.lock().unwrap() = vec![owned("c", &owner, SessionActivity::Idle)];
        *s.sessions.wind_down_answer.lock().unwrap() = Some(answer);
        assert_eq!(s.tick(&mut tx).outcomes[0].outcome, expected);
    }
}

/// HS2-48H57C, HS2-XHQ1EH: a wind-down only reduces activity. It never asks a person,
/// and a policy that no longer permits the target does not deny it, whatever is
/// remembered.
#[test]
fn hs2_xhq1eh_a_wind_down_never_asks_and_is_never_denied_by_the_policy() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let owner = s.owner();
    let mut body = policy(true);
    body.targets[0].max_sessions = Some(1);
    set_policy(&s.m, body, &mut tx);
    *s.sessions.sessions.lock().unwrap() = vec![
        owned("a", &owner, SessionActivity::Idle),
        owned("b", &owner, SessionActivity::Idle),
    ];
    let tick = s.tick(&mut tx);
    assert_eq!(tick.outcomes[0].outcome, "wind_down_requested");
    assert!(!s.sessions.calls().is_empty());
    // Nothing remembered for session starts, and the target disabled: still stopped.
    let s = setup(false, &mut tx);
    let owner = s.owner();
    let mut disabled = policy(true);
    disabled.targets[0].enabled = false;
    set_policy(&s.m, disabled, &mut tx);
    *s.sessions.sessions.lock().unwrap() = vec![owned("a", &owner, SessionActivity::Idle)];
    assert_eq!(s.tick(&mut tx).outcomes[0].outcome, "wind_down_requested");
    assert!(
        s.m.runtime
            .permission_list(&owner, &mut tx)
            .unwrap()
            .requests
            .is_empty()
    );
}

#[test]
fn hs2_ecwg50_a_session_whose_run_waits_on_ci_is_free_capacity() {
    tx!(tx);
    let mut s = setup(true, &mut tx);
    let ci = ScriptedGates::new(CI, GateKind::Ci);
    s.m.runtime = s.m.runtime.clone().with_gate_provider(ci);
    let owner = s.owner();
    let mut body = policy(false);
    body.targets[0].max_sessions = Some(1);
    set_policy(&s.m, body, &mut tx);
    // A run on one ticket, integrated at a commit whose CI gate is pending.
    let (working, _) = s.ready("Working", &mut tx);
    let run =
        s.m.runtime
            .run_dispatch(
                &owner,
                serde_json::from_value(json!({
                    "ticket": {"connection_id": s.m.owner_connection(),
                        "native_id": s.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": s.m.target_connection(),
                    "native_id": working.slug, "operation_id": "op-working",
                    "worker_id": "worker-a",
                }))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap()
            .run;
    let mut session = owned("s1", &owner, SessionActivity::Busy);
    session.run_id = Some(run.run_id.clone());
    *s.sessions.sessions.lock().unwrap() = vec![session];
    let (_, independent) = s.ready("Independent", &mut tx);
    let fate = |tx: &mut Transaction<'_>| {
        let plan =
            s.m.runtime
                .scheduler_plan(&owner, Some(&worker()), tx)
                .unwrap();
        let placement = plan.schedule.placements[0].clone();
        (
            placement.reason.code(),
            placement.steps,
            unplaced(&plan)
                .into_iter()
                .map(|(code, _)| code)
                .collect::<Vec<_>>(),
        )
    };
    // Busy on its run: the target is full and the independent work waits.
    assert_eq!(fate(&mut tx), ("busy", Vec::new(), vec!["target_cap"]));
    // Its commit goes to CI: the session waits on the gate, and takes the work.
    s.m.runtime
        .gate_link(
            &owner,
            &run.run_id,
            link(&sha('a'), CI),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(fate(&mut tx), ("refill", vec![independent], Vec::new()));
}

fn event(kind: RunEventKind) -> RunEvent {
    RunEvent {
        at_ms: 200,
        run_id: (!kind.is_step_event()).then(|| id(500)),
        step_id: kind.is_step_event().then(|| id(500)),
        kind,
        source: RunEventSource::Orchestrator,
        state: None,
        reason: None,
        actor_id: None,
        dedupe: None,
        gate_id: None,
        gate_state: None,
    }
}

#[test]
fn hs2_ecwg50_the_follower_runs_a_pass_on_events_and_never_on_its_own() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let owner = s.owner();
    let (_, first) = s.ready("First", &mut tx);
    let mut state = SchedulerFollowState::default();
    let step = |state: &mut SchedulerFollowState, wait_ms: u64, tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_follow_step(&owner, state, wait_ms, tx)
    };
    // No policy, then a policy without automatic placement: there is no loop.
    assert_eq!(step(&mut state, 0, &mut tx), SchedulerStep::default());
    set_policy(&s.m, policy(false), &mut tx);
    assert!(!step(&mut state, 0, &mut tx).active);
    assert!(s.log().is_empty() && s.sessions.calls().is_empty());

    // Enabled: the first step is a pass, acting as the policy's actor.
    set_policy(&s.m, policy(true), &mut tx);
    let started = step(&mut state, 0, &mut tx);
    assert_eq!(
        (started.active, started.trigger, started.failed),
        (true, Some("start"), false)
    );
    let [SessionCall::Start(request)] = &s.sessions.calls()[..] else {
        panic!("one start");
    };
    assert_eq!(request.actor_id, "worker-1");
    assert_eq!(request.steps, [first]);
    let logged = s.log().len();
    assert_eq!(s.log()[0].trigger, "start");

    // Nothing changed: no pass, no reading, no log entry, however often it steps.
    let asked = s.probe.asked();
    for _ in 0..3 {
        let idle = step(&mut state, 0, &mut tx);
        assert_eq!((idle.active, idle.trigger), (true, None));
    }
    assert_eq!((s.probe.asked(), s.log().len()), (asked, logged));

    // A lease renewal is not a reason to plan. Any other run event is.
    let journal = RunEventJournal::new(&s.m.home, &owner).unwrap();
    journal.record(event(RunEventKind::Lease)).unwrap();
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    for kind in [
        RunEventKind::Session,
        RunEventKind::Readiness,
        RunEventKind::Gate,
        RunEventKind::Validation,
        RunEventKind::State,
    ] {
        journal.record(event(kind)).unwrap();
        assert_eq!(
            step(&mut state, 0, &mut tx).trigger,
            Some("event"),
            "{kind:?}"
        );
        assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    }
    // The decisions did not change, so those passes logged nothing new.
    assert_eq!(
        s.log().len(),
        logged + 2,
        "the refill after the start, once"
    );
    assert_eq!(s.sessions.calls().len(), 1);

    // A tool limit or a policy change is a signal.
    OrchestrationRuntime::scheduler_wake_at(&s.m.home);
    assert_eq!(step(&mut state, 0, &mut tx).trigger, Some("signal"));
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    // A time the last pass named has come.
    state.retry_at_ms = Some(150);
    let retried = step(&mut state, 0, &mut tx);
    assert_eq!(
        (retried.trigger, retried.retry_at_ms),
        (Some("retry"), None)
    );
    // A time still ahead is not a reason.
    state.retry_at_ms = Some(201);
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    state.retry_at_ms = None;

    // A waiting step is woken by the event itself.
    let home = s.m.home.clone();
    let waker = std::thread::spawn(move || OrchestrationRuntime::scheduler_wake_at(&home));
    let waited = std::time::Instant::now();
    let mut woken = None;
    while woken.is_none() && waited.elapsed() < Duration::from_secs(20) {
        woken = step(&mut state, 5_000, &mut tx).trigger;
    }
    waker.join().unwrap();
    assert_eq!(woken, Some("signal"));

    // Automatic placement is turned off: the change wakes the follower, which ends
    // without a pass.
    let logged = s.log().len();
    set_policy(&s.m, policy(false), &mut tx);
    assert_eq!(step(&mut state, 0, &mut tx), SchedulerStep::default());
    assert_eq!(s.log().len(), logged);
    set_policy(&s.m, policy(true), &mut tx);
    assert_eq!(step(&mut state, 0, &mut tx).trigger, Some("signal"));

    // An executor that fails marks the step, so the host backs off.
    *s.sessions.fail_list.lock().unwrap() = Some("session_store_unreadable".into());
    OrchestrationRuntime::scheduler_wake_at(&s.m.home);
    assert!(step(&mut state, 0, &mut tx).failed);
    // A policy that can no longer be read keeps the loop alive, and failing.
    std::fs::write(
        std::path::Path::new(&s.m.owner.root).join(".hotsheet2/orchestration-policy.json"),
        b"{not json",
    )
    .unwrap();
    let broken = step(&mut state, 0, &mut tx);
    assert_eq!(
        (broken.active, broken.failed, broken.trigger),
        (true, true, None)
    );
}

/// HS2-38MFXT: the checked-in plan written by another machine (an accept or steps,
/// pulled in) moves no run event and no wake marker here; the follower still sees the
/// new revision and runs a pass, once, and a waiting step is woken by the write.
#[test]
fn hs2_38mfxt_a_plan_written_elsewhere_wakes_the_follower() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let owner = s.owner();
    set_policy(&s.m, policy(true), &mut tx);
    s.ready("First", &mut tx);
    let mut state = SchedulerFollowState::default();
    let step = |state: &mut SchedulerFollowState, wait_ms: u64, tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_follow_step(&owner, state, wait_ms, tx)
    };
    assert_eq!(step(&mut state, 0, &mut tx).trigger, Some("start"));
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    let hold = |operation: &str| hotsheet_ticketing::orchestration::PlanHold {
        operation_id: operation.into(),
        template_id: id(700),
        template_name: "Synthetic template".into(),
        goal: hotsheet_ticketing::orchestration::RunTicket {
            connection_id: "elsewhere".into(),
            native_id: id(701),
        },
        goal_slug: None,
        accepted_steps: Vec::new(),
        accepted_at_ms: None,
        accepted_by: None,
        created_at_ms: 1,
    };
    // Another machine: its own home, the same checkout.
    let elsewhere = tempfile::tempdir().unwrap();
    let other_plan = |home: std::path::PathBuf| {
        let root = std::path::PathBuf::from(&s.m.owner.root);
        hotsheet_ticketing::orchestration::PlanRegistry::new(&home, move |_| Ok(root.clone()))
    };
    let write = |operation: &str, tx: &mut Transaction<'_>| {
        other_plan(elsewhere.path().to_path_buf())
            .update_holds(&owner, tx, |holds, _| {
                holds.push(hold(operation));
                Ok(())
            })
            .unwrap();
    };
    write("op-elsewhere", &mut tx);
    assert_eq!(step(&mut state, 0, &mut tx).trigger, Some("plan"));
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    // Unchanged again: the same hold written twice keeps the revision.
    write("op-elsewhere", &mut tx);
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    // A write made here is not a reason: it publishes its own events and marker.
    s.m.runtime
        .plan()
        .update_holds(&owner, &mut tx, |holds, _| {
            holds.push(hold("op-here"));
            Ok(())
        })
        .unwrap();
    assert_eq!(step(&mut state, 0, &mut tx).trigger, None);
    // A waiting step is woken by another machine's write itself.
    let plan = other_plan(elsewhere.path().to_path_buf());
    let owner_id = owner.clone();
    let writer = std::thread::spawn(move || {
        let mut rng = Rng(77);
        let mut tx = Transaction {
            clock: &Clock,
            rng: &mut rng,
        };
        plan.update_holds(&owner_id, &mut tx, |holds, _| {
            holds.push(hold("op-waiting"));
            Ok(())
        })
        .unwrap();
    });
    let waited = std::time::Instant::now();
    let mut woken = None;
    while woken.is_none() && waited.elapsed() < Duration::from_secs(20) {
        woken = step(&mut state, 5_000, &mut tx).trigger;
    }
    writer.join().unwrap();
    assert_eq!(woken, Some("plan"));
}

#[test]
fn hs2_sqs266_removing_a_step_wakes_the_follower_even_when_the_plan_empties() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let owner = s.owner();
    set_policy(&s.m, policy(true), &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    let (_, second) = s.ready("Second", &mut tx);
    let mut state = SchedulerFollowState::default();
    let step = |state: &mut SchedulerFollowState, tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_follow_step(&owner, state, 0, tx)
            .trigger
    };
    let remove = |step_id: &str, tx: &mut Transaction<'_>| {
        s.m.runtime.readiness_remove(
            &owner,
            &serde_json::from_value(json!({ "step_id": step_id })).unwrap(),
            Some(&worker()),
            tx,
        )
    };
    let journal = RunEventJournal::new(&s.m.home, &owner).unwrap();
    // `(reason, dedupe)` of a step's readiness events, oldest first.
    let levels = |step_id: &str| -> Vec<(Option<String>, Option<String>)> {
        journal
            .read(0, 100, Some(step_id))
            .unwrap()
            .entries
            .into_iter()
            .filter(|entry| entry.record.kind == RunEventKind::Readiness)
            .map(|entry| (entry.record.reason, entry.record.dedupe))
            .collect()
    };
    assert_eq!(step(&mut state, &mut tx), Some("start"));
    assert_eq!(step(&mut state, &mut tx), None);

    // A step whose removal moves no other step's level.
    remove(&first, &mut tx).unwrap();
    assert_eq!(step(&mut state, &mut tx), Some("event"));
    assert_eq!(step(&mut state, &mut tx), None);
    // The last step: the plan is empty and no level is left to publish.
    remove(&second, &mut tx).unwrap();
    assert!(
        s.m.runtime
            .readiness_plan(&owner, &mut tx)
            .unwrap()
            .steps
            .is_empty()
    );
    assert_eq!(step(&mut state, &mut tx), Some("event"));
    assert_eq!(step(&mut state, &mut tx), None);
    // Each removal is its step's last event, published once.
    for removed in [&first, &second] {
        let published = levels(removed);
        assert_eq!(
            published.last().unwrap(),
            &(Some("removed".into()), Some(format!("removed-{removed}"))),
            "{published:?}"
        );
        assert_eq!(
            published
                .iter()
                .filter(|(reason, _)| reason.as_deref() == Some("removed"))
                .count(),
            1
        );
    }
    // Removing it again changes nothing and publishes nothing.
    assert!(matches!(
        remove(&second, &mut tx),
        Err(OrchestrationError::Readiness(
            hotsheet_ticketing::orchestration::ReadinessError::StepNotFound
        ))
    ));
    assert_eq!(step(&mut state, &mut tx), None);

    // Empty, then planned again: the new step is new work with its own levels.
    let (_, third) = s.ready("Third", &mut tx);
    assert_ne!(third, second);
    assert_eq!(step(&mut state, &mut tx), Some("event"));
    assert_eq!(
        levels(&third),
        [(Some("confirmed".into()), Some("readiness-1".into()))]
    );
    // And removed again: the loop hears of it once more.
    remove(&third, &mut tx).unwrap();
    assert_eq!(step(&mut state, &mut tx), Some("event"));
    assert_eq!(step(&mut state, &mut tx), None);
}

#[test]
fn hs2_ecwg50_scheduler_routes_share_the_runtime_and_validate_their_bodies() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    set_policy(&s.m, policy(false), &mut tx);
    let owner = s.owner();
    let base = format!("/checkouts/{owner}/orchestration/scheduler");
    let actor = json!({"role": "ai", "id": "worker-1"});
    let mut call = |operation: &str, mut body: Value| {
        body["actor"] = actor.clone();
        s.m.runtime
            .request("POST", &format!("{base}/{operation}"), &body, &mut tx)
    };
    let plan = call("plan", json!({})).unwrap();
    assert_eq!(plan["enabled"], true);
    assert_eq!(plan["mode"], "dry_run");
    assert_eq!(plan["placements"][0]["action"], "start");
    assert_eq!(plan["placements"][0]["steps"][0], first.as_str());
    assert_eq!(plan["ranking"][0]["score"]["priority"], 2000);
    let explained = call("explain", json!({"step_id": first})).unwrap();
    assert_eq!(explained["standing"], "start");
    let tick = call("tick", json!({})).unwrap();
    assert_eq!(tick["mode"], "dry_run");
    assert_eq!(tick["logged"], 2);
    assert_eq!(tick["outcomes"], json!([]));
    let log = call("decisions", json!({})).unwrap();
    assert_eq!(log["entries"][0]["kind"], "tick");
    assert_eq!(log["entries"][1]["kind"], "start");
    assert_eq!(log["entries"][1]["reason"], "ready_work");
    // Unknown members and operations are refused, and nothing was started.
    for (operation, body) in [
        ("plan", json!({"extra": 1})),
        ("tick", json!({"dry": true})),
        ("explain", json!({"step": first})),
        ("decisions", json!({"since": 0})),
        ("apply", json!({})),
    ] {
        assert_eq!(
            call(operation, body).unwrap_err().code(),
            "invalid_request",
            "{operation}"
        );
    }
    for path in [format!("{base}/plan"), format!("{base}/tick")] {
        assert!(is_path(&path) && is_machine_path(&path), "{path}");
    }
    assert!(s.sessions.calls().is_empty());
    let _ = MutationActor::parse("ai", Some("worker-1".into())).unwrap();
}
/// HS2-2FG91X: scheduling around claimable resources, on the same fixtures.
mod resources;

/// HS2-DG0YPA: a start the executor answers by adopting a live session is logged as
/// `adopted` with that session and run, audited, and is not a start: the target's
/// memory is unchanged.
#[test]
fn hs2_dg0ypa_an_adopted_start_is_logged_and_audited_and_not_remembered() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let (_, first) = s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    *s.sessions
        .adopt_starts
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(("session-held".into(), "run-held".into()));
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("adopted", None)]);
    assert_eq!(
        (
            tick.outcomes[0].session_id.as_deref(),
            tick.outcomes[0].run_id.as_deref()
        ),
        (Some("session-held"), Some("run-held"))
    );
    let log = s.log();
    assert_eq!(log[1].kind, DecisionKind::Start);
    assert_eq!(log[1].outcome.as_deref(), Some("adopted"));
    assert_eq!(log[1].session_id.as_deref(), Some("session-held"));
    assert_eq!(log[1].run_id.as_deref(), Some("run-held"));
    assert!(s.memory().is_empty());
    assert_eq!(
        s.audited("scheduler_start"),
        [(
            AuditOutcome::Succeeded,
            Some("adopted".into()),
            Some(format!("sched-start-{first}"))
        )]
    );
}

/// HS2-J3ZF27: a Software project has no orchestration. Its kept automatic policy
/// places nothing, the loop ends, every acting action is refused by the gate with a
/// typed detail, while observation and winding down stay allowed; switching back to
/// Orchestration resumes placement from the same policy.
#[test]
fn hs2_j3zf27_a_software_project_places_and_dispatches_nothing() {
    use hotsheet_ticketing::orchestration::{
        AccessRequest, DenialReason, ProjectType, SessionRequest, SetProjectType, TargetRef,
    };
    tx!(tx);
    let s = setup(true, &mut tx);
    let owner = s.owner();
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let switch = |kind: ProjectType, tx: &mut Transaction<'_>| {
        s.m.runtime
            .set_project_type(
                &owner,
                SetProjectType {
                    project_type: kind,
                    keep_projects: true,
                },
                Some(&human()),
                tx,
            )
            .unwrap()
    };
    // A project that declared targets before Project Type existed orchestrates.
    assert_eq!(
        s.m.runtime.project_type(&owner).unwrap().project_type,
        ProjectType::Orchestration
    );
    assert_eq!(s.m.runtime.scheduler_owners(), std::slice::from_ref(&owner));

    // Back to Software, keeping the projects and the automatic policy.
    let mut state = SchedulerFollowState::default();
    let view = switch(ProjectType::Software, &mut tx);
    assert!(view.changed && view.active_projects == 1);
    assert!(s.m.runtime.scheduler_owners().is_empty());
    // The loop ends at once, without a pass; repeated steps stay ended.
    for _ in 0..2 {
        assert_eq!(
            s.m.runtime
                .scheduler_follow_step(&owner, &mut state, 0, &mut tx),
            SchedulerStep::default()
        );
    }
    // A manual tick and a plan are dry runs: nothing starts.
    for _ in 0..2 {
        let tick = s.tick(&mut tx);
        assert_eq!(tick.view.mode, DecisionMode::DryRun);
        assert!(tick.outcomes.is_empty());
    }
    let planned =
        s.m.runtime
            .scheduler_plan(&owner, Some(&worker()), &mut tx)
            .unwrap();
    assert_eq!(planned.mode, DecisionMode::DryRun);
    assert!(s.sessions.calls().is_empty());

    // Acting actions are refused by the gate, even a person's own, and audited.
    let target = TargetRef {
        owner_checkout_id: owner.clone(),
        target_id: id(1),
    };
    for (actor, operation) in [(worker(), "op-ai"), (human(), "op-person")] {
        let refused = s.m.runtime.authorize(
            &target,
            Some(&actor),
            ActionRequest {
                operation_id: Some(operation.into()),
                ..ActionRequest::new(TargetAction::WorkStart)
            },
            &mut tx,
        );
        assert!(matches!(
            refused,
            Err(OrchestrationError::Denied(DenialReason::PolicyDenied))
        ));
    }
    assert_eq!(
        s.audited("work_start")
            .into_iter()
            .map(|(outcome, reason, _)| (outcome, reason))
            .collect::<Vec<_>>(),
        vec![
            (
                AuditOutcome::Denied,
                Some("policy_project_software".to_owned())
            );
            2
        ]
    );
    // The side-effect-free check says why; the dry run agrees.
    let start = SessionRequest {
        tool: "codex".into(),
        model: None,
        running: 0,
        starting: true,
    };
    let check = |session: Option<SessionRequest>, action, tx: &mut Transaction<'_>| {
        let mut request = AccessRequest::new("worker-1".to_owned(), action);
        request.session = session;
        s.m.runtime.access(&target, &request, false, tx).unwrap()
    };
    let asked = check(Some(start.clone()), TargetAction::SessionsManage, &mut tx);
    assert_eq!(
        (asked.allowed, asked.detail.as_deref()),
        (false, Some("policy_project_software"))
    );
    // Observation and winding down stay allowed: running work stays as it is.
    assert!(check(None, TargetAction::TicketsRead, &mut tx).allowed);
    let stop = SessionRequest {
        starting: false,
        ..start
    };
    assert!(check(Some(stop), TargetAction::SessionsManage, &mut tx).allowed);
    let dry =
        s.m.runtime
            .dry_run_policy(&owner, serde_json::from_value(json!({})).unwrap())
            .unwrap();
    let details: Vec<_> = dry.targets[0]
        .actions
        .iter()
        .map(|action| (action.action, action.policy_detail))
        .collect();
    for (action, detail) in details {
        let expected = (!action.observes()).then_some("policy_project_software");
        assert_eq!(detail, expected, "{action:?}");
    }

    // Forward again: the kept policy places at once.
    switch(ProjectType::Orchestration, &mut tx);
    assert_eq!(s.m.runtime.scheduler_owners(), std::slice::from_ref(&owner));
    let resumed =
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!((resumed.active, resumed.trigger), (true, Some("start")));
    assert_eq!(s.sessions.calls().len(), 1);
}

/// HS2-AWB7BX: wait (on state) until `done` or the bound passes.
fn until_state(bound: Duration, mut done: impl FnMut() -> bool) -> bool {
    let began = std::time::Instant::now();
    while began.elapsed() < bound {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

/// HS2-AWB7BX: follow steps until one is triggered, within `bound`.
fn followed_until(
    s: &Setup,
    state: &mut SchedulerFollowState,
    bound: Duration,
    tx: &mut Transaction<'_>,
) -> Option<&'static str> {
    let began = std::time::Instant::now();
    let mut trigger = None;
    while trigger.is_none() && began.elapsed() < bound {
        trigger =
            s.m.runtime
                .scheduler_follow_step(&s.owner(), state, 1_000, tx)
                .trigger;
    }
    trigger
}

#[test]
fn hs2_awb7bx_a_machine_that_gets_room_wakes_the_follower() {
    tx!(tx);
    let mut s = setup(true, &mut tx);
    s.m.runtime =
        s.m.runtime
            .clone()
            .with_capacity_resample(Duration::from_millis(20));
    let (_, first) = s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    s.probe
        .set(|observation| observation.memory.free_mb = Some(2500));
    let mut state = SchedulerFollowState::default();
    let pass =
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!(pass.trigger, Some("start"));
    assert!(s.sessions.calls().is_empty());
    // The target is followed from the version the pass read.
    assert_eq!(s.m.runtime.capacity_watches(&owner), [id(1)]);
    let asked = s.probe.asked();
    assert!(until_state(Duration::from_secs(5), || s.probe.asked() > asked));
    // While the capacity stands still nothing wakes the loop.
    assert_eq!(
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 300, &mut tx)
            .trigger,
        None
    );
    // Room appears on the machine: the follow sees the change, lifts the refusal and
    // wakes the loop, which starts the work long before the backoff ends.
    s.probe.set(|observation| *observation = roomy());
    assert_eq!(
        followed_until(&s, &mut state, Duration::from_secs(20), &mut tx),
        Some("signal")
    );
    let [SessionCall::Start(request)] = &s.sessions.calls()[..] else {
        panic!("one start: {:?}", s.sessions.calls());
    };
    assert_eq!(request.steps, [first]);
    assert!(s.memory().iter().all(|entry| entry.refusals == 0));
    assert!(until_state(Duration::from_secs(5), || s
        .m
        .runtime
        .capacity_watches(&owner)
        .is_empty()));
}

#[test]
fn hs2_awb7bx_a_followed_capacity_refusal_waits_for_the_change_not_the_time() {
    tx!(tx);
    let mut s = setup(true, &mut tx);
    s.m.runtime =
        s.m.runtime
            .clone()
            .with_capacity_resample(Duration::from_millis(20));
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    // The host refuses the start for its own reason after the pass saw room.
    *s.sessions.refuse_starts.lock().unwrap() = Some("below_ram_floor".into());
    let mut state = SchedulerFollowState::default();
    let first =
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!(first.trigger, Some("start"));
    assert_eq!(
        s.memory()[0].refusal_reason.as_deref(),
        Some("below_ram_floor")
    );
    // Without a follow the backoff retry stood; the next pass, with the target
    // followed, waits for the change instead of a time.
    OrchestrationRuntime::scheduler_wake_at(&s.m.home);
    let next =
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!(next.trigger, Some("signal"));
    assert_eq!(s.m.runtime.capacity_watches(&owner), [id(1)]);
    let view = s.tick(&mut tx).view;
    assert_eq!(
        unplaced(&view),
        [("refusal_backoff", Some("below_ram_floor"))]
    );
    assert_eq!(view.schedule.unplaced[0].retry_at_ms, None);
    // The machine changes: the refusal is lifted and the target asked again.
    *s.sessions.refuse_starts.lock().unwrap() = None;
    s.probe
        .set(|observation| observation.memory.free_mb = Some(12_288));
    assert_eq!(
        followed_until(&s, &mut state, Duration::from_secs(20), &mut tx),
        Some("signal")
    );
    assert!(s.memory().iter().all(|entry| entry.refusals == 0));
    assert!(
        s.sessions
            .calls()
            .iter()
            .filter(|call| matches!(call, SessionCall::Start(_)))
            .count()
            >= 2
    );
}

#[test]
fn hs2_awb7bx_a_follow_ends_without_an_event_and_keeps_the_backoff() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let target = TargetRef {
        owner_checkout_id: s.owner(),
        target_id: id(1),
    };
    // A version that is not current answers at once as a change.
    let changed = s.m.runtime.follow_capacity_change(
        &target,
        &worker(),
        &[],
        "0000000000000000",
        std::time::Instant::now() + Duration::from_secs(30),
        &mut tx,
    );
    assert!(matches!(changed, CapacityFollow::Changed(_)));
    // A deadline already passed asks nothing.
    let asked = s.probe.asked();
    assert_eq!(
        s.m.runtime.follow_capacity_change(
            &target,
            &worker(),
            &[],
            "0000000000000000",
            std::time::Instant::now(),
            &mut tx,
        ),
        CapacityFollow::Ended("deadline".into())
    );
    assert_eq!(s.probe.asked(), asked);
    // A target the gate cannot reach ends the follow before the host is asked.
    let undeclared = TargetRef {
        owner_checkout_id: s.owner(),
        target_id: id(7),
    };
    assert!(matches!(
        s.m.runtime.follow_capacity_change(
            &undeclared,
            &worker(),
            &[],
            "0000000000000000",
            std::time::Instant::now() + Duration::from_secs(30),
            &mut tx,
        ),
        CapacityFollow::Ended(code) if code != "deadline"
    ));
    assert_eq!(s.probe.asked(), asked);
}

/// HS2-SV4SMY: the capacity reads of a busy scheduling loop leave one pair of audit
/// entries per target and window, not one pair per pass, and anything that is not an
/// identical observation is still recorded every time.
#[test]
fn hs2_sv4smy_scheduler_capacity_reads_are_audited_once_per_window() {
    let clock = super::job_monitor::At(std::sync::atomic::AtomicU64::new(1_000));
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &clock,
        rng: &mut rng,
    };
    let s = setup(true, &mut tx);
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(false), &mut tx);
    let observed = |s: &Setup| s.audited("gates_observe");
    let before = observed(&s).len();
    let tick = |tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_tick(&s.owner(), &TickRequest::default(), Some(&worker()), tx)
            .unwrap()
    };
    // Twenty passes inside the window: one allowed and one succeeded read.
    for _ in 0..20 {
        tick(&mut tx);
        clock.0.fetch_add(1_000, Ordering::SeqCst);
    }
    let after = observed(&s);
    assert_eq!(after.len() - before, 2, "{after:?}");
    // The audit journal still answers every decision of the window.
    assert_eq!(
        after[after.len() - 2..]
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        [AuditOutcome::Allowed, AuditOutcome::Succeeded]
    );
    // Past the window the next read is recorded again, once.
    clock.0.fetch_add(
        hotsheet_ticketing::orchestration::AUDIT_COALESCE_MS,
        Ordering::SeqCst,
    );
    tick(&mut tx);
    tick(&mut tx);
    assert_eq!(observed(&s).len() - before, 4);
    // A refused read is recorded, and so is the next allowed one after it, even inside
    // the window: the newest entry of the subject is what a repeat must match.
    super::tickets::unbind(&s.m, 1, &mut tx);
    tick(&mut tx);
    let refused = observed(&s);
    assert_eq!(refused.last().unwrap().0, AuditOutcome::Denied);
    tick(&mut tx);
    assert_eq!(
        observed(&s).len(),
        refused.len() + 1,
        "every denial is recorded"
    );
    super::tickets::rebind(&s.m, 1, &mut tx);
    tick(&mut tx);
    let back = observed(&s);
    assert_eq!(
        back[refused.len() + 1..]
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        [AuditOutcome::Allowed, AuditOutcome::Succeeded]
    );
}

/// HS2-1JFVCJ: a follower waiting while new work is planned is woken by the step's
/// readiness event, never first by the wake marker. Woken by the marker first, its
/// pass read the new step as a `signal` before the event existed, and the `event` pass
/// the event then caused decided the same and logged nothing.
#[test]
fn hs2_1jfvcj_planning_new_work_wakes_a_waiting_follower_with_its_event() {
    tx!(tx);
    let s = setup(false, &mut tx);
    let owner = s.owner();
    set_policy(&s.m, policy(true), &mut tx);
    let mut state = SchedulerFollowState::default();
    let started =
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx);
    assert_eq!(started.trigger, Some("start"));
    assert_eq!(
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx)
            .trigger,
        None
    );
    let logged = s.log().len();
    let woken = std::thread::scope(|scope| {
        let follower = scope.spawn(|| {
            let mut rng = Rng(900);
            let mut tx = Transaction {
                clock: &Clock,
                rng: &mut rng,
            };
            let mut woken = None;
            // Each step waits on the run event stream and the wake marker; a step that
            // returns without a pass (a spurious wake-up) is simply taken again.
            for _ in 0..20 {
                woken =
                    s.m.runtime
                        .scheduler_follow_step(&owner, &mut state, 20_000, &mut tx)
                        .trigger;
                if woken.is_some() {
                    break;
                }
            }
            woken
        });
        s.ready("Planned while the follower waits", &mut tx);
        follower.join().unwrap()
    });
    assert_eq!(woken, Some("event"));
    // That pass read the new work and logged it under the event that caused it.
    let log = s.log();
    assert!(log.len() > logged);
    assert!(
        log[logged..].iter().all(|record| record.trigger == "event"),
        "{:?}",
        log[logged..]
            .iter()
            .map(|record| &record.trigger)
            .collect::<Vec<_>>()
    );
}

/// HS2-XB8ABT: work planned between a follower step's two reads, after the step read
/// the wake marker and before it read the run event stream. The planner publishes its
/// event before it moves the marker, so reading the marker first means a follower that
/// sees the new marker also finds the event: the pass is the event's, and the marker
/// it moved causes no second pass. Read the other way round, the step missed the event,
/// saw the marker, and logged the new work as a `signal`.
#[test]
fn hs2_xb8abt_work_planned_between_a_follower_steps_reads_is_its_event() {
    tx!(tx);
    let s = setup(false, &mut tx);
    let owner = s.owner();
    set_policy(&s.m, policy(true), &mut tx);
    let mut state = SchedulerFollowState::default();
    let step = |state: &mut SchedulerFollowState, tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_follow_step(&owner, state, 0, tx)
            .trigger
    };
    assert_eq!(step(&mut state, &mut tx), Some("start"));
    assert_eq!(step(&mut state, &mut tx), None);
    let logged = s.log().len();
    let (reached, between) = std::sync::mpsc::channel::<()>();
    let (planned, resume) = std::sync::mpsc::channel::<()>();
    let woken = std::thread::scope(|scope| {
        let follower = scope.spawn(|| {
            let mut rng = Rng(901);
            let mut tx = Transaction {
                clock: &Clock,
                rng: &mut rng,
            };
            // The step stops between its reads until the work is planned.
            crate::orchestration::scheduler::BETWEEN_FOLLOW_READS.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    reached.send(()).unwrap();
                    resume.recv().unwrap();
                }));
            });
            let first = step(&mut state, &mut tx);
            (first, step(&mut state, &mut tx))
        });
        between.recv().unwrap();
        s.ready("Planned between the follower's reads", &mut tx);
        planned.send(()).unwrap();
        follower.join().unwrap()
    });
    assert_eq!(woken, (Some("event"), None));
    let log = s.log();
    assert!(log.len() > logged);
    assert!(
        log[logged..].iter().all(|record| record.trigger == "event"),
        "{:?}",
        log[logged..]
            .iter()
            .map(|record| &record.trigger)
            .collect::<Vec<_>>()
    );
}

/// HS2-AH8CRS: an applied pass acts on what reconciliation stored. A `retry_dispatch`
/// run is dispatched again under its own operation id, at most three times for one
/// stored outcome; a paused run is left alone; a `needs_attention` run gets one
/// FEEDBACK NEEDED note on its goal ticket. A dry run acts on nothing.
#[test]
fn hs2_ah8crs_the_scheduler_acts_on_reconciliation_dispositions() {
    use hotsheet_ticketing::orchestration::{
        DispatchMode, Disposition, NewRun, RunReconciliation, RunRegistry, RunState, RunTarget,
        RunTicket, RunUpdate,
    };
    tx!(tx);
    let s = setup(false, &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    let registry = RunRegistry::new(&s.m.home);
    let target = |title: &str| {
        ops::create(
            &s.m.target_store,
            ulid::Ulid::new(),
            "TGT",
            NOW.into(),
            NewTicket {
                title: title.into(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    // A run recorded before its dispatch reached the target, with what reconciliation
    // stored about it.
    let stored = |operation: &str,
                  target_id: String,
                  native: &Ticket,
                  disposition: Disposition,
                  tx: &mut Transaction<'_>| {
        let (run, _) = registry
            .begin(
                &owner,
                NewRun {
                    operation_id: operation.into(),
                    ticket: RunTicket {
                        connection_id: s.m.owner_connection(),
                        native_id: s.orchestration.id.to_string(),
                    },
                    target: RunTarget {
                        target_id,
                        connection_id: s.m.target_connection(),
                        native_id: native.id.to_string(),
                    },
                    mode: DispatchMode::Dispatcher,
                    worker_id: None,
                },
                Some("worker-1".into()),
                tx,
            )
            .unwrap();
        registry
            .update(
                &owner,
                &run.run_id,
                RunUpdate {
                    reconciliation: Some(RunReconciliation {
                        at_ms: 77,
                        disposition,
                        findings: Vec::new(),
                    }),
                    ..RunUpdate::default()
                },
                tx,
            )
            .unwrap()
    };
    let retry = stored(
        "op-retry",
        id(1),
        &target("Retry"),
        Disposition::RetryDispatch,
        &mut tx,
    );
    let paused = stored(
        "op-paused",
        id(1),
        &target("Paused"),
        Disposition::RetryDispatch,
        &mut tx,
    );
    s.m.runtime
        .run_pause(
            &owner,
            &paused.run_id,
            serde_json::from_value(json!({})).unwrap(),
            Some(&human()),
            &mut tx,
        )
        .unwrap();
    let attention = stored(
        "op-attn",
        id(1),
        &target("Attention"),
        Disposition::NeedsAttention,
        &mut tx,
    );
    // A target this project never declared: the gate refuses every try.
    let refused = stored(
        "op-refused",
        id(2),
        &target("Elsewhere"),
        Disposition::RetryDispatch,
        &mut tx,
    );
    let state = |run_id: &str| s.m.runtime.run(&owner, run_id).unwrap().state;
    let notes = || {
        s.m.owner_store
            .read_ticket(&s.orchestration.id)
            .unwrap()
            .notes
            .into_iter()
            .filter(|note| note.kind == hotsheet_model::NoteKind::FeedbackNeeded)
            .collect::<Vec<_>>()
    };
    let reconciled = |s: &Setup| {
        s.log()
            .into_iter()
            .filter(|record| record.kind == DecisionKind::Reconcile)
            .map(|record| {
                (
                    record.run_id.unwrap(),
                    record.reason.unwrap(),
                    record.outcome.unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    // A dry run acts on nothing.
    s.m.runtime
        .scheduler_tick(
            &owner,
            &serde_json::from_value(json!({"dry_run": true})).unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    assert_eq!(state(&retry.run_id), RunState::Requested);
    assert!(notes().is_empty() && reconciled(&s).is_empty());
    // Applied: the retry is dispatched again (queued for the dispatcher), the paused
    // run is untouched, a person is told about the other, the refusal is recorded.
    s.tick(&mut tx);
    assert_eq!(state(&retry.run_id), RunState::Queued);
    assert_eq!(
        s.m.runtime.run(&owner, &retry.run_id).unwrap().operation_id,
        "op-retry"
    );
    assert_eq!(state(&paused.run_id), RunState::Requested);
    assert_eq!(state(&refused.run_id), RunState::Requested);
    let asked = notes();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].text.contains(&attention.run_id));
    assert!(asked[0].text.contains("needs_attention"));
    assert!(!asked[0].text.contains("Attention"), "no ticket content");
    let first = reconciled(&s);
    assert!(first.contains(&(retry.run_id.clone(), "redispatch".into(), "queued".into())));
    assert!(first.contains(&(
        attention.run_id.clone(),
        "needs_attention".into(),
        "asked".into()
    )));
    assert!(
        first
            .iter()
            .any(|(run, reason, outcome)| *run == refused.run_id
                && reason == "redispatch"
                && outcome != "queued")
    );
    assert!(!first.iter().any(|(run, _, _)| *run == paused.run_id));
    // Repeated passes: the queued run needs nothing more, the note is not repeated,
    // and the refused run is tried three times in all for this stored outcome.
    for _ in 0..4 {
        s.tick(&mut tx);
    }
    assert_eq!(notes().len(), 1);
    let all = reconciled(&s);
    assert_eq!(
        all.iter()
            .filter(|(run, _, _)| *run == refused.run_id)
            .count(),
        3
    );
    assert_eq!(
        all.iter()
            .filter(|(run, _, _)| *run == retry.run_id)
            .count(),
        1
    );
    assert_eq!(
        all.iter()
            .filter(|(run, _, _)| *run == attention.run_id)
            .count(),
        1
    );
}

/// HS2-TH53NN: a plan step's preferred tool and model reach the scheduler's work, and
/// a placed start uses them; without them the policy's preferred tool starts.
#[test]
fn hs2_th53nn_a_planned_tool_and_model_reach_the_placed_start() {
    tx!(tx);
    let s = setup(true, &mut tx);
    let ticket = ops::create(
        &s.m.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: "Prefers claude".into(),
            ..Default::default()
        },
    )
    .unwrap();
    s.m.runtime
        .readiness_define(
            &s.owner(),
            serde_json::from_value(json!({
                "ticket": {"connection_id": s.m.owner_connection(),
                    "native_id": s.orchestration.id.to_string()},
                "target_id": id(1), "connection_id": s.m.target_connection(),
                "native_id": ticket.slug, "prerequisites": [],
                "tool": "claude", "model": "synthetic-model",
            }))
            .unwrap(),
            Some(&worker()),
            &mut tx,
        )
        .unwrap();
    let ready = s.m.runtime.ready_work(&s.owner(), &mut tx).unwrap();
    assert_eq!(
        (ready[0].tool.as_deref(), ready[0].model.as_deref()),
        (Some("claude"), Some("synthetic-model"))
    );
    set_policy(&s.m, policy(true), &mut tx);
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let [SessionCall::Start(request)] = &s.sessions.calls()[..] else {
        panic!("one start");
    };
    // The policy prefers codex; the plan step's preference wins.
    assert_eq!(
        (request.tool.as_str(), request.model.as_deref()),
        ("claude", Some("synthetic-model"))
    );
}

/// HS2-TK9ADC: write the target checkout's coordination pool, as its sessions would.
fn target_pool(m: &Machine, change: impl FnOnce(&mut crate::coordination::State)) {
    let root = Path::new(&m.target.root);
    if !root.join(".git").exists() {
        let status = hotsheet_ticketing::git::command_in(root)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(status.success());
    }
    let mut state = crate::coordination::State::new("project".into(), "source".into());
    change(&mut state);
    let directory = root.join(".git").join("hotsheet-coordination");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("state.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
}

#[test]
fn hs2_tk9adc_the_scheduler_starts_a_dispatcher_then_an_integrator_through_the_executor() {
    use hotsheet_ticketing::orchestration::{RoleSessionKind, SessionRole, TargetRoleSessions};
    tx!(tx);
    let s = setup(true, &mut tx);
    s.ready("First", &mut tx);
    target_pool(&s.m, |_| {});
    let mut body = policy(true);
    body.targets[0].max_sessions = Some(3);
    // Opted out (an entry with no roles; unlisted is Auto, HS2-R2N33M): the worker only.
    body.placement.role_sessions = vec![TargetRoleSessions {
        target_id: id(1),
        roles: Vec::new(),
    }];
    set_policy(&s.m, body.clone(), &mut tx);
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let starts = |s: &Setup| {
        s.sessions
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                SessionCall::Start(request) => Some(request),
                SessionCall::WindDown(_) => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(starts(&s)[0].role, None);

    // Opted in: the target's pool shows no dispatcher and the step is still ready, so
    // a dispatcher starts, as its own operation and with no step.
    body.placement.role_sessions = vec![TargetRoleSessions {
        target_id: id(1),
        roles: vec![RoleSessionKind::Dispatcher, RoleSessionKind::Integrator],
    }];
    set_policy(&s.m, body, &mut tx);
    let capacity = s.m.runtime.hosted_capacity(&s.m.target.id, &[]).unwrap();
    assert_eq!(capacity.pool, Some(Default::default()));
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    let dispatcher = format!("sched-role-dispatcher-{}", id(1));
    assert_eq!(tick.outcomes[0].operation_id, dispatcher);
    let request = starts(&s).pop().unwrap();
    assert_eq!(
        (
            request.role,
            request.steps.clone(),
            request.operation_id.clone()
        ),
        (
            Some(SessionRole::Dispatcher),
            Vec::new(),
            dispatcher.clone()
        )
    );
    assert_eq!(request.load.target_sessions, 1);
    assert_eq!(
        s.audited("scheduler_start").last().unwrap().2.as_deref(),
        Some(dispatcher.as_str())
    );
    // Repeated passes start no second dispatcher; the dispatcher is kept, never refilled.
    for _ in 0..2 {
        let again = s.tick(&mut tx);
        assert!(again.outcomes.is_empty(), "{:?}", outcomes(&again));
        let kept = again
            .view
            .schedule
            .placements
            .iter()
            .find(|placement| placement.role == Some(SessionRole::Dispatcher))
            .unwrap();
        assert_eq!((kept.reason.code(), kept.steps.len()), ("role_needed", 0));
    }
    assert_eq!(starts(&s).len(), 2);

    // A worker handed its work off: the pool shows it, and an integrator starts.
    target_pool(&s.m, |state| {
        let handed = super::sessions::assignment("someone", crate::coordination::Phase::Handoff);
        state.assignments.insert(handed.id.clone(), handed);
    });
    let pool =
        s.m.runtime
            .hosted_capacity(&s.m.target.id, &[])
            .unwrap()
            .pool
            .unwrap();
    assert_eq!(pool.handoffs_pending, 1);
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
    assert_eq!(
        tick.outcomes[0].operation_id,
        format!("sched-role-integrator-{}", id(1))
    );
    assert_eq!(
        starts(&s).pop().unwrap().role,
        Some(SessionRole::Integrator)
    );
    // The target is at its cap of three; nothing more starts.
    assert!(s.tick(&mut tx).outcomes.is_empty());
    assert_eq!(starts(&s).len(), 3);
    // The decision log names the role of each role start.
    let logged: Vec<_> = s
        .log()
        .into_iter()
        .filter(|record| {
            record.kind == DecisionKind::Start
                && matches!(
                    record.reason.as_deref(),
                    Some("role_needed" | "integrator_started")
                )
        })
        .map(|record| (record.reason, record.detail))
        .collect();
    // HS2-4JQ41V: an integrator's start says it was for a pending handoff.
    assert_eq!(
        logged,
        [
            (
                Some("role_needed".to_owned()),
                Some("dispatcher".to_owned())
            ),
            (
                Some("integrator_started".to_owned()),
                Some("handoff_pending".to_owned())
            )
        ]
    );
}

/// HS2-2YCHRC: one pass starts both of a target's role sessions. Each start's decision
/// record carries its own operation and the session it began, not the first role's.
#[test]
fn hs2_2ychrc_one_pass_starting_both_roles_logs_each_start_with_its_own_operation() {
    use hotsheet_ticketing::orchestration::{RoleSessionKind, TargetRoleSessions};
    tx!(tx);
    let s = setup(true, &mut tx);
    s.ready("First", &mut tx);
    // No dispatcher in the pool and a handoff waiting: both roles are needed at once.
    target_pool(&s.m, |state| {
        let handed = super::sessions::assignment("someone", crate::coordination::Phase::Handoff);
        state.assignments.insert(handed.id.clone(), handed);
    });
    let mut body = policy(true);
    body.targets[0].max_sessions = Some(3);
    body.placement.role_sessions = vec![TargetRoleSessions {
        target_id: id(1),
        roles: vec![RoleSessionKind::Dispatcher, RoleSessionKind::Integrator],
    }];
    set_policy(&s.m, body, &mut tx);
    let tick = s.tick(&mut tx);
    let dispatcher = format!("sched-role-dispatcher-{}", id(1));
    let integrator = format!("sched-role-integrator-{}", id(1));
    let started: Vec<_> = tick
        .outcomes
        .iter()
        .filter(|outcome| outcome.operation_id.starts_with("sched-role-"))
        .map(|outcome| {
            (
                outcome.operation_id.clone(),
                outcome.outcome.clone(),
                outcome.session_id.clone().unwrap(),
            )
        })
        .collect();
    assert_eq!(started.len(), 2, "{:?}", outcomes(&tick));
    assert!(started.iter().all(|(_, outcome, _)| outcome == "started"));
    assert_ne!(started[0].2, started[1].2);
    let session_of = |operation: &str| {
        started
            .iter()
            .find(|(id, _, _)| id == operation)
            .map(|(_, _, session)| session.clone())
    };
    let logged: Vec<_> = s
        .log()
        .into_iter()
        .filter(|record| {
            record.kind == DecisionKind::Start
                && matches!(
                    record.reason.as_deref(),
                    Some("role_needed" | "integrator_started")
                )
        })
        .map(|record| {
            (
                record.reason.unwrap(),
                record.operation_id.unwrap(),
                record.session_id,
                record.outcome,
            )
        })
        .collect();
    let mut expected = vec![
        (
            "role_needed".to_owned(),
            dispatcher.clone(),
            session_of(&dispatcher),
            Some("started".to_owned()),
        ),
        (
            "integrator_started".to_owned(),
            integrator.clone(),
            session_of(&integrator),
            Some("started".to_owned()),
        ),
    ];
    let mut logged_sorted = logged.clone();
    logged_sorted.sort();
    expected.sort();
    assert_eq!(logged_sorted, expected, "{logged:?}");
    // A repeated pass starts nothing and logs no further role start.
    assert!(
        s.tick(&mut tx)
            .outcomes
            .iter()
            .all(|outcome| !outcome.operation_id.starts_with("sched-role-"))
    );
}

/// HS2-ZY4Z4G: a plan step's requirements reach the scheduler. Work that needs
/// another machine starts nowhere and `explain` names the missing requirement; once
/// the machine reports what the step needs, the same work starts.
#[test]
fn hs2_zy4z4g_a_step_starts_only_on_a_machine_that_meets_its_requirements() {
    use hotsheet_ticketing::orchestration::{HostCapabilities, OsFamily, ToolchainCapability};
    tx!(tx);
    let s = setup(true, &mut tx);
    let ticket = ops::create(
        &s.m.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: "Needs Windows on Arm with cargo".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let defined =
        s.m.runtime
            .readiness_define(
                &s.owner(),
                serde_json::from_value(json!({
                    "ticket": {"connection_id": s.m.owner_connection(),
                        "native_id": s.orchestration.id.to_string()},
                    "target_id": id(1), "connection_id": s.m.target_connection(),
                    "native_id": ticket.slug, "prerequisites": [],
                    "requirements": {"os": ["win", "windows"], "arch": ["aarch64"],
                        "toolchains": ["cargo"]},
                }))
                .unwrap(),
                Some(&worker()),
                &mut tx,
            )
            .unwrap();
    let step = defined.readiness.step.step_id.clone();
    // Stored in canonical form, and the same definition spelled otherwise is no change.
    let ready = s.m.runtime.ready_work(&s.owner(), &mut tx).unwrap();
    assert_eq!(
        serde_json::to_value(&ready[0].requirements).unwrap(),
        json!({"os": ["windows"], "arch": ["arm64"], "toolchains": ["cargo"]})
    );
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    let explain = |tx: &mut Transaction<'_>| {
        s.m.runtime
            .scheduler_explain(
                &owner,
                &serde_json::from_value(json!({"step_id": step})).unwrap(),
                Some(&worker()),
                tx,
            )
            .unwrap()
    };
    // The machine has not said what it is: nothing starts on a guess.
    let unknown = explain(&mut tx);
    assert_eq!(
        (unknown.reason.as_str(), unknown.detail.as_deref()),
        ("requirement_unknown", Some("os:windows"))
    );
    // A Linux machine misses the OS.
    s.probe.set(|observation| {
        observation.capabilities = Some(HostCapabilities::bare(OsFamily::Linux, "arm64"));
    });
    let tick = s.tick(&mut tx);
    assert!(s.sessions.calls().is_empty());
    assert_eq!(
        unplaced(&tick.view),
        [("requirement_unmet", Some("os:windows"))]
    );
    // Windows on Arm without cargo installed misses the toolchain.
    s.probe.set(|observation| {
        observation.capabilities = Some(HostCapabilities {
            toolchains: Some(vec![ToolchainCapability {
                name: "cargo".into(),
                installed: false,
                version: None,
            }]),
            ..HostCapabilities::bare(OsFamily::Windows, "arm64")
        });
    });
    let missing = explain(&mut tx);
    assert_eq!(
        (missing.reason.as_str(), missing.detail.as_deref()),
        ("requirement_unmet", Some("toolchain:cargo"))
    );
    // Installed: the work starts.
    s.probe.set(|observation| {
        if let Some(toolchains) = observation
            .capabilities
            .as_mut()
            .and_then(|caps| caps.toolchains.as_mut())
        {
            toolchains[0].installed = true;
        }
    });
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)]);
}

/// HS2-R2N33M: placement left unset is Auto, "On once a plan exists": with no plan a
/// pass is a dry run, the owner has no loop and the timeline shows no plan; once the
/// plan has a step, a pass places its work, the owner's loop runs and the timeline
/// runs by default (the banner's cue). An explicit `false` stays off with a plan, and
/// an explicit `true` is not "by default".
#[test]
fn hs2_r2n33m_unset_placement_turns_on_once_a_plan_exists() {
    use hotsheet_ticketing::orchestration::{TargetRoleSessions, TimelinePhase};
    tx!(tx);
    let s = setup(true, &mut tx);
    let mut body = policy(true);
    body.placement.automatic = None;
    // Worker sessions only, so the starts below are the work's.
    body.placement.role_sessions = vec![TargetRoleSessions {
        target_id: id(1),
        roles: Vec::new(),
    }];
    set_policy(&s.m, body.clone(), &mut tx);
    let timeline = |tx: &mut Transaction<'_>| {
        s.m.runtime
            .orchestration_timeline(&s.owner(), None, 0, tx)
            .unwrap()
    };

    // No plan yet: nothing is placed.
    let tick = s.tick(&mut tx);
    assert_eq!(tick.view.mode, DecisionMode::DryRun);
    assert!(tick.outcomes.is_empty());
    assert!(!s.m.runtime.scheduler_owners().contains(&s.owner()));
    let shown = timeline(&mut tx);
    assert_eq!(shown.phase, TimelinePhase::NoPlan);
    assert!(!shown.automatic && !shown.automatic_by_default);

    // A plan exists: sessions start, with no Start Orchestration press.
    s.ready("First", &mut tx);
    assert!(s.m.runtime.scheduler_owners().contains(&s.owner()));
    let shown = timeline(&mut tx);
    assert_eq!(shown.phase, TimelinePhase::Running);
    assert!(shown.automatic && shown.automatic_by_default);
    assert!(shown.kick_off.can_pause);
    let tick = s.tick(&mut tx);
    assert_eq!(tick.view.mode, DecisionMode::Applied);
    assert_eq!(outcomes(&tick), [("started", None)]);

    // Pause writes an explicit false, which stays off with the plan there.
    body.placement.automatic = Some(false);
    set_policy(&s.m, body.clone(), &mut tx);
    assert!(!s.m.runtime.scheduler_owners().contains(&s.owner()));
    let shown = timeline(&mut tx);
    assert_ne!(shown.phase, TimelinePhase::Running);
    assert!(!shown.automatic && !shown.automatic_by_default);
    assert_eq!(s.tick(&mut tx).view.mode, DecisionMode::DryRun);

    // Start Orchestration writes true: running, but not by default.
    body.placement.automatic = Some(true);
    set_policy(&s.m, body, &mut tx);
    let shown = timeline(&mut tx);
    assert!(shown.automatic && !shown.automatic_by_default);
}

/// HS2-R2N33M: with role sessions unlisted (Auto) and placement on by default, the
/// project's dispatcher starts with its first worker once ready work exists.
#[test]
fn hs2_r2n33m_unlisted_role_sessions_follow_placement() {
    use hotsheet_ticketing::orchestration::SessionRole;
    tx!(tx);
    let s = setup(true, &mut tx);
    target_pool(&s.m, |_| {});
    let mut body = policy(true);
    body.placement.automatic = None;
    body.targets[0].max_sessions = Some(3);
    set_policy(&s.m, body, &mut tx);
    // No plan: no session at all, role or worker.
    assert!(s.tick(&mut tx).outcomes.is_empty());
    s.ready("First", &mut tx);
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None), ("started", None)]);
    assert_eq!(
        tick.outcomes[0].operation_id,
        format!("sched-role-dispatcher-{}", id(1))
    );
    let roles: Vec<Option<SessionRole>> = s
        .sessions
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            SessionCall::Start(request) => Some(request.role),
            SessionCall::WindDown(_) => None,
        })
        .collect();
    assert_eq!(roles, [Some(SessionRole::Dispatcher), None]);
}

/// HS2-0VTQFF: a target whose tool lists only model patterns starts a session on the
/// newest model the target's machine reports that matches, through the runtime and
/// its executor. Without a report it starts nothing and says why.
#[test]
fn hs2_0vtqff_a_pattern_only_tool_starts_the_newest_reported_matching_model() {
    tx!(tx);
    let s = setup(true, &mut tx);
    s.ready("Pattern model", &mut tx);
    let mut body = policy(true);
    body.targets[0].tools = vec![ToolScope {
        tool: "codex".into(),
        models: vec!["syn-codex-*".into()],
    }];
    // The machine reports no models (an older peer): nothing starts on a guess.
    set_policy(&s.m, body, &mut tx);
    let tick = s.tick(&mut tx);
    assert_eq!(
        unplaced(&tick.view),
        [("no_tool_available", Some("model_unresolved"))],
        "{tick:#?}"
    );
    assert!(s.sessions.calls().is_empty());

    // It reports its catalog, default first: the first match starts.
    s.probe.set(|observation| {
        let tools = observation.tools.as_mut().unwrap();
        tools[0].models = Some(vec![
            "syn-other-9".into(),
            "syn-codex-3".into(),
            "syn-codex-2".into(),
        ]);
    });
    let tick = s.tick(&mut tx);
    assert_eq!(outcomes(&tick), [("started", None)], "{tick:#?}");
    let [SessionCall::Start(request)] = &s.sessions.calls()[..] else {
        panic!("one start");
    };
    assert_eq!(
        (request.tool.as_str(), request.model.as_deref()),
        ("codex", Some("syn-codex-3"))
    );
}

/// HS2-K0RSCQ: a shutdown while a capacity follow's long poll is in flight on a target
/// of this machine ends it at once: the hosted wait sees the stop token, the follow
/// thread is joined well inside the server's 2 s grace and nothing is reported still
/// running (measured before: the full grace, one outstanding, ~8 s to end). A stopping
/// owner's served long poll answers at once too.
#[test]
fn hs2_k0rscq_a_shutdown_ends_a_capacity_follow_in_flight() {
    tx!(tx);
    let mut s = setup(true, &mut tx);
    s.m.runtime =
        s.m.runtime
            .clone()
            .with_capacity_resample(Duration::from_millis(20));
    s.ready("First", &mut tx);
    set_policy(&s.m, policy(true), &mut tx);
    let owner = s.owner();
    s.probe
        .set(|observation| observation.memory.free_mb = Some(2500));
    let mut state = SchedulerFollowState::default();
    assert_eq!(
        s.m.runtime
            .scheduler_follow_step(&owner, &mut state, 0, &mut tx)
            .trigger,
        Some("start")
    );
    assert_eq!(s.m.runtime.capacity_watches(&owner), [id(1)]);
    // The follow's long poll is sampling the machine.
    let asked = s.probe.asked();
    assert!(until_state(Duration::from_secs(5), || s.probe.asked() > asked));

    let grace = Duration::from_secs(2);
    let began = std::time::Instant::now();
    let report = s.m.runtime.shutdown(grace);
    assert!(began.elapsed() < grace, "{:?}", began.elapsed());
    assert_eq!(report.outstanding, 0, "{report:?}");
    assert!(report.joined >= 1, "{report:?}");
    assert_eq!(s.m.runtime.tasks().running(), 0);
    assert!(s.m.runtime.capacity_watches(&owner).is_empty());
    assert!(s.sessions.calls().is_empty());
    // Served while stopping, a long poll on an unchanged version answers at once.
    let checkout = s.m.target.id.clone();
    let version =
        s.m.runtime
            .hosted_capacity(&checkout, &[])
            .unwrap()
            .version
            .unwrap();
    let began = std::time::Instant::now();
    let answer =
        s.m.runtime
            .hosted_capacity_wait(&checkout, &[], Some(&version), 8_000)
            .unwrap();
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "{:?}",
        began.elapsed()
    );
    assert!(answer.version.is_some());
}
