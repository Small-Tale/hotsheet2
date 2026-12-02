use std::path::PathBuf;

use super::*;
use crate::gitref_cas::{Acquired, RefMarker};
use hotsheet_model::{StartedPhase, Ticket, Timestamp, to_file_string};

const BRANCH: &str = "refs/heads/main";
const EXPIRY: u64 = 20_000;

struct Fixture {
    _root: tempfile::TempDir,
    remote: PathBuf,
    owner: GitRefCas,
    successor: GitRefCas,
    request: CompletionRequest,
    ticket_path: String,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let remote = root.path().join("tickets.git");
        command(
            root.path(),
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                remote.to_str().unwrap(),
            ],
        );
        let destination = remote.to_str().unwrap();
        command(
            root.path(),
            &["clone", "--quiet", "--no-local", destination, "owner"],
        );
        let owner = GitRefCas::new(root.path().join("owner"), "origin");
        let ticket = Ulid::new();
        let ticket_path = format!("tickets/{}/{ticket}.md", &ticket.to_string()[24..]);
        let now = Timestamp::new("2026-01-01T00:00:00Z");
        let mut document = Ticket::new(
            ticket,
            "HS-TEST",
            "Synthetic completion",
            "task",
            now.clone(),
            now.clone(),
        );
        document.status = Status::Started;
        document.started_phase = Some(StartedPhase::FinalTesting);
        document.claimed_by = Some("worker".into());
        document.claim_lease_expires_at = Some(crate::gitref_cas::timestamp(EXPIRY));
        write_fixture(owner.repository(), &ticket_path, &to_file_string(&document));
        let branch_base = commit(owner.repository(), "started");
        command(
            owner.repository(),
            &["push", "--quiet", "origin", "HEAD:main"],
        );
        command(
            root.path(),
            &["clone", "--quiet", "--no-local", destination, "successor"],
        );
        let successor = GitRefCas::new(root.path().join("successor"), "origin");
        let claim_ref = GitRefCas::ticket_ref(&ticket);
        assert!(matches!(
            owner
                .acquire(
                    &claim_ref,
                    RefMarker::new("worker", "attempt", 10_000, EXPIRY),
                    10_000
                )
                .unwrap(),
            Acquired::Won(_)
        ));
        let (claim, _) = owner.read(&claim_ref).unwrap().unwrap();
        let identity = Ulid::new();
        let store = CompletionStore::new(&owner, BRANCH).unwrap();
        let pending = store.prepare_owner(identity, None).unwrap();
        store.activate_owner(identity, &pending).unwrap();
        document.status = Status::Completed;
        document.completed_at = Some(now);
        document.started_phase = None;
        document.claimed_by = None;
        document.claim_lease_expires_at = None;
        write_fixture(owner.repository(), &ticket_path, &to_file_string(&document));
        let request = CompletionRequest {
            operation: Ulid::new(),
            ticket,
            owner: identity,
            branch_base,
            completed_ticket: commit(owner.repository(), "completed"),
            claim,
            publication: "1234567890123456789012345678901234567890".into(),
        };
        Self {
            _root: root,
            remote,
            owner,
            successor,
            request,
            ticket_path,
        }
    }

    fn store(&self) -> CompletionStore<'_> {
        CompletionStore::new(&self.owner, BRANCH).unwrap()
    }

    fn snapshot(&self) -> String {
        command(
            &self.remote,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    }

    fn assert_pending(&self, claim: &str) {
        let name = GitRefCas::ticket_ref(&self.request.ticket);
        let refs = self.store().refs(&[BRANCH, &name]).unwrap();
        assert_eq!(refs[BRANCH], self.request.branch_base);
        assert_eq!(refs[&name], claim);
        assert_eq!(self.store().receipt(self.request.operation).unwrap(), None);
    }
}

fn command(path: &Path, args: &[&str]) -> String {
    let (ok, output, error) = git(path, args);
    assert!(ok, "git {args:?}: {error}");
    output.trim().to_owned()
}

