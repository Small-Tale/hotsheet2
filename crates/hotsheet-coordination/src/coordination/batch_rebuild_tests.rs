//! HS2-Z24GMK: rebuilding batch member state from a carried ledger, verified against
//! receipts. Receipts are synthetic facts here; the two-host fixture in
//! `hotsheet-cli/src/dispatch/managed_completion_batch_replay.rs` reads real ones from a
//! bare ticket remote. Synthetic data only.

use std::collections::BTreeMap;
use std::fs;

use hotsheet_model::Ulid;

use super::batch::{BatchConclusion, BatchLedger, LEDGER_FILE};
use super::batch_rebuild::{BatchReplayError, BatchReplayReport, LedgerInstall};
use super::batch_replay::{
    MemberCompletion, ReceiptFacts, ReceiptRefusal, RefusalKind, replay_verified_completions,
};
use super::completion_abandonment_tests::admitted_pool;
use super::strategy::CircuitBreaker;
use super::tests::{NOW, fixture};
use super::*;

const LIMITS: CircuitBreaker = CircuitBreaker {
    max_red_batches: 5,
    max_red_minutes: 600,
};
const I: &str = "integrator";
const G: &str = "generation-1";
const MAIN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const S0: &str = "1111111111111111111111111111111111111111";
const S1: &str = "2222222222222222222222222222222222222222";

type Lookup = BTreeMap<String, Result<Option<ReceiptFacts>, ReceiptRefusal>>;

/// Host A: a green unstaged batch of admitted members `a0` and `a1` in `ci`.
struct HostA {
    _root: tempfile::TempDir,
    c: Coordinator,
    ops: [Ulid; 3],
    natives: [String; 3],
}

fn host_a() -> HostA {
    let (root, c, _store, ops) = admitted_pool(IntegrationStrategy::Batch);
    let members = vec![
        ("a0".to_owned(), vec!["src/a0.rs".to_owned()]),
        ("a1".to_owned(), vec!["src/a1.rs".to_owned()]),
    ];
    c.batch_open(I, G, NOW, "b1", members, LIMITS).unwrap();
    let shipping = BTreeMap::from([
        ("a0".to_owned(), vec![S0.to_owned()]),
        ("a1".to_owned(), vec![S1.to_owned()]),
    ]);
    c.batch_pushed(I, G, NOW, "b1", MAIN, shipping, vec!["smoke".into()])
        .unwrap();
    c.batch_result(I, G, NOW, "b1", "run-1", BatchConclusion::Success, LIMITS)
        .unwrap();
    let state = c.state().unwrap();
    let natives = ["a0", "a1", "a2"].map(|id| state.assignments[id].ticket.native_id.clone());
    HostA {
        _root: root,
        c,
        ops,
        natives,
    }
}

impl HostA {
    fn ledger_bytes(&self) -> Vec<u8> {
        fs::read(self.c.directory.join(LEDGER_FILE)).unwrap()
    }

    /// The receipt a0's finalization wrote: its operation, ticket and shipping commit.
    fn a0_receipt(&self) -> Lookup {
        BTreeMap::from([(
            self.ops[0].to_string(),
            Ok(Some(ReceiptFacts {
                operation: self.ops[0].to_string(),
                ticket: self.natives[0].clone(),
                publication: S0.into(),
            })),
        )])
    }
}

/// A fresh clone's pool: a new integrator session and no batches.
fn fresh() -> (tempfile::TempDir, Coordinator) {
    let (root, c) = fixture();
    c.register_with_strategy(
        Role::Integrator,
        I,
        G,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
        StrategyRequest {
            requested: Some(IntegrationStrategy::Batch),
            default: IntegrationStrategy::Serial,
            all_participants_upgraded: true,
        },
    )
    .unwrap();
    (root, c)
}

fn replay(
    c: &Coordinator,
    bytes: &[u8],
    lookup: &Lookup,
    dry_run: bool,
) -> Result<BatchReplayReport, BatchReplayError> {
    let carried = Coordinator::decode_carried_ledger(bytes)?;
    let replays = replay_verified_completions(&carried, |operation| {
        lookup.get(operation).cloned().unwrap_or(Ok(None))
    });
    c.batch_replay(I, G, NOW, carried, replays, dry_run)
}

fn states(report: &BatchReplayReport) -> Vec<(String, String, MemberCompletion, Option<Phase>)> {
    report
        .members
        .iter()
        .map(|m| {
            (
                m.replay.batch.clone(),
                m.replay.assignment.clone(),
                m.replay.completion.clone(),
                m.assignment_phase,
            )
        })
        .collect()
}

