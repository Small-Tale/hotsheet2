//! HS2-K3D6CP: which coordination transitions give up a batch member's admitted
//! completion. Only a review return does; an abort, re-stage, invalidation, released hold,
//! red result or recover keeps the operation, so the member re-batches with it.
//! Synthetic data only.

use hotsheet_model::{NoteKind, Timestamp, Ulid};
use hotsheet_ticketing::NewTicket;

use super::batch::{BatchConclusion, BatchFailure};
use super::batch_staged::StagingOpen;
use super::strategy::CircuitBreaker;
use super::tests::{NOW, SHA, assignment, fixture, register};
use super::*;

const LIMITS: CircuitBreaker = CircuitBreaker {
    max_red_batches: 5,
    max_red_minutes: 600,
};
const I: &str = "integrator";
const G: &str = "generation-1";
const MAIN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const S1: &str = "1111111111111111111111111111111111111111";
const S2: &str = "2222222222222222222222222222222222222222";
const S3: &str = "3333333333333333333333333333333333333333";

fn at() -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(NOW).unwrap()
}

/// A pool whose integrator runs `strategy`, with admitted code handoffs `a0`, `a1` and
/// `a2` of real tickets in the selected store. Returns their operations.
pub(super) fn admitted_pool(
    strategy: IntegrationStrategy,
) -> (tempfile::TempDir, Coordinator, FsStore, [Ulid; 3]) {
    let (root, c) = fixture();
    c.register_with_strategy(
        Role::Integrator,
        I,
        G,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
        StrategyRequest {
            requested: Some(strategy),
            default: IntegrationStrategy::Serial,
            all_participants_upgraded: true,
        },
    )
    .unwrap();
    let store = FsStore::open(&c.source).unwrap();
    let operations = [Ulid::new(), Ulid::new(), Ulid::new()];
    for (index, operation) in operations.iter().enumerate() {
        let ticket = ops::create(
            &store,
            Ulid::new(),
            "HS",
            Timestamp::from_datetime(at()),
            NewTicket {
                title: format!("synthetic batch member {index}"),
                up_next: true,
                ..NewTicket::default()
            },
        )
        .unwrap();
        let worker = format!("worker-{index}");
        let id = format!("a{index}");
        register(&c, Role::Worker, &worker, G, NOW);
        let mut a = assignment(&id, &worker, &ticket.id.to_string());
        a.ticket.connection_id = git_connection_id(&store);
        a.slug = ticket.slug.clone();
        c.assign(I, G, NOW, a).unwrap();
        c.worker_transition(&worker, G, &id, Phase::Accepted, None)
            .unwrap();
        c.worker_admitted_handoff(&worker, G, &id, SHA.into(), *operation, true)
            .unwrap();
    }
    (root, c, store, operations)
}

fn left(c: &Coordinator, id: &str) -> Option<String> {
    c.state().unwrap().assignments[id]
        .abandoned_admission()
        .map(str::to_owned)
}

fn kept(c: &Coordinator, id: &str) -> Option<String> {
    c.state().unwrap().assignments[id]
        .handoff
        .as_ref()
        .and_then(HandoffEvidence::completion_operation)
        .map(str::to_owned)
}

fn review_note(store: &FsStore, c: &Coordinator, id: &str) -> String {
    let native = c.state().unwrap().assignments[id].ticket.native_id.clone();
    let note = Ulid::new();
    ops::add_note(
        store,
        &native.parse().unwrap(),
        note,
        Timestamp::from_datetime(at()),
        NoteKind::Regular,
        format!("## Review return\n{id} {SHA}\nSynthetic correction needed."),
    )
    .unwrap();
    note.to_string()
}

