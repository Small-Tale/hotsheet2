//! HS2-QPHVC6: pending completion admission at handoff, finalized at batch green or
//! promotion through the serial transaction, or abandoned for a red batch. Every case
//! runs against a bare ticket remote through two independent clones. Synthetic data.

use super::*;

const ATTEMPT_B: &str = "attempt-b";

fn admission_request(fixture: &Fixture) -> AdmissionRequest {
    AdmissionRequest {
        operation: fixture.request.operation,
        ticket: fixture.request.ticket,
        claim: fixture.request.claim.clone(),
    }
}

/// The finalization request once the shipping commit exists: the current keyed claim.
fn admitted(fixture: &Fixture, admission: &CompletionAdmission) -> CompletionRequest {
    CompletionRequest {
        claim: admission.admitted_claim.clone(),
        ..fixture.request.clone()
    }
}

fn owner_marker(store: &CompletionStore<'_>) -> String {
    store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone()
}

fn claim_of(fixture: &Fixture, ticket: Ulid) -> Option<(String, RefMarker)> {
    fixture
        .successor
        .read(&GitRefCas::ticket_ref(&ticket))
        .unwrap()
}

fn ticket_path(ticket: Ulid) -> String {
    format!("tickets/{}/{ticket}.md", &ticket.to_string()[24..])
}

/// Commit `ticket` completed on top of `base` in the owner clone, without pushing.
fn complete_on(fixture: &Fixture, ticket: Ulid, base: &str, outcome: &str) -> String {
    let root = fixture.owner.repository();
    command(root, &["checkout", "--quiet", "--detach", base]);
    let path = ticket_path(ticket);
    let mut document = parse_file(&std::fs::read_to_string(root.join(&path)).unwrap()).unwrap();
    document.status = Status::Completed;
    document.completed_at = Some(Timestamp::new("2026-01-01T00:00:00Z"));
    document.started_phase = None;
    document.claimed_by = None;
    document.claim_lease_expires_at = None;
    write_fixture(root, &path, &to_file_string(&document));
    commit(root, outcome)
}

/// Add a second Started member on the canonical branch and take its live claim.
fn second_member(fixture: &Fixture) -> (Ulid, String, String) {
    let root = fixture.owner.repository();
    command(
        root,
        &[
            "checkout",
            "--quiet",
            "--detach",
            &fixture.request.branch_base,
        ],
    );
    let ticket = Ulid::new();
    let now = Timestamp::new("2026-01-01T00:00:00Z");
    let mut document = Ticket::new(
        ticket,
        "HS-TEST-B",
        "Synthetic member",
        "task",
        now.clone(),
        now,
    );
    document.status = Status::Started;
    document.started_phase = Some(StartedPhase::FinalTesting);
    document.claimed_by = Some("worker".into());
    document.claim_lease_expires_at = Some(crate::gitref_cas::timestamp(EXPIRY));
    write_fixture(root, &ticket_path(ticket), &to_file_string(&document));
    let base = commit(root, "second member started");
    command(root, &["push", "--quiet", "origin", "HEAD:main"]);
    let name = GitRefCas::ticket_ref(&ticket);
    assert!(matches!(
        fixture
            .owner
            .acquire(
                &name,
                RefMarker::new("worker", ATTEMPT_B, 10_000, EXPIRY),
                10_000
            )
            .unwrap(),
        Acquired::Won(_)
    ));
    let (claim, _) = fixture.owner.read(&name).unwrap().unwrap();
    (ticket, base, claim)
}