fn write_fixture(root: &Path, relative_path: &str, content: &str) {
    let path = root.join(relative_path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    command(root, &["add", "--", relative_path]);
}

fn commit(path: &Path, outcome: &str) -> String {
    command(
        path,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            outcome,
        ],
    );
    command(path, &["rev-parse", "HEAD"])
}

#[test]
fn hs2_7j9j01_a_live_reservation_survives_expiry_and_recovers_once() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let reservation = store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    fixture.assert_pending(&reservation.admitted_claim);
    let claim_ref = GitRefCas::ticket_ref(&fixture.request.ticket);
    let (_, claim) = fixture.owner.read(&claim_ref).unwrap().unwrap();
    assert!(!claim.is_live(EXPIRY + 1));
    assert_eq!(
        crate::distclaim::sweep_expired(
            fixture.successor.repository(),
            &crate::gitref_cas::timestamp(EXPIRY + 1),
        )
        .unwrap(),
        0
    );
    assert_eq!(
        store.reserve(&fixture.request, || EXPIRY + 1).unwrap(),
        reservation
    );
    let receipt = store
        .finalize(fixture.request.owner, fixture.request.operation)
        .unwrap();
    assert_eq!(receipt.request, fixture.request);
    assert!(fixture.successor.read(&claim_ref).unwrap().is_none());
    let snapshot = fixture.snapshot();
    let recovered = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    assert_eq!(
        recovered.receipt(fixture.request.operation).unwrap(),
        Some(receipt.clone())
    );
    assert_eq!(
        recovered
            .finalize(fixture.request.owner, fixture.request.operation)
            .unwrap(),
        receipt
    );
    assert_eq!(fixture.snapshot(), snapshot);
    assert_eq!(
        command(&fixture.remote, &["rev-list", "--count", BRANCH]),
        "2"
    );
    assert_eq!(
        recovered
            .ticket_at(&fixture.request.branch_base, &fixture.ticket_path)
            .unwrap()
            .status,
        Status::Started
    );
    assert_eq!(
        recovered
            .ticket_at(&fixture.request.completed_ticket, &fixture.ticket_path)
            .unwrap()
            .status,
        Status::Completed
    );
}

#[test]
fn hs2_7j9j01_expired_or_replaced_claim_cannot_admit() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let before = fixture.snapshot();
    assert!(matches!(
        store.reserve(&fixture.request, || EXPIRY),
        Err(CompletionError::ClaimChanged)
    ));
    assert_eq!(fixture.snapshot(), before);
    let mut wrong_claim = fixture.request.clone();
    wrong_claim.claim = wrong_claim.publication.clone();
    assert!(matches!(
        store.reserve(&wrong_claim, || EXPIRY - 1),
        Err(CompletionError::ClaimChanged)
    ));
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn hs2_7j9j01_new_claim_fences_an_already_admitted_reservation() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let claim_ref = GitRefCas::ticket_ref(&fixture.request.ticket);
    assert!(matches!(
        fixture
            .successor
            .acquire(
                &claim_ref,
                RefMarker::new("new worker", "later attempt", EXPIRY, EXPIRY + 10_000),
                EXPIRY,
            )
            .unwrap(),
        Acquired::Won(_)
    ));
    let snapshot = fixture.snapshot();
    assert!(matches!(
        store.finalize(fixture.request.owner, fixture.request.operation),
        Err(CompletionError::ClaimChanged)
    ));
    assert_eq!(fixture.snapshot(), snapshot);
}

