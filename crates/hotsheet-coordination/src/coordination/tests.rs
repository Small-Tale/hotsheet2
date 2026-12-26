use super::*;
use hotsheet_model::{Timestamp, Ulid};
use hotsheet_ticketing::{NewTicket, StoreMetadata};

pub(super) const NOW: i64 = 1_800_000_000;
pub(super) const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

pub(super) fn fixture() -> (tempfile::TempDir, Coordinator) {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q"])
            .arg(&project)
            .status()
            .unwrap()
            .success()
    );
    let store = root.path().join("store");
    FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    // HS2-7QPJ05: provider configuration is one file per machine home, so each fixture
    // gets its own home instead of sharing the test process's.
    let coordinator =
        Coordinator::open_with_registry_home(&project, &store, root.path().join("home")).unwrap();
    (root, coordinator)
}

pub(super) fn register(c: &Coordinator, role: Role, id: &str, generation: &str, now: i64) {
    c.register(role, id, generation, now, 120, ReturnRoute::HumanRelay)
        .unwrap();
}

pub(super) fn assignment(id: &str, worker: &str, native: &str) -> Assignment {
    Assignment {
        id: id.into(),
        worker: worker.into(),
        generation: "generation-1".into(),
        ticket: TicketRef {
            connection_id: "source-a".into(),
            native_id: native.into(),
        },
        slug: "HS-1".into(),
        base: SHA.into(),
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
    }
}

