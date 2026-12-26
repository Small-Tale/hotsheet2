//! These paired completion fixtures execute POSIX receiver hooks.
#![cfg(unix)]

use std::path::Path;

use hotsheet_model::{Confidence, NoteKind, ProjectTicketRef, StartedPhase, Status, Timestamp};
use serde_json::json;

use super::handover::{configure_code, executable, guarded_code_update, prepare_script};
use super::{
    BRANCH, CompletionError, CompletionStore, Fixture, GitRefCas, GithubCodeOrigin, OWNER_REF,
    OwnerState, PublicationCheck, ReceiptCycle, SerialCompletion, SerialCompletionError,
    SerialExecution, Ulid, command, commit, reservation_ref,
};
use crate::actor::{self, MutationActor};
use crate::checkouts::{Checkout, CheckoutRegistry};
use crate::claim_gate::{HolderKey, TicketGate, attempt_id};
use crate::gitref_cas::{Acquired, COMPLETION_RESERVATION_KEY, RefMarker, marker_commit, millis};
use crate::ops::{self, NoteMetadataInput, TicketPatch};
use crate::orchestration::OfflinePolicy;
use crate::{FsStore, ManagedCompletionMode, STORE_METADATA_FILE, StoreMetadata};

const CODE_OWNER_REF: &str = "refs/hotsheet/integration-owner";
const REPOSITORY_ID: u64 = 4912;
const REPOSITORY: &str = "github.com:4912";
const WORKER: &str = "worker";

fn gate(repository: &Path) -> TicketGate {
    TicketGate {
        configuration: "synthetic-paired".into(),
        cas: GitRefCas::new(repository, "origin"),
        offline: OfflinePolicy::FailClosed,
        holder: HolderKey::Plain,
    }
}

fn registered(
    registry: &Path,
    code: &Path,
    source: &Path,
    id: Ulid,
) -> (Checkout, ProjectTicketRef) {
    let checkout = CheckoutRegistry::new(registry)
        .register(code, None, None, vec![source.to_path_buf()])
        .unwrap();
    let ticket = ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: checkout.sources[0].connection_id.clone(),
        native_id: id.to_string(),
    };
    (checkout, ticket)
}

#[test]
fn hs2_6s70by_paired_resume_keeps_the_acquisition_after_lease_expiry() {
    check_paired_operation(false, false);
}

#[test]
fn hs2_6s70by_paired_abandonment_keeps_the_exact_claim_and_pairing() {
    check_paired_operation(true, false);
}

/// HS2-H1CBM8: a paired owner finalizes an admitted batch member only with its paired
/// Ready observation; the unpaired admitted path is refused before any write.
#[test]
fn hs2_h1cbm8_paired_owner_finalizes_an_admitted_member_with_its_ready_observation() {
    check_paired_operation(false, true);
}

