//! Managed completion intents in the batch ledger and their replay (HS2-Q0SN8S).

use std::collections::BTreeMap;
use std::fs;

use hotsheet_ticketing::TicketRef;

use super::batch::{
    BatchLedger, BatchManifest, BatchState, BatchTicket, LEDGER_FILE, LEDGER_VERSION,
    LEDGER_VERSION_COMPLETION, LEDGER_VERSION_STAGED, StagedBatch,
};
use super::batch_replay::{
    MemberCompletion, ReceiptFacts, check_staging_tip, finalizable, replay_completions,
};
use super::tests::fixture;

const SHIPPED: &str = "1111111111111111111111111111111111111111";
const OTHER: &str = "2222222222222222222222222222222222222222";
const STAGED_1: &str = "3333333333333333333333333333333333333333";
const STAGED_2: &str = "4444444444444444444444444444444444444444";
const OP_A: &str = "01KAAAAAAAAAAAAAAAAAAAAAAA";
const OP_B: &str = "01KBBBBBBBBBBBBBBBBBBBBBBB";

fn member(assignment: &str, native: &str, operation: Option<&str>) -> BatchTicket {
    BatchTicket {
        assignment: assignment.into(),
        ticket: TicketRef {
            connection_id: "local".into(),
            native_id: native.into(),
        },
        slug: format!("HS2-{}", assignment.to_uppercase()),
        source_commit: OTHER.into(),
        paths: vec![format!("src/{assignment}.rs")],
        shipping_commits: vec![SHIPPED.into()],
        completion_operation: operation.map(str::to_owned),
    }
}

fn batch(id: &str, state: BatchState, tickets: Vec<BatchTicket>) -> BatchManifest {
    BatchManifest {
        id: id.into(),
        integrator: "integrator".into(),
        generation: "generation-1".into(),
        state,
        opened_at: 0,
        tickets,
        main_commit: None,
        smoke_checks: Vec::new(),
        pushed_at: None,
        run: None,
        concluded_at: None,
        abort_reason: None,
        attributed: false,
        failures: Vec::new(),
        staging: None,
    }
}

fn staged(id: &str, state: BatchState, parent: Option<&str>, commit: &str) -> BatchManifest {
    BatchManifest {
        staging: Some(StagedBatch {
            branch: "integration".into(),
            base_commit: OTHER.into(),
            parent: parent.map(str::to_owned),
            staged_commit: Some(commit.into()),
            implied_by: None,
            promoted_at: None,
            invalidated_by: None,
            restage_reason: None,
            held: Vec::new(),
            released: Vec::new(),
            train: None,
        }),
        ..batch(id, state, vec![member(id, &format!("native-{id}"), None)])
    }
}

fn ledger(batches: Vec<BatchManifest>) -> BatchLedger {
    BatchLedger {
        version: LEDGER_VERSION,
        batches: batches
            .into_iter()
            .map(|b| (b.id.clone(), b))
            .collect::<BTreeMap<_, _>>(),
        breaker: Default::default(),
        train_departures: Vec::new(),
    }
}

fn receipt(operation: &str, ticket: &str, publication: &str) -> ReceiptFacts {
    ReceiptFacts {
        operation: operation.into(),
        ticket: ticket.into(),
        publication: publication.into(),
    }
}

#[test]
fn hs2_q0sn8s_replay_completes_a_green_member_from_its_receipt_alone() {
    // A fresh clone has only the ledger projection and the ticket remote's receipts.
    let ledger = ledger(vec![batch(
        "b1",
        BatchState::Green,
        vec![
            member("a", "native-a", Some(OP_A)),
            member("b", "native-b", Some(OP_B)),
            member("c", "native-c", None),
        ],
    )]);
    let replays = replay_completions(&ledger, |operation| {
        (operation == OP_A).then(|| receipt(OP_A, "native-a", SHIPPED))
    });
    let states: Vec<_> = replays
        .iter()
        .map(|r| (r.assignment.as_str(), &r.completion))
        .collect();
    assert_eq!(
        states,
        [
            (
                "a",
                &MemberCompletion::Completed {
                    publication: SHIPPED.into()
                }
            ),
            // An admitted reservation whose finalization was interrupted stays owed.
            ("b", &MemberCompletion::Pending),
            // A handoff from before the intent completes the legacy way.
            ("c", &MemberCompletion::Legacy),
        ]
    );
}

#[test]
fn hs2_q0sn8s_replay_refuses_a_receipt_that_disagrees_with_the_member() {
    let ledger = ledger(vec![batch(
        "b1",
        BatchState::Green,
        vec![member("a", "native-a", Some(OP_A))],
    )]);
    for (facts, reason) in [
        (receipt(OP_B, "native-a", SHIPPED), "names operation"),
        (
            receipt(OP_A, "native-x", SHIPPED),
            "completes ticket native-x",
        ),
        // A second code push would publish another commit: the receipt must name the shipped one.
        (
            receipt(OP_A, "native-a", OTHER),
            "not among HS2-A's shipping commits",
        ),
    ] {
        let replays = replay_completions(&ledger, |_| Some(facts.clone()));
        let MemberCompletion::Refused { reason: got } = &replays[0].completion else {
            panic!(
                "expected a refusal for {facts:?}, got {:?}",
                replays[0].completion
            );
        };
        assert!(got.contains(reason), "{got}");
    }
}