#[test]
fn hs2_2d3099_suspension_fences_replay_and_serial_resume() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register(&c, Role::Worker, "worker", "generation-1", NOW);
    c.assign(
        "integrator",
        "generation-1",
        NOW,
        assignment("original", "worker", "source"),
    )
    .unwrap();
    c.worker_transition("worker", "generation-1", "original", Phase::Accepted, None)
        .unwrap();
    c.worker_transition(
        "worker",
        "generation-1",
        "original",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    c.mark(
        "integrator",
        "generation-1",
        NOW,
        "original",
        Phase::Integrating,
    )
    .unwrap();
    let suspended = IntegrationSuspension {
        main_commit: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
        prerequisite: TicketRef {
            connection_id: "source-a".into(),
            native_id: "prerequisite".into(),
        },
        failure_note: Ulid::new().to_string(),
        resumed: None,
    };
    let path = c.directory.join("state.json");
    let before = fs::read(&path).unwrap();
    let refusal = c
        .suspend_integration(
            "integrator",
            "generation-1",
            NOW,
            "original",
            suspended.clone(),
            false,
        )
        .unwrap_err();
    assert_eq!((refusal.code(), refusal.status()), ("conflict", 409));
    assert_eq!(
        refusal.to_string(),
        "stop old participants and switch every participant to a schema-six artifact, then pass --all-participants-upgraded"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(c.state().unwrap().version, 3);
    assert!(
        c.suspend_integration(
            "integrator",
            "stale-generation",
            NOW,
            "original",
            suspended.clone(),
            true,
        )
        .is_err()
    );
    c.suspend_integration(
        "integrator",
        "generation-1",
        NOW,
        "original",
        suspended.clone(),
        true,
    )
    .unwrap();
    c.suspend_integration(
        "integrator",
        "generation-1",
        NOW,
        "original",
        suspended.clone(),
        false,
    )
    .unwrap();
    let parked = c.state().unwrap();
    assert_eq!(parked.version, 6);
    assert_eq!(
        parked.assignments["original"].phase,
        Phase::SuspendedIntegration
    );
    assert_eq!(parked.assignments["original"].commit.as_deref(), Some(SHA));
    assert_eq!(
        parked.assignments["original"].suspension.as_ref(),
        Some(&suspended)
    );
    assert!(
        c.mark("integrator", "generation-1", NOW, "original", Phase::Ci)
            .is_err()
    );
    c.assign(
        "integrator",
        "generation-1",
        NOW,
        assignment("prerequisite", "worker", "prerequisite"),
    )
    .unwrap();
    c.worker_transition(
        "worker",
        "generation-1",
        "prerequisite",
        Phase::Accepted,
        None,
    )
    .unwrap();
    c.worker_transition(
        "worker",
        "generation-1",
        "prerequisite",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    c.mark(
        "integrator",
        "generation-1",
        NOW,
        "prerequisite",
        Phase::Integrating,
    )
    .unwrap();
    let gate = PrerequisiteGate {
        main_commit: "cccccccccccccccccccccccccccccccccccccccc".into(),
        tree: "dddddddddddddddddddddddddddddddddddddddd".into(),
        evidence_note: Ulid::new().to_string(),
    };
    let before = fs::read(&path).unwrap();
    let refusal = c
        .resume_integration("integrator", "generation-1", NOW, "original", gate.clone())
        .unwrap_err();
    assert_eq!((refusal.code(), refusal.status()), ("conflict", 409));
    assert_eq!(
        refusal.to_string(),
        "another ticket is integrating or verifying; serialize integrator work"
    );
    assert_eq!(fs::read(path).unwrap(), before);
    c.mark("integrator", "generation-1", NOW, "prerequisite", Phase::Ci)
        .unwrap();
    c.resume_integration("integrator", "generation-1", NOW, "original", gate.clone())
        .unwrap();
    c.resume_integration("integrator", "generation-1", NOW, "original", gate.clone())
        .unwrap();
    let resumed = c.state().unwrap();
    assert_eq!(resumed.assignments["original"].phase, Phase::Integrating);
    assert_eq!(
        resumed.assignments["original"]
            .suspension
            .as_ref()
            .unwrap()
            .resumed
            .as_ref(),
        Some(&gate)
    );
    assert_eq!(
        resumed.assignments["original"]
            .transitions
            .iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>(),
        [
            TransitionKind::Offered,
            TransitionKind::Accepted,
            TransitionKind::Handoff,
            TransitionKind::Integrating,
            TransitionKind::SuspendedIntegration,
            TransitionKind::Integrating,
        ]
    );
    assert!(
        c.mark(
            "integrator",
            "generation-1",
            NOW,
            "prerequisite",
            Phase::Integrating,
        )
        .is_err()
    );
    let second = IntegrationSuspension {
        main_commit: "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee".into(),
        prerequisite: TicketRef {
            connection_id: "source-a".into(),
            native_id: "second-prerequisite".into(),
        },
        failure_note: Ulid::new().to_string(),
        resumed: None,
    };
    c.suspend_integration(
        "integrator",
        "generation-1",
        NOW,
        "original",
        second.clone(),
        false,
    )
    .unwrap();
    c.suspend_integration(
        "integrator",
        "generation-1",
        NOW,
        "original",
        second.clone(),
        false,
    )
    .unwrap();
    let again = c.state().unwrap();
    let original = &again.assignments["original"];
    assert_eq!(original.phase, Phase::SuspendedIntegration);
    assert_eq!(original.suspension.as_ref(), Some(&second));
    let mut first_completed = suspended.clone();
    first_completed.resumed = Some(gate.clone());
    assert_eq!(original.suspension_history, [first_completed.clone()]);
    assert!(
        c.mark("integrator", "generation-1", NOW, "original", Phase::Ci)
            .is_err()
    );
    let second_gate = PrerequisiteGate {
        main_commit: "1111111111111111111111111111111111111111".into(),
        tree: "ffffffffffffffffffffffffffffffffffffffff".into(),
        evidence_note: Ulid::new().to_string(),
    };
    c.resume_integration(
        "integrator",
        "generation-1",
        NOW,
        "original",
        second_gate.clone(),
    )
    .unwrap();
    let final_state = c.state().unwrap();
    let original = &final_state.assignments["original"];
    assert_eq!(original.phase, Phase::Integrating);
    assert_eq!(original.suspension_history, [first_completed]);
    assert_eq!(
        original.suspension.as_ref().unwrap().resumed.as_ref(),
        Some(&second_gate)
    );
    assert_eq!(
        original
            .transitions
            .iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>()
            .as_slice(),
        &[
            TransitionKind::Offered,
            TransitionKind::Accepted,
            TransitionKind::Handoff,
            TransitionKind::Integrating,
            TransitionKind::SuspendedIntegration,
            TransitionKind::Integrating,
            TransitionKind::SuspendedIntegration,
            TransitionKind::Integrating,
        ]
    );
    let mut forged = final_state;
    forged.version = 5;
    let original = forged.assignments.get_mut("original").unwrap();
    original.phase = Phase::Ci;
    original.suspension = None;
    assert!(
        Coordinator::schema_fence(&forged)
            .unwrap_err()
            .to_string()
            .contains("requires schema six")
    );
}

#[test]
fn hs2_r745nb_transaction_refusals_preserve_pool_bytes() {
    let (_root, coordinator) = fixture();
    let path = coordinator.directory.join("state.json");
    let before = fs::read(&path).unwrap();
    let revision = coordinator.state().unwrap().revision;

    let callback = coordinator
        .change_transaction(|state| {
            state.plan_revision += 1;
            Err::<(), _>(CoordinationError::Invalid(
                "synthetic transaction refusal".into(),
            ))
        })
        .unwrap_err();
    assert_eq!((callback.code(), callback.status()), ("invalid", 400));
    assert_eq!(callback.to_string(), "synthetic transaction refusal");
    assert_eq!(fs::read(&path).unwrap(), before);

    let fence = coordinator
        .change_transaction::<_, CoordinationError>(|state| {
            state.plan_revision += 1;
            Ok(())
        })
        .unwrap_err();
    assert_eq!((fence.code(), fence.status()), ("conflict", 409));
    assert_eq!(
        fence.to_string(),
        "next plans require schema seven; upgrade every participant first"
    );
    assert_eq!(coordinator.state().unwrap().revision, revision);
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn hs2_r745nb_pool_lock_failure_is_typed_without_writing_state() {
    let (_root, coordinator) = fixture();
    let state_path = coordinator.directory.join("state.json");
    let lock_path = coordinator.directory.join("state.lock");
    let before = fs::read(&state_path).unwrap();
    fs::remove_file(&lock_path).unwrap();
    fs::create_dir(&lock_path).unwrap();

    let error = coordinator
        .change_transaction::<(), CoordinationError>(|_| panic!("pool lock was not held"))
        .err()
        .unwrap();
    assert_eq!((error.code(), error.status()), ("storage", 503));
    assert_eq!(fs::read(&state_path).unwrap(), before);

    fs::remove_dir(lock_path).unwrap();
    coordinator.state().unwrap();
    assert_eq!(fs::read(state_path).unwrap(), before);
}

#[test]
fn hs2_rdvnq7_transition_format_failure_preserves_history() {
    let mut assignment = assignment("operation", "worker", "synthetic");
    let at = time::OffsetDateTime::UNIX_EPOCH + time::Duration::nanoseconds(123_456_789);
    assignment
        .record_transition(TransitionKind::Offered, at, Role::Integrator, "integrator")
        .unwrap();
    let history = assignment.transitions.clone();
    assert_eq!(
        history,
        [AssignmentTransition {
            kind: TransitionKind::Offered,
            at: "1970-01-01T00:00:00.123456789Z".into(),
            actor: Some(TransitionActor {
                role: Role::Integrator,
                id: "integrator".into(),
            }),
        }]
    );

    let before_rfc3339 = time::Date::from_calendar_date(-1, time::Month::January, 1)
        .unwrap()
        .midnight()
        .assume_utc();
    assert!(matches!(
        assignment.record_transition(
            TransitionKind::Accepted,
            before_rfc3339,
            Role::Worker,
            "worker",
        ),
        Err(time::error::Format::InvalidComponent("year"))
    ));
    assert_eq!(assignment.transitions, history);
}

#[test]
fn hs2_4273qb_assignment_history_survives_replay_restart_and_reversed_transitions() {
    let (root, c) = fixture();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    register(&c, Role::Integrator, "i", "generation-1", now);
    register(&c, Role::Worker, "a", "generation-1", now);
    let input = assignment("operation", "a", "synthetic");
    let offered = c.assign("i", "generation-1", now, input.clone()).unwrap();
    assert_eq!(offered.transitions[0].kind, TransitionKind::Offered);
    assert_eq!(
        offered.transitions[0].actor.as_ref().unwrap().role,
        Role::Integrator
    );
    assert_eq!(offered.transitions[0].actor.as_ref().unwrap().id, "i");
    assert_eq!(c.assign("i", "generation-1", now, input).unwrap(), offered);

    c.worker_transition("a", "generation-1", "operation", Phase::Accepted, None)
        .unwrap();
    c.worker_transition("a", "generation-1", "operation", Phase::Accepted, None)
        .unwrap();
    c.worker_transition(
        "a",
        "generation-1",
        "operation",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    c.mark(
        "i",
        "generation-1",
        now + 1,
        "operation",
        Phase::Integrating,
    )
    .unwrap();
    c.mark("i", "generation-1", now + 2, "operation", Phase::Ci)
        .unwrap();
    c.mark(
        "i",
        "generation-1",
        now + 3,
        "operation",
        Phase::Integrating,
    )
    .unwrap();
    c.mark("i", "generation-1", now + 4, "operation", Phase::Ci)
        .unwrap();
    c.mark("i", "generation-1", now + 4, "operation", Phase::Ci)
        .unwrap();
    c.mark("i", "generation-1", now + 5, "operation", Phase::Done)
        .unwrap();

    let reopened = Coordinator::open(&root.path().join("project"), &c.source).unwrap();
    let history = &reopened.snapshot(now + 5).unwrap().state.assignments["operation"].transitions;
    assert_eq!(
        history.iter().map(|event| event.kind).collect::<Vec<_>>(),
        [
            TransitionKind::Offered,
            TransitionKind::Accepted,
            TransitionKind::Handoff,
            TransitionKind::Integrating,
            TransitionKind::Ci,
            TransitionKind::Integrating,
            TransitionKind::Ci,
            TransitionKind::Done,
        ]
    );
    for event in history {
        time::OffsetDateTime::parse(&event.at, &time::format_description::well_known::Rfc3339)
            .unwrap();
        assert!(!event.actor.as_ref().unwrap().id.is_empty());
    }
    assert_eq!(history[1].actor.as_ref().unwrap().role, Role::Worker);
    assert_eq!(history[3].actor.as_ref().unwrap().role, Role::Integrator);

    let mut legacy =
        serde_json::to_value(&reopened.state().unwrap().assignments["operation"]).unwrap();
    legacy.as_object_mut().unwrap().remove("transitions");
    let legacy: Assignment = serde_json::from_value(legacy).unwrap();
    assert!(legacy.transitions.is_empty());
}

#[test]
fn hs2_76vmyg_startup_orders_reconnect_and_idle_renewal_preserve_state() {
    for worker_first in [true, false] {
        let (_root, c) = fixture();
        let roles = if worker_first {
            [Role::Worker, Role::Integrator]
        } else {
            [Role::Integrator, Role::Worker]
        };
        for role in roles {
            register(
                &c,
                role,
                if role == Role::Worker {
                    "worker"
                } else {
                    "integrator"
                },
                "generation-1",
                NOW,
            );
        }
        let first = c.snapshot(NOW).unwrap();
        assert_eq!(first.live_workers, ["worker"]);
        assert!(first.live_integrator);
        register(&c, Role::Worker, "worker", "generation-1", NOW + 30);
        assert_eq!(
            first.cursor,
            c.snapshot(NOW + 30).unwrap().cursor,
            "lease heartbeats must not masquerade as queue events"
        );
        let reopened =
            Coordinator::open(c.directory.parent().unwrap().parent().unwrap(), &c.source).unwrap();
        assert_eq!(reopened.state().unwrap(), c.state().unwrap());
    }
}

#[test]
fn hs2_76vmyg_duplicate_assignment_and_old_session_cannot_take_other_work() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    for worker in ["a", "b"] {
        register(&c, Role::Worker, worker, "generation-1", NOW);
    }
    let a = assignment("operation-1", "a", "opaque/native-id");
    let offered = c.assign("i", "generation-1", NOW, a.clone()).unwrap();
    assert_eq!(
        c.assign("i", "generation-1", NOW, a.clone()).unwrap(),
        offered
    );
    assert_eq!(offered.transitions.len(), 1);
    assert!(
        c.assign(
            "i",
            "generation-1",
            NOW,
            assignment("operation-2", "b", "opaque/native-id")
        )
        .is_err()
    );
    assert!(
        c.assign(
            "i",
            "generation-1",
            NOW,
            assignment("operation-3", "a", "other-id")
        )
        .is_err()
    );
    assert!(
        c.assign(
            "i",
            "generation-1",
            NOW,
            assignment("operation-1", "b", "other-id")
        )
        .is_err()
    );
    assert!(
        c.worker_transition("a", "old-generation", &a.id, Phase::Accepted, None)
            .is_err()
    );
    c.worker_transition("a", "generation-1", &a.id, Phase::Accepted, None)
        .unwrap();
    assert_eq!(
        c.assign("i", "generation-1", NOW, a).unwrap().phase,
        Phase::Accepted
    );
    assert!(
        c.register(
            Role::Worker,
            "a",
            "replacement",
            NOW + 200,
            120,
            ReturnRoute::HumanRelay
        )
        .is_err()
    );
    assert_eq!(
        c.state().unwrap().active_assignment("a").unwrap().phase,
        Phase::Accepted
    );
}

#[test]
fn hs2_76vmyg_worker_refills_while_handoff_or_ci_waits_for_integrator() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    register(&c, Role::Worker, "a", "generation-1", NOW);
    c.assign("i", "generation-1", NOW, assignment("one", "a", "1"))
        .unwrap();
    assert!(
        c.worker_transition("a", "generation-1", "one", Phase::Handoff, Some(SHA.into()))
            .is_err()
    );
    c.worker_transition("a", "generation-1", "one", Phase::Accepted, None)
        .unwrap();
    c.worker_transition("a", "generation-1", "one", Phase::Handoff, Some(SHA.into()))
        .unwrap();
    c.worker_transition("a", "generation-1", "one", Phase::Handoff, Some(SHA.into()))
        .unwrap();
    assert_eq!(c.snapshot(NOW).unwrap().live_workers, ["a"]);
    c.assign("i", "generation-1", NOW, assignment("two", "a", "2"))
        .unwrap();
    assert!(
        c.mark("i", "generation-1", NOW, "one", Phase::Done)
            .is_err()
    );
    c.mark("i", "generation-1", NOW, "one", Phase::Integrating)
        .unwrap();
    c.mark("i", "generation-1", NOW, "one", Phase::Ci).unwrap();
    assert!(c.finish("i", "generation-1", NOW, "drained").is_err());
    c.leave(Role::Integrator, "i", "generation-1").unwrap();
    register(&c, Role::Integrator, "i2", "generation-2", NOW);
    assert_eq!(c.state().unwrap().assignments["one"].phase, Phase::Ci);
    assert!(
        c.mark("i", "generation-1", NOW, "one", Phase::Done)
            .is_err()
    );
    c.mark("i2", "generation-2", NOW, "one", Phase::Integrating)
        .unwrap();
    c.mark("i2", "generation-2", NOW, "one", Phase::Ci).unwrap();
    c.mark("i2", "generation-2", NOW, "one", Phase::Done)
        .unwrap();
    c.worker_transition("a", "generation-1", "two", Phase::Blocked, None)
        .unwrap();
    let blocked = c.state().unwrap().assignments["two"].clone();
    assert_eq!(
        blocked.transitions.last().unwrap().kind,
        TransitionKind::Blocked
    );
    assert_eq!(
        blocked
            .transitions
            .last()
            .unwrap()
            .actor
            .as_ref()
            .unwrap()
            .role,
        Role::Worker
    );
    assert!(c.state().unwrap().active_assignment("a").is_none());
    c.finish("i2", "generation-2", NOW, "blocked").unwrap();
    assert_eq!(c.state().unwrap().stopped.as_deref(), Some("blocked"));
    c.resume().unwrap();
    c.assign("i2", "generation-2", NOW, assignment("three", "a", "3"))
        .unwrap();
}

#[test]
fn hs2_a1f615_findings_handoff_is_fenced_and_never_enters_code_ci() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    register(&c, Role::Worker, "a", "generation-1", NOW);
    c.assign("i", "generation-1", NOW, assignment("findings", "a", "1"))
        .unwrap();
    c.worker_transition("a", "generation-1", "findings", Phase::Accepted, None)
        .unwrap();
    let note_id = Ulid::new().to_string();
    let state_path = c.directory.join("state.json");
    let before = fs::read(&state_path).unwrap();
    let stale = c
        .worker_findings_transition("a", "stale-generation", "findings", note_id.clone())
        .unwrap_err();
    assert_eq!((stale.code(), stale.status()), ("conflict", 409));
    assert_eq!(stale.to_string(), "assignment belongs to another session");
    let invalid = c
        .worker_findings_transition("a", "generation-1", "findings", "invalid".into())
        .unwrap_err();
    assert_eq!((invalid.code(), invalid.status()), ("conflict", 409));
    assert_eq!(
        invalid.to_string(),
        Ulid::from_string("invalid").unwrap_err().to_string()
    );
    assert_eq!(fs::read(&state_path).unwrap(), before);
    c.worker_findings_transition("a", "generation-1", "findings", note_id.clone())
        .unwrap();
    c.worker_findings_transition("a", "generation-1", "findings", note_id.clone())
        .unwrap();
    let reopened =
        Coordinator::open(c.directory.parent().unwrap().parent().unwrap(), &c.source).unwrap();
    let evidence = &reopened.state().unwrap().assignments["findings"];
    assert_eq!(evidence.commit, None);
    assert_eq!(
        evidence.handoff,
        Some(HandoffEvidence::Findings { note_id })
    );
    let before = fs::read(&state_path).unwrap();
    let refusal = c
        .mark("i", "generation-1", NOW, "findings", Phase::Integrating)
        .unwrap_err();
    assert_eq!((refusal.code(), refusal.status()), ("conflict", 409));
    assert_eq!(refusal.to_string(), "only code handoffs enter integration");
    assert_eq!(fs::read(&state_path).unwrap(), before);
    assert!(
        c.mark("i", "generation-1", NOW, "findings", Phase::Ci)
            .is_err()
    );
    c.mark("i", "generation-1", NOW, "findings", Phase::Verifying)
        .unwrap();
    assert!(
        c.mark("i", "generation-1", NOW, "findings", Phase::Ci)
            .is_err()
    );
    c.mark("i", "generation-1", NOW, "findings", Phase::Done)
        .unwrap();

    c.assign("i", "generation-1", NOW, assignment("code", "a", "2"))
        .unwrap();
    c.worker_transition("a", "generation-1", "code", Phase::Accepted, None)
        .unwrap();
    c.worker_transition(
        "a",
        "generation-1",
        "code",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    assert!(
        c.mark("i", "generation-1", NOW, "code", Phase::Verifying)
            .is_err()
    );
    c.mark("i", "generation-1", NOW, "code", Phase::Integrating)
        .unwrap();
    c.mark("i", "generation-1", NOW, "code", Phase::Ci).unwrap();
    assert_eq!(
        c.state().unwrap().assignments["code"].commit.as_deref(),
        Some(SHA)
    );
}

#[test]
fn hs2_a1f615_version_one_code_records_migrate_without_losing_ci() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    register(&c, Role::Worker, "a", "generation-1", NOW);
    c.assign("i", "generation-1", NOW, assignment("old-code", "a", "1"))
        .unwrap();
    c.worker_transition("a", "generation-1", "old-code", Phase::Accepted, None)
        .unwrap();
    c.worker_transition(
        "a",
        "generation-1",
        "old-code",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    c.mark("i", "generation-1", NOW, "old-code", Phase::Integrating)
        .unwrap();
    c.mark("i", "generation-1", NOW, "old-code", Phase::Ci)
        .unwrap();
    let path = c.directory.join("state.json");
    let mut old = serde_json::to_value(c.state().unwrap()).unwrap();
    old["version"] = serde_json::json!(1);
    old["assignments"]["old-code"]
        .as_object_mut()
        .unwrap()
        .remove("handoff");
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let reopened =
        Coordinator::open(c.directory.parent().unwrap().parent().unwrap(), &c.source).unwrap();
    let state = reopened.state().unwrap();
    assert_eq!(state.version, 3);
    assert_eq!(state.assignments["old-code"].commit.as_deref(), Some(SHA));
    assert_eq!(
        state.assignments["old-code"].handoff,
        Some(HandoffEvidence::Code {
            commit: SHA.into(),
            completion_operation: None
        })
    );
    reopened
        .mark("i", "generation-1", NOW, "old-code", Phase::Integrating)
        .unwrap();
    reopened
        .mark("i", "generation-1", NOW, "old-code", Phase::Ci)
        .unwrap();
    reopened
        .mark("i", "generation-1", NOW, "old-code", Phase::Done)
        .unwrap();
}

#[test]
fn hs2_76vmyg_expired_claim_or_availability_never_reassigns_existing_work() {
    let (_root, c) = fixture();
    let store = FsStore::open(&c.source).unwrap();
    let at = |seconds| {
        Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(seconds).unwrap())
    };
    let t = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at(NOW),
        NewTicket {
            title: "synthetic".into(),
            up_next: true,
            ..NewTicket::default()
        },
    )
    .unwrap();
    ops::claim(&store, &t.id, &at(NOW), at(NOW + 20), "a", None).unwrap();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    register(&c, Role::Worker, "a", "generation-1", NOW);
    c.assign(
        "i",
        "generation-1",
        NOW,
        assignment("one", "a", &t.id.to_string()),
    )
    .unwrap();
    c.worker_transition("a", "generation-1", "one", Phase::Accepted, None)
        .unwrap();
    assert_eq!(
        c.snapshot(NOW).unwrap().local_queue.unwrap()[0]
            .claimed_by
            .as_deref(),
        Some("a")
    );
    assert!(
        c.snapshot(NOW + 21).unwrap().local_queue.unwrap()[0]
            .claimed_by
            .is_none()
    );
    assert!(c.snapshot(NOW + 200).unwrap().live_workers.is_empty());
    register(&c, Role::Integrator, "i2", "generation-2", NOW + 200);
    register(&c, Role::Worker, "b", "generation-1", NOW + 200);
    assert!(
        c.assign(
            "i2",
            "generation-2",
            NOW + 200,
            assignment("two", "b", &t.id.to_string())
        )
        .is_err()
    );
    assert!(
        c.finish("i2", "generation-2", NOW + 200, "drained")
            .is_err()
    );
    assert_eq!(c.state().unwrap().assignments["one"].worker, "a");
}

