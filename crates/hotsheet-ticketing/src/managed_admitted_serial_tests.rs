//! HS2-H1CBM8: the serial adapter admits a batch member's completion while its exact
//! claim is live, the worker releases, and the integrator later finalizes the admitted
//! member after the lease expired, through the same verified publication and one receipt.
//! Real Git: a bare ticket remote, a bare code remote and independent clones. Synthetic data.

use std::path::{Path, PathBuf};

use hotsheet_model::{Confidence, NoteKind, ProjectTicketRef};
use serde_json::json;

use super::*;
use crate::actor::{self, MutationActor};
use crate::checkouts::{Checkout, CheckoutRegistry};
use crate::claim_gate::{HolderKey, TicketGate, attempt_id};
use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, marker_commit, millis};
use crate::ops::{self, NewTicket, NoteMetadataInput, TicketPatch};
use crate::orchestration::OfflinePolicy;
use crate::{FsStore, ManagedCompletionMode, STORE_METADATA_FILE, StoreMetadata};

const WORKER: &str = "worker";
const REPOSITORY: &str = "github.com:4912";

fn gate(repository: PathBuf) -> TicketGate {
    TicketGate {
        configuration: "synthetic-admitted".into(),
        cas: GitRefCas::new(repository, "origin"),
        offline: OfflinePolicy::FailClosed,
        holder: HolderKey::Plain,
    }
}

struct Member {
    root: tempfile::TempDir,
    bare: PathBuf,
    owner: PathBuf,
    code: PathBuf,
    store: FsStore,
    id: Ulid,
    attempt: Ulid,
    at: Timestamp,
    expires: Timestamp,
    instance: String,
    actor: MutationActor,
}

