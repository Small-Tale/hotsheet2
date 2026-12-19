//! HS2-SHA5NM: the pull request ledger, its revision guard and the pr-review transitions.

use super::*;
use crate::coordination::tests::{assignment, fixture, register};
use hotsheet_ticketing::NewTicket;

const NOW: i64 = 1_800_000_000;
const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const CORRECTED: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const MERGE: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn at() -> time::OffsetDateTime {
    time::OffsetDateTime::from_unix_timestamp(NOW).unwrap()
}

fn register_integrator(c: &Coordinator, strategy: IntegrationStrategy) {
    c.register_with_strategy(
        Role::Integrator,
        "i",
        "generation-1",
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
}

/// A code handoff `id` of a fresh ticket by worker `a`, under an integrator of `strategy`.
fn handoff(c: &Coordinator, strategy: IntegrationStrategy) -> hotsheet_model::Ticket {
    let store = FsStore::open(&c.source).unwrap();
    let t = ops::create(
        &store,
        Ulid::new(),
        "HS",
        Timestamp::from_datetime(at()),
        NewTicket {
            title: "synthetic reviewed task".into(),
            up_next: true,
            ..NewTicket::default()
        },
    )
    .unwrap();
    register_integrator(c, strategy);
    register(c, Role::Worker, "a", "generation-1", NOW);
    hand_off(c, &store, &t, "original", SHA);
    t
}

fn hand_off(c: &Coordinator, store: &FsStore, t: &hotsheet_model::Ticket, id: &str, commit: &str) {
    let mut a = assignment(id, "a", &t.id.to_string());
    a.ticket.connection_id = git_connection_id(store);
    a.slug = t.slug.clone();
    c.assign("i", "generation-1", NOW, a).unwrap();
    c.worker_transition("a", "generation-1", id, Phase::Accepted, None)
        .unwrap();
    c.worker_transition("a", "generation-1", id, Phase::Handoff, Some(commit.into()))
        .unwrap();
}

fn record(c: &Coordinator, t: &hotsheet_model::Ticket, id: &str, head: &str) -> PullRequestRecord {
    let store = FsStore::open(&c.source).unwrap();
    PullRequestRecord {
        assignment: id.into(),
        ticket: TicketRef {
            connection_id: git_connection_id(&store),
            native_id: t.id.to_string(),
        },
        slug: t.slug.clone(),
        repository: "acme/widgets".into(),
        branch: format!("review/{}", t.slug),
        base: "main".into(),
        number: 7,
        url: "https://github.com/acme/widgets/pull/7".into(),
        head_sha: head.into(),
        state: PullRequestState::Open,
        merge_commit: None,
        provider_updated_at: Some("2026-12-20T00:00:00Z".into()),
        opened_at: NOW,
        last_synced_at: None,
        last_signal: None,
        review_return_note: None,
    }
}

fn observed(state: PullRequestState, head: &str, at: &str) -> PullRequestObservation {
    PullRequestObservation {
        number: 7,
        state,
        head_sha: head.into(),
        merge_commit: (state == PullRequestState::Merged).then(|| MERGE.into()),
        updated_at: at.into(),
        signal: None,
    }
}

#[test]
fn hs2_sha5nm_ledger_round_trips_and_refuses_unknown_versions_and_fields() {
    let (_root, c) = fixture();
    assert_eq!(c.pull_request_ledger().unwrap(), None);
    let t = handoff(&c, IntegrationStrategy::PrReview);
    c.pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
        .unwrap();
    let ledger = c.pull_request_ledger().unwrap().unwrap();
    assert_eq!(ledger.version, PR_LEDGER_VERSION);
    let stored = &ledger.pull_requests["original"];
    assert_eq!(stored.last_synced_at, Some(NOW));
    let path = c.directory.join(PR_LEDGER_FILE);
    let text = std::fs::read_to_string(&path).unwrap();
    let parsed: PullRequestLedger = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed, ledger);
    let mut newer: serde_json::Value = serde_json::from_str(&text).unwrap();
    newer["version"] = serde_json::json!(PR_LEDGER_VERSION + 1);
    std::fs::write(&path, newer.to_string()).unwrap();
    let error = c.pull_request_ledger().unwrap_err();
    assert_eq!(error.code(), "unsupported_version");
    // The refused ledger also fences the snapshot instead of being dropped.
    assert!(c.snapshot(NOW).is_err());
    let mut unknown: serde_json::Value = serde_json::from_str(&text).unwrap();
    unknown["extra"] = serde_json::json!(1);
    std::fs::write(&path, unknown.to_string()).unwrap();
    assert!(
        c.pull_request_ledger()
            .unwrap_err()
            .to_string()
            .contains("invalid pull request ledger")
    );
}