#[test]
fn hs2_76vmyg_qualified_refs_and_unknown_provider_queue_do_not_imply_empty() {
    let (root, c) = fixture();
    assert!(
        // HS2-67N8SJ: an isolated registry home, since a source mismatch consults it.
        Coordinator::open_with_registry_home(
            &root.path().join("project"),
            &root.path().join("project"),
            root.path().join("home"),
        )
        .is_err(),
        "the same project cannot silently switch source scopes"
    );
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    for worker in ["a", "b"] {
        register(&c, Role::Worker, worker, "generation-1", NOW);
    }
    c.assign("i", "generation-1", NOW, assignment("one", "a", "123"))
        .unwrap();
    let mut other = assignment("two", "b", "123");
    other.ticket.connection_id = "source-b".into();
    c.assign("i", "generation-1", NOW, other).unwrap();
    assert!(
        c.register(
            Role::Worker,
            "a",
            "generation-1",
            NOW,
            0,
            ReturnRoute::HumanRelay
        )
        .is_err()
    );
    assert!("terminal:".parse::<ReturnRoute>().is_err());
    assert!("token:secret".parse::<ReturnRoute>().is_err());
    assert!("terminal:connection-id".parse::<ReturnRoute>().is_ok());
}

#[test]
fn hs2_76vmyg_explicit_recovery_and_serial_integration_preserve_old_artifacts() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    for worker in ["a", "b"] {
        register(&c, Role::Worker, worker, "generation-1", NOW);
    }
    c.assign("i", "generation-1", NOW, assignment("one", "a", "1"))
        .unwrap();
    let evidence = Ulid::new().to_string();
    let path = c.directory.join("state.json");
    let before = fs::read(&path).unwrap();
    let refusal = c
        .recover("i", "generation-1", NOW, "one", &evidence)
        .unwrap_err();
    assert_eq!((refusal.code(), refusal.status()), ("conflict", 409));
    assert_eq!(refusal.to_string(), "worker availability is still live");
    assert_eq!(fs::read(path).unwrap(), before);
    register(&c, Role::Integrator, "i", "generation-1", NOW + 200);
    c.recover("i", "generation-1", NOW + 200, "one", &evidence)
        .unwrap();
    let recovered = c.state().unwrap().assignments["one"].clone();
    assert_eq!(
        recovered.transitions.last().unwrap().kind,
        TransitionKind::Blocked
    );
    assert_eq!(
        recovered
            .transitions
            .last()
            .unwrap()
            .actor
            .as_ref()
            .unwrap()
            .role,
        Role::Integrator
    );
    assert_eq!(
        c.state().unwrap().assignments["one"]
            .recovery_note
            .as_deref(),
        Some(evidence.as_str())
    );
    c.mark("i", "generation-1", NOW + 200, "one", Phase::Done)
        .unwrap();
    register(&c, Role::Worker, "a", "replacement", NOW + 200);
    register(&c, Role::Worker, "b", "generation-1", NOW + 200);
    let mut replacement = assignment("two", "a", "1");
    replacement.generation = "replacement".into();
    c.assign("i", "generation-1", NOW + 200, replacement)
        .unwrap();
    c.assign(
        "i",
        "generation-1",
        NOW + 200,
        assignment("three", "b", "2"),
    )
    .unwrap();
    for (id, worker, generation) in [("two", "a", "replacement"), ("three", "b", "generation-1")] {
        c.worker_transition(worker, generation, id, Phase::Accepted, None)
            .unwrap();
        c.worker_transition(worker, generation, id, Phase::Handoff, Some(SHA.into()))
            .unwrap();
    }
    c.mark("i", "generation-1", NOW + 200, "two", Phase::Integrating)
        .unwrap();
    assert!(
        c.mark("i", "generation-1", NOW + 200, "three", Phase::Integrating)
            .is_err()
    );
    c.mark("i", "generation-1", NOW + 200, "two", Phase::Ci)
        .unwrap();
    c.mark("i", "generation-1", NOW + 200, "three", Phase::Integrating)
        .unwrap();
    assert!(
        c.worker_transition("a", "generation-1", "two", Phase::Accepted, None)
            .is_err()
    );
}