impl Member {
    /// A managed store with one Started, final-testing, scored ticket claimed live by
    /// `WORKER` on both the canonical ticket and the shared Git-ref gate.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let bare = root.path().join("tickets.git");
        let owner = root.path().join("owner");
        let code = root.path().join("code");
        let code_remote = root.path().join("code.git");
        for (args, at) in [
            (vec!["init", "-q", "--bare", "-b", "main"], &bare),
            (vec!["init", "-q", "-b", "main"], &owner),
            (vec!["init", "-q"], &code),
            (vec!["init", "-q", "--bare", "-b", "main"], &code_remote),
        ] {
            let mut args = args;
            let target = at.to_str().unwrap().to_owned();
            args.push(&target);
            command(root.path(), &args);
        }
        command(&owner, &["remote", "add", "origin", bare.to_str().unwrap()]);
        command(
            &code,
            &["remote", "add", "origin", code_remote.to_str().unwrap()],
        );
        command(&code, &["config", "hotsheet.managedPublication", "true"]);
        let mut metadata = StoreMetadata::new("HS");
        metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
        let store = FsStore::init(&owner, &metadata)
            .unwrap()
            .with_deferred_push();
        command(&owner, &["add", "--", STORE_METADATA_FILE]);
        commit(&owner, "managed policy");
        let at = Timestamp::new("2026-01-01T00:00:00Z");
        let expires = at.plus_minutes(30);
        let id = Ulid::new();
        ops::create(
            &store,
            id,
            "HS",
            at.clone(),
            NewTicket {
                title: "Synthetic batch member".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let claimed = ops::claim(&store, &id, &at, expires.clone(), WORKER, None).unwrap();
        let attempt = attempt_id(&claimed, WORKER).unwrap();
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
        let actor = MutationActor::parse("ai", Some("synthetic-integrator".into())).unwrap();
        ops::add_note_with_metadata(
            &store,
            &id,
            Ulid::new(),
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
        let shared = gate(owner.clone());
        assert!(matches!(
            shared
                .cas
                .acquire(
                    &GitRefCas::ticket_ref(&id),
                    RefMarker::new(WORKER, &attempt.to_string(), millis(&at), millis(&expires)),
                    millis(&at),
                )
                .unwrap(),
            Acquired::Won(_)
        ));
        command(&owner, &["push", "-q", "-u", "origin", "main"]);
        Self {
            root,
            bare,
            owner,
            code,
            store,
            id,
            attempt,
            at,
            expires,
            instance: metadata.instance_id.unwrap(),
            actor,
        }
    }

    fn checkout(&self, file: &str, store: &Path) -> (Checkout, ProjectTicketRef) {
        let checkout = CheckoutRegistry::new(self.root.path().join(file))
            .register(&self.code, None, None, vec![store.to_path_buf()])
            .unwrap();
        let ticket = ProjectTicketRef {
            project_id: checkout.id.clone(),
            connection_id: checkout.sources[0].connection_id.clone(),
            native_id: self.id.to_string(),
        };
        (checkout, ticket)
    }

    /// The worker's release after the admission: the canonical ticket loses the holder
    /// and the keyed Git-ref claim stays, as the claim release keeps it.
    fn release(&self) {
        ops::release(
            &self.store,
            &self.id,
            self.at.plus_minutes(2),
            WORKER,
            false,
        )
        .unwrap();
        command(&self.owner, &["push", "-q", "origin", "main"]);
    }

    /// The batch's code publication on the managed code remote, bound to `operation`.
    fn publish(
        &self,
        completion: &CompletionStore<'_>,
        ticket: &ProjectTicketRef,
        operation: Ulid,
    ) -> (String, String) {
        write_fixture(&self.code, "seed", "Synthetic batch code\n");
        let head = commit(&self.code, "batch code");
        let intent = completion
            .marker(
                &json!({
                    "version": 1, "operation": operation, "ticket": ticket.qualified(),
                    "storeInstance": self.instance, "ticketBranch": BRANCH,
                    "codeRepository": REPOSITORY, "codeHead": head, "source": [&head]
                }),
                &[],
            )
            .unwrap();
        command(
            &self.owner,
            &[
                "push",
                "-q",
                "origin",
                &format!("{intent}:refs/hotsheet/completion-intents/{operation}"),
            ],
        );
        let marker = marker_commit(
            &self.code,
            &json!({
                "version": 1,
                "owner": "11111111-2222-4333-8444-555555555555",
                "generation": "66666666-7777-4888-8999-000000000000",
                "publication": { "target": BRANCH, "head": head,
                    "completionIntent": { "intent": intent, "operation": operation,
                        "ticket": ticket.qualified(), "source": [&head] } }
            }),
            &[],
        )
        .unwrap();
        command(
            &self.code,
            &[
                "push",
                "-q",
                "--atomic",
                "origin",
                &format!("{head}:{BRANCH}"),
                &format!("{marker}:refs/hotsheet/integration-owner"),
            ],
        );
        (head, marker)
    }
}

fn provider_run(head: &str) -> GithubRun {
    serde_json::from_value(json!({
        "id": 747, "run_attempt": 1, "name": "CI", "path": ".github/workflows/ci.yml",
        "event": "push", "status": "completed", "conclusion": "success",
        "head_branch": "main", "head_sha": head,
        "repository": { "id": 4912, "full_name": "example/widget" },
    }))
    .unwrap()
}

#[test]
fn hs2_h1cbm8_serial_adapter_admits_at_handoff_and_finalizes_after_release_and_expiry() {
    let member = Member::new();
    let worker_gate = gate(member.owner.clone());
    let (checkout, ticket) = member.checkout("worker.json", &member.owner);
    let serial = SerialCompletion::bind(&checkout, &ticket, &worker_gate, BRANCH).unwrap();
    let live = member.at.plus_minutes(1);
    let claim_ref = GitRefCas::ticket_ref(&member.id);

    // Another worker or attempt cannot admit; nothing changes.
    let operation = Ulid::new();
    assert!(matches!(
        serial.admit_handoff("someone-else", member.attempt, operation, &live),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    assert!(matches!(
        serial.admit_handoff(WORKER, Ulid::new(), operation, &live),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    // After the lease the worker can no longer admit.
    assert!(matches!(
        serial.admit_handoff(WORKER, member.attempt, operation, &member.expires),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    assert_eq!(
        serial
            .admitted_handoff(WORKER, member.attempt, operation)
            .unwrap(),
        None
    );

    // An abandoned admission frees the claim key; the worker admits again while live.
    let withdrawn = Ulid::new();
    serial
        .admit_handoff(WORKER, member.attempt, withdrawn, &live)
        .unwrap();
    serial.abandon_admitted(withdrawn).unwrap();
    let (_, unkeyed) = worker_gate.cas.read(&claim_ref).unwrap().unwrap();
    assert!(!unkeyed.metadata.contains_key(COMPLETION_RESERVATION_KEY));

    let admission = serial
        .admit_handoff(WORKER, member.attempt, operation, &live)
        .unwrap();
    assert_eq!(admission.request.ticket, member.id);
    // The worker's replay, even after its release, returns the same admission.
    member.release();
    assert_eq!(
        serial
            .admit_handoff(WORKER, member.attempt, operation, &member.expires)
            .unwrap(),
        admission
    );
    assert_eq!(
        serial
            .admitted_handoff(WORKER, member.attempt, operation)
            .unwrap(),
        Some(admission.clone())
    );
    assert!(matches!(
        serial.admitted_handoff(WORKER, Ulid::new(), operation),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));

    // The batch publishes and goes green; the integrator finalizes on another clone.
    let completion = CompletionStore::new(&worker_gate.cas, BRANCH).unwrap();
    let authority = Ulid::new();
    let pending = completion.prepare_owner(authority, None).unwrap();
    completion.activate_owner(authority, &pending).unwrap();
    let (head, marker) = member.publish(&completion, &ticket, operation);
    let integrator_clone = member.root.path().join("integrator");
    command(
        member.root.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            member.bare.to_str().unwrap(),
            "integrator",
        ],
    );
    let integrator_gate = gate(integrator_clone.clone());
    let (integrator_checkout, integrator_ticket) =
        member.checkout("integrator.json", &integrator_clone);
    let integrator = SerialCompletion::bind(
        &integrator_checkout,
        &integrator_ticket,
        &integrator_gate,
        BRANCH,
    )
    .unwrap();
    let reviewed = GithubCodeOrigin::fixture(member.code.clone());
    let check = PublicationCheck {
        operation,
        code_marker: &marker,
        repository_id: 4912,
        run_id: 747,
        run_attempt: 1,
    };
    let verify =
        || integrator.verify_publication(&reviewed, &check, |_, _| Ok(provider_run(&head)));
    let execution = SerialExecution {
        owner: authority,
        operation,
        code_repository: REPOSITORY,
        code_marker: &marker,
        run_id: 747,
        run_attempt: 1,
        worker: WORKER,
        claim_attempt: member.attempt,
        actor: &member.actor,
    };
    let finish_at = member.expires.plus_minutes(5);
    let (_, keyed) = integrator_gate.cas.read(&claim_ref).unwrap().unwrap();
    assert!(!keyed.is_live(millis(&finish_at)));

    // The serial (live-claim) path cannot take an admitted operation.
    assert!(
        integrator
            .finalize_verified(&execution, verify, || finish_at.clone())
            .is_err()
    );
    assert_eq!(
        completion.reservation(&reservation_ref(operation)).unwrap(),
        None
    );
    // A different worker attempt is refused before CI is read.
    let other_attempt = SerialExecution {
        claim_attempt: Ulid::new(),
        ..execution
    };
    assert!(matches!(
        integrator.finalize_admitted_verified(
            &other_attempt,
            || panic!("a foreign attempt must not read CI"),
            || finish_at.clone()
        ),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));

    let finalized = integrator
        .finalize_admitted_verified(&execution, verify, || finish_at.clone())
        .unwrap();
    let ReceiptCycle::Current(receipt) = &finalized.cycle else {
        panic!("expected the current canonical cycle");
    };
    assert_eq!(finalized.publication.code_head, head);
    assert_eq!(
        command(&member.bare, &["rev-parse", BRANCH]),
        receipt.request.completed_ticket
    );
    assert_eq!(integrator_gate.cas.read(&claim_ref).unwrap(), None);
    // The reservation names the admission as its fourth parent.
    let reservation_oid = command(&member.bare, &["rev-parse", &reservation_ref(operation)]);
    let parents = command(
        &member.bare,
        &["show", "-s", "--format=%P", &reservation_oid],
    );
    let admission_oid = command(
        &member.bare,
        &[
            "rev-parse",
            &format!("refs/hotsheet/completion-admissions/{operation}"),
        ],
    );
    assert_eq!(
        parents.split_whitespace().nth(3),
        Some(admission_oid.as_str())
    );

    // Exactly once: a replay from the integrator or a fresh clone returns the receipt
    // without reading CI, and the admission can no longer be abandoned.
    let never = || panic!("a recorded receipt must not read CI");
    assert_eq!(
        integrator
            .finalize_admitted_verified(&execution, never, || finish_at.clone())
            .unwrap(),
        finalized
    );
    let fresh = member.root.path().join("fresh");
    command(
        member.root.path(),
        &[
            "clone",
            "-q",
            "--no-local",
            member.bare.to_str().unwrap(),
            "fresh",
        ],
    );
    let fresh_gate = gate(fresh.clone());
    let (fresh_checkout, fresh_ticket) = member.checkout("fresh.json", &fresh);
    let recovered = SerialCompletion::bind(&fresh_checkout, &fresh_ticket, &fresh_gate, BRANCH)
        .unwrap()
        .recover_verified(&execution)
        .unwrap();
    assert_eq!(recovered, Some(finalized));
    assert!(matches!(
        integrator.abandon_admitted(operation),
        Err(SerialCompletionError::Completion(
            CompletionError::OperationConflict
        ))
    ));
}