#[test]
fn hs2_7j9j01_changed_branch_and_missing_atomic_support_do_not_partly_finalize() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    command(
        &fixture.remote,
        &["config", "receive.advertiseAtomic", "false"],
    );
    let snapshot = fixture.snapshot();
    assert!(matches!(
        store.finalize(fixture.request.owner, fixture.request.operation),
        Err(CompletionError::RemoteUnconfirmed)
    ));
    assert_eq!(fixture.snapshot(), snapshot);
    command(
        &fixture.remote,
        &["config", "receive.advertiseAtomic", "true"],
    );
    write_fixture(
        fixture.successor.repository(),
        "other.txt",
        "unrelated edit",
    );
    commit(fixture.successor.repository(), "other ticket updated");
    command(
        fixture.successor.repository(),
        &["push", "--quiet", "origin", "HEAD:main"],
    );
    let after_other_write = fixture.snapshot();
    assert!(matches!(
        store.finalize(fixture.request.owner, fixture.request.operation),
        Err(CompletionError::BranchChanged)
    ));
    assert_eq!(fixture.snapshot(), after_other_write);
    let branch = store.refs(&[BRANCH]).unwrap()[BRANCH].clone();
    store
        .abandon(fixture.request.owner, fixture.request.operation)
        .unwrap();
    assert_eq!(store.refs(&[BRANCH]).unwrap()[BRANCH], branch);
    assert_eq!(store.receipt(fixture.request.operation).unwrap(), None);
    let name = GitRefCas::ticket_ref(&fixture.request.ticket);
    let (_, claim) = fixture.owner.read(&name).unwrap().unwrap();
    assert!(!claim.metadata.contains_key(COMPLETION_RESERVATION_KEY));
    assert!(claim.is_live(EXPIRY - 1));
}

#[test]
fn hs2_7j9j01_prepare_fences_old_owner_and_pending_owner_cannot_reserve() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let reservation = store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let next = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let mut next_request = fixture.request.clone();
    next_request.owner = Ulid::new();
    next_request.operation = Ulid::new();
    next_request.claim.clone_from(&reservation.admitted_claim);
    let pending = next
        .prepare_owner(next_request.owner, Some(&reservation.owner_marker))
        .unwrap();
    assert!(matches!(
        store.reserve(&fixture.request, || EXPIRY + 1),
        Err(CompletionError::OwnerChanged)
    ));
    assert!(matches!(
        store.finalize(fixture.request.owner, fixture.request.operation),
        Err(CompletionError::OwnerChanged)
    ));
    assert!(matches!(
        next.reserve(&next_request, || EXPIRY - 1),
        Err(CompletionError::OwnerChanged)
    ));
    next.activate_owner(next_request.owner, &pending).unwrap();
    fixture.assert_pending(&reservation.admitted_claim);
    // The old reserved candidate is available in a clone with no local ledger,
    // but taking ownership never gives it authority to skip the live claim.
    next.fetch_object(&reservation_ref(fixture.request.operation), &{
        let name = reservation_ref(fixture.request.operation);
        next.refs(&[&name]).unwrap()[&name].clone()
    })
    .unwrap();
    next.reserve(&next_request, || EXPIRY - 1).unwrap();
    assert_eq!(
        next.finalize(next_request.owner, next_request.operation)
            .unwrap()
            .request,
        next_request
    );
}

#[test]
fn hs2_7j9j01_a_renewal_of_the_same_attempt_can_still_be_completed() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let name = GitRefCas::ticket_ref(&fixture.request.ticket);
    fixture
        .successor
        .renew(&name, "attempt", EXPIRY + 10_000)
        .unwrap()
        .unwrap();
    let receipt = store
        .finalize(fixture.request.owner, fixture.request.operation)
        .unwrap();
    assert_eq!(receipt.request, fixture.request);
    assert!(fixture.successor.read(&name).unwrap().is_none());
}

#[test]
fn hs2_7j9j01_reservation_cannot_publish_to_another_branch_at_the_same_commit() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let alternate = "refs/heads/another";
    command(
        &fixture.remote,
        &["update-ref", alternate, &fixture.request.branch_base],
    );
    let other = CompletionStore::new(&fixture.owner, alternate).unwrap();
    let snapshot = fixture.snapshot();
    assert!(matches!(
        other.finalize(fixture.request.owner, fixture.request.operation),
        Err(CompletionError::Invalid)
    ));
    assert_eq!(fixture.snapshot(), snapshot);
}

#[test]
fn hs2_7j9j01_operation_replay_cannot_replace_the_reserved_inputs() {
    let fixture = Fixture::new();
    let store = fixture.store();
    store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let snapshot = fixture.snapshot();
    let mut another = fixture.request.clone();
    another.publication = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into();
    assert!(matches!(
        store.reserve(&another, || EXPIRY - 1),
        Err(CompletionError::OperationConflict)
    ));
    another.operation = Ulid::new();
    assert!(matches!(
        store.reserve(&another, || EXPIRY - 1),
        Err(CompletionError::OwnerBusy)
    ));
    assert_eq!(fixture.snapshot(), snapshot);
}