#[test]
fn hs2_sha5nm_only_a_pr_review_integrator_opens_and_several_may_integrate_at_once() {
    let (_root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::Serial);
    let refused = c
        .pull_request_preflight("i", "generation-1", NOW, "original")
        .unwrap_err()
        .to_string();
    assert!(refused.contains("pr-review strategy"), "{refused}");
    assert!(
        c.pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
            .is_err()
    );
    assert_eq!(c.pull_request_ledger().unwrap(), None);

    let (_root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::PrReview);
    let store = FsStore::open(&c.source).unwrap();
    let preflight = c
        .pull_request_preflight("i", "generation-1", NOW, "original")
        .unwrap();
    assert_eq!(preflight.title, "synthetic reviewed task");
    assert_eq!(preflight.existing, None);
    // The record must carry the exact handoff commit and review branch.
    assert!(
        c.pull_request_opened(
            "i",
            "generation-1",
            NOW,
            record(&c, &t, "original", CORRECTED)
        )
        .is_err()
    );
    let mut wrong_branch = record(&c, &t, "original", SHA);
    wrong_branch.branch = "review/other".into();
    assert!(
        c.pull_request_opened("i", "generation-1", NOW, wrong_branch)
            .is_err()
    );
    let opened = c
        .pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
        .unwrap();
    assert_eq!(
        c.state().unwrap().assignments["original"].phase,
        Phase::Integrating
    );
    // Replaying returns the stored record without another transition.
    let revision = c.state().unwrap().revision;
    let mut replay = record(&c, &t, "original", SHA);
    replay.number = 99;
    assert_eq!(
        c.pull_request_opened("i", "generation-1", NOW + 5, replay)
            .unwrap(),
        opened
    );
    assert_eq!(c.state().unwrap().revision, revision);
    assert_eq!(
        c.pull_request_preflight("i", "generation-1", NOW, "original")
            .unwrap()
            .existing,
        Some(opened)
    );
    // Not exclusive: a second ticket's pull request may integrate at the same time.
    let second = ops::create(
        &store,
        Ulid::new(),
        "HS",
        Timestamp::from_datetime(at()),
        NewTicket {
            title: "second synthetic task".into(),
            up_next: true,
            ..NewTicket::default()
        },
    )
    .unwrap();
    hand_off(&c, &store, &second, "second", CORRECTED);
    let mut other = record(&c, &second, "second", CORRECTED);
    other.number = 8;
    c.pull_request_opened("i", "generation-1", NOW, other)
        .unwrap();
    let snapshot = c.snapshot(NOW).unwrap();
    assert_eq!(
        snapshot.pull_requests.unwrap().open,
        BTreeMap::from([("open".to_owned(), 2)])
    );
}