#[test]
fn hs2_k3d6cp_only_a_review_returned_code_handoff_gives_up_its_admission() {
    let (_root, c, _store, [operation, ..]) = admitted_pool(IntegrationStrategy::Batch);
    let base = c.state().unwrap().assignments["a0"].clone();
    let evidence = [
        Some(HandoffEvidence::Code {
            commit: SHA.into(),
            completion_operation: Some(operation.to_string()),
        }),
        Some(HandoffEvidence::Code {
            commit: SHA.into(),
            completion_operation: None,
        }),
        Some(HandoffEvidence::Findings {
            note_id: Ulid::new().to_string(),
        }),
        None,
    ];
    let phases = [
        Phase::Offered,
        Phase::Accepted,
        Phase::Handoff,
        Phase::Integrating,
        Phase::Verifying,
        Phase::SuspendedIntegration,
        Phase::Ci,
        Phase::Blocked,
        Phase::Done,
    ];
    for handoff in &evidence {
        for phase in phases {
            for note in [None, Some(Ulid::new().to_string())] {
                let mut a = base.clone();
                a.handoff = handoff.clone();
                a.phase = phase;
                a.recovery_note = note.clone();
                let expected = (phase == Phase::Blocked
                    && note.is_some()
                    && handoff
                        .as_ref()
                        .and_then(HandoffEvidence::completion_operation)
                        .is_some())
                .then(|| operation.to_string());
                assert_eq!(
                    a.abandoned_admission().map(str::to_owned),
                    expected,
                    "{phase:?} {handoff:?} {note:?}"
                );
            }
        }
    }
}

#[test]
fn hs2_k3d6cp_unstaged_abort_and_red_keep_admissions_for_the_same_operation() {
    let (_root, c, _store, [op0, op1, _]) = admitted_pool(IntegrationStrategy::Batch);
    let members = || {
        vec![
            ("a0".to_owned(), vec!["src/a0.rs".to_owned()]),
            ("a1".to_owned(), vec!["src/a1.rs".to_owned()]),
        ]
    };
    // Abort, then repeat it: members return to handoff with their operations.
    c.batch_open(I, G, NOW, "batch-1", members(), LIMITS)
        .unwrap();
    for _ in 0..2 {
        c.batch_abort(I, G, NOW, "batch-1", "smoke failed").unwrap();
        assert_eq!(kept(&c, "a0"), Some(op0.to_string()));
        assert_eq!(left(&c, "a0"), None);
        assert_eq!(left(&c, "a1"), None);
    }
    // Re-batch with the same operations, push, then a red result with follow-ups: the
    // code is on main and a later green run can still finalize, so nothing is given up.
    let manifest = c
        .batch_open(I, G, NOW + 1, "batch-2", members(), LIMITS)
        .unwrap();
    assert_eq!(
        manifest
            .tickets
            .iter()
            .map(|t| t.completion_operation.clone())
            .collect::<Vec<_>>(),
        vec![Some(op0.to_string()), Some(op1.to_string())]
    );
    c.batch_pushed(
        I,
        G,
        NOW + 2,
        "batch-2",
        S1,
        [
            ("a0".into(), vec![S1.into()]),
            ("a1".into(), vec![S1.into()]),
        ]
        .into(),
        vec!["smoke".into()],
    )
    .unwrap();
    c.batch_result(
        I,
        G,
        NOW + 3,
        "batch-2",
        "run-1",
        BatchConclusion::Failure,
        LIMITS,
    )
    .unwrap();
    c.batch_follow_ups(
        I,
        G,
        NOW + 4,
        "batch-2",
        vec![BatchFailure {
            key: "run-1:job:test".into(),
            follow_up: "HS2-FOLLOW".into(),
            follow_up_ticket: None,
            suspects: vec!["a0".into()],
        }],
    )
    .unwrap();
    for id in ["a0", "a1"] {
        assert_eq!(c.state().unwrap().assignments[id].phase, Phase::Ci);
        assert_eq!(left(&c, id), None);
    }
    // A batch member in CI is never returned for review or recovered by hand.
    assert!(
        c.review_return(I, G, at(), "a0", &Ulid::new().to_string())
            .is_err()
    );
    assert!(
        c.recover(I, G, NOW, "a0", &Ulid::new().to_string())
            .is_err()
    );
    assert_eq!(kept(&c, "a0"), Some(op0.to_string()));
}