fn check_paired_operation(abandon: bool, admitted: bool) {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let source = fixture.successor.repository();
    let id = fixture.request.ticket;
    let at = Timestamp::new("2026-01-01T00:00:00Z");
    let expires = at.plus_minutes(30);
    let admitted_at = at.plus_minutes(1);
    let retry_at = expires.plus_minutes(1);
    let actor = MutationActor::parse("ai", Some("synthetic-paired-operator".into())).unwrap();
    let mut metadata = StoreMetadata::new("HS");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    let local = FsStore::init(source, &metadata)
        .unwrap()
        .with_deferred_push();
    command(source, &["add", "--", STORE_METADATA_FILE]);
    commit(source, "Synthetic managed store metadata");
    let claimed = ops::claim(&local, &id, &at, expires.clone(), WORKER, None).unwrap();
    let attempt = attempt_id(&claimed, WORKER).unwrap();
    ops::update(
        &local,
        &id,
        at.clone(),
        TicketPatch {
            started_phase: Some(Some(StartedPhase::FinalTesting)),
            ..Default::default()
        },
    )
    .unwrap();
    ops::add_note_with_metadata(
        &local,
        &id,
        Ulid::new(),
        at.clone(),
        NoteKind::Regular,
        NoteMetadataInput {
            kind_explicit: true,
            confidence: Some(Confidence::new(92).unwrap()),
            actor: actor::note_actor(Some(&actor)),
            ..Default::default()
        },
        "Synthetic paired result".into(),
    )
    .unwrap();
    command(source, &["push", "-q", "origin", "HEAD:main"]);
    let branch_base = command(&fixture.remote, &["rev-parse", BRANCH]);
    let ticket_gate = gate(source);
    let claim_ref = GitRefCas::ticket_ref(&id);
    assert!(matches!(
        ticket_gate
            .cas
            .acquire(
                &claim_ref,
                RefMarker::new(WORKER, &attempt.to_string(), millis(&at), millis(&expires)),
                millis(&at),
            )
            .unwrap(),
        Acquired::Won(_)
    ));

    let code_remote = root.join("paired-code.git");
    let issuer = root.join("paired-issuer");
    let unowned = root.join("paired-unowned");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            code_remote.to_str().unwrap(),
        ],
    );
    configure_code(&issuer, &code_remote);
    configure_code(&unowned, &code_remote);
    let reviewed = GithubCodeOrigin::fixture(issuer.clone());
    let owner_op = Ulid::new();
    let prepared = prepare_script(&issuer, owner_op, None);
    let acquisition = reviewed.prepared_acquisition(owner_op).unwrap();
    let store = CompletionStore::new(&ticket_gate.cas, BRANCH).unwrap();
    let prior = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let pending = store
        .prepare_paired_owner(&reviewed, REPOSITORY_ID, &acquisition, Some(&prior))
        .unwrap();
    let sent = guarded_code_update(&issuer, &acquisition);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let ready = store
        .recover_paired_owner(&pending, owner_op, &reviewed, REPOSITORY_ID)
        .unwrap()
        .activate()
        .unwrap();
    let pairing = store.read_owner(&ready).unwrap().paired.unwrap();

    let (checkout, qualified) = registered(&root.join("issuer.json"), &issuer, source, id);
    let serial = SerialCompletion::bind(&checkout, &qualified, &ticket_gate, BRANCH).unwrap();
    let operation = Ulid::new();
    let head = marker_commit(&code_remote, &json!({"synthetic": "reviewed code"}), &[]).unwrap();
    let intent = store
        .marker(
            &json!({
                "version": 1, "operation": operation, "ticket": qualified.qualified(),
                "storeInstance": metadata.instance_id, "ticketBranch": BRANCH,
                "codeRepository": REPOSITORY, "codeHead": head, "source": [&head]
            }),
            &[],
        )
        .unwrap();
    command(
        source,
        &[
            "push",
            "-q",
            "origin",
            &format!("{intent}:refs/hotsheet/completion-intents/{operation}"),
        ],
    );
    // The acquisition uses the tracked guard above. Seed its exact synthetic
    // main publication in the receiver, as the existing handover witnesses do.
    let marker = marker_commit(
        &code_remote,
        &json!({
            "version": 1, "owner": prepared["owner"],
            "generation": "11111111-2222-4333-8444-555555555555",
            "publication": { "target": BRANCH, "head": head, "acquisition": acquisition.oid(),
                "completionIntent": { "intent": intent, "operation": operation,
                    "ticket": qualified.qualified(), "source": [&head] } }
        }),
        &[acquisition.oid()],
    )
    .unwrap();
    command(&code_remote, &["update-ref", BRANCH, &head]);
    command(
        &code_remote,
        &["update-ref", CODE_OWNER_REF, &marker, acquisition.oid()],
    );
    let execution = SerialExecution {
        owner: acquisition.epoch(),
        operation,
        code_repository: REPOSITORY,
        code_marker: &marker,
        run_id: 74,
        run_attempt: 2,
        worker: WORKER,
        claim_attempt: attempt,
        actor: &actor,
    };
    let check = PublicationCheck {
        operation,
        code_marker: &marker,
        repository_id: REPOSITORY_ID,
        run_id: execution.run_id,
        run_attempt: execution.run_attempt,
    };
    let verify = || {
        serial.verify_publication(&reviewed, &check, |_, _| {
            Ok(serde_json::from_value(json!({
                "id": 74, "run_attempt": 2, "name": "CI", "path": ".github/workflows/ci.yml",
                "event": "push", "status": "completed", "conclusion": "success",
                "head_branch": "main", "head_sha": head,
                "repository": { "id": REPOSITORY_ID, "full_name": "example/widget" },
            }))
            .unwrap())
        })
    };
    if admitted {
        serial
            .admit_handoff(WORKER, attempt, operation, &admitted_at)
            .unwrap();
        ops::release(&local, &id, admitted_at.clone(), WORKER, false).unwrap();
        command(source, &["push", "-q", "origin", "HEAD:main"]);
        let released = fixture.snapshot();
        assert!(
            serial
                .finalize_admitted_verified(&execution, verify, || retry_at.clone())
                .is_err()
        );
        assert_eq!(fixture.snapshot(), released);
        let finished = serial
            .finalize_admitted_paired_verified(&reviewed, &execution, verify, || retry_at.clone())
            .unwrap();
        assert!(matches!(finished.cycle, ReceiptCycle::Current(_)));
        assert!(ticket_gate.cas.read(&claim_ref).unwrap().is_none());
        let current = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
        let owner = store.read_owner(&current).unwrap();
        assert_eq!(owner.state, OwnerState::Ready);
        assert_eq!(owner.identity, acquisition.epoch());
        assert_eq!(owner.paired.as_ref(), Some(&pairing));
        let never = || panic!("a recorded receipt must not read CI");
        assert_eq!(
            serial
                .finalize_admitted_paired_verified(&reviewed, &execution, never, || retry_at
                    .clone())
                .unwrap(),
            finished
        );
        return;
    }
    let never_read_ci = || panic!("an unowned or admitted operation must not read CI");
    let (foreign_checkout, foreign_ticket) =
        registered(&root.join("unowned.json"), &unowned, source, id);
    let foreign =
        SerialCompletion::bind(&foreign_checkout, &foreign_ticket, &ticket_gate, BRANCH).unwrap();
    let before = fixture.snapshot();
    assert!(
        foreign
            .finalize_paired_verified(
                &GithubCodeOrigin::fixture(unowned.clone()),
                &execution,
                never_read_ci,
                || admitted_at.clone(),
            )
            .is_err()
    );
    assert!(matches!(
        serial.finalize_paired_verified(&reviewed, &execution, verify, || expires.clone()),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    assert_eq!(fixture.snapshot(), before);

    let hook = fixture.remote.join("hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\nwhile read -r old new ref; do\n  [ \"$ref\" != refs/heads/main ] || exit 1\ndone\n").unwrap();
    executable(&hook);
    assert!(matches!(
        serial.finalize_paired_verified(&reviewed, &execution, verify, || admitted_at.clone()),
        Err(SerialCompletionError::Completion(
            CompletionError::RemoteUnconfirmed
        ))
    ));
    let (_, reservation) = store
        .reservation(&reservation_ref(operation))
        .unwrap()
        .unwrap();
    let reserved = store.read_owner(&reservation.owner_marker).unwrap();
    assert_eq!(reserved.paired.as_ref(), Some(&pairing));
    assert_eq!(reserved.state, OwnerState::Reserved(operation));
    assert_eq!(reserved.identity, acquisition.epoch());
    assert_eq!(store.refs(&[BRANCH]).unwrap()[BRANCH], branch_base);
    let admitted = ticket_gate.cas.read(&claim_ref).unwrap().unwrap();
    assert!(!admitted.1.is_live(millis(&retry_at)));
    let reserved_refs = fixture.snapshot();
    command(&unowned, &["fetch", "--quiet", "origin", CODE_OWNER_REF]);
    let successor_op = Ulid::new();
    prepare_script(&unowned, successor_op, Some(&marker));
    let successor_code = GithubCodeOrigin::fixture(unowned);
    let successor = successor_code.prepared_acquisition(successor_op).unwrap();
    let successor_store = fixture.store();
    assert!(matches!(
        successor_store.prepare_paired_owner(
            &successor_code,
            REPOSITORY_ID,
            &successor,
            Some(&reservation.owner_marker),
        ),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerBusy
        ))
    ));
    assert_eq!(fixture.snapshot(), reserved_refs);
    for refusal in [
        store
            .reserve(&reservation.request, || millis(&retry_at))
            .map(|_| ()),
        store.finalize(execution.owner, operation).map(|_| ()),
        store.abandon(execution.owner, operation),
    ] {
        assert!(matches!(refusal, Err(CompletionError::OwnerChanged)));
    }
    let different_claim = SerialExecution {
        claim_attempt: Ulid::new(),
        ..execution
    };
    assert!(matches!(
        serial.finalize_paired_verified(&reviewed, &different_claim, never_read_ci, || retry_at
            .clone()),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    let transferred_operation = Ulid::new();
    prepare_script(&issuer, transferred_operation, Some(&marker));
    let transferred = reviewed
        .prepared_acquisition(transferred_operation)
        .unwrap();
    let sent = guarded_code_update(&issuer, &transferred);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert_ne!(transferred.epoch(), execution.owner);
    assert!(matches!(
        serial.finalize_paired_verified(&reviewed, &execution, never_read_ci, || retry_at.clone()),
        Err(SerialCompletionError::Evidence)
    ));
    // Restore the exact disposable receiver to test the original acquisition.
    command(
        &code_remote,
        &["update-ref", CODE_OWNER_REF, &marker, transferred.oid()],
    );
    let replacement = marker_commit(
        &fixture.remote,
        &RefMarker::new(
            "other",
            &Ulid::new().to_string(),
            millis(&retry_at),
            millis(&retry_at.plus_minutes(5)),
        ),
        &[&admitted.0],
    )
    .unwrap();
    command(
        &fixture.remote,
        &["update-ref", &claim_ref, &replacement, &admitted.0],
    );
    assert!(matches!(
        serial.finalize_paired_verified(&reviewed, &execution, never_read_ci, || retry_at.clone()),
        Err(SerialCompletionError::Completion(
            CompletionError::ClaimChanged
        ))
    ));
    command(
        &fixture.remote,
        &["update-ref", &claim_ref, &admitted.0, &replacement],
    );
    assert_eq!(fixture.snapshot(), reserved_refs);

    if abandon {
        serial.abandon_paired(&reviewed, &execution).unwrap();
        let recovered = ticket_gate.cas.read(&claim_ref).unwrap().unwrap();
        assert_eq!(recovered.1.claim_id, attempt.to_string());
        assert!(
            !recovered
                .1
                .metadata
                .contains_key(COMPLETION_RESERVATION_KEY)
        );
        assert_eq!(store.refs(&[BRANCH]).unwrap()[BRANCH], branch_base);
        assert!(store.receipt(operation).unwrap().is_none());
    } else {
        std::fs::remove_file(hook).unwrap();
        let second = root.join("paired-ticket-recovery");
        command(
            root,
            &[
                "clone",
                "-q",
                "--no-local",
                fixture.remote.to_str().unwrap(),
                second.to_str().unwrap(),
            ],
        );
        let second_gate = gate(&second);
        let (second_checkout, second_ticket) =
            registered(&root.join("second.json"), &issuer, &second, id);
        let second_serial =
            SerialCompletion::bind(&second_checkout, &second_ticket, &second_gate, BRANCH).unwrap();
        // Leave the caller's first reply unused. A second clone can recover the
        // exact receipt even after the canonical ticket subsequently changes cycle.
        second_serial
            .finalize_paired_verified(&reviewed, &execution, never_read_ci, || retry_at.clone())
            .unwrap();
        let confirmed = fixture.snapshot();
        let result = serial.recover_verified(&execution).unwrap().unwrap();
        assert!(matches!(result.cycle, ReceiptCycle::Current(_)));
        assert_eq!(fixture.snapshot(), confirmed);
        assert!(ticket_gate.cas.read(&claim_ref).unwrap().is_none());
        command(&second, &["pull", "-q", "--ff-only"]);
        let next = FsStore::open(&second).unwrap().with_deferred_push();
        ops::update(
            &next,
            &id,
            retry_at.plus_minutes(1),
            TicketPatch {
                status: Some(Status::NotStarted),
                ..Default::default()
            },
        )
        .unwrap();
        command(&second, &["push", "-q", "origin", "HEAD:main"]);
        let result = serial.recover_verified(&execution).unwrap().unwrap();
        assert!(matches!(result.cycle, ReceiptCycle::Historical(_)));
    }

    let current = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let owner = store.read_owner(&current).unwrap();
    assert_ne!(current, reservation.owner_marker);
    assert_eq!(owner.state, OwnerState::Ready);
    assert_eq!(owner.identity, acquisition.epoch());
    assert_eq!(owner.paired.as_ref(), Some(&pairing));
    assert!(matches!(
        store.finish_paired_handover(
            &reviewed,
            REPOSITORY_ID,
            owner_op,
            &reservation.owner_marker,
        ),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    assert_eq!(
        store
            .inspect_paired_ready_owner(&reviewed)
            .unwrap()
            .acquisition(),
        acquisition.oid()
    );
}