#[test]
fn hs2_76vmyg_additional_enabled_sources_prevent_false_drained() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    let registry =
        hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&c.registry_home, &c.source)
            .unwrap();
    let mut source = hotsheet_ticketing::ProviderConnection {
        id: "other-source".into(),
        provider: "github".into(),
        locator: "synthetic/project".into(),
        name: None,
        default: false,
        settings: serde_json::json!({}),
        disabled: false,
    };
    registry.save(&[source.clone()]).unwrap();
    let checkouts = checkouts::CheckoutRegistry::new(c.registry_home.join("checkouts.json"));
    let project = c.directory.parent().unwrap().parent().unwrap();
    checkouts
        .register_registered_sources(
            &registry,
            project,
            None,
            None,
            vec![
                checkouts::TicketSource::git(&c.source),
                checkouts::TicketSource {
                    connection_id: source.id.clone(),
                    provider: source.provider.clone(),
                    locator: source.locator.clone(),
                },
            ],
            None,
        )
        .unwrap();
    assert_eq!(c.snapshot(NOW).unwrap().uncovered_sources, ["other-source"]);
    // HS2-83KFB5: the source configured in providers.json and linked by the checkout is
    // reported once, by name, as unsupported by design; the selected Git source is covered.
    let gaps = c.snapshot(NOW).unwrap().coverage_gaps;
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0].connection_id, "other-source");
    assert_eq!(gaps[0].name, "GitHub synthetic/project");
    assert_eq!(gaps[0].reason, CoverageGapReason::Unsupported);
    assert!(c.finish("i", "generation-1", NOW, "drained").is_err());
    source.disabled = true;
    registry.save(&[source]).unwrap();
    assert!(
        c.snapshot(NOW).unwrap().uncovered_sources.is_empty(),
        "a disabled linked provider must not be re-added from checkout sources"
    );
    c.finish("i", "generation-1", NOW, "drained").unwrap();
}