#[test]
fn hs2_qphvc6_admission_binds_no_owner_and_finalizes_once_after_expiry() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let owner = owner_marker(&store);
    let admission = store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    // The owner and the canonical branch are untouched; the claim carries the operation.
    assert_eq!(owner_marker(&store), owner);
    fixture.assert_pending(&admission.admitted_claim);
    let (_, claim) = claim_of(&fixture, fixture.request.ticket).unwrap();
    assert_eq!(
        claim.metadata.get(COMPLETION_RESERVATION_KEY),
        Some(&fixture.request.operation.to_string())
    );

    // Restart on another host after expiry: the identical admission is read back.
    let snapshot = fixture.snapshot();
    let other_host = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    assert_eq!(
        other_host
            .admit(&admission_request(&fixture), || EXPIRY + 1)
            .unwrap(),
        admission
    );
    // The expiry sweep keeps the admitted claim.
    assert_eq!(
        crate::distclaim::sweep_expired(
            fixture.successor.repository(),
            &crate::gitref_cas::timestamp(EXPIRY + 1),
        )
        .unwrap(),
        0
    );
    assert_eq!(fixture.snapshot(), snapshot);

    // Batch green: one reservation and one terminal write, with the lease long expired.
    let request = admitted(&fixture, &admission);
    let receipt = store.finalize_admitted(&request).unwrap();
    assert_eq!(receipt.request, request);
    assert!(claim_of(&fixture, fixture.request.ticket).is_none());
    let refs = store.refs(&[BRANCH]).unwrap();
    assert_eq!(refs[BRANCH], fixture.request.completed_ticket);
    let finished = fixture.snapshot();

    // Replays from either clone return the same receipt without a second write.
    assert_eq!(store.finalize_admitted(&request).unwrap(), receipt);
    assert_eq!(other_host.finalize_admitted(&request).unwrap(), receipt);
    assert_eq!(
        other_host.receipt(request.operation).unwrap(),
        Some(receipt)
    );
    assert_eq!(fixture.snapshot(), finished);
    assert_eq!(
        command(&fixture.remote, &["rev-list", "--count", BRANCH]),
        "2"
    );
    // The owner can reserve again: it holds no reservation after finalization.
    let (_, ready) = store.owner(fixture.request.owner).unwrap();
    assert_eq!(ready.state, OwnerState::Ready);
}

#[test]
fn hs2_qphvc6_refuses_out_of_order_and_conflicting_admissions_without_writing() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let before = fixture.snapshot();
    let request = fixture.request.clone();
    assert!(matches!(
        store.finalize_admitted(&request),
        Err(CompletionError::MissingReservation)
    ));
    assert!(matches!(
        store.reserve_admitted(&request),
        Err(CompletionError::MissingReservation)
    ));
    assert!(matches!(
        store.abandon_admission(request.operation),
        Err(CompletionError::MissingReservation)
    ));
    assert!(matches!(
        store.admit(&admission_request(&fixture), || EXPIRY),
        Err(CompletionError::ClaimChanged)
    ));
    let mut wrong_claim = admission_request(&fixture);
    wrong_claim.claim.clone_from(&request.publication);
    assert!(matches!(
        store.admit(&wrong_claim, || EXPIRY - 1),
        Err(CompletionError::ClaimChanged)
    ));
    wrong_claim.claim = "not an object id".into();
    assert!(matches!(
        store.admit(&wrong_claim, || EXPIRY - 1),
        Err(CompletionError::Invalid)
    ));
    // Without atomic push support nothing is partly admitted.
    command(
        &fixture.remote,
        &["config", "receive.advertiseAtomic", "false"],
    );
    assert!(matches!(
        store.admit(&admission_request(&fixture), || EXPIRY - 1),
        Err(CompletionError::RemoteUnconfirmed)
    ));
    command(
        &fixture.remote,
        &["config", "receive.advertiseAtomic", "true"],
    );
    assert_eq!(fixture.snapshot(), before);

    let admission = store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    let admitted_state = fixture.snapshot();
    // The same operation with other inputs, or another operation on the keyed claim.
    let mut changed = admission_request(&fixture);
    changed.claim.clone_from(&admission.admitted_claim);
    assert!(matches!(
        store.admit(&changed, || EXPIRY - 1),
        Err(CompletionError::OperationConflict)
    ));
    changed.operation = Ulid::new();
    assert!(matches!(
        store.admit(&changed, || EXPIRY - 1),
        Err(CompletionError::OperationConflict)
    ));
    // A live serial reservation can bypass neither the admission nor its keyed claim.
    let live = admitted(&fixture, &admission);
    assert!(matches!(
        store.reserve(&live, || EXPIRY - 1),
        Err(CompletionError::OperationConflict)
    ));
    let mut other_operation = live.clone();
    other_operation.operation = Ulid::new();
    assert!(matches!(
        store.reserve(&other_operation, || EXPIRY - 1),
        Err(CompletionError::OperationConflict)
    ));
    // The admitted operation completes only its own ticket.
    let mut other_ticket = live.clone();
    other_ticket.ticket = Ulid::new();
    assert!(matches!(
        store.reserve_admitted(&other_ticket),
        Err(CompletionError::OperationConflict)
    ));
    assert!(matches!(
        store.finalize_admitted(&other_ticket),
        Err(CompletionError::OperationConflict)
    ));
    // The pre-admission claim marker is no longer current.
    assert!(matches!(
        store.reserve_admitted(&request),
        Err(CompletionError::ClaimChanged)
    ));
    assert_eq!(fixture.snapshot(), admitted_state);
}