fn revision(c: &Coordinator) -> u64 {
    c.state().unwrap().revision
}

#[test]
fn hs2_z24gmk_a_fresh_clone_with_the_carried_ledger_rebuilds_the_same_state() {
    let a = host_a();
    let (_root, b) = fresh();
    assert_eq!(b.batch_ledger().unwrap(), None);
    let report = replay(&b, &a.ledger_bytes(), &a.a0_receipt(), false).unwrap();
    assert_eq!(report.ledger, LedgerInstall::Installed);
    assert!(
        report.moved.is_empty(),
        "host B holds no assignment to move"
    );
    assert_eq!(
        states(&report),
        [
            (
                "b1".into(),
                "a0".into(),
                MemberCompletion::Completed {
                    publication: S0.into()
                },
                None
            ),
            ("b1".into(), "a1".into(), MemberCompletion::Pending, None),
        ]
    );
    // The same ledger as host A, byte for byte in content, and the same batch status.
    assert_eq!(b.batch_ledger().unwrap(), a.c.batch_ledger().unwrap());
    assert_eq!(
        fs::read(b.directory.join(LEDGER_FILE)).unwrap(),
        a.ledger_bytes()
    );
    // Host A replaying its own file reports the same completions and moves its member.
    let own = replay(&a.c, &a.ledger_bytes(), &a.a0_receipt(), false).unwrap();
    assert_eq!(own.ledger, LedgerInstall::Unchanged);
    assert_eq!(own.moved, ["a0"]);
    let strip = |report: &BatchReplayReport| -> Vec<_> {
        report
            .members
            .iter()
            .map(|m| m.replay.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(strip(&own), strip(&report));
    let state = a.c.state().unwrap();
    assert_eq!(state.assignments["a0"].phase, Phase::Done);
    assert_eq!(state.assignments["a1"].phase, Phase::Ci);
    assert_eq!(
        state.assignments["a0"].transitions.last().unwrap().kind,
        TransitionKind::Done
    );
}

#[test]
fn hs2_z24gmk_replay_is_idempotent_and_a_dry_run_writes_nothing() {
    let a = host_a();
    let bytes = a.ledger_bytes();
    // A dry run on host A reports the move without making it.
    let before = revision(&a.c);
    let dry = replay(&a.c, &bytes, &a.a0_receipt(), true).unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.moved, ["a0"]);
    assert_eq!(dry.members[0].assignment_phase, Some(Phase::Done));
    assert_eq!(revision(&a.c), before);
    assert_eq!(a.c.state().unwrap().assignments["a0"].phase, Phase::Ci);

    let first = replay(&a.c, &bytes, &a.a0_receipt(), false).unwrap();
    let after_first = revision(&a.c);
    assert_eq!(after_first, before + 1);
    let again = replay(&a.c, &bytes, &a.a0_receipt(), false).unwrap();
    assert!(again.moved.is_empty());
    assert_eq!(again.members, first.members);
    assert_eq!(revision(&a.c), after_first, "a repeat writes nothing");
    assert_eq!(a.ledger_bytes(), bytes);

    // On a fresh clone: install once, then every repeat is unchanged.
    let (_root, b) = fresh();
    let installed = replay(&b, &bytes, &a.a0_receipt(), false).unwrap();
    let rev = revision(&b);
    for _ in 0..2 {
        let repeat = replay(&b, &bytes, &a.a0_receipt(), false).unwrap();
        assert_eq!(repeat.ledger, LedgerInstall::Unchanged);
        assert_eq!(repeat.members, installed.members);
        assert_eq!(revision(&b), rev);
    }
}

#[test]
fn hs2_z24gmk_tampered_incomplete_unreachable_and_missing_receipts_are_refused_typed() {
    let a = host_a();
    let bytes = a.ledger_bytes();
    for (refusal, kind) in [
        (ReceiptRefusal::Tampered, RefusalKind::Tampered),
        (ReceiptRefusal::Incomplete, RefusalKind::Incomplete),
        (ReceiptRefusal::Unreachable, RefusalKind::Unreachable),
    ] {
        let mut lookup = a.a0_receipt();
        lookup.insert(a.ops[1].to_string(), Err(refusal));
        let (_root, b) = fresh();
        let rev = revision(&b);
        let error = replay(&b, &bytes, &lookup, false).unwrap_err();
        assert_eq!(error.code(), "replay_refused");
        let BatchReplayError::Refused(members) = &error else {
            panic!("expected a typed refusal, got {error}");
        };
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].assignment, "a1");
        assert!(
            matches!(&members[0].completion, MemberCompletion::Refused { kind: got, .. } if *got == kind),
            "{:?}",
            members[0].completion
        );
        // All or nothing: the fresh pool gained no ledger and no state change.
        assert_eq!(b.batch_ledger().unwrap(), None);
        assert_eq!(revision(&b), rev);
        // The refusal on host A moves neither member.
        assert!(replay(&a.c, &bytes, &lookup, false).is_err());
        assert_eq!(a.c.state().unwrap().assignments["a0"].phase, Phase::Ci);
    }
    // A receipt naming another shipping commit is a mismatch.
    let mut lookup = a.a0_receipt();
    lookup.insert(
        a.ops[1].to_string(),
        Ok(Some(ReceiptFacts {
            operation: a.ops[1].to_string(),
            ticket: a.natives[1].clone(),
            publication: MAIN.into(),
        })),
    );
    let BatchReplayError::Refused(members) = replay(&a.c, &bytes, &lookup, false).unwrap_err()
    else {
        panic!("expected a refusal");
    };
    assert!(matches!(
        members[0].completion,
        MemberCompletion::Refused {
            kind: RefusalKind::Mismatch,
            ..
        }
    ));
    // Missing: host A already marked a1 done, but no receipt records its completion.
    a.c.mark(I, G, NOW, "a1", Phase::Done).unwrap();
    let rev = revision(&a.c);
    let error = replay(&a.c, &bytes, &a.a0_receipt(), false).unwrap_err();
    let BatchReplayError::Refused(members) = &error else {
        panic!("expected a refusal, got {error}");
    };
    assert!(
        matches!(
            &members[..],
            [m] if m.assignment == "a1" && matches!(m.completion, MemberCompletion::Refused { kind: RefusalKind::MissingReceipt, .. })
        ),
        "{members:?}"
    );
    assert!(error.to_string().contains("missing_receipt"), "{error}");
    assert_eq!(revision(&a.c), rev);
    assert_eq!(a.c.state().unwrap().assignments["a0"].phase, Phase::Ci);
}