#[test]
fn hs2_76vmyg_live_claim_outside_up_next_is_neither_idle_nor_drained() {
    let (_root, c) = fixture();
    let store = FsStore::open(&c.source).unwrap();
    let at = |seconds| {
        Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(seconds).unwrap())
    };
    let t = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at(NOW),
        NewTicket {
            title: "synthetic".into(),
            ..NewTicket::default()
        },
    )
    .unwrap();
    ops::claim(&store, &t.id, &at(NOW), at(NOW + 30), "a", None).unwrap();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    register(&c, Role::Worker, "a", "generation-1", NOW);
    let snapshot = c.snapshot(NOW).unwrap();
    assert_eq!(
        wait::claim_deadline(Role::Integrator, &snapshot, NOW),
        Some(NOW + 30)
    );
    assert_eq!(wait::claim_deadline(Role::Worker, &snapshot, NOW), None);
    assert_eq!(
        wait::claim_deadline(Role::Integrator, &snapshot, NOW + 30),
        None
    );
    assert!(snapshot.local_queue.unwrap().is_empty());
    assert!(snapshot.live_workers.is_empty());
    assert_eq!(snapshot.live_claims.len(), 1);
    let path = c.directory.join("state.json");
    let before = fs::read(&path).unwrap();
    let refusal = c.finish("i", "generation-1", NOW, "drained").unwrap_err();
    assert_eq!((refusal.code(), refusal.status()), ("conflict", 409));
    assert_eq!(
        refusal.to_string(),
        "live ticket claims remain in flight, including tickets outside Up Next"
    );
    assert_eq!(fs::read(path).unwrap(), before);
    ops::release(&store, &t.id, at(NOW), "a", false).unwrap();
    assert_eq!(c.snapshot(NOW).unwrap().live_workers, ["a"]);
    c.finish("i", "generation-1", NOW, "drained").unwrap();
}