#[test]
fn hs2_qphvc6_red_batch_abandons_the_admission_and_a_later_batch_readmits() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let owner = owner_marker(&store);
    let admission = store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    store.abandon_admission(fixture.request.operation).unwrap();
    assert_eq!(store.admission(fixture.request.operation).unwrap(), None);
    assert_eq!(owner_marker(&store), owner);
    let (claim_oid, claim) = claim_of(&fixture, fixture.request.ticket).unwrap();
    assert!(!claim.metadata.contains_key(COMPLETION_RESERVATION_KEY));
    assert_eq!(claim.claim_id, "attempt");
    assert!(claim.is_live(EXPIRY - 1));
    fixture.assert_pending(&claim_oid);
    let abandoned = fixture.snapshot();
    assert!(matches!(
        store.finalize_admitted(&admitted(&fixture, &admission)),
        Err(CompletionError::MissingReservation)
    ));
    assert!(matches!(
        store.abandon_admission(fixture.request.operation),
        Err(CompletionError::MissingReservation)
    ));
    assert_eq!(fixture.snapshot(), abandoned);

    // The member returns to handoff; a later batch admits a new operation.
    let later = AdmissionRequest {
        operation: Ulid::new(),
        ticket: fixture.request.ticket,
        claim: claim_oid,
    };
    let readmitted = store.admit(&later, || EXPIRY - 1).unwrap();
    let request = CompletionRequest {
        operation: later.operation,
        claim: readmitted.admitted_claim.clone(),
        ..fixture.request.clone()
    };
    assert_eq!(store.finalize_admitted(&request).unwrap().request, request);
    assert_eq!(store.receipt(fixture.request.operation).unwrap(), None);
}

#[test]
fn hs2_qphvc6_a_new_claimant_fences_the_admission_and_abandon_keeps_its_claim() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let admission = store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    let name = GitRefCas::ticket_ref(&fixture.request.ticket);
    assert!(matches!(
        fixture
            .successor
            .acquire(
                &name,
                RefMarker::new("new worker", "later attempt", EXPIRY, EXPIRY + 10_000),
                EXPIRY,
            )
            .unwrap(),
        Acquired::Won(_)
    ));
    let (new_claim, _) = claim_of(&fixture, fixture.request.ticket).unwrap();
    let fenced = fixture.snapshot();
    assert!(matches!(
        store.finalize_admitted(&admitted(&fixture, &admission)),
        Err(CompletionError::ClaimChanged)
    ));
    let mut current = admitted(&fixture, &admission);
    current.claim.clone_from(&new_claim);
    assert!(matches!(
        store.finalize_admitted(&current),
        Err(CompletionError::ClaimChanged)
    ));
    assert_eq!(fixture.snapshot(), fenced);
    store.abandon_admission(fixture.request.operation).unwrap();
    assert_eq!(store.admission(fixture.request.operation).unwrap(), None);
    assert_eq!(
        claim_of(&fixture, fixture.request.ticket).unwrap().0,
        new_claim
    );
    assert_eq!(store.receipt(fixture.request.operation).unwrap(), None);
}

#[test]
fn hs2_qphvc6_a_renewed_admitted_claim_still_finalizes_and_a_receipt_cannot_be_abandoned() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    let name = GitRefCas::ticket_ref(&fixture.request.ticket);
    fixture
        .successor
        .renew(&name, "attempt", EXPIRY + 10_000)
        .unwrap()
        .unwrap();
    let (renewed, claim) = claim_of(&fixture, fixture.request.ticket).unwrap();
    assert_eq!(
        claim.metadata.get(COMPLETION_RESERVATION_KEY),
        Some(&fixture.request.operation.to_string())
    );
    let request = CompletionRequest {
        claim: renewed,
        ..fixture.request.clone()
    };
    let receipt = store.finalize_admitted(&request).unwrap();
    let finished = fixture.snapshot();
    assert!(matches!(
        store.abandon_admission(fixture.request.operation),
        Err(CompletionError::OperationConflict)
    ));
    assert_eq!(fixture.snapshot(), finished);
    assert_eq!(
        store.receipt(fixture.request.operation).unwrap(),
        Some(receipt)
    );
}