#[test]
fn hs2_z24gmk_interleaved_and_out_of_order_entries_replay_the_same() {
    let a = host_a();
    let ops = a.ops.map(|op| op.to_string());
    let member = |id: &str, native: &str, op: &str, ship: &str| {
        serde_json::json!({
            "assignment": id,
            "ticket": {"connection_id": "local", "native_id": native},
            "slug": format!("HS-{id}"),
            "source_commit": MAIN,
            "paths": [format!("src/{id}.rs")],
            "shipping_commits": [ship],
            "completion_operation": op,
        })
    };
    let (n0, n1, n2) = (&a.natives[0], &a.natives[1], &a.natives[2]);
    // "z-first" was opened first and aborted; "a-retry" took a0 and a1 again later but
    // sorts first. "m-mid" is an unrelated green batch interleaved between them.
    let aborted = serde_json::json!({
        "id": "z-first", "integrator": I, "generation": G, "state": "aborted",
        "opened_at": NOW, "abort_reason": "smoke failed",
        "tickets": [member("a0", n0, &ops[0], S0), member("a1", n1, &ops[1], S1)],
    });
    let retry = |tickets: Vec<serde_json::Value>| {
        serde_json::json!({
            "id": "a-retry", "integrator": I, "generation": G, "state": "green",
            "opened_at": NOW + 20, "main_commit": MAIN, "run": "run-2", "tickets": tickets,
        })
    };
    let mid = serde_json::json!({
        "id": "m-mid", "integrator": I, "generation": G, "state": "green",
        "opened_at": NOW + 10, "main_commit": MAIN, "run": "run-1",
        "tickets": [member("a2", n2, &ops[2], S1)],
    });
    let forward = format!(
        r#"{{"version":3,"batches":{{"z-first":{aborted},"m-mid":{mid},"a-retry":{}}}}}"#,
        retry(vec![
            member("a0", n0, &ops[0], S0),
            member("a1", n1, &ops[1], S1)
        ])
    );
    let reversed = format!(
        r#"{{"batches":{{"a-retry":{},"m-mid":{mid},"z-first":{aborted}}},"version":3}}"#,
        retry(vec![
            member("a1", n1, &ops[1], S1),
            member("a0", n0, &ops[0], S0)
        ])
    );
    let mut lookup = a.a0_receipt();
    lookup.insert(
        ops[2].clone(),
        Ok(Some(ReceiptFacts {
            operation: ops[2].clone(),
            ticket: n2.clone(),
            publication: S1.into(),
        })),
    );
    let sorted = |text: &str| {
        let (_root, b) = fresh();
        let report = replay(&b, text.as_bytes(), &lookup, false).unwrap();
        let mut rows = states(&report);
        rows.sort_by(|x, y| (&x.0, &x.1).cmp(&(&y.0, &y.1)));
        rows
    };
    let rows = sorted(&forward);
    assert_eq!(rows, sorted(&reversed));
    let completed = |publication: &str| MemberCompletion::Completed {
        publication: publication.into(),
    };
    let superseded = MemberCompletion::Superseded {
        by: "a-retry".into(),
    };
    assert_eq!(
        rows,
        [
            ("a-retry".into(), "a0".into(), completed(S0), None),
            (
                "a-retry".into(),
                "a1".into(),
                MemberCompletion::Pending,
                None
            ),
            ("m-mid".into(), "a2".into(), completed(S1), None),
            ("z-first".into(), "a0".into(), superseded.clone(), None),
            ("z-first".into(), "a1".into(), superseded, None),
        ]
    );
}

