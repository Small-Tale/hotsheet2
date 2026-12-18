use super::*;

fn at(minutes: i64) -> Timestamp {
    Timestamp::new("2026-12-15T00:00:00Z").plus_minutes(minutes)
}

fn event(kind: ClaimEventKind, host: &str, minute: i64, expiry: Option<i64>) -> ClaimEvent {
    ClaimEvent {
        id: Ulid::new(),
        kind,
        worker: "synthetic-worker".into(),
        at: at(minute),
        host: Some(host.into()),
        lease_expires_at: expiry.map(at),
        eta_at: None,
        worker_label: None,
        reason: None,
        holder: None,
    }
}

#[test]
fn hs2_92bv6r_live_attempt_requires_local_unreleased_unprojected_history() {
    let mut ticket = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "bug", at(0), at(0));
    assert!(live_attempt(&ticket, "local", &at(10)).is_none());
    ticket
        .claim_history
        .push(event(ClaimEventKind::Claim, "local", 0, Some(20)));
    let attempt = ticket.claim_history[0].id;
    assert_eq!(
        live_attempt(&ticket, "local", &at(10)).unwrap().0.id,
        attempt
    );
    assert!(live_attempt(&ticket, "foreign", &at(10)).is_none());
    assert!(live_attempt(&ticket, "local", &at(20)).is_none());
    ticket
        .claim_history
        .push(event(ClaimEventKind::Renew, "local", 15, Some(30)));
    assert!(live_attempt(&ticket, "local", &at(20)).is_some());
    ticket
        .claim_history
        .push(event(ClaimEventKind::Release, "foreign", 16, None));
    assert!(live_attempt(&ticket, "local", &at(20)).is_some());
    ticket.claimed_by = Some("synthetic-worker".into());
    assert!(live_attempt(&ticket, "local", &at(20)).is_none());
    ticket.claimed_by = None;
    ticket
        .claim_history
        .push(event(ClaimEventKind::Release, "local", 21, None));
    assert!(live_attempt(&ticket, "local", &at(22)).is_none());
    ticket
        .claim_history
        .push(event(ClaimEventKind::Claim, "local", 23, Some(40)));
    assert_ne!(
        live_attempt(&ticket, "local", &at(24)).unwrap().0.id,
        attempt
    );
}

#[test]
fn hs2_92bv6r_acknowledgment_retains_exact_attempt_and_unreachable_notice() {
    let dir = tempfile::tempdir().unwrap();
    let store =
        FsStore::init_git(dir.path().join("store"), &crate::StoreMetadata::new("HS")).unwrap();
    let host = crate::claim_host::local_host_id().unwrap();
    let mut ticket = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "bug", at(0), at(0));
    ticket
        .claim_history
        .push(event(ClaimEventKind::Claim, &host, 0, Some(20)));
    store.write_ticket_committing(&ticket).unwrap();
    let first = reconcile(&store, &at(10)).unwrap().conflicts;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].holder_confirmed, Some(false));
    assert!(first[0].holder.is_empty());
    assert!(reconcile(&store, &at(11)).unwrap().conflicts.is_empty());
    assert_eq!(pending(&store), first);
    // A later attempt on the same ticket must not be acknowledged by the first delivery.
    ticket
        .claim_history
        .push(event(ClaimEventKind::Release, &host, 11, None));
    ticket
        .claim_history
        .push(event(ClaimEventKind::Claim, &host, 12, Some(40)));
    store.write_ticket_committing(&ticket).unwrap();
    let second = reconcile(&store, &at(13)).unwrap().conflicts;
    assert_eq!(second.len(), 1);
    acknowledge(&store, &first).unwrap();
    assert_eq!(pending(&store), second);
    assert!(reconcile(&store, &at(14)).unwrap().conflicts.is_empty());
    // Unreachable notices survive expiry; delivered receipts can be compacted.
    assert!(reconcile(&store, &at(41)).unwrap().conflicts.is_empty());
    assert_eq!(pending(&store), second);
    assert_eq!(read(&git_path(&store, JOURNAL).unwrap()).unwrap().len(), 1);
    acknowledge(&store, &second).unwrap();
    reconcile(&store, &at(42)).unwrap();
    assert!(
        read(&git_path(&store, JOURNAL).unwrap())
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.read_ticket(&ticket.id).unwrap(), ticket);
}

#[test]
fn hs2_92bv6r_corrupt_journal_is_not_overwritten_or_acknowledged() {
    let dir = tempfile::tempdir().unwrap();
    let store =
        FsStore::init_git(dir.path().join("store"), &crate::StoreMetadata::new("HS")).unwrap();
    let path = git_path(&store, JOURNAL).unwrap();
    std::fs::write(&path, "synthetic-invalid-json").unwrap();
    assert!(reconcile(&store, &at(10)).is_err());
    let conflict = ClaimConflict {
        ticket: Ulid::new(),
        slug: "HS-1".into(),
        worker: "synthetic-worker".into(),
        holder: String::new(),
        holder_confirmed: Some(false),
        detected_at: at(10),
    };
    assert!(acknowledge(&store, &[conflict]).is_err());
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "synthetic-invalid-json"
    );
}

#[test]
fn hs2_92bv6r_concurrent_reconciliation_records_one_notice() {
    let dir = tempfile::tempdir().unwrap();
    let store =
        FsStore::init_git(dir.path().join("store"), &crate::StoreMetadata::new("HS")).unwrap();
    let host = crate::claim_host::local_host_id().unwrap();
    let mut ticket = Ticket::new(Ulid::new(), "HS-1", "Synthetic", "bug", at(0), at(0));
    ticket
        .claim_history
        .push(event(ClaimEventKind::Claim, &host, 0, Some(20)));
    store.write_ticket_committing(&ticket).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let count = std::thread::scope(|scope| {
        let run = || {
            barrier.wait();
            reconcile(&store, &at(10)).unwrap().conflicts.len()
        };
        let first = scope.spawn(run);
        let second = scope.spawn(run);
        first.join().unwrap() + second.join().unwrap()
    });
    assert_eq!(count, 1);
    assert_eq!(pending(&store).len(), 1);
    assert_eq!(store.read_ticket(&ticket.id).unwrap(), ticket);
}