#[test]
fn hs2_7qpj05_sources_only_other_projects_link_do_not_fence_this_project() {
    let (root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    let registry =
        hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&c.registry_home, &c.source)
            .unwrap();
    let source = |id: &str| hotsheet_ticketing::ProviderConnection {
        id: id.into(),
        provider: "github".into(),
        locator: format!("synthetic/{id}"),
        name: None,
        default: false,
        settings: serde_json::json!({}),
        disabled: false,
    };
    // One machine registry: a source of another project, and one no checkout links.
    registry
        .save(&[source("elsewhere-source"), source("unowned-source")])
        .unwrap();
    let elsewhere = root.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    checkouts::CheckoutRegistry::new(c.registry_home.join("checkouts.json"))
        .register_registered_sources(
            &registry,
            &elsewhere,
            Some("elsewhere"),
            None,
            vec![checkouts::TicketSource {
                connection_id: "elsewhere-source".into(),
                provider: "github".into(),
                locator: "synthetic/elsewhere-source".into(),
            }],
            None,
        )
        .unwrap();
    let snapshot = c.snapshot(NOW).unwrap();
    assert_eq!(snapshot.uncovered_sources, ["unowned-source"]);
    assert!(
        !snapshot
            .coverage_gaps
            .iter()
            .any(|gap| gap.connection_id == "elsewhere-source")
    );
    assert!(
        c.unsupported_source("elsewhere-source")
            .unwrap()
            .contains("unknown to the configured source metadata")
    );
}