#[test]
fn hs2_sha5nm_observations_apply_with_a_revision_guard_and_merge_enters_ci() {
    let (_root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::PrReview);
    c.pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
        .unwrap();
    let (approved, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(PullRequestState::Approved, SHA, "2026-12-20T00:05:00Z"),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::Recorded);
    assert_eq!(approved.state, PullRequestState::Approved);
    // An older read is ignored and changes nothing.
    let (stale, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(
                PullRequestState::ChangesRequested,
                SHA,
                "2026-12-20T00:01:00Z",
            ),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::Stale);
    assert_eq!(stale, approved);
    // The wrong pull request number is refused.
    let mut other = observed(PullRequestState::Merged, SHA, "2026-12-20T00:06:00Z");
    other.number = 8;
    assert!(
        c.pull_request_observed("i", "generation-1", NOW, "original", other)
            .is_err()
    );
    // A merged read without its merge commit is invalid.
    let mut headless = observed(PullRequestState::Merged, SHA, "2026-12-20T00:06:00Z");
    headless.merge_commit = None;
    assert!(
        c.pull_request_observed("i", "generation-1", NOW, "original", headless)
            .is_err()
    );
    let (merged, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(PullRequestState::Merged, SHA, "2026-12-20T00:06:00Z"),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::Merged);
    assert_eq!(merged.merge_commit.as_deref(), Some(MERGE));
    let a = &c.state().unwrap().assignments["original"];
    assert_eq!(a.phase, Phase::Ci);
    assert_eq!(a.transitions.last().unwrap().kind, TransitionKind::Ci);
    // A replayed merged read moves nothing again; CI then completes it as usual.
    let (_, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(PullRequestState::Merged, SHA, "2026-12-20T00:06:00Z"),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::Recorded);
    c.mark("i", "generation-1", NOW, "original", Phase::Done)
        .unwrap();
    assert_eq!(
        c.snapshot(NOW).unwrap().pull_requests.unwrap().open.len(),
        0
    );
}

#[test]
fn hs2_sha5nm_changes_requested_review_returns_from_integration_only_under_pr_review() {
    let (_root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::PrReview);
    c.pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
        .unwrap();
    // Not returnable while the pull request is merely open.
    assert!(
        c.pull_request_review_return("i", "generation-1", at(), "original", None)
            .is_err()
    );
    // A change request on an older head is not a decision about this handoff.
    let (record_now, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(
                PullRequestState::ChangesRequested,
                CORRECTED,
                "2026-12-20T00:02:00Z",
            ),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::Recorded);
    assert_eq!(record_now.state, PullRequestState::Open);
    let (_, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(
                PullRequestState::ChangesRequested,
                SHA,
                "2026-12-20T00:03:00Z",
            ),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::ReturnNeeded);
    let returned = c
        .pull_request_review_return("i", "generation-1", at(), "original", None)
        .unwrap();
    let note = returned.review_return_note.clone().unwrap();
    let a = &c.state().unwrap().assignments["original"];
    assert!(a.returned_for_review());
    assert_eq!(a.recovery_note.as_deref(), Some(note.as_str()));
    assert_eq!(
        a.transitions.last().unwrap().kind,
        TransitionKind::ReviewReturn
    );
    let store = FsStore::open(&c.source).unwrap();
    let ticket = store.read_ticket(&t.id).unwrap();
    let text = &ticket
        .notes
        .iter()
        .find(|n| n.id.to_string() == note)
        .unwrap()
        .text;
    assert!(text.starts_with(REVIEW_RETURN_HEADING));
    assert!(text.contains("https://github.com/acme/widgets/pull/7"));
    assert!(text.contains(SHA));
    // Replaying reuses the same note.
    let replay = c
        .pull_request_review_return("i", "generation-1", at(), "original", None)
        .unwrap();
    assert_eq!(replay.review_return_note, Some(note));
    assert_eq!(
        store.read_ticket(&t.id).unwrap().notes.len(),
        ticket.notes.len()
    );
    // A later read keeps the returned decision.
    let (_, outcome) = c
        .pull_request_observed(
            "i",
            "generation-1",
            NOW,
            "original",
            observed(PullRequestState::Approved, SHA, "2026-12-20T00:09:00Z"),
        )
        .unwrap();
    assert_eq!(outcome, PullRequestOutcome::Recorded);
    // The correction opens its own record on the same pull request number.
    hand_off(&c, &store, &t, "correction", CORRECTED);
    c.pull_request_opened(
        "i",
        "generation-1",
        NOW,
        record(&c, &t, "correction", CORRECTED),
    )
    .unwrap();
    assert_eq!(
        c.state().unwrap().assignments["correction"].phase,
        Phase::Integrating
    );
}