#[test]
fn hs2_q0sn8s_replay_never_confirms_a_completion_before_green_or_promotion() {
    // Unstaged: only a green covering run finalizes. Staged: only promotion to main does,
    // so a denied promotion (green but never promoted) leaves the receipt unconfirmed.
    for (manifest, final_) in [
        (batch("b", BatchState::Ci, vec![]), false),
        (batch("b", BatchState::Red, vec![]), false),
        (batch("b", BatchState::Green, vec![]), true),
        (staged("b", BatchState::Green, None, STAGED_1), false),
        (staged("b", BatchState::Promoted, None, STAGED_1), true),
        (staged("b", BatchState::Restaged, None, STAGED_1), false),
    ] {
        assert_eq!(finalizable(&manifest), final_, "{}", manifest.state);
        let manifest = BatchManifest {
            tickets: vec![member("a", "native-a", Some(OP_A))],
            ..manifest
        };
        let replays = replay_completions(&ledger(vec![manifest]), |_| {
            Some(receipt(OP_A, "native-a", SHIPPED))
        });
        assert_eq!(
            matches!(replays[0].completion, MemberCompletion::Completed { .. }),
            final_
        );
    }
}

#[test]
fn hs2_q0sn8s_replay_refuses_one_operation_recorded_for_two_members() {
    let ledger = ledger(vec![
        batch(
            "b1",
            BatchState::Aborted,
            vec![member("a", "native-a", Some(OP_A))],
        ),
        batch(
            "b2",
            BatchState::Green,
            vec![member("a2", "native-a", Some(OP_A))],
        ),
    ]);
    let replays = replay_completions(&ledger, |_| Some(receipt(OP_A, "native-a", SHIPPED)));
    assert!(matches!(
        replays[1].completion,
        MemberCompletion::Refused { .. }
    ));
}

#[test]
fn hs2_q0sn8s_refuses_a_stale_staging_tip() {
    let ledger = ledger(vec![
        staged("s1", BatchState::Green, None, STAGED_1),
        staged("s2", BatchState::Ci, Some("s1"), STAGED_2),
    ]);
    // The tip is the batch's own staged commit, or a batch stacked above it.
    assert_eq!(check_staging_tip(&ledger, "s1", STAGED_1), Ok(()));
    assert_eq!(check_staging_tip(&ledger, "s1", STAGED_2), Ok(()));
    assert_eq!(check_staging_tip(&ledger, "s2", STAGED_2), Ok(()));
    // The parent's commit does not contain its child.
    assert!(check_staging_tip(&ledger, "s2", STAGED_1).is_err());
    // Anything else moved the branch out from under the batch.
    let error = check_staging_tip(&ledger, "s1", OTHER).unwrap_err();
    assert!(error.contains("stale staging tip"), "{error}");
    assert!(check_staging_tip(&ledger, "missing", STAGED_1).is_err());
    // A child that was re-staged no longer vouches for the tip.
    let mut restaged = ledger.clone();
    restaged.batches.get_mut("s2").unwrap().state = BatchState::Restaged;
    assert!(check_staging_tip(&restaged, "s1", STAGED_2).is_err());
}

#[test]
fn hs2_q0sn8s_ledger_versions_follow_their_contents() {
    assert_eq!(
        (
            LEDGER_VERSION,
            LEDGER_VERSION_STAGED,
            LEDGER_VERSION_COMPLETION
        ),
        // HS2-RCKZSE: four holds release train departures.
        (4, 2, 3)
    );
    let (_root, coordinator) = fixture();
    let path = coordinator.directory.join(LEDGER_FILE);
    let with_intent = |version| {
        serde_json::to_vec(&BatchLedger {
            version,
            ..ledger(vec![batch(
                "b1",
                BatchState::Green,
                vec![member("a", "native-a", Some(OP_A))],
            )])
        })
        .unwrap()
    };
    // Version three reads; a staged-era version holding an intent is refused, never rewritten
    // without it.
    fs::write(&path, with_intent(LEDGER_VERSION_COMPLETION)).unwrap();
    let read = coordinator.batch_ledger().unwrap().unwrap();
    assert!(read.holds_completion_intent());
    for version in [1, LEDGER_VERSION_STAGED] {
        let bytes = with_intent(version);
        fs::write(&path, &bytes).unwrap();
        let error = coordinator.batch_ledger().unwrap_err();
        assert!(
            error.to_string().contains("cannot hold completion intents"),
            "{error}"
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    // A ledger without an intent never mentions the field, so version-two readers still parse it.
    let plain = serde_json::to_string(&ledger(vec![batch(
        "b1",
        BatchState::Green,
        vec![member("a", "native-a", None)],
    )]))
    .unwrap();
    assert!(!plain.contains("completion_operation"));
}
