//! HS2-K6KG1T transition tests: a claim starts the work it leases from Not Started or
//! Backlog unless it asks to keep the status (HS2-QZVKDV), a phase edit starts open
//! unstarted work and never applies to closed work, and an edit that ends a claim says so
//! instead of dropping it silently.

use super::*;
use crate::store::StoreMetadata;

fn store() -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    (dir, store)
}

fn ts(s: &str) -> Timestamp {
    Timestamp::new(s)
}

fn add(store: &FsStore, id: u128, status: Status) -> Ticket {
    create(
        store,
        Ulid(id),
        "HS",
        ts("2026-11-26T00:00:00Z"),
        NewTicket {
            title: format!("synthetic {id}"),
            status,
            ..Default::default()
        },
    )
    .unwrap()
}

fn claim_at(store: &FsStore, id: &Ulid, at: &str, worker: &str) -> Result<Ticket, OpError> {
    let now = ts(at);
    claim(store, id, &now, now.plus_minutes(30), worker, None)
}

fn set(store: &FsStore, id: &Ulid, at: &str, patch: TicketPatch) -> Result<Ticket, StoreError> {
    update(store, id, ts(at), patch)
}

fn status(s: Status) -> TicketPatch {
    TicketPatch {
        status: Some(s),
        ..Default::default()
    }
}

fn phase(p: StartedPhase) -> TicketPatch {
    TicketPatch {
        started_phase: Some(Some(p)),
        ..Default::default()
    }
}

fn last_note(t: &Ticket) -> &str {
    t.notes.last().map_or("", |note| note.text.as_str())
}

/// Write a live claim straight onto a ticket, as releases before HS2-K6KG1T could leave on
/// a Backlog ticket.
fn legacy_claim(store: &FsStore, id: &Ulid, worker: &str, until: &str) -> Ticket {
    let mut t = store.read_ticket(id).unwrap();
    t.claimed_by = Some(worker.into());
    t.claim_lease_expires_at = Some(ts(until));
    store.write_ticket_committing(&t).unwrap();
    t
}

#[test]
fn hs2_nmzx5d_only_the_losing_ai_cannot_progress_work_until_a_fresh_claim() {
    use hotsheet_model::{AttachmentActorRole, ClaimEventReason, NoteActor};

    let (_dir, store) = store();
    let t = add(&store, 1, Status::NotStarted);
    claim_at(&store, &t.id, "2026-11-26T00:01:00Z", "worker-a").unwrap();
    let mut released =
        release(&store, &t.id, ts("2026-11-26T00:02:00Z"), "worker-a", false).unwrap();
    let event = released.claim_history.last_mut().unwrap();
    event.reason = Some(ClaimEventReason::LostAfterSync);
    event.holder = Some("worker-b".into());
    store.write_ticket_committing(&released).unwrap();
    let current = claim_at(&store, &t.id, "2026-11-26T00:03:00Z", "worker-b").unwrap();
    let ai = |id: &str| NoteActor {
        role: AttachmentActorRole::Ai,
        id: Some(id.into()),
        on_behalf_of: None,
    };
    for mut change in [
        phase(StartedPhase::Working),
        status(Status::Started),
        status(Status::Completed),
        status(Status::Verified),
    ] {
        change.actor = Some(ai("worker-a"));
        assert!(matches!(
            set(&store, &t.id, "2026-11-26T00:04:00Z", change),
            Err(StoreError::ClaimLostAfterSync { .. })
        ));
        assert_eq!(store.read_ticket(&t.id).unwrap(), current);
    }
    set(
        &store,
        &t.id,
        "2026-11-26T00:05:00Z",
        TicketPatch {
            details: Some("synthetic handoff".into()),
            actor: Some(ai("worker-a")),
            ..Default::default()
        },
    )
    .unwrap();
    let mut winner_progress = phase(StartedPhase::Working);
    winner_progress.actor = Some(ai("worker-b"));
    set(&store, &t.id, "2026-11-26T00:06:00Z", winner_progress).unwrap();
    let mut human_progress = phase(StartedPhase::Planning);
    human_progress.actor = Some(NoteActor {
        role: AttachmentActorRole::Human,
        ..ai("worker-a")
    });
    set(&store, &t.id, "2026-11-26T00:07:00Z", human_progress).unwrap();
    release(&store, &t.id, ts("2026-11-26T00:08:00Z"), "worker-b", false).unwrap();
    claim_at(&store, &t.id, "2026-11-26T00:09:00Z", "worker-a").unwrap();
    let mut renewed_progress = phase(StartedPhase::Working);
    renewed_progress.actor = Some(ai("worker-a"));
    assert_eq!(
        set(&store, &t.id, "2026-11-26T00:10:00Z", renewed_progress)
            .unwrap()
            .started_phase,
        Some(StartedPhase::Working)
    );
}