#[test]
fn hs2_sha5nm_an_integrating_handoff_is_not_review_returned_under_other_strategies() {
    let (_root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::Serial);
    let store = FsStore::open(&c.source).unwrap();
    c.mark("i", "generation-1", NOW, "original", Phase::Integrating)
        .unwrap();
    let note = Ulid::new();
    ops::add_note(
        &store,
        &t.id,
        note,
        Timestamp::from_datetime(at()),
        NoteKind::Regular,
        format!("## Review return\noriginal {SHA}"),
    )
    .unwrap();
    let refused = c
        .review_return("i", "generation-1", at(), "original", &note.to_string())
        .unwrap_err()
        .to_string();
    assert!(refused.contains("only a handoff"), "{refused}");
}

#[test]
fn hs2_sha5nm_a_webhook_signal_changes_the_cursor_until_synced() {
    let (root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::PrReview);
    c.pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
        .unwrap();
    let quiet = c.snapshot(NOW).unwrap();
    assert!(quiet.pull_requests.as_ref().unwrap().signaled.is_empty());
    hotsheet_ticketing::pr_signals::record(
        &root.path().join("home"),
        "acme/widgets",
        7,
        "pull_request_review",
        "delivery-1",
        "2026-12-20T00:04:00Z",
    )
    .unwrap();
    let signaled = c.snapshot(NOW).unwrap();
    assert_eq!(
        signaled.pull_requests.as_ref().unwrap().signaled,
        ["original"]
    );
    assert_ne!(signaled.cursor, quiet.cursor);
    let mut read = observed(PullRequestState::Open, SHA, "2026-12-20T00:04:00Z");
    read.signal = Some("delivery-1".into());
    c.pull_request_observed("i", "generation-1", NOW, "original", read)
        .unwrap();
    let synced = c.snapshot(NOW).unwrap();
    assert!(synced.pull_requests.as_ref().unwrap().signaled.is_empty());
}

#[test]
fn hs2_sha5nm_review_branches_are_plain_branch_names() {
    assert_eq!(review_branch("HS2-SHA5NM").unwrap(), "review/HS2-SHA5NM");
    assert!(review_branch("..").is_err());
    assert!(review_branch("a b").is_err());
}

#[test]
fn hs2_8wz6zs_mark_cannot_move_an_open_pull_request_out_of_integration() {
    let (_root, c) = fixture();
    let t = handoff(&c, IntegrationStrategy::PrReview);
    c.pull_request_opened("i", "generation-1", NOW, record(&c, &t, "original", SHA))
        .unwrap();
    for state in [PullRequestState::Open, PullRequestState::Approved] {
        if state == PullRequestState::Approved {
            c.pull_request_observed(
                "i",
                "generation-1",
                NOW,
                "original",
                observed(state, SHA, "2026-12-20T00:05:00Z"),
            )
            .unwrap();
        }
        let error = c
            .mark("i", "generation-1", NOW, "original", Phase::Ci)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("has a {state} pull request")) && error.contains("pr-merge"),
            "{error}"
        );
        assert_eq!(
            c.state().unwrap().assignments["original"].phase,
            Phase::Integrating
        );
    }
    // Once the code host reports the merge, the ordinary CI completion applies.
    c.pull_request_observed(
        "i",
        "generation-1",
        NOW,
        "original",
        observed(PullRequestState::Merged, SHA, "2026-12-20T00:06:00Z"),
    )
    .unwrap();
    c.mark("i", "generation-1", NOW, "original", Phase::Done)
        .unwrap();
}