#[test]
fn hs2_k3d6cp_a_restaged_member_keeps_and_a_held_suspect_leaves_by_review_return() {
    let (_root, c, store, [op0, op1, op2]) = admitted_pool(IntegrationStrategy::CiStaged);
    let staging = || StagingOpen {
        branch: "integration".into(),
        main_commit: MAIN.into(),
    };
    let members = |ids: &[&str]| {
        ids.iter()
            .map(|id| ((*id).to_owned(), vec![format!("src/{id}.rs")]))
            .collect::<Vec<_>>()
    };
    c.batch_open_staged(
        I,
        G,
        NOW,
        "batch-1",
        members(&["a0", "a1"]),
        LIMITS,
        staging(),
    )
    .unwrap();
    c.batch_staged(
        I,
        G,
        NOW,
        "batch-1",
        S1,
        [
            ("a0".into(), vec![S1.into()]),
            ("a1".into(), vec![S1.into()]),
        ]
        .into(),
        vec!["smoke".into()],
    )
    .unwrap();
    c.batch_result(
        I,
        G,
        NOW + 1,
        "batch-1",
        "run-1",
        BatchConclusion::Failure,
        LIMITS,
    )
    .unwrap();
    c.batch_follow_ups(
        I,
        G,
        NOW + 2,
        "batch-1",
        vec![BatchFailure {
            key: "run-1:job:test".into(),
            follow_up: "HS2-FOLLOW".into(),
            follow_up_ticket: None,
            suspects: vec!["a0".into()],
        }],
    )
    .unwrap();
    // Re-stage holding a0, twice: both return to handoff and keep their operations.
    for _ in 0..2 {
        c.batch_restage(I, G, NOW + 3, "batch-1", "red run 1", vec!["a0".into()])
            .unwrap();
        for (id, op) in [("a0", op0), ("a1", op1)] {
            assert_eq!(c.state().unwrap().assignments[id].phase, Phase::Handoff);
            assert_eq!(kept(&c, id), Some(op.to_string()));
            assert_eq!(left(&c, id), None);
        }
    }
    // A handoff is never recovered: recover takes only interrupted reservations.
    assert!(
        c.recover(I, G, NOW, "a0", &Ulid::new().to_string())
            .is_err()
    );

    // The unheld member re-stages with its same operation, and a2 stacks above it. A
    // stale re-stage of the lower batch invalidates the upper one: both members return
    // to handoff keeping their operations.
    c.batch_open_staged(
        I,
        G,
        NOW + 4,
        "batch-2",
        members(&["a1"]),
        LIMITS,
        staging(),
    )
    .unwrap();
    c.batch_staged(
        I,
        G,
        NOW + 4,
        "batch-2",
        S2,
        [("a1".into(), vec![S2.into()])].into(),
        vec!["smoke".into()],
    )
    .unwrap();
    assert_eq!(
        c.batch_ledger().unwrap().unwrap().batches["batch-2"].tickets[0].completion_operation,
        Some(op1.to_string())
    );
    c.batch_open_staged(
        I,
        G,
        NOW + 5,
        "batch-3",
        members(&["a2"]),
        LIMITS,
        staging(),
    )
    .unwrap();
    c.batch_staged(
        I,
        G,
        NOW + 5,
        "batch-3",
        S3,
        [("a2".into(), vec![S3.into()])].into(),
        vec!["smoke".into()],
    )
    .unwrap();
    c.batch_restage(I, G, NOW + 6, "batch-2", "main moved", Vec::new())
        .unwrap();
    let ledger = c.batch_ledger().unwrap().unwrap();
    assert_eq!(
        ledger.batches["batch-3"].state,
        super::batch::BatchState::Invalidated
    );
    for (id, op) in [("a1", op1), ("a2", op2)] {
        assert_eq!(c.state().unwrap().assignments[id].phase, Phase::Handoff);
        assert_eq!(kept(&c, id), Some(op.to_string()));
        assert_eq!(left(&c, id), None);
    }

    // The held suspect leaves by review return; a refused return gives nothing up, and a
    // replay with the same evidence reports the same operation again.
    assert!(
        c.review_return(I, G, at(), "a0", &Ulid::new().to_string())
            .is_err()
    );
    assert_eq!(left(&c, "a0"), None);
    let note = review_note(&store, &c, "a0");
    for _ in 0..2 {
        c.review_return(I, G, at(), "a0", &note).unwrap();
        assert_eq!(left(&c, "a0"), Some(op0.to_string()));
        assert_eq!(left(&c, "a1"), None);
        assert_eq!(left(&c, "a2"), None);
    }
}