#[test]
fn hs2_z24gmk_an_empty_ledger_replays_nothing_and_creates_no_ledger() {
    let (_root, b) = fresh();
    for text in [
        r#"{"version":1}"#,
        r#"{"version":1,"batches":{}}"#,
        r#"{"version":3,"batches":{},"breaker":{"consecutive_red":0}}"#,
    ] {
        let rev = revision(&b);
        let report = replay(&b, text.as_bytes(), &Lookup::new(), false).unwrap();
        assert_eq!(report.ledger, LedgerInstall::Empty);
        assert!(report.members.is_empty() && report.moved.is_empty());
        assert_eq!(b.batch_ledger().unwrap(), None);
        assert_eq!(revision(&b), rev);
    }
    // An empty carried ledger never clears a pool that has batches.
    let a = host_a();
    let before = a.c.batch_ledger().unwrap();
    let report = replay(&a.c, br#"{"version":1}"#, &Lookup::new(), false).unwrap();
    assert_eq!(report.ledger, LedgerInstall::Empty);
    assert_eq!(a.c.batch_ledger().unwrap(), before);
}

#[test]
fn hs2_z24gmk_a_corrupt_future_or_divergent_ledger_is_refused_typed() {
    let (_root, b) = fresh();
    for (text, code) in [
        ("not json", "corrupt"),
        (r#"{"version":1,"unknown":true}"#, "corrupt"),
        (r#"{"version":99}"#, "unsupported_version"),
        (r#"{"version":0}"#, "unsupported_version"),
    ] {
        let error = replay(&b, text.as_bytes(), &Lookup::new(), false).unwrap_err();
        assert_eq!(error.code(), code, "{text}: {error}");
    }
    // A completion intent in a version-one ledger would be dropped by an older reader.
    let a = host_a();
    let mut raw: serde_json::Value = serde_json::from_slice(&a.ledger_bytes()).unwrap();
    raw["version"] = 1.into();
    let error = replay(&b, raw.to_string().as_bytes(), &Lookup::new(), false).unwrap_err();
    assert_eq!(error.code(), "corrupt", "{error}");

    // A pool that already holds a different ledger is never overwritten.
    let mut other: BatchLedger = serde_json::from_slice(&a.ledger_bytes()).unwrap();
    other.batches.get_mut("b1").unwrap().run = Some("run-elsewhere".into());
    fs::write(
        b.directory.join(LEDGER_FILE),
        serde_json::to_vec(&other).unwrap(),
    )
    .unwrap();
    let error = replay(&b, &a.ledger_bytes(), &a.a0_receipt(), false).unwrap_err();
    assert_eq!(error.code(), "ledger_diverged");
    assert_eq!(b.batch_ledger().unwrap(), Some(other));
}

#[test]
fn hs2_z24gmk_replay_requires_the_live_batch_integrator() {
    let a = host_a();
    let (_root, b) = fresh();
    let carried = Coordinator::decode_carried_ledger(&a.ledger_bytes()).unwrap();
    let replays = replay_verified_completions(&carried, |_| Ok(None));
    let error = b
        .batch_replay("someone-else", G, NOW, carried, replays, false)
        .unwrap_err();
    assert!(matches!(error, BatchReplayError::Pool(_)), "{error}");
    assert_eq!(b.batch_ledger().unwrap(), None);
}