#[test]
fn hs2_7j9j01_admits_only_a_direct_terminal_commit_of_the_expected_ticket() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let snapshot = fixture.snapshot();
    let mut request = fixture.request.clone();
    request.ticket = Ulid::new();
    assert!(matches!(
        store.reserve(&request, || EXPIRY - 1),
        Err(CompletionError::Invalid)
    ));

    let root = fixture.successor.repository();
    let mut started = store
        .ticket_at(&fixture.request.branch_base, &fixture.ticket_path)
        .unwrap();
    started.details = "A nonterminal change.".into();
    write_fixture(root, &fixture.ticket_path, &to_file_string(&started));
    request = fixture.request.clone();
    request.completed_ticket = commit(root, "still started");
    command(
        fixture.owner.repository(),
        &["fetch", "--quiet", root.to_str().unwrap(), "HEAD"],
    );
    assert!(matches!(
        store.reserve(&request, || EXPIRY - 1),
        Err(CompletionError::Invalid)
    ));
    assert_eq!(fixture.snapshot(), snapshot);
}

#[cfg(unix)]
fn finalize_while_receiving(
    fixture: &Fixture,
    while_receiving: impl FnOnce(),
) -> Result<CompletionReceipt, CompletionError> {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let store = fixture.store();
    let hook = fixture.remote.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        r#"#!/bin/sh
while read -r old new ref; do
    case "$ref" in
        refs/hotsheet/completion-receipts/*) hold=yes ;;
    esac
done
[ "$hold" = yes ] || exit 0
touch receiving-completion
attempt=0
while [ ! -f release-completion ]; do
    [ "$attempt" -lt 500 ] || exit 1
    attempt=$((attempt + 1))
    sleep 0.02
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o700)).unwrap();

    std::thread::scope(|scope| {
        let sender =
            scope.spawn(|| store.finalize(fixture.request.owner, fixture.request.operation));
        let entered = fixture.remote.join("receiving-completion");
        let deadline = Instant::now() + Duration::from_secs(8);
        while !entered.exists() {
            assert!(
                Instant::now() < deadline,
                "sender never entered receive-pack"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        while_receiving();
        std::fs::write(fixture.remote.join("release-completion"), "").unwrap();
        sender.join().unwrap()
    })
}

#[cfg(unix)]
#[test]
fn hs2_7j9j01_owner_change_during_receive_pack_rejects_all_terminal_updates() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let reservation = store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let mut snapshot = String::new();
    let finished = finalize_while_receiving(&fixture, || {
        let next = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
        let new_owner = Ulid::new();
        let pending = next
            .prepare_owner(new_owner, Some(&reservation.owner_marker))
            .unwrap();
        next.activate_owner(new_owner, &pending).unwrap();
        snapshot = fixture.snapshot();
    });
    assert!(matches!(finished, Err(CompletionError::RemoteUnconfirmed)));
    assert_eq!(fixture.snapshot(), snapshot);
    fixture.assert_pending(&reservation.admitted_claim);
}

#[cfg(unix)]
#[test]
fn hs2_7j9j01_expiry_during_receive_pack_preserves_the_reserved_completion() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let reservation = store.reserve(&fixture.request, || EXPIRY - 1).unwrap();
    let finished = finalize_while_receiving(&fixture, || {
        let (oid, claim) = fixture
            .successor
            .read(&GitRefCas::ticket_ref(&fixture.request.ticket))
            .unwrap()
            .unwrap();
        assert!(claim.is_live(EXPIRY - 1));
        assert!(!claim.is_live(EXPIRY));
        assert_eq!(oid, reservation.admitted_claim);
        assert_eq!(
            crate::distclaim::sweep_expired(
                fixture.successor.repository(),
                &crate::gitref_cas::timestamp(EXPIRY),
            )
            .unwrap(),
            0
        );
        fixture.assert_pending(&reservation.admitted_claim);
    });
    assert_eq!(finished.unwrap().request, fixture.request);
}
