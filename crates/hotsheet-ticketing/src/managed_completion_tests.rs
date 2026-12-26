use std::path::PathBuf;

use super::*;
use crate::gitref_cas::{Acquired, RefMarker};
use hotsheet_model::{StartedPhase, Ticket, Timestamp, to_file_string};

const BRANCH: &str = "refs/heads/main";
const EXPIRY: u64 = 20_000;

#[path = "managed_admission_tests.rs"]
mod admission;

#[path = "managed_admitted_serial_tests.rs"]
mod admitted_serial;

#[path = "managed_handover_tests.rs"]
mod handover;

#[path = "managed_paired_completion_tests.rs"]
mod paired;

#[path = "managed_receiving_tests.rs"]
mod receiving;

#[test]
fn hs2_rz7db9_prepares_one_canonical_ticket_and_never_projects_a_reopened_receipt() {
    use crate::actor::{self, MutationActor};
    use crate::checkouts::CheckoutRegistry;
    use crate::claim_gate::{HolderKey, TicketGate, attempt_id};
    use crate::gitref_cas::millis;
    use crate::ops::{self, NewTicket, NoteMetadataInput, TicketPatch};
    use crate::orchestration::OfflinePolicy;
    use crate::{FsStore, ManagedCompletionMode, STORE_METADATA_FILE, StoreMetadata};
    use hotsheet_model::{Confidence, NoteKind, ProjectTicketRef};

    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("tickets.git");
    let owner = root.path().join("owner");
    let code = root.path().join("code");
    command(
        root.path(),
        &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    command(
        root.path(),
        &["init", "-q", "-b", "main", owner.to_str().unwrap()],
    );
    command(root.path(), &["init", "-q", code.to_str().unwrap()]);
    command(&owner, &["remote", "add", "origin", bare.to_str().unwrap()]);
    let mut metadata = StoreMetadata::new("HS");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    let store = FsStore::init(&owner, &metadata)
        .unwrap()
        .with_deferred_push();
    command(&owner, &["add", "--", STORE_METADATA_FILE]);
    commit(&owner, "managed policy");

    let at = Timestamp::new("2026-01-01T00:00:00Z");
    let expires = at.plus_minutes(30);
    let finish_at = at.plus_minutes(1);
    let id = Ulid::new();
    ops::create(
        &store,
        id,
        "HS",
        at.clone(),
        NewTicket {
            title: "Synthetic result".into(),
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap();
    let claimed = ops::claim(&store, &id, &at, expires.clone(), "worker", None).unwrap();
    let attempt = attempt_id(&claimed, "worker").unwrap();
    ops::update(
        &store,
        &id,
        at.clone(),
        TicketPatch {
            started_phase: Some(Some(StartedPhase::FinalTesting)),
            ..Default::default()
        },
    )
    .unwrap();
    let gate = |repository| TicketGate {
        configuration: "synthetic".into(),
        cas: GitRefCas::new(repository, "origin"),
        offline: OfflinePolicy::FailClosed,
        holder: HolderKey::Plain,
    };
    let a = gate(owner.clone());
    let claim_ref = GitRefCas::ticket_ref(&id);
    assert!(matches!(
        a.cas
            .acquire(
                &claim_ref,
                RefMarker::new(
                    "worker",
                    &attempt.to_string(),
                    millis(&at),
                    millis(&expires)
                ),
                millis(&at)
            )
            .unwrap(),
        Acquired::Won(_)
    ));
    command(&owner, &["push", "-q", "-u", "origin", "main"]);
    let register = |file, store| {
        CheckoutRegistry::new(root.path().join(file))
            .register(&code, None, None, vec![store])
            .unwrap()
    };
    let qualified = |checkout: &crate::checkouts::Checkout| ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: checkout.sources[0].connection_id.clone(),
        native_id: id.to_string(),
    };
    let original_checkout = register("original.json", owner.clone());
    let original_ticket = qualified(&original_checkout);
    let serial = SerialCompletion::bind(&original_checkout, &original_ticket, &a, BRANCH).unwrap();
    let mut wrong = original_ticket.clone();
    wrong.project_id.push_str("-other");
    assert!(matches!(
        SerialCompletion::bind(&original_checkout, &wrong, &a, BRANCH),
        Err(SerialCompletionError::Binding)
    ));
    let actor = MutationActor::parse("ai", Some("synthetic-integrator".into())).unwrap();
    assert!(matches!(
        serial.prepare("worker", &actor, &finish_at),
        Err(SerialCompletionError::Confidence(_))
    ));
    let result_note = Ulid::new();
    ops::add_note_with_metadata(
        &store,
        &id,
        result_note,
        at.clone(),
        NoteKind::Regular,
        NoteMetadataInput {
            kind_explicit: true,
            confidence: Some(Confidence::new(90).unwrap()),
            actor: actor::note_actor(Some(&actor)),
            ..Default::default()
        },
        "synthetic result".into(),
    )
    .unwrap();
    command(&owner, &["push", "-q", "origin", "main"]);

    let before_head = command(&owner, &["rev-parse", "HEAD"]);
    let before_index = std::fs::read(owner.join(".git/index")).unwrap();
    let ticket_path = store.ticket_path(&id);
    let before_file = std::fs::read(&ticket_path).unwrap();
    let before_ref = a.cas.read(&claim_ref).unwrap().unwrap().0;
    assert!(matches!(
        serial.prepare("another-worker", &actor, &finish_at),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    let candidate = serial.prepare("worker", &actor, &finish_at).unwrap();
    assert_eq!(
        serial.prepare("worker", &actor, &finish_at).unwrap(),
        candidate
    );
    assert_eq!(candidate.branch_base, before_head);
    assert_eq!(candidate.claim, before_ref);
    assert_eq!(std::fs::read(&ticket_path).unwrap(), before_file);
    assert_eq!(
        std::fs::read(owner.join(".git/index")).unwrap(),
        before_index
    );
    assert_eq!(command(&owner, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(command(&bare, &["rev-parse", BRANCH]), before_head);
    let path = crate::slash_path(ticket_path.strip_prefix(&owner).unwrap());
    let prepared = parse_file(&command(
        &owner,
        &["show", &format!("{}:{path}", candidate.completed_ticket)],
    ))
    .unwrap();
    assert_eq!(prepared.status, Status::Completed);
    assert_eq!(prepared.completed_at.as_ref(), Some(&finish_at));
    assert_eq!(
        ops::latest_confidence(&prepared),
        Some(Confidence::new(90).unwrap())
    );
    assert!(prepared.notes.iter().any(|note| note.id == result_note));
    assert!(prepared.claimed_by.is_none());
    assert!(!prepared.up_next);
    assert_eq!(
        prepared.claim_history.last().unwrap().kind,
        hotsheet_model::ClaimEventKind::Release
    );

    let publication = CompletionStore::new(&a.cas, BRANCH).unwrap();
    let authority = Ulid::new();
    let pending = publication.prepare_owner(authority, None).unwrap();
    publication.activate_owner(authority, &pending).unwrap();
    let operation = Ulid::new();
    let code_remote = root.path().join("code.git");
    command(
        root.path(),
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            code_remote.to_str().unwrap(),
        ],
    );
    command(
        &code,
        &["remote", "add", "origin", code_remote.to_str().unwrap()],
    );
    write_fixture(&code, "seed", "Synthetic reviewed code\n");
    let code_head = commit(&code, "reviewed code");
    let code_repository = "github.com:4912";
    let store_instance = metadata.instance_id.unwrap();
    let intent = publication
        .marker(
            &serde_json::json!({
                "version": 1, "operation": operation, "ticket": original_ticket.qualified(),
                "storeInstance": store_instance, "ticketBranch": BRANCH,
                "codeRepository": code_repository, "codeHead": code_head, "source": [&code_head]
            }),
            &[],
        )
        .unwrap();
    command(
        &owner,
        &[
            "push",
            "-q",
            "origin",
            &format!("{intent}:refs/hotsheet/completion-intents/{operation}"),
        ],
    );
    let code_marker = marker_commit(
        &code,
        &serde_json::json!({
            "version": 1,
            "owner": "11111111-2222-4333-8444-555555555555",
            "generation": "66666666-7777-4888-8999-000000000000",
            "publication": { "target": BRANCH, "head": code_head,
                "completionIntent": { "intent": intent, "operation": operation,
                    "ticket": original_ticket.qualified(), "source": [&code_head] } }
        }),
        &[],
    )
    .unwrap();
    command(
        &code,
        &[
            "push",
            "-q",
            "--atomic",
            "origin",
            &format!("{code_head}:{BRANCH}"),
            &format!("{code_marker}:refs/hotsheet/integration-owner"),
        ],
    );
    let execution = SerialExecution {
        operation,
        owner: authority,
        code_repository,
        code_marker: &code_marker,
        run_id: 747,
        run_attempt: 2,
        worker: "worker",
        claim_attempt: attempt,
        actor: &actor,
    };
    let expected: PublicationEvidence = serde_json::from_value(serde_json::json!({
        "version": 1, "operation": operation, "ticket": id,
        "storeInstance": store_instance, "ticketBranch": BRANCH, "ticketBase": before_head,
        "codeRepository": code_repository, "codeMarker": code_marker, "codeHead": code_head,
        "intent": intent, "gate": { "runId": 747, "attempt": 2, "head": code_head }
    }))
    .unwrap();
    let reviewed = GithubCodeOrigin::fixture(code.clone());
    let check = PublicationCheck {
        operation,
        code_marker: &code_marker,
        repository_id: 4912,
        run_id: 747,
        run_attempt: 2,
    };
    let provider_run = serde_json::json!({
        "id": 747, "run_attempt": 2, "name": "CI",
        "path": ".github/workflows/ci.yml@refs/heads/main", "event": "workflow_dispatch",
        "status": "completed", "conclusion": "success", "head_branch": "main",
        "head_sha": code_head, "repository": { "id": 4912, "full_name": "example/widget" },
    });
    assert!(matches!(
        serial.verify_publication(&reviewed, &check, |_, _| panic!(
            "unmanaged origin contacted CI"
        )),
        Err(SerialCompletionError::Binding)
    ));
    command(&code, &["config", "hotsheet.managedPublication", "true"]);
    assert!(matches!(
        GithubCodeOrigin::from_checkout(&original_checkout),
        Err(SerialCompletionError::Binding)
    ));
    for (field, wrong) in [
        (
            "repository",
            serde_json::json!({ "id": 4913, "full_name": "example/widget" }),
        ),
        ("run_attempt", serde_json::json!(1)),
        ("event", serde_json::json!("pull_request")),
        ("event", serde_json::json!("schedule")),
        ("head_branch", serde_json::json!("other")),
        ("conclusion", serde_json::json!("failure")),
        ("path", serde_json::json!(".github/workflows/platforms.yml")),
        ("head_sha", serde_json::json!("e".repeat(40))),
    ] {
        let mut candidate = provider_run.clone();
        candidate[field] = wrong;
        assert!(
            matches!(
                serial.verify_publication(&reviewed, &check, |_, _| Ok(serde_json::from_value(
                    candidate
                )
                .unwrap())),
                Err(SerialCompletionError::Evidence)
            ),
            "{field}"
        );
    }
    let intent_ref = format!("refs/hotsheet/completion-intents/{operation}");
    command(&bare, &["update-ref", "-d", &intent_ref, &intent]);
    assert!(matches!(
        serial.verify_publication(&reviewed, &check, |_, _| panic!(
            "missing intent contacted CI"
        )),
        Err(SerialCompletionError::Evidence)
    ));
    command(&bare, &["update-ref", &intent_ref, &intent]);
    let verified = serial
        .verify_publication(&reviewed, &check, |slug, run| {
            assert_eq!((slug, run), ("example/widget", 747));
            Ok(serde_json::from_value(provider_run).unwrap())
        })
        .unwrap();
    assert_eq!(verified.evidence(), &expected);
    assert_eq!(a.cas.read(&claim_ref).unwrap().unwrap().0, before_ref);
    assert_eq!(command(&bare, &["rev-parse", BRANCH]), before_head);
    let clock = || finish_at.clone();
    assert!(matches!(
        serial.finalize_verified(&execution, || Err(SerialCompletionError::Evidence), clock),
        Err(SerialCompletionError::Evidence)
    ));
    assert!(matches!(
        verified
            .clone()
            .check_remote_commits(&owner.to_string_lossy()),
        Err(SerialCompletionError::Binding)
    ));
    let replaced = marker_commit(
        &code_remote,
        &serde_json::json!({"synthetic": "replaced main"}),
        &[],
    )
    .unwrap();
    command(&code_remote, &["update-ref", BRANCH, &replaced, &code_head]);
    assert!(matches!(
        serial.finalize_verified(&execution, || Ok(verified.clone()), clock),
        Err(SerialCompletionError::Evidence)
    ));
    command(&code_remote, &["update-ref", BRANCH, &code_head, &replaced]);
    let tree = command(&bare, &["show", "-s", "--format=%T", &before_head]);
    let changed = command(
        &bare,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit-tree",
            &tree,
            "-p",
            &before_head,
            "-m",
            "Synthetic concurrent branch advance",
        ],
    );
    command(&bare, &["update-ref", BRANCH, &changed, &before_head]);
    assert!(matches!(
        serial.finalize_verified(&execution, || Ok(verified.clone()), clock),
        Err(SerialCompletionError::Evidence)
    ));
    command(&bare, &["update-ref", BRANCH, &before_head, &changed]);
    assert_eq!(a.cas.read(&claim_ref).unwrap().unwrap().0, before_ref);
    assert_eq!(command(&bare, &["rev-parse", BRANCH]), before_head);
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::PermissionsExt;
        let hook = bare.join("hooks/pre-receive");
        std::fs::write(&hook, "#!/bin/sh\nwhile read -r old new ref; do\n  [ \"$ref\" != refs/heads/main ] || exit 1\ndone\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(
            serial.finalize_verified(&execution, || Ok(verified.clone()), clock),
            Err(SerialCompletionError::Completion(
                CompletionError::RemoteUnconfirmed
            ))
        ));
        let (_, reserved) = publication
            .reservation(&reservation_ref(operation))
            .unwrap()
            .unwrap();
        assert_eq!(command(&bare, &["rev-parse", BRANCH]), before_head);
        let retry_at = expires.plus_minutes(1);
        let admitted = a.cas.read(&claim_ref).unwrap().unwrap();
        assert!(!admitted.1.is_live(millis(&retry_at)));
        let disputed_proof = SerialExecution {
            run_attempt: 3,
            ..execution
        };
        let check_ci = || panic!("an admitted operation must not read CI");
        assert!(matches!(
            serial.finalize_verified(&disputed_proof, check_ci, || retry_at.clone()),
            Err(SerialCompletionError::Evidence)
        ));
        let other_attempt = SerialExecution {
            claim_attempt: Ulid::new(),
            ..execution
        };
        assert!(matches!(
            serial.finalize_verified(&other_attempt, check_ci, || retry_at.clone()),
            Err(SerialCompletionError::Completion(
                CompletionError::ClaimChanged
            ))
        ));
        std::fs::remove_file(hook).unwrap();
        let replacement = publication
            .prepare_owner(Ulid::new(), Some(&reserved.owner_marker))
            .unwrap();
        assert!(matches!(
            serial.finalize_verified(&execution, check_ci, || retry_at.clone()),
            Err(SerialCompletionError::Completion(
                CompletionError::OwnerChanged
            ))
        ));
        assert_eq!(a.cas.read(&claim_ref).unwrap().unwrap(), admitted);
        assert_eq!(command(&bare, &["rev-parse", BRANCH]), before_head);
        assert_eq!(publication.receipt(operation).unwrap(), None);
        // Restore the exact reserved owner in the disposable receiver for the
        // successful outage retry. Real owners use the separate handover protocol.
        command(
            &bare,
            &[
                "update-ref",
                OWNER_REF,
                &reserved.owner_marker,
                &replacement,
            ],
        );
        let restarted = root.path().join("admitted-recovery");
        command(
            root.path(),
            &[
                "clone",
                "-q",
                "--no-local",
                bare.to_str().unwrap(),
                "admitted-recovery",
            ],
        );
        let recovery_gate = gate(restarted.clone());
        let recovery_checkout = register("admitted-recovery.json", restarted);
        let recovery_ticket = qualified(&recovery_checkout);
        SerialCompletion::bind(&recovery_checkout, &recovery_ticket, &recovery_gate, BRANCH)
            .unwrap()
            .finalize_verified(
                &execution,
                || Err(SerialCompletionError::Evidence),
                || retry_at.clone(),
            )
            .unwrap()
    };
    #[cfg(not(unix))]
    let result = serial
        .finalize_verified(&execution, || Ok(verified.clone()), clock)
        .unwrap();
    let ReceiptCycle::Current(receipt) = result.cycle else {
        panic!("expected current canonical cycle");
    };
    assert_eq!(&result.publication, verified.evidence());
    assert_eq!(receipt.request.completed_ticket, candidate.completed_ticket);
    assert_eq!(
        command(&bare, &["rev-parse", BRANCH]),
        receipt.request.completed_ticket
    );
    assert_eq!(a.cas.read(&claim_ref).unwrap(), None);

    let successor = root.path().join("successor");
    command(
        root.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            bare.to_str().unwrap(),
            "successor",
        ],
    );
    let b = gate(successor.clone());
    let second_checkout = register("successor.json", successor.clone());
    let second_ticket = qualified(&second_checkout);
    let recovered = SerialCompletion::bind(&second_checkout, &second_ticket, &b, BRANCH).unwrap();
    assert_eq!(
        recovered
            .finalize_verified(
                &execution,
                || panic!("recovery should read the durable proof"),
                clock
            )
            .unwrap(),
        VerifiedCompletion {
            cycle: ReceiptCycle::Current(receipt.clone()),
            publication: verified.evidence().clone()
        }
    );
    let wrong_run = SerialExecution {
        run_id: 748,
        ..execution
    };
    assert!(matches!(
        recovered.recover_verified(&wrong_run),
        Err(SerialCompletionError::Evidence)
    ));
    let wrong_owner = SerialExecution {
        owner: Ulid::new(),
        ..execution
    };
    assert!(matches!(
        recovered.recover_verified(&wrong_owner),
        Err(SerialCompletionError::Completion(
            CompletionError::OperationConflict
        ))
    ));
    let wrong_attempt = SerialExecution {
        claim_attempt: Ulid::new(),
        ..execution
    };
    assert!(matches!(
        recovered.recover_verified(&wrong_attempt),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    assert_eq!(
        command(&bare, &["rev-parse", BRANCH]),
        receipt.request.completed_ticket
    );
    let b_store = FsStore::open(&successor).unwrap().with_deferred_push();
    for (status, current) in [(Status::Verified, true), (Status::Started, false)] {
        ops::update(
            &b_store,
            &id,
            at.plus_minutes(2),
            TicketPatch {
                status: Some(status),
                ..Default::default()
            },
        )
        .unwrap();
        command(&successor, &["push", "-q", "origin", "main"]);
        let expected = if current {
            ReceiptCycle::Current(receipt.clone())
        } else {
            ReceiptCycle::Historical(receipt.clone())
        };
        assert_eq!(
            recovered.recover_verified(&execution).unwrap(),
            Some(VerifiedCompletion {
                cycle: expected,
                publication: verified.evidence().clone()
            })
        );
    }
    assert_eq!(publication.receipt(operation).unwrap(), Some(receipt));
}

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
        Self::with_legacy_owner(true)
    }

    fn with_legacy_owner(publish_legacy: bool) -> Self {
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
        if publish_legacy {
            let pending = store.prepare_owner(identity, None).unwrap();
            store.activate_owner(identity, &pending).unwrap();
        }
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
    git(path, args)
        .unwrap_or_else(|error| panic!("git {args:?}: {error}"))
        .stdout_lossy()
        .trim()
        .to_owned()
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
fn hs2_mrcxpx_sync_pulls_a_canonical_receipt_and_keeps_stale_completion_local() {
    use crate::{FsStore, ManagedCompletionMode, StoreMetadata, SyncReport, ops, sync_once};

    let fixture = Fixture::new();
    let stale = fixture.owner.repository();
    let canonical = fixture.successor.repository();
    let mut metadata = StoreMetadata::new("HS");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    let store = FsStore::init(canonical, &metadata)
        .unwrap()
        .with_deferred_push();
    assert!(store.autocommit("Synthetic managed policy").unwrap());
    let base = command(canonical, &["rev-parse", "HEAD"]);
    command(canonical, &["push", "-q", "origin", "HEAD:main"]);
    let fresh = fixture._root.path().join("fresh");
    command(
        fixture._root.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            fixture.remote.to_str().unwrap(),
            fresh.to_str().unwrap(),
        ],
    );
    command(&fresh, &["config", "user.name", "Synthetic"]);
    command(
        &fresh,
        &["config", "user.email", "synthetic@example.invalid"],
    );
    let diverged = fixture._root.path().join("diverged");
    command(
        fixture._root.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            fixture.remote.to_str().unwrap(),
            diverged.to_str().unwrap(),
        ],
    );
    crate::sync::tests::identity(&diverged);
    let pending = FsStore::open(&diverged).unwrap().with_deferred_push();
    let ordinary_id = Ulid::new();
    ops::create(
        &pending,
        ordinary_id,
        "HS",
        Timestamp::new("2026-01-02T00:00:00Z"),
        ops::NewTicket {
            title: "Ordinary offline preparation".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let stale_path = stale.join(&fixture.ticket_path);
    let stale_bytes = std::fs::read(&stale_path).unwrap();
    let mut legitimate = parse_file(std::str::from_utf8(&stale_bytes).unwrap()).unwrap();
    legitimate.title = "Canonical synthetic completion".into();
    write_fixture(
        canonical,
        &fixture.ticket_path,
        &to_file_string(&legitimate),
    );
    let completed = commit(canonical, "Trusted synthetic completion");
    let request = CompletionRequest {
        branch_base: base,
        completed_ticket: completed.clone(),
        ..fixture.request.clone()
    };
    let authority = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    authority.reserve(&request, || EXPIRY - 1).unwrap();
    let receipt = authority
        .finalize(request.owner, request.operation)
        .unwrap();
    let confirmed = fixture.snapshot();

    assert_eq!(sync_once(stale), SyncReport::Rejected);
    assert_eq!(std::fs::read(&stale_path).unwrap(), stale_bytes);
    assert_eq!(fixture.snapshot(), confirmed);
    assert_eq!(
        sync_once(&fresh),
        SyncReport::Synced {
            pulled: true,
            pushed: false
        }
    );
    assert_eq!(fixture.snapshot(), confirmed);
    let fresh_claims = GitRefCas::new(&fresh, "origin");
    let fresh_authority = CompletionStore::new(&fresh_claims, BRANCH).unwrap();
    assert_eq!(
        fresh_authority.receipt(request.operation).unwrap(),
        Some(receipt.clone())
    );
    assert_eq!(command(&fresh, &["rev-parse", "HEAD"]), completed);
    assert_eq!(
        sync_once(&diverged),
        SyncReport::Synced {
            pulled: true,
            pushed: true
        }
    );
    assert_eq!(
        pending.read_ticket(&request.ticket).unwrap().status,
        Status::Completed
    );
    assert_eq!(
        pending.read_ticket(&ordinary_id).unwrap().status,
        Status::NotStarted
    );
    assert_eq!(
        fresh_authority.receipt(request.operation).unwrap(),
        Some(receipt.clone())
    );
    command(&fresh, &["pull", "-q", "--ff-only"]);
    command(canonical, &["pull", "-q", "--ff-only"]);
    let reviewed_base = command(&fresh, &["rev-parse", "HEAD"]);
    let local = FsStore::open(&fresh).unwrap().with_deferred_push();
    let updated = ops::update(
        &local,
        &request.ticket,
        Timestamp::new("2026-01-02T00:00:00Z"),
        ops::TicketPatch {
            title: Some("Ordinary synthetic edit".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(updated.status, Status::Completed);
    // A custom fetch mapping can rename the tracking ref. Keep a second
    // remote branch at the same old SHA so a misdirected lease could succeed.
    command(
        &fixture.remote,
        &["update-ref", "refs/heads/renamed", &reviewed_base],
    );
    let decoy = fixture._root.path().join("decoy.git");
    command(
        fixture._root.path(),
        &[
            "clone",
            "-q",
            "--mirror",
            fixture.remote.to_str().unwrap(),
            decoy.to_str().unwrap(),
        ],
    );
    let raw = "file:///synthetic-managed-alias";
    command(&fresh, &["remote", "set-url", "origin", raw]);
    command(&fresh, &["remote", "set-url", "--push", "origin", raw]);
    command(
        &fresh,
        &[
            "config",
            &format!("url.{}.insteadOf", fixture.remote.display()),
            raw,
        ],
    );
    command(
        &fresh,
        &[
            "config",
            &format!("url.{}.insteadOf", decoy.display()),
            fixture.remote.to_str().unwrap(),
        ],
    );
    command(
        &fresh,
        &[
            "config",
            &format!("url.{}.pushInsteadOf", decoy.display()),
            raw,
        ],
    );
    command(
        &fresh,
        &[
            "config",
            "remote.origin.fetch",
            "refs/heads/main:refs/remotes/origin/renamed",
        ],
    );
    command(&fresh, &["fetch", "--quiet"]);
    assert_eq!(
        command(&fresh, &["rev-parse", "--symbolic-full-name", "@{u}"]),
        "refs/remotes/origin/renamed"
    );
    let reviewed = crate::sync_managed::prepare_push(&fresh).unwrap().unwrap();
    write_fixture(canonical, "synthetic-setting.txt", "ordinary peer update\n");
    let advanced = commit(canonical, "Ordinary peer update");
    command(canonical, &["push", "-q", "origin", "HEAD:main"]);
    assert!(reviewed.push(&fresh).is_err());
    assert_eq!(command(&fixture.remote, &["rev-parse", BRANCH]), advanced);
    assert_eq!(command(&decoy, &["rev-parse", BRANCH]), reviewed_base);
    assert_eq!(
        command(&fixture.remote, &["rev-parse", "refs/heads/renamed"]),
        reviewed_base
    );
    assert_eq!(
        sync_once(&fresh),
        SyncReport::Synced {
            pulled: true,
            pushed: true
        }
    );
    assert_eq!(
        fresh_authority.receipt(request.operation).unwrap(),
        Some(receipt)
    );
    assert_eq!(
        command(&fixture.remote, &["rev-parse", "refs/heads/renamed"]),
        reviewed_base
    );
    assert_eq!(command(&decoy, &["rev-parse", BRANCH]), reviewed_base);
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
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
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
        let hook_marker = fixture.remote.join("receiving-completion");
        let transition = catch_unwind(AssertUnwindSafe(|| {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                if sender.is_finished() {
                    return false;
                }
                if hook_marker.exists() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "sender is still running at the receive-pack readiness deadline"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            while_receiving();
            true
        }));
        // Release before the scope joins the sender, even when the transition panicked.
        let released = std::fs::write(fixture.remote.join("release-completion"), "");
        let transition_ran = match transition {
            Ok(transition_ran) => transition_ran,
            Err(panic) => resume_unwind(panic),
        };
        released.unwrap();
        let result = sender.join().unwrap();
        assert!(
            transition_ran,
            "sender finished before the held receive-pack transition (hook marker present: {}): {result:?}",
            hook_marker.exists()
        );
        result
    })
}

#[cfg(unix)]
#[test]
#[should_panic(expected = "hook marker present: false): Err(MissingReservation)")]
fn hs2_xet6rw_reports_early_sender_result_without_a_hook_marker() {
    let fixture = Fixture::new();
    let _ = finalize_while_receiving(&fixture, || panic!("the hook never entered"));
}

#[cfg(unix)]
#[test]
fn hs2_xet6rw_releases_receive_pack_when_the_transition_panics() {
    use std::panic::catch_unwind;

    let fixture = Fixture::new();
    let store = fixture.store();
    store.reserve(&fixture.request, || EXPIRY - 1).unwrap();

    let panic = catch_unwind(|| {
        let _ = finalize_while_receiving(&fixture, || panic!("synthetic transition failure"));
    })
    .expect_err("the transition panic must propagate");

    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"synthetic transition failure")
    );
    assert!(fixture.remote.join("release-completion").exists());
    assert!(store.receipt(fixture.request.operation).unwrap().is_some());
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