#[test]
fn hs2_k6kg1t_claim_starts_not_started_and_backlog_tickets_at_analyzing() {
    for (n, from, label) in [
        (1, Status::NotStarted, "Not Started"),
        (2, Status::Backlog, "Backlog"),
    ] {
        let (_d, store) = store();
        let t = add(&store, n, from);
        let claimed = claim_at(&store, &t.id, "2026-11-26T00:01:00Z", "w1").unwrap();
        assert_eq!(claimed.status, Status::Started, "{label}");
        assert_eq!(claimed.started_phase, Some(StartedPhase::Analyzing));
        assert_eq!(claimed.claimed_by.as_deref(), Some("w1"));
        let texts: Vec<_> = claimed.notes.iter().map(|n| n.text.as_str()).collect();
        assert!(
            texts.contains(&format!("Status changed from {label} to Started").as_str()),
            "{texts:?}"
        );
        // The claim and the start are one durable write.
        assert_eq!(store.read_ticket(&t.id).unwrap(), claimed);
    }
}

#[test]
fn hs2_k6kg1t_claim_keeps_a_started_tickets_phase_and_refuses_closed_tickets() {
    let (_d, store) = store();
    let started = add(&store, 1, Status::Started);
    set(
        &store,
        &started.id,
        "2026-11-26T00:01:00Z",
        phase(StartedPhase::Planning),
    )
    .unwrap();
    let claimed = claim_at(&store, &started.id, "2026-11-26T00:02:00Z", "w1").unwrap();
    assert_eq!(claimed.status, Status::Started);
    assert_eq!(claimed.started_phase, Some(StartedPhase::Planning));

    for (n, closed) in [
        (2, Status::Completed),
        (3, Status::Verified),
        (4, Status::Archive),
        (5, Status::Deleted),
    ] {
        let t = add(&store, n, Status::NotStarted);
        let closed_ticket = set(&store, &t.id, "2026-11-26T00:03:00Z", status(closed)).unwrap();
        assert!(matches!(
            claim_at(&store, &t.id, "2026-11-26T00:04:00Z", "w1"),
            Err(OpError::ClaimUnavailable { .. })
        ));
        assert_eq!(
            store.read_ticket(&t.id).unwrap(),
            closed_ticket,
            "{closed:?}"
        );
    }
}

#[test]
fn hs2_k6kg1t_phase_edits_on_a_claimed_backlog_ticket_keep_the_claim() {
    let (_d, store) = store();
    let t = add(&store, 1, Status::Backlog);
    claim_at(&store, &t.id, "2026-11-26T00:01:00Z", "w1").unwrap();
    for (at, p) in [
        ("2026-11-26T00:02:00Z", StartedPhase::Working),
        ("2026-11-26T00:03:00Z", StartedPhase::InitialTesting),
        ("2026-11-26T00:04:00Z", StartedPhase::Working),
    ] {
        let edited = set(&store, &t.id, at, phase(p)).unwrap();
        assert_eq!(edited.claimed_by.as_deref(), Some("w1"));
        assert_eq!(edited.started_phase, Some(p));
        assert!(last_note(&edited).starts_with("Started phase changed from"));
    }
    let history: Vec<_> = store
        .read_ticket(&t.id)
        .unwrap()
        .claim_history
        .iter()
        .map(|event| event.kind)
        .collect();
    assert_eq!(history, [ClaimEventKind::Claim], "no release was recorded");
}