#[test]
fn hs2_qphvc6_an_owner_moving_hosts_finalizes_the_admission_and_fences_the_old_owner() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let admission = store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    let next = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let identity = Ulid::new();
    let pending = next
        .prepare_owner(identity, Some(&owner_marker(&next)))
        .unwrap();
    // A pending owner cannot reserve.
    let old = admitted(&fixture, &admission);
    let moved = CompletionRequest {
        owner: identity,
        ..old.clone()
    };
    assert!(matches!(
        next.finalize_admitted(&moved),
        Err(CompletionError::OwnerChanged)
    ));
    next.activate_owner(identity, &pending).unwrap();
    let handed_over = fixture.snapshot();
    assert!(matches!(
        store.finalize_admitted(&old),
        Err(CompletionError::OwnerChanged)
    ));
    assert_eq!(fixture.snapshot(), handed_over);
    // The new host holds its own candidate commit for the shipping result.
    command(
        fixture.successor.repository(),
        &[
            "fetch",
            "--quiet",
            fixture.owner.repository().to_str().unwrap(),
            "HEAD",
        ],
    );
    assert_eq!(next.finalize_admitted(&moved).unwrap().request, moved);
}

#[test]
fn hs2_qphvc6_batch_members_finalize_serially_on_the_moving_ticket_branch() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let (ticket_b, base, claim_b) = second_member(&fixture);
    // Both workers admit at handoff while the owner is idle; neither binds the branch.
    let admission_a = store
        .admit(&admission_request(&fixture), || EXPIRY - 1)
        .unwrap();
    let admission_b = store
        .admit(
            &AdmissionRequest {
                operation: Ulid::new(),
                ticket: ticket_b,
                claim: claim_b,
            },
            || EXPIRY - 1,
        )
        .unwrap();
    let request_a = CompletionRequest {
        branch_base: base.clone(),
        completed_ticket: complete_on(&fixture, fixture.request.ticket, &base, "a completed"),
        ..admitted(&fixture, &admission_a)
    };
    let request_b = CompletionRequest {
        operation: admission_b.request.operation,
        ticket: ticket_b,
        branch_base: base.clone(),
        completed_ticket: complete_on(&fixture, ticket_b, &base, "b completed"),
        claim: admission_b.admitted_claim.clone(),
        ..fixture.request.clone()
    };

    // The owner reserves one member at a time.
    store.reserve_admitted(&request_a).unwrap();
    let reserved = fixture.snapshot();
    assert!(matches!(
        store.finalize_admitted(&request_b),
        Err(CompletionError::OwnerBusy)
    ));
    assert_eq!(fixture.snapshot(), reserved);

    // An interrupted finalization resumes the recorded reservation, never a new candidate.
    let rebuilt_a = CompletionRequest {
        completed_ticket: complete_on(&fixture, fixture.request.ticket, &base, "a rebuilt"),
        ..request_a.clone()
    };
    assert_ne!(rebuilt_a.completed_ticket, request_a.completed_ticket);
    let receipt_a = store.finalize_admitted(&rebuilt_a).unwrap();
    assert_eq!(receipt_a.request, request_a);

    // B's candidate was prepared on the old base; it must be rebuilt on A's completion.
    let moved = fixture.snapshot();
    assert!(matches!(
        store.finalize_admitted(&request_b),
        Err(CompletionError::BranchChanged)
    ));
    assert_eq!(fixture.snapshot(), moved);
    // A failed reservation attempt leaves no partial reservation behind.
    assert_eq!(
        store
            .reservation(&reservation_ref(request_b.operation))
            .unwrap(),
        None
    );
    let rebased_b = CompletionRequest {
        branch_base: request_a.completed_ticket.clone(),
        completed_ticket: complete_on(&fixture, ticket_b, &request_a.completed_ticket, "b rebased"),
        ..request_b
    };
    let receipt_b = store.finalize_admitted(&rebased_b).unwrap();
    assert_eq!(receipt_b.request, rebased_b);
    assert_eq!(
        store.refs(&[BRANCH]).unwrap()[BRANCH],
        rebased_b.completed_ticket
    );
    // Initial, B started, A completed, B completed.
    assert_eq!(
        command(&fixture.remote, &["rev-list", "--count", BRANCH]),
        "4"
    );
    // A fresh clone with no local ledger reads both receipts.
    let fresh = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    assert_eq!(fresh.receipt(request_a.operation).unwrap(), Some(receipt_a));
    assert_eq!(fresh.receipt(rebased_b.operation).unwrap(), Some(receipt_b));
}