/// HS2-WMTD66: the waiters' producer wake binds the selected store's ticket channel beside
/// the pool's, and a ticket written through the store arrives as a change under
/// `<store>/tickets`, which `next` and the worker view treat as a ticket change.
#[cfg(unix)]
#[test]
fn hs2_wmtd66_producer_wake_delivers_a_ticket_write_under_the_store_tickets() {
    let (_root, c) = fixture();
    let (sender, received) = std::sync::mpsc::channel();
    let listeners = c.producer_wake(move |event| {
        let _ = sender.send(event);
    });
    assert_eq!(listeners.len(), 2, "the pool and the ticket channel");
    let store = hotsheet_ticketing::FsStore::open_without_maintenance(&c.source).unwrap();
    let created = hotsheet_ticketing::ops::create(
        &store,
        hotsheet_model::Ulid::new(),
        "HS",
        hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
        hotsheet_ticketing::NewTicket {
            title: "synthetic ticket".into(),
            ..hotsheet_ticketing::NewTicket::default()
        },
    )
    .unwrap();
    let tickets = c.source.join("tickets");
    let expected = tickets.join(format!("{}.md", created.id));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        let event = received
            .recv_timeout(remaining)
            .expect("the ticket write woke the listener")
            .unwrap();
        // The pool may announce its own writes too; only the ticket file is under test.
        if event.paths.contains(&expected) {
            assert!(event.paths.iter().all(|path| path.starts_with(&tickets)));
            break;
        }
    }
    drop(listeners);
}