/// HS2-QZVKDV (replacing HS2-K6KG1T's refusal for open work): a phase alone starts a Not
/// Started or Backlog ticket at that phase and keeps its claim; closed work and a phase
/// beside another status are still refused and write nothing.
#[test]
fn hs2_qzvkdv_a_phase_starts_open_unstarted_work_and_is_refused_on_closed_work() {
    let (_d, store) = store();
    for (n, from, label) in [
        (1, Status::NotStarted, "Not Started"),
        (2, Status::Backlog, "Backlog"),
    ] {
        let t = add(&store, n, from);
        // Clearing a phase that does not exist stays a harmless no-op.
        let cleared = set(
            &store,
            &t.id,
            "2026-11-26T00:01:00Z",
            TicketPatch {
                started_phase: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(cleared, t, "{label}");
        let started = set(
            &store,
            &t.id,
            "2026-11-26T00:02:00Z",
            phase(StartedPhase::Working),
        )
        .unwrap();
        assert_eq!(started.status, Status::Started, "{label}");
        assert_eq!(
            started.started_phase,
            Some(StartedPhase::Working),
            "{label}"
        );
        let texts: Vec<_> = started.notes.iter().map(|n| n.text.as_str()).collect();
        assert!(
            texts.iter().any(|t| t.starts_with("Status changed from")),
            "{label}: {texts:?}"
        );
        // Status and phase in one edit still start the ticket at that phase.
        let again = add(&store, n + 10, from);
        let both = set(
            &store,
            &again.id,
            "2026-11-26T00:03:00Z",
            TicketPatch {
                status: Some(Status::Started),
                started_phase: Some(Some(StartedPhase::Planning)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(both.started_phase, Some(StartedPhase::Planning), "{label}");
    }
    for (n, closed) in [
        (3, Status::Completed),
        (4, Status::Verified),
        (5, Status::Archive),
        (6, Status::Deleted),
    ] {
        let t = add(&store, n, closed);
        let error = set(
            &store,
            &t.id,
            "2026-11-26T00:04:00Z",
            phase(StartedPhase::Working),
        )
        .unwrap_err();
        assert!(
            matches!(error, StoreError::StartedPhaseRequiresStarted { .. }),
            "{closed:?}"
        );
        assert!(error.to_string().contains("not Started"), "{error}");
        assert_eq!(store.read_ticket(&t.id).unwrap(), t, "{closed:?}");
    }
    // A phase alongside a status that leaves Started is refused as a whole.
    let t = add(&store, 7, Status::Started);
    let before = store.read_ticket(&t.id).unwrap();
    for other in [Status::Backlog, Status::NotStarted] {
        assert!(matches!(
            set(
                &store,
                &t.id,
                "2026-11-26T00:05:00Z",
                TicketPatch {
                    status: Some(other),
                    started_phase: Some(Some(StartedPhase::Working)),
                    ..Default::default()
                },
            ),
            Err(StoreError::StartedPhaseRequiresStarted { .. })
        ));
    }
    assert_eq!(store.read_ticket(&t.id).unwrap(), before);
}

fn keep_at(store: &FsStore, id: &Ulid, at: &str, worker: &str) -> Result<Ticket, OpError> {
    let now = ts(at);
    claim_with_options(
        store,
        id,
        &now,
        now.plus_minutes(30),
        worker,
        Some("Automation rule".into()),
        None,
        ClaimStart::Keep,
        None,
    )
}

/// HS2-QZVKDV: a claim that keeps the status leases a Not Started ticket without touching
/// its status, phase or notes; edits keep the claim; a phase write or an explicit status
/// starts it under the same claim; release leaves whatever status the session set.
#[test]
fn hs2_qzvkdv_a_keep_claim_leases_without_starting() {
    let (_d, store) = store();
    let t = add(&store, 1, Status::NotStarted);
    let claimed = keep_at(&store, &t.id, "2026-11-26T00:01:00Z", "rule-1").unwrap();
    assert_eq!(claimed.status, Status::NotStarted);
    assert_eq!(claimed.started_phase, None);
    assert_eq!(claimed.notes, t.notes, "no status or phase activity");
    assert_eq!(claimed.claimed_by.as_deref(), Some("rule-1"));
    assert_eq!(claimed.worker_label.as_deref(), Some("Automation rule"));
    assert_eq!(claimed.claim_count, 1);
    // A retry by the holder stays idempotent and still does not start it.
    let retry = keep_at(&store, &t.id, "2026-11-26T00:02:00Z", "rule-1").unwrap();
    assert_eq!((retry.status, retry.claim_count), (Status::NotStarted, 1));
    // Another worker cannot take the live claim.
    assert!(matches!(
        keep_at(&store, &t.id, "2026-11-26T00:03:00Z", "other"),
        Err(OpError::WrongWorker { .. })
    ));
    // An ordinary edit (a milestone, a note) keeps the claim on a Not Started ticket.
    let edited = set(
        &store,
        &t.id,
        "2026-11-26T00:04:00Z",
        TicketPatch {
            priority: Some(Priority::High),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(edited.claimed_by.as_deref(), Some("rule-1"));
    assert_eq!(edited.status, Status::NotStarted);
    // Prepare-only: release leaves it Not Started.
    let released = release(&store, &t.id, ts("2026-11-26T00:05:00Z"), "rule-1", false).unwrap();
    assert_eq!(released.status, Status::NotStarted);
    assert!(released.claimed_by.is_none());

    // Working the ticket: a phase write starts it and keeps the claim.
    let worked = add(&store, 2, Status::NotStarted);
    keep_at(&store, &worked.id, "2026-11-26T00:06:00Z", "rule-2").unwrap();
    let phased = set(
        &store,
        &worked.id,
        "2026-11-26T00:07:00Z",
        phase(StartedPhase::Working),
    )
    .unwrap();
    assert_eq!(phased.status, Status::Started);
    assert_eq!(phased.started_phase, Some(StartedPhase::Working));
    assert_eq!(phased.claimed_by.as_deref(), Some("rule-2"));
    // An explicit status start keeps the claim the same way.
    let explicit = add(&store, 3, Status::NotStarted);
    keep_at(&store, &explicit.id, "2026-11-26T00:08:00Z", "rule-3").unwrap();
    let started = set(
        &store,
        &explicit.id,
        "2026-11-26T00:09:00Z",
        status(Status::Started),
    )
    .unwrap();
    assert_eq!(started.started_phase, Some(StartedPhase::Analyzing));
    assert_eq!(started.claimed_by.as_deref(), Some("rule-3"));
    // An ordinary claim by the holder after a keep claim starts it.
    let then_start = add(&store, 4, Status::NotStarted);
    keep_at(&store, &then_start.id, "2026-11-26T00:10:00Z", "w").unwrap();
    let upgraded = claim_at(&store, &then_start.id, "2026-11-26T00:11:00Z", "w").unwrap();
    assert_eq!(upgraded.status, Status::Started);
    assert_eq!(upgraded.claim_count, 1);
}

/// HS2-QZVKDV: a keep claim leaves an already Started ticket's status and phase alone.
/// HS2-GC7T9C: it keeps a Backlog ticket Backlog, with no transition notes.
#[test]
fn hs2_qzvkdv_a_keep_claim_keeps_backlog_and_started() {
    let (_d, store) = store();
    let backlog = add(&store, 1, Status::Backlog);
    let kept_backlog = keep_at(&store, &backlog.id, "2026-11-26T00:01:00Z", "w").unwrap();
    assert_eq!(kept_backlog.status, Status::Backlog);
    assert_eq!(kept_backlog.started_phase, None);
    assert_eq!(kept_backlog.notes, backlog.notes);
    assert_eq!(kept_backlog.claimed_by.as_deref(), Some("w"));
    let started = add(&store, 2, Status::Started);
    let phased = set(
        &store,
        &started.id,
        "2026-11-26T00:02:00Z",
        phase(StartedPhase::Planning),
    )
    .unwrap();
    let kept = keep_at(&store, &started.id, "2026-11-26T00:03:00Z", "w").unwrap();
    assert_eq!(kept.status, Status::Started);
    assert_eq!(kept.started_phase, Some(StartedPhase::Planning));
    assert_eq!(kept.notes, phased.notes);
    // Closed work is unclaimable either way.
    let done = add(&store, 3, Status::Completed);
    assert!(matches!(
        keep_at(&store, &done.id, "2026-11-26T00:04:00Z", "w"),
        Err(OpError::ClaimUnavailable { .. })
    ));
    assert_eq!(ClaimStart::from_flag(Some(false)), ClaimStart::Keep);
    assert_eq!(ClaimStart::from_flag(Some(true)), ClaimStart::Start);
    assert_eq!(ClaimStart::from_flag(None), ClaimStart::Start);
}

#[test]
fn hs2_k6kg1t_repeated_claim_release_and_reclaim_keep_status_and_phase() {
    let (_d, store) = store();
    let t = add(&store, 1, Status::Backlog);
    let first = claim_at(&store, &t.id, "2026-11-26T00:01:00Z", "w1").unwrap();
    let retry = claim_at(&store, &t.id, "2026-11-26T00:02:00Z", "w1").unwrap();
    assert_eq!(
        retry.claim_count, 1,
        "a holder retry is not a new acquisition"
    );
    assert_eq!(
        retry.notes.len(),
        first.notes.len(),
        "no repeated transition"
    );
    set(
        &store,
        &t.id,
        "2026-11-26T00:03:00Z",
        phase(StartedPhase::Working),
    )
    .unwrap();
    let released = release(&store, &t.id, ts("2026-11-26T00:04:00Z"), "w1", false).unwrap();
    assert_eq!(released.status, Status::Started);
    assert_eq!(released.started_phase, Some(StartedPhase::Working));
    let again = claim_at(&store, &t.id, "2026-11-26T00:05:00Z", "w2").unwrap();
    assert_eq!(again.status, Status::Started);
    assert_eq!(again.started_phase, Some(StartedPhase::Working));
    assert_eq!(again.claim_count, 2);
    assert!(matches!(
        claim_at(&store, &t.id, "2026-11-26T00:06:00Z", "w1"),
        Err(OpError::WrongWorker { .. })
    ));
}

#[test]
fn hs2_k6kg1t_a_legacy_claim_on_backlog_is_taken_over_or_kept_explicitly() {
    let (_d, store) = store();
    // An expired legacy claim: a new worker's claim takes it and starts the ticket.
    let expired = add(&store, 1, Status::Backlog);
    legacy_claim(&store, &expired.id, "old", "2026-11-26T00:05:00Z");
    let taken = claim_at(&store, &expired.id, "2026-11-26T00:10:00Z", "w1").unwrap();
    assert_eq!(taken.claimed_by.as_deref(), Some("w1"));
    assert_eq!(taken.status, Status::Started);

    // A live legacy claim: another worker is refused and nothing changes.
    let live = add(&store, 2, Status::Backlog);
    let held = legacy_claim(&store, &live.id, "w1", "2026-11-26T01:00:00Z");
    assert!(matches!(
        claim_at(&store, &live.id, "2026-11-26T00:10:00Z", "w2"),
        Err(OpError::WrongWorker { .. })
    ));
    assert_eq!(store.read_ticket(&live.id).unwrap(), held);
    // Starting it keeps the holder's claim.
    let started = set(
        &store,
        &live.id,
        "2026-11-26T00:12:00Z",
        status(Status::Started),
    )
    .unwrap();
    assert_eq!(started.claimed_by.as_deref(), Some("w1"));
    assert_eq!(ops_notice(&held, &started), None);
    // So does a phase edit, which starts it at that phase (HS2-QZVKDV).
    let phased_backlog = add(&store, 4, Status::Backlog);
    let phased_held = legacy_claim(&store, &phased_backlog.id, "w1", "2026-11-26T01:00:00Z");
    let phased = set(
        &store,
        &phased_backlog.id,
        "2026-11-26T00:11:00Z",
        phase(StartedPhase::Working),
    )
    .unwrap();
    assert_eq!(phased.status, Status::Started);
    assert_eq!(phased.started_phase, Some(StartedPhase::Working));
    assert_eq!(phased.claimed_by.as_deref(), Some("w1"));
    assert_eq!(ops_notice(&phased_held, &phased), None);
    // The holder's own claim retry also starts a still-Backlog legacy ticket.
    let retried = add(&store, 3, Status::Backlog);
    legacy_claim(&store, &retried.id, "w1", "2026-11-26T01:00:00Z");
    let retry = claim_at(&store, &retried.id, "2026-11-26T00:13:00Z", "w1").unwrap();
    assert_eq!(retry.status, Status::Started);
}

fn ops_notice(before: &Ticket, after: &Ticket) -> Option<String> {
    claim_released_by_edit_notice(before, after)
}

#[test]
fn hs2_k6kg1t_an_edit_that_ends_a_claim_names_it() {
    let (_d, store) = store();
    let t = add(&store, 1, Status::NotStarted);
    let claimed = claim_at(&store, &t.id, "2026-11-26T00:01:00Z", "w1").unwrap();
    // An edit that keeps the claim has no notice.
    let titled = set(
        &store,
        &t.id,
        "2026-11-26T00:02:00Z",
        TicketPatch {
            title: Some("renamed".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(ops_notice(&claimed, &titled), None);
    // Moving it to Backlog ends the claim, and the notice says so.
    let shelved = set(
        &store,
        &t.id,
        "2026-11-26T00:03:00Z",
        status(Status::Backlog),
    )
    .unwrap();
    assert!(shelved.claimed_by.is_none());
    let notice = ops_notice(&titled, &shelved).unwrap();
    assert!(notice.contains("Released w1's claim on HS-"), "{notice}");
    assert!(notice.contains("Backlog"), "{notice}");
    // Without a prior claim there is nothing to report.
    assert_eq!(ops_notice(&shelved, &shelved), None);

    // HS2-GC7T9C: a live claim on Backlog (a rule session's kept claim, or a legacy one) survives
    // an unrelated edit, with no notice; its holder's release or its lease ends it.
    let legacy = legacy_claim(&store, &t.id, "w2", "2026-11-26T00:04:30Z");
    let kept = set(
        &store,
        &t.id,
        "2026-11-26T00:04:00Z",
        TicketPatch {
            title: Some("renamed again".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(kept.claimed_by.as_deref(), Some("w2"));
    assert_eq!(ops_notice(&legacy, &kept), None);

    // Claim from Backlog again: started, and a phase edit keeps it.
    let reclaimed = claim_at(&store, &t.id, "2026-11-26T00:05:00Z", "w1").unwrap();
    assert_eq!(reclaimed.status, Status::Started);
    let working = set(
        &store,
        &t.id,
        "2026-11-26T00:06:00Z",
        phase(StartedPhase::Working),
    )
    .unwrap();
    assert_eq!(ops_notice(&reclaimed, &working), None);
}

/// HS2-K6Q8TW: automatic selection skips parked Backlog work, even urgent or (legacy)
/// Up Next Backlog, while an exact claim still takes and starts it. Moving it back to Not
/// Started makes it selectable again.
#[test]
fn hs2_k6q8tw_claim_next_skips_backlog_but_an_exact_claim_starts_it() {
    let (_d, store) = store();
    let parked = add(&store, 1, Status::Backlog);
    let mut urgent = store.read_ticket(&parked.id).unwrap();
    urgent.priority = Priority::Highest;
    urgent.up_next = true; // only reachable by a hand-edited or legacy file
    store.write_ticket_committing(&urgent).unwrap();
    let urgent = store.read_ticket(&parked.id).unwrap();
    let ready = add(&store, 2, Status::NotStarted);
    let now = ts("2026-11-26T00:01:00Z");
    let lease = now.plus_minutes(30);

    assert_eq!(
        peek_claim_next(&store, &now).unwrap().map(|t| t.id),
        Some(ready.id)
    );
    let first = claim_next(&store, &now, lease.clone(), "w1", None)
        .unwrap()
        .unwrap();
    assert_eq!(first.id, ready.id);
    assert!(
        claim_next(&store, &now, lease.clone(), "w2", None)
            .unwrap()
            .is_none(),
        "only parked work is left"
    );
    let (_e, sibling) = self::store();
    assert!(
        claim_next_across_with_eta(&[&sibling, &store], &now, lease.clone(), "w2", None, None)
            .unwrap()
            .is_none()
    );
    assert_eq!(store.read_ticket(&parked.id).unwrap(), urgent, "untouched");

    // Empty, then refilled by moving the parked ticket back to Not Started.
    set(
        &store,
        &parked.id,
        "2026-11-26T00:02:00Z",
        status(Status::NotStarted),
    )
    .unwrap();
    let later = ts("2026-11-26T00:03:00Z");
    let refilled = claim_next(&store, &later, later.plus_minutes(30), "w2", None)
        .unwrap()
        .expect("a Not Started ticket is selectable again");
    assert_eq!(refilled.id, parked.id);
    assert_eq!(refilled.status, Status::Started);

    // Parked again and released: still skipped; an exact claim starts it.
    release(&store, &parked.id, ts("2026-11-26T00:04:00Z"), "w2", false).unwrap();
    set(
        &store,
        &parked.id,
        "2026-11-26T00:05:00Z",
        status(Status::Backlog),
    )
    .unwrap();
    let after = ts("2026-11-26T00:06:00Z");
    assert!(
        claim_next(&store, &after, after.plus_minutes(30), "w3", None)
            .unwrap()
            .is_none()
    );
    let exact = claim_at(&store, &parked.id, "2026-11-26T00:07:00Z", "w3").unwrap();
    assert_eq!(exact.status, Status::Started);
}

#[test]
fn hs2_k6q8tw_auto_selectable_admits_only_open_non_backlog_statuses() {
    let (_d, store) = store();
    for (n, s, expected) in [
        (1, Status::NotStarted, true),
        (2, Status::Started, true),
        (3, Status::Backlog, false),
        (4, Status::Completed, false),
        (5, Status::Verified, false),
        (6, Status::Archive, false),
        (7, Status::Deleted, false),
    ] {
        let t = add(&store, n, Status::NotStarted);
        let t = if s == Status::NotStarted {
            t
        } else {
            set(&store, &t.id, "2026-11-26T00:01:00Z", status(s)).unwrap()
        };
        assert_eq!(auto_selectable(&t), expected, "{s:?}");
    }
}

/// HS2-GC7T9C: a kept Backlog claim survives edits that leave the ticket Backlog (a field
/// edit, a repeated Backlog status, Up Next, which Backlog drops), ends when the ticket closes,
/// and starting the ticket keeps it. Moving claimed work into Backlog still ends its claim
/// (HS2-K6KG1T), and a release leaves Backlog alone. The sequence repeats after a reclaim.
#[test]
fn hs2_gc7t9c_a_kept_backlog_claim_survives_edits_that_keep_it_backlog() {
    let (_d, store) = store();
    let t = add(&store, 1, Status::Backlog);
    for round in 0..2 {
        let at = |minute: u32| format!("2026-11-26T0{round}:{minute:02}:00Z");
        keep_at(&store, &t.id, &at(1), "rule").unwrap();
        let edits = [
            TicketPatch {
                priority: Some(hotsheet_model::Priority::High),
                ..Default::default()
            },
            status(Status::Backlog),
            TicketPatch {
                up_next: Some(true),
                ..Default::default()
            },
        ];
        for (index, patch) in edits.into_iter().enumerate() {
            let edited = set(&store, &t.id, &at(2 + u32::try_from(index).unwrap()), patch).unwrap();
            assert_eq!(edited.status, Status::Backlog, "round {round} edit {index}");
            assert!(!edited.up_next, "Backlog is never Up Next");
            assert_eq!(
                edited.claimed_by.as_deref(),
                Some("rule"),
                "round {round} edit {index}"
            );
        }
        let released = release(&store, &t.id, ts(&at(9)), "rule", false).unwrap();
        assert_eq!(released.status, Status::Backlog);
        assert_eq!(released.claimed_by, None);
    }

    // Closing a kept Backlog ticket ends its claim.
    let closing = add(&store, 2, Status::Backlog);
    keep_at(&store, &closing.id, "2026-11-26T03:00:00Z", "rule").unwrap();
    let closed = set(
        &store,
        &closing.id,
        "2026-11-26T03:01:00Z",
        status(Status::Completed),
    )
    .unwrap();
    assert_eq!(closed.claimed_by, None);

    // Starting it (a status or a phase) keeps the claim.
    for (id, patch) in [
        (3, status(Status::Started)),
        (4, phase(StartedPhase::Working)),
    ] {
        let started = add(&store, id, Status::Backlog);
        keep_at(&store, &started.id, "2026-11-26T04:00:00Z", "rule").unwrap();
        let worked = set(&store, &started.id, "2026-11-26T04:01:00Z", patch).unwrap();
        assert_eq!(worked.status, Status::Started);
        assert_eq!(worked.claimed_by.as_deref(), Some("rule"));
    }

    // Moving claimed active work into Backlog still ends its claim.
    let shelved = add(&store, 5, Status::NotStarted);
    keep_at(&store, &shelved.id, "2026-11-26T05:00:00Z", "rule").unwrap();
    let parked = set(
        &store,
        &shelved.id,
        "2026-11-26T05:01:00Z",
        status(Status::Backlog),
    )
    .unwrap();
    assert_eq!(parked.claimed_by, None);
}

fn ai(id: &str) -> hotsheet_model::NoteActor {
    hotsheet_model::NoteActor {
        role: hotsheet_model::AttachmentActorRole::Ai,
        id: Some(id.into()),
        on_behalf_of: None,
    }
}

type Attributed = Vec<(String, Option<hotsheet_model::NoteActor>)>;

/// The text and actor of each note a claim appended after the `before` ticket's notes.
fn appended(before: &Ticket, after: &Ticket) -> Attributed {
    after.notes[before.notes.len()..]
        .iter()
        .map(|note| (note.text.clone(), note.actor.clone()))
        .collect()
}

fn start_activity(actor: Option<&hotsheet_model::NoteActor>) -> Attributed {
    vec![
        (
            "Status changed from Not Started to Started".to_owned(),
            actor.cloned(),
        ),
        (
            "Started phase changed from Unspecified to Analyzing".to_owned(),
            actor.cloned(),
        ),
    ]
}

/// HS2-0YMSNB: the Started and Analyzing activity a claim writes is attributed to the
/// claiming actor on every claim path (exact, claim-next, and across stores); a caller that
/// gives no actor leaves it unattributed, as before; a keep claim writes no activity.
#[test]
fn hs2_0ymsnb_a_starting_claim_attributes_its_activity_to_the_actor() {
    let (_d, store) = store();
    let (_e, other) = self::store();
    let actor = ai("worker-1");
    let now = ts("2026-11-26T01:00:00Z");
    let lease = now.plus_minutes(30);

    let exact = add(&store, 1, Status::NotStarted);
    let claimed = claim_with_options(
        &store,
        &exact.id,
        &now,
        lease.clone(),
        "worker-1",
        None,
        None,
        ClaimStart::Start,
        Some(&actor),
    )
    .unwrap();
    assert_eq!(appended(&exact, &claimed), start_activity(Some(&actor)));
    assert_eq!(store.read_ticket(&exact.id).unwrap(), claimed, "durable");

    let next = add(&store, 2, Status::NotStarted);
    let claimed = claim_next_for(
        &store,
        &now,
        lease.clone(),
        "worker-1",
        None,
        None,
        &ClaimNextAssignee::Any,
        Some(&actor),
    )
    .unwrap()
    .unwrap();
    assert_eq!(claimed.id, next.id);
    assert_eq!(appended(&next, &claimed), start_activity(Some(&actor)));

    let across = add(&other, 3, Status::NotStarted);
    let (index, claimed) = claim_next_across_for(
        &[&store, &other],
        &now,
        lease.clone(),
        "worker-1",
        None,
        None,
        &ClaimNextAssignee::Any,
        Some(&actor),
    )
    .unwrap()
    .unwrap();
    assert_eq!((index, claimed.id), (1, across.id));
    assert_eq!(appended(&across, &claimed), start_activity(Some(&actor)));

    // A Backlog ticket's exact claim names its own previous status.
    let parked = add(&store, 4, Status::Backlog);
    let claimed = claim_with_options(
        &store,
        &parked.id,
        &now,
        lease.clone(),
        "worker-1",
        None,
        None,
        ClaimStart::Start,
        Some(&actor),
    )
    .unwrap();
    let notes = appended(&parked, &claimed);
    assert_eq!(notes[0].0, "Status changed from Backlog to Started");
    assert!(notes.iter().all(|(_, by)| by.as_ref() == Some(&actor)));

    // No actor given: unattributed, as before.
    let anonymous = add(&store, 5, Status::NotStarted);
    let claimed = claim_at(&store, &anonymous.id, "2026-11-26T02:00:00Z", "worker-2").unwrap();
    assert_eq!(appended(&anonymous, &claimed), start_activity(None));

    // A keep claim writes no activity, so it has nothing to attribute.
    let kept = add(&store, 6, Status::NotStarted);
    let claimed = claim_with_options(
        &store,
        &kept.id,
        &now,
        lease,
        "worker-1",
        None,
        None,
        ClaimStart::Keep,
        Some(&actor),
    )
    .unwrap();
    assert_eq!(appended(&kept, &claimed), Vec::new());
}
