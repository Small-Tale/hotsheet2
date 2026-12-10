//! These Git handover fixtures execute POSIX shell hooks.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;

use super::{BRANCH, Fixture, command, write_fixture};
use crate::managed_completion::publication::READY_HISTORY_LIMIT;
use crate::managed_completion::{
    CodeOwnerAcquisition, CompletionError, CompletionStore, GithubCodeOrigin, OWNER_REF,
    OwnerState, SerialCompletionError,
};
use hotsheet_model::Ulid;
use serde_json::{Value, json};

const CODE_OWNER_REF: &str = "refs/hotsheet/integration-owner";

pub(super) fn executable(path: &Path) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

pub(super) fn configure_code(repo: &Path, origin: &Path) {
    command(
        repo.parent().unwrap(),
        &["init", "-q", "-b", "main", repo.to_str().unwrap()],
    );
    command(repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
    command(repo, &["config", "hotsheet.managedPublication", "true"]);
    for (name, source) in [
        (
            ".githooks/pre-push",
            include_str!("../../../.githooks/pre-push"),
        ),
        (
            "scripts/main-integration-window.mjs",
            include_str!("../../../scripts/main-integration-window.mjs"),
        ),
        (
            "scripts/main-integration-options.mjs",
            include_str!("../../../scripts/main-integration-options.mjs"),
        ),
        (
            "scripts/integration-record.mjs",
            include_str!("../../../scripts/integration-record.mjs"),
        ),
        (
            "scripts/ci-gate.mjs",
            include_str!("../../../scripts/ci-gate.mjs"),
        ),
        (
            "clients/web/scripts/repository-env.mjs",
            include_str!("../../../clients/web/scripts/repository-env.mjs"),
        ),
        (
            "prepare-fixture.mjs",
            r#"import { prepareCompletionEpochCandidate } from './scripts/main-integration-window.mjs';
const [operation, previous] = process.argv.slice(2);
console.log(JSON.stringify(prepareCompletionEpochCandidate(process.cwd(), operation, previous || null)));"#,
        ),
        (
            "bin/zsh",
            "#!/bin/sh\nif [ -x /bin/zsh ]; then exec /bin/zsh \"$@\"; fi\nexec /bin/sh \"$@\"\n",
        ),
    ] {
        write_fixture(repo, name, source);
    }
    executable(&repo.join(".githooks/pre-push"));
    executable(&repo.join("bin/zsh"));
    command(repo, &["config", "core.hooksPath", ".githooks"]);
}

pub(super) fn use_portable_pre_push(repo: &Path) {
    // Keep the tracked hook and make the fixture's zsh shim available to
    // native Git pushes, which use the ambient PATH to start the hook.
    let hooks = repo.join(".githooks");
    std::fs::rename(hooks.join("pre-push"), hooks.join("original-pre-push")).unwrap();
    write_fixture(
        repo,
        ".githooks/pre-push",
        "#!/bin/sh\nPATH=\"$PWD/bin:$PATH\" exec bash .githooks/original-pre-push \"$@\"\n",
    );
    executable(&hooks.join("pre-push"));
}

pub(super) fn prepare_script(repo: &Path, operation: Ulid, previous: Option<&str>) -> Value {
    let response = crate::git::launch("node")
        .current_dir(repo)
        .args([
            "prepare-fixture.mjs",
            &operation.to_string(),
            previous.unwrap_or_default(),
        ])
        .output()
        .unwrap();
    assert!(
        response.status.success(),
        "{}",
        String::from_utf8_lossy(&response.stderr)
    );
    serde_json::from_slice(&response.stdout).unwrap()
}

pub(super) fn guarded_code_update(repo: &Path, acquired: &CodeOwnerAcquisition) -> Output {
    let zero = "0".repeat(40);
    let previous = acquired.predecessor().unwrap_or_default();
    let from = acquired.predecessor().unwrap_or(&zero);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(repo.join("bin")).chain(std::env::split_paths(&inherited)),
    )
    .unwrap();
    crate::git::command_in(repo)
        .args([
            "push",
            "--atomic",
            "--no-follow-tags",
            &format!("--force-with-lease={CODE_OWNER_REF}:{previous}"),
            "origin",
            &format!("{}:{CODE_OWNER_REF}", acquired.oid()),
        ])
        .env("PATH", path)
        .env_remove("HOTSHEET_MAIN_WINDOW_TOKEN")
        .env(
            "HOTSHEET_PUBLICATION_CLAIM",
            format!("{from}:{}", acquired.oid()),
        )
        .output()
        .unwrap()
}

#[test]
fn hs2_556abr_managed_ticket_authority_refuses_common_history_overrides() {
    use crate::gitref_cas::GitRefCas;

    let fixture = Fixture::new();
    let linked = fixture._root.path().join("linked-ticket-history");
    command(
        fixture.owner.repository(),
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            linked.to_str().unwrap(),
            "HEAD",
        ],
    );
    let claims = GitRefCas::new(linked.clone(), "origin");
    let store = CompletionStore::new(&claims, BRANCH).unwrap();
    let (owner, _) = store.owner(fixture.request.owner).unwrap();
    let common = crate::git::managed_history_directory(fixture.owner.repository()).unwrap();
    assert_eq!(
        crate::git::managed_history_directory(&linked),
        Some(common.clone())
    );
    let before = fixture.snapshot();

    for metadata in ["info/grafts", "shallow"] {
        // A harmless empty file exercises the policy without modifying commit relationships.
        let path = common.join(metadata);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        assert!(matches!(
            CompletionStore::new(&claims, BRANCH),
            Err(CompletionError::IncompleteHistory)
        ));
        assert!(matches!(
            store.prepare_owner(Ulid::new(), Some(&owner)),
            Err(CompletionError::IncompleteHistory)
        ));
        assert_eq!(fixture.snapshot(), before);
        std::fs::remove_file(path).unwrap();
    }
    assert!(CompletionStore::new(&claims, BRANCH).is_ok());
}

#[test]
fn hs2_556abr_native_code_owner_refuses_unsupported_history() {
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("code.git");
    let checkout = root.path().join("code");
    command(
        root.path(),
        &["init", "--quiet", "--bare", remote.to_str().unwrap()],
    );
    configure_code(&checkout, &remote);
    let operation = Ulid::new();
    prepare_script(&checkout, operation, None);
    let code = GithubCodeOrigin::fixture(checkout.clone());
    assert!(code.prepared_acquisition(operation).is_ok());

    let common = crate::git::managed_history_directory(&checkout).unwrap();
    let grafts = common.join("info/grafts");
    std::fs::create_dir_all(grafts.parent().unwrap()).unwrap();
    std::fs::write(grafts, "").unwrap();
    assert!(matches!(
        code.prepared_acquisition(operation),
        Err(SerialCompletionError::Completion(
            CompletionError::IncompleteHistory
        ))
    ));
    assert!(command(&remote, &["for-each-ref", "--format=%(refname)"]).is_empty());
}

#[test]
fn hs2_p0g8xn_guarded_code_retry_preserves_pending_until_native_confirmation() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let remote = root.join("code.git");
    let first = root.join("first-code");
    let second = root.join("second-code");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remote.to_str().unwrap(),
        ],
    );
    configure_code(&first, &remote);
    configure_code(&second, &remote);
    let first_op = Ulid::new();
    let first_json = prepare_script(&first, first_op, None);
    let first_read = GithubCodeOrigin::fixture(first.clone());
    let initial = first_read.prepared_acquisition(first_op).unwrap();
    assert_eq!(first_json["acquisition"], initial.oid());
    assert_eq!(first_json["epoch"], initial.epoch().to_string());

    let store = fixture.store();
    let prior = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let initial_pending = store.prepare_owner(initial.epoch(), Some(&prior)).unwrap();
    assert!(first_read.confirm_acquisition(&initial).is_err());
    let sent = guarded_code_update(&first, &initial);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    first_read.confirm_acquisition(&initial).unwrap();
    let ready = store
        .activate_owner(initial.epoch(), &initial_pending)
        .unwrap();

    command(
        &second,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "origin",
            CODE_OWNER_REF,
        ],
    );
    let transfer = Ulid::new();
    let successor_json = prepare_script(&second, transfer, Some(initial.oid()));
    let second_read = GithubCodeOrigin::fixture(second.clone());
    let successor = second_read.prepared_acquisition(transfer).unwrap();
    assert_eq!(successor_json["acquisition"], successor.oid());
    assert_eq!(successor_json["epoch"], successor.epoch().to_string());
    assert_ne!(successor.epoch(), initial.epoch());
    let incoming = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let pending = incoming
        .prepare_owner(successor.epoch(), Some(&ready))
        .unwrap();
    let paused = fixture.snapshot();
    let mut stale = fixture.request.clone();
    stale.owner = initial.epoch();
    assert!(matches!(
        store.reserve(&stale, || 10_000),
        Err(CompletionError::OwnerChanged)
    ));
    stale.owner = successor.epoch();
    assert!(matches!(
        incoming.reserve(&stale, || 10_000),
        Err(CompletionError::OwnerChanged)
    ));

    let reject = remote.join("hooks/pre-receive");
    std::fs::write(
        &reject,
        "#!/bin/sh\necho synthetic-code-receive-paused >&2\nexit 1\n",
    )
    .unwrap();
    executable(&reject);
    let stopped = guarded_code_update(&second, &successor);
    assert!(!stopped.status.success());
    assert!(String::from_utf8_lossy(&stopped.stderr).contains("synthetic-code-receive-paused"));
    assert_eq!(
        command(&remote, &["rev-parse", CODE_OWNER_REF]),
        initial.oid()
    );
    assert!(second_read.confirm_acquisition(&successor).is_err());
    assert_eq!(fixture.snapshot(), paused);
    assert_eq!(
        incoming.owner(successor.epoch()).unwrap().1.state,
        OwnerState::Pending
    );
    std::fs::remove_file(reject).unwrap();

    assert_eq!(
        prepare_script(&second, transfer, Some(initial.oid())),
        successor_json
    );
    let resumed_read = GithubCodeOrigin::fixture(second.clone());
    let recovered = resumed_read.prepared_acquisition(transfer).unwrap();
    assert_eq!(recovered, successor);
    // Code Git accepts the same OID here. Recover from the recorded ref rather
    // than relying on its command output as the acknowledgement.
    let _acknowledgement = guarded_code_update(&second, &recovered);
    resumed_read.confirm_acquisition(&recovered).unwrap();
    assert_eq!(fixture.snapshot(), paused);
    assert!(first_read.confirm_acquisition(&initial).is_err());
    incoming
        .activate_owner(recovered.epoch(), &pending)
        .unwrap();
    assert_eq!(
        incoming.owner(recovered.epoch()).unwrap().1.state,
        OwnerState::Ready
    );
    fixture.assert_pending(&fixture.request.claim);
    assert!(
        command(
            &remote,
            &["for-each-ref", "--format=%(refname)", "refs/heads/"]
        )
        .is_empty()
    );
}

#[test]
fn hs2_p0g8xn_paired_successor_fences_ready_before_guarded_code_transfer() {
    use crate::checkouts::CheckoutRegistry;
    use crate::claim_gate::{HolderKey, TicketGate};
    use crate::gitref_cas::GitRefCas;
    use crate::managed_completion::SerialCompletion;
    use crate::orchestration::OfflinePolicy;
    use crate::{FsStore, ManagedCompletionMode, STORE_METADATA_FILE, StoreMetadata};
    use hotsheet_model::ProjectTicketRef;

    let fixture = Fixture::new();
    let root = fixture._root.path();
    let remote = root.join("successor-code.git");
    let previous_code = root.join("previous-code");
    let next_code = root.join("next-code");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remote.to_str().unwrap(),
        ],
    );
    configure_code(&previous_code, &remote);
    configure_code(&next_code, &remote);
    let first = GithubCodeOrigin::fixture(previous_code.clone());
    let next = GithubCodeOrigin::fixture(next_code.clone());
    let before = fixture.store();
    let after = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let ticket_checkout = fixture.successor.repository();
    let mut metadata = StoreMetadata::new("HS");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    FsStore::init(ticket_checkout, &metadata).unwrap();
    command(ticket_checkout, &["add", "--", STORE_METADATA_FILE]);
    let ticket_head = super::commit(ticket_checkout, "Configure synthetic handover");
    command(ticket_checkout, &["push", "--quiet", "origin", "HEAD:main"]);
    let checkout = CheckoutRegistry::new(root.join("successor-registration.json"))
        .register(&next_code, None, None, vec![ticket_checkout.to_owned()])
        .unwrap();
    let ticket = ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: checkout.sources[0].connection_id.clone(),
        native_id: fixture.request.ticket.to_string(),
    };
    let gate = TicketGate {
        configuration: "synthetic-handover".into(),
        cas: GitRefCas::new(ticket_checkout, "origin"),
        offline: OfflinePolicy::FailClosed,
        holder: HolderKey::Plain,
    };
    let serial = SerialCompletion::bind(&checkout, &ticket, &gate, BRANCH).unwrap();
    let repository_id = 4912;
    let initial_op = Ulid::new();
    let initial_prepared = prepare_script(&previous_code, initial_op, None);
    let initial = first.prepared_acquisition(initial_op).unwrap();
    let legacy = before.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let pending = before
        .prepare_paired_owner(&first, repository_id, &initial, Some(&legacy))
        .unwrap();
    let sent = guarded_code_update(&previous_code, &initial);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let ready = before
        .recover_paired_owner(&pending, initial_op, &first, repository_id)
        .unwrap()
        .activate()
        .unwrap();

    // Code main may have advanced since the acquisition. An incoming owner
    // must use the current code marker as predecessor.
    let head =
        crate::gitref_cas::marker_commit(&remote, &json!({"fixture": "code main"}), &[]).unwrap();
    let published = crate::gitref_cas::marker_commit(
        &remote,
        &json!({
            "version": 1, "owner": initial_prepared["owner"],
            "generation": "11111111-2222-4333-8444-555555555555",
            "publication": { "target": BRANCH, "head": head, "acquisition": initial.oid() }
        }),
        &[initial.oid()],
    )
    .unwrap();
    command(&remote, &["update-ref", BRANCH, &head]);
    command(
        &remote,
        &["update-ref", CODE_OWNER_REF, &published, initial.oid()],
    );
    let active = before.inspect_paired_ready_owner(&first).unwrap();
    assert_eq!(active.code_marker(), published);
    command(&next_code, &["fetch", "--quiet", "origin", CODE_OWNER_REF]);
    let stale_op = Ulid::new();
    prepare_script(&next_code, stale_op, Some(initial.oid()));
    let stale = next.prepared_acquisition(stale_op).unwrap();
    let successor_op = Ulid::new();
    prepare_script(&next_code, successor_op, Some(&published));
    let successor = next.prepared_acquisition(successor_op).unwrap();
    let ready_refs = fixture.snapshot();
    assert!(matches!(
        after.prepare_paired_owner(&next, repository_id, &stale, Some(&ready)),
        Err(SerialCompletionError::Evidence)
    ));
    assert!(matches!(
        after.prepare_paired_owner(&next, repository_id + 1, &successor, Some(&ready)),
        Err(SerialCompletionError::Binding)
    ));
    assert!(matches!(
        after.prepare_paired_owner(&next, repository_id, &successor, Some(&pending)),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    assert_eq!(fixture.snapshot(), ready_refs);
    assert_eq!(command(&remote, &["rev-parse", CODE_OWNER_REF]), published);

    let pending_successor = serial
        .prepare_paired_handover(&next, repository_id, successor_op, &ready)
        .unwrap();
    assert_eq!(
        before
            .prepare_paired_owner(&next, repository_id, &successor, Some(&ready))
            .unwrap(),
        pending_successor
    );
    assert!(active.recheck().is_err());
    assert!(after.inspect_paired_ready_owner(&next).is_err());
    assert!(
        after
            .recover_paired_owner(&pending_successor, successor_op, &next, repository_id)
            .is_err()
    );
    assert_eq!(command(&remote, &["rev-parse", CODE_OWNER_REF]), published);

    command(&next_code, &["config", "core.hooksPath", ".missing-hooks"]);
    assert!(matches!(
        serial.finish_paired_handover(&next, repository_id, successor_op, &pending_successor),
        Err(SerialCompletionError::TransferHook)
    ));
    assert_eq!(command(&remote, &["rev-parse", CODE_OWNER_REF]), published);
    command(&next_code, &["config", "core.hooksPath", ".githooks"]);
    use_portable_pre_push(&next_code);
    let refuse_activation = fixture.remote.join("hooks/pre-receive");
    std::fs::write(&refuse_activation, "#!/bin/sh\nexit 1\n").unwrap();
    executable(&refuse_activation);
    assert!(matches!(
        serial.finish_paired_handover(&next, repository_id, successor_op, &pending_successor),
        Err(SerialCompletionError::Completion(
            CompletionError::RemoteUnconfirmed
        ))
    ));
    assert_eq!(
        command(&remote, &["rev-parse", CODE_OWNER_REF]),
        successor.oid()
    );
    assert_eq!(
        after.refs(&[OWNER_REF]).unwrap()[OWNER_REF],
        pending_successor
    );
    std::fs::remove_file(refuse_activation).unwrap();
    command(
        &next_code,
        &[
            "update-ref",
            "-d",
            &format!("refs/hotsheet/local-completion-acquisitions/{successor_op}"),
        ],
    );
    assert!(next.prepared_acquisition(successor_op).is_err());
    let ready_successor = before
        .finish_paired_handover(&next, repository_id, successor_op, &pending_successor)
        .unwrap();
    assert_eq!(
        serial
            .finish_paired_handover(&next, repository_id, successor_op, &pending_successor)
            .unwrap(),
        ready_successor
    );
    assert!(matches!(
        after.finish_paired_handover(&next, repository_id, successor_op, &ready),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    assert!(before.inspect_paired_ready_owner(&first).is_err());
    let authority = after.inspect_paired_ready_owner(&next).unwrap();
    assert_eq!(authority.ticket_marker(), ready_successor);
    assert_eq!(authority.acquisition(), successor.oid());
    assert_eq!(authority.code_head(), Some(head.as_str()));
    let claim_ref = GitRefCas::ticket_ref(&fixture.request.ticket);
    let refs = after.refs(&[BRANCH, &claim_ref]).unwrap();
    assert_eq!(refs[BRANCH], ticket_head);
    assert_eq!(refs[&claim_ref], fixture.request.claim);
    assert!(after.receipt(fixture.request.operation).unwrap().is_none());
}

#[test]
fn hs2_p0g8xn_paired_pending_recovers_from_code_origin_after_the_local_anchor_is_lost() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let remote = root.join("paired-code.git");
    let issuer = root.join("paired-issuer");
    let recovery = root.join("paired-recovery");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remote.to_str().unwrap(),
        ],
    );
    configure_code(&issuer, &remote);
    configure_code(&recovery, &remote);
    let code = GithubCodeOrigin::fixture(issuer.clone());
    let fresh = GithubCodeOrigin::fixture(recovery.clone());
    let operation = Ulid::new();
    let repository_id = 4912;
    prepare_script(&issuer, operation, None);
    let acquisition = code.prepared_acquisition(operation).unwrap();
    let store = fixture.store();
    let prior = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let legacy: Value = store.read_marker(OWNER_REF, &prior).unwrap();
    assert_eq!(legacy["version"], 1);
    assert!(legacy.get("paired").is_none());
    let pending = store
        .prepare_paired_owner(&code, repository_id, &acquisition, Some(&prior))
        .unwrap();
    let ticket_snapshot = fixture.snapshot();
    let incoming = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    assert_eq!(
        incoming
            .prepare_paired_owner(&code, repository_id, &acquisition, Some(&prior))
            .unwrap(),
        pending
    );
    assert!(matches!(
        incoming.prepare_paired_owner(&code, repository_id + 1, &acquisition, Some(&prior)),
        Err(SerialCompletionError::Completion(
            CompletionError::OperationConflict
        ))
    ));
    let stored: Value = incoming.read_marker(OWNER_REF, &pending).unwrap();
    assert_eq!(stored["version"], 2);
    assert_eq!(stored["paired"]["repositoryId"], repository_id);
    assert_eq!(stored["paired"]["slug"], "example/widget");
    assert_eq!(stored["paired"]["codeBranch"], BRANCH);
    assert_eq!(stored["paired"]["operation"], operation.to_string());
    assert_eq!(stored["paired"]["acquisition"], acquisition.oid());
    assert!(matches!(
        incoming.activate_owner(acquisition.epoch(), &pending),
        Err(CompletionError::OwnerChanged)
    ));
    assert!(matches!(
        incoming.prepare_owner(Ulid::new(), Some(&pending)),
        Err(CompletionError::OwnerChanged)
    ));
    // HS2-09V69C: before the code CAS the origin still names the predecessor.
    assert!(matches!(
        incoming.recover_paired_owner(&pending, operation, &fresh, repository_id),
        Err(SerialCompletionError::UnpublishedAcquisition)
    ));

    let sent = guarded_code_update(&issuer, &acquisition);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    std::fs::remove_dir_all(issuer.join(".git")).unwrap();
    assert!(fresh.prepared_acquisition(operation).is_err());
    let superseded = incoming
        .recover_paired_owner(&pending, operation, &fresh, repository_id)
        .unwrap();
    assert_eq!(superseded.epoch(), acquisition.epoch());
    assert_eq!(superseded.acquisition(), acquisition.oid());
    assert!(fresh.prepared_acquisition(operation).is_err());
    assert!(matches!(
        incoming.recover_paired_owner(&pending, operation, &fresh, repository_id + 1),
        Err(SerialCompletionError::Binding)
    ));
    assert!(matches!(
        incoming.recover_paired_owner(&prior, operation, &fresh, repository_id),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    assert!(matches!(
        incoming.recover_paired_owner(&pending, Ulid::new(), &fresh, repository_id),
        Err(SerialCompletionError::Completion(
            CompletionError::OperationConflict
        ))
    ));

    let fork = root.join("fork-code.git");
    let fork_checkout = root.join("fork-recovery");
    command(
        root,
        &[
            "clone",
            "-q",
            "--mirror",
            remote.to_str().unwrap(),
            fork.to_str().unwrap(),
        ],
    );
    assert_eq!(
        command(&fork, &["rev-parse", CODE_OWNER_REF]),
        acquisition.oid()
    );
    configure_code(&fork_checkout, &fork);
    let fork_read = GithubCodeOrigin::fixture_with_slug(fork_checkout, "fork/widget");
    assert!(matches!(
        incoming.recover_paired_owner(&pending, operation, &fork_read, repository_id),
        Err(SerialCompletionError::Binding)
    ));

    let superseding = Ulid::new();
    prepare_script(&recovery, superseding, Some(acquisition.oid()));
    let latest = fresh.prepared_acquisition(superseding).unwrap();
    let sent = guarded_code_update(&recovery, &latest);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert!(matches!(
        incoming.recover_paired_owner(&pending, operation, &fresh, repository_id),
        Err(SerialCompletionError::Evidence)
    ));
    assert!(matches!(
        superseded.activate(),
        Err(SerialCompletionError::Evidence)
    ));
    assert_eq!(fixture.snapshot(), ticket_snapshot);
    assert_eq!(
        incoming.owner(acquisition.epoch()).unwrap().1.state,
        OwnerState::Pending
    );
    fixture.assert_pending(&fixture.request.claim);
}

/// HS2-09V69C: an issuer checkout lost before its guarded code CAS takes the only copy of the
/// acquisition with it. The Pending fence stays terminal (maintainer choice C, until HS2-K4NXF9):
/// a fresh clone reports the untouched predecessor as an unpublished acquisition, any other code
/// owner as conflicting evidence, and neither activates or changes the ticket or its claim.
#[test]
fn hs2_09v69c_a_checkout_lost_before_the_code_cas_keeps_the_pending_fence() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let remote = root.join("paired-code.git");
    let issuer = root.join("paired-issuer");
    let recovery = root.join("paired-recovery");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remote.to_str().unwrap(),
        ],
    );
    configure_code(&issuer, &remote);
    configure_code(&recovery, &remote);
    let code = GithubCodeOrigin::fixture(issuer.clone());
    let fresh = GithubCodeOrigin::fixture(recovery.clone());
    let operation = Ulid::new();
    let repository_id = 4913;
    prepare_script(&issuer, operation, None);
    let acquisition = code.prepared_acquisition(operation).unwrap();
    let store = fixture.store();
    let prior = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let pending = store
        .prepare_paired_owner(&code, repository_id, &acquisition, Some(&prior))
        .unwrap();
    let ticket_snapshot = fixture.snapshot();
    let incoming = CompletionStore::new(&fixture.successor, BRANCH).unwrap();

    // Every issuer object is gone before the code CAS: the code origin still has no owner, the
    // acquisition's own predecessor, and no clone holds the acquisition.
    std::fs::remove_dir_all(issuer.join(".git")).unwrap();
    assert!(fresh.prepared_acquisition(operation).is_err());
    for _ in 0..2 {
        assert!(matches!(
            incoming.recover_paired_owner(&pending, operation, &fresh, repository_id),
            Err(SerialCompletionError::UnpublishedAcquisition)
        ));
    }
    assert!(matches!(
        incoming.activate_owner(acquisition.epoch(), &pending),
        Err(CompletionError::OwnerChanged)
    ));
    assert!(matches!(
        incoming.prepare_owner(Ulid::new(), Some(&pending)),
        Err(CompletionError::OwnerChanged)
    ));

    // Another clone publishes its own acquisition over the same predecessor: that conflicting
    // code owner is evidence against this operation, not an unpublished acquisition.
    let conflicting = Ulid::new();
    prepare_script(&recovery, conflicting, None);
    let other = fresh.prepared_acquisition(conflicting).unwrap();
    assert_ne!(other.oid(), acquisition.oid());
    let sent = guarded_code_update(&recovery, &other);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert_eq!(
        command(&remote, &["rev-parse", CODE_OWNER_REF]),
        other.oid()
    );
    assert!(matches!(
        incoming.recover_paired_owner(&pending, operation, &fresh, repository_id),
        Err(SerialCompletionError::Evidence)
    ));

    // Nothing moved: the ticket, its claim and the Pending owner are exactly as prepared.
    assert_eq!(fixture.snapshot(), ticket_snapshot);
    assert_eq!(
        incoming.owner(acquisition.epoch()).unwrap().1.state,
        OwnerState::Pending
    );
    assert_eq!(incoming.refs(&[OWNER_REF]).unwrap()[OWNER_REF], pending);
    fixture.assert_pending(&fixture.request.claim);
}

#[test]
fn hs2_p0g8xn_paired_activation_consumes_only_the_exact_pending_cas() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let remote = root.join("activation-code.git");
    let issuer = root.join("activation-issuer");
    let recovery = root.join("activation-recovery");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remote.to_str().unwrap(),
        ],
    );
    configure_code(&issuer, &remote);
    configure_code(&recovery, &remote);
    let code = GithubCodeOrigin::fixture(issuer.clone());
    let fresh = GithubCodeOrigin::fixture(recovery);
    let operation = Ulid::new();
    let repository_id = 4912;
    prepare_script(&issuer, operation, None);
    let acquisition = code.prepared_acquisition(operation).unwrap();
    let store = fixture.store();
    let prior = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let pending = store
        .prepare_paired_owner(&code, repository_id, &acquisition, Some(&prior))
        .unwrap();
    let pending_record: Value = store.read_marker(OWNER_REF, &pending).unwrap();
    let sent = guarded_code_update(&issuer, &acquisition);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    std::fs::remove_dir_all(issuer.join(".git")).unwrap();
    let incoming = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let recover = || {
        incoming
            .recover_paired_owner(&pending, operation, &fresh, repository_id)
            .unwrap()
    };
    let proved = recover();
    let stale = recover();
    let wrong_remote = recover();
    let paused = fixture.snapshot();
    command(
        fixture.successor.repository(),
        &["remote", "set-url", "origin", remote.to_str().unwrap()],
    );
    assert!(matches!(
        wrong_remote.activate(),
        Err(SerialCompletionError::Binding)
    ));
    command(
        fixture.successor.repository(),
        &[
            "remote",
            "set-url",
            "origin",
            fixture.remote.to_str().unwrap(),
        ],
    );
    assert_eq!(fixture.snapshot(), paused);

    let ready = proved.activate().unwrap();
    assert_eq!(incoming.refs(&[OWNER_REF]).unwrap()[OWNER_REF], ready);
    assert_eq!(
        command(
            fixture.successor.repository(),
            &["show", "-s", "--format=%P", &ready]
        ),
        pending
    );
    let ready_record: Value = incoming.read_marker(OWNER_REF, &ready).unwrap();
    assert_eq!(ready_record["version"], 2);
    assert_eq!(ready_record["state"], "Ready");
    assert_eq!(ready_record["paired"], pending_record["paired"]);
    assert_ne!(ready_record["generation"], pending_record["generation"]);
    let active = fixture.snapshot();
    assert!(matches!(
        stale.activate(),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    let mut legacy_request = fixture.request.clone();
    legacy_request.owner = acquisition.epoch();
    assert!(matches!(
        incoming.reserve(&legacy_request, || 10_000),
        Err(CompletionError::OwnerChanged)
    ));
    assert!(matches!(
        incoming.prepare_owner(Ulid::new(), Some(&ready)),
        Err(CompletionError::OwnerChanged)
    ));
    assert!(matches!(
        incoming.recover_paired_owner(&ready, operation, &fresh, repository_id),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    assert_eq!(fixture.snapshot(), active);
    assert_eq!(
        command(&remote, &["rev-parse", CODE_OWNER_REF]),
        acquisition.oid()
    );
    fixture.assert_pending(&fixture.request.claim);
}

#[test]
fn hs2_p0g8xn_ready_proof_follows_the_latest_linear_local_owner_acquisition() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let remote = root.join("ready-code.git");
    let issuer = root.join("ready-issuer");
    let unowned = root.join("ready-unowned");
    command(
        root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            remote.to_str().unwrap(),
        ],
    );
    configure_code(&issuer, &remote);
    configure_code(&unowned, &remote);
    let code = GithubCodeOrigin::fixture(issuer.clone());
    let no_identity = GithubCodeOrigin::fixture(unowned);
    let repository_id = 4912;
    let operation = Ulid::new();
    let owner_json = prepare_script(&issuer, operation, None);
    let acquired = code.prepared_acquisition(operation).unwrap();
    let store = fixture.store();
    let prior = store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let pending = store
        .prepare_paired_owner(&code, repository_id, &acquired, Some(&prior))
        .unwrap();
    assert!(matches!(
        store.inspect_paired_ready_owner(&code),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerChanged
        ))
    ));
    let sent = guarded_code_update(&issuer, &acquired);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let ready = store
        .recover_paired_owner(&pending, operation, &code, repository_id)
        .unwrap()
        .activate()
        .unwrap();
    let snapshot = fixture.snapshot();
    let initial_proof = store.inspect_paired_ready_owner(&code).unwrap();
    assert_eq!(initial_proof.epoch(), acquired.epoch());
    assert_eq!(initial_proof.ticket_marker(), ready);
    assert_eq!(initial_proof.acquisition(), acquired.oid());
    assert_eq!(initial_proof.code_repository_id(), repository_id);
    assert_eq!(initial_proof.code_marker(), acquired.oid());
    assert_eq!(initial_proof.code_head(), None);
    assert!(matches!(
        store.inspect_paired_ready_owner(&no_identity),
        Err(SerialCompletionError::Evidence)
    ));

    // Seed valid and malformed histories inside the disposable code receiver.
    // The real tracked guard is exercised by the acquisition updates.
    let head =
        crate::gitref_cas::marker_commit(&remote, &serde_json::json!({"synthetic": "main"}), &[])
            .unwrap();
    let publication = |parents: &[&str], generation: usize, acquisition: Option<&str>| {
        let mut published = serde_json::json!({ "target": BRANCH, "head": head });
        if let Some(acquisition) = acquisition {
            published["acquisition"] = serde_json::json!(acquisition);
        }
        crate::gitref_cas::marker_commit(
            &remote,
            &serde_json::json!({
                "version": 1,
                "owner": owner_json["owner"],
                "generation": format!("11111111-2222-4333-8444-{generation:012x}"),
                "publication": published,
            }),
            parents,
        )
        .unwrap()
    };
    let later = publication(&[acquired.oid()], 1, None);
    crate::distclaim::git_stdin(
        &remote,
        &["update-ref", "--stdin"],
        &format!(
            "create {BRANCH} {head}\nupdate {CODE_OWNER_REF} {later} {}\n",
            acquired.oid()
        ),
    )
    .unwrap_or_else(|error| panic!("synthetic code refs: {error}"));
    assert!(matches!(
        initial_proof.recheck(),
        Err(SerialCompletionError::Evidence)
    ));
    let latest_proof = store.inspect_paired_ready_owner(&code).unwrap();
    assert_eq!(latest_proof.epoch(), acquired.epoch());
    assert_eq!(latest_proof.acquisition(), acquired.oid());
    assert_eq!(latest_proof.code_marker(), later);
    assert_eq!(latest_proof.code_head(), Some(head.as_str()));
    latest_proof.recheck().unwrap();

    let merge = publication(&[&later, acquired.oid()], 2, None);
    command(&remote, &["update-ref", CODE_OWNER_REF, &merge, &later]);
    assert!(matches!(
        store.inspect_paired_ready_owner(&code),
        Err(SerialCompletionError::Evidence)
    ));
    command(&remote, &["update-ref", CODE_OWNER_REF, &later, &merge]);
    let mut deep = later.clone();
    for generation in 3..(3 + READY_HISTORY_LIMIT) {
        deep = publication(&[&deep], generation, None);
    }
    command(&remote, &["update-ref", CODE_OWNER_REF, &deep, &later]);
    assert!(matches!(
        store.inspect_paired_ready_owner(&code),
        Err(SerialCompletionError::ReadyHistoryLimit)
    ));
    command(&remote, &["update-ref", CODE_OWNER_REF, &later, &deep]);

    // HS2-ZGW4XK: carry the exact same acquisition across a longer history.
    let mut carried = later.clone();
    for generation in 200..(202 + READY_HISTORY_LIMIT) {
        carried = publication(&[&carried], generation, Some(acquired.oid()));
    }
    command(&remote, &["update-ref", CODE_OWNER_REF, &carried, &later]);
    let long_proof = store.inspect_paired_ready_owner(&code).unwrap();
    assert_eq!(long_proof.acquisition(), acquired.oid());
    assert_eq!(long_proof.code_marker(), carried);
    long_proof.recheck().unwrap();

    let invalid = publication(&[&carried], 501, Some("not an oid"));
    command(&remote, &["update-ref", CODE_OWNER_REF, &invalid, &carried]);
    assert!(store.inspect_paired_ready_owner(&code).is_err());
    command(&remote, &["update-ref", CODE_OWNER_REF, &carried, &invalid]);

    let next = Ulid::new();
    let reacquired_json = prepare_script(&issuer, next, Some(&carried));
    let reacquired = code.prepared_acquisition(next).unwrap();
    assert_eq!(reacquired_json["owner"], owner_json["owner"]);
    assert_ne!(acquired.epoch(), reacquired.epoch());
    let sent = guarded_code_update(&issuer, &reacquired);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    assert!(matches!(
        store.inspect_paired_ready_owner(&code),
        Err(SerialCompletionError::Evidence)
    ));
    let mismatched = publication(&[reacquired.oid()], 502, Some(acquired.oid()));
    command(
        &remote,
        &["update-ref", CODE_OWNER_REF, &mismatched, reacquired.oid()],
    );
    assert!(matches!(
        store.inspect_paired_ready_owner(&code),
        Err(SerialCompletionError::Evidence)
    ));
    command(
        &remote,
        &["update-ref", CODE_OWNER_REF, reacquired.oid(), &mismatched],
    );
    assert_eq!(fixture.snapshot(), snapshot);
    fixture.assert_pending(&fixture.request.claim);
}

#[test]
fn hs2_12befv_adopts_and_recovers_only_the_authenticated_first_owner() {
    check_first_adoption(true);
}

#[test]
fn hs2_12befv_authenticated_public_operation_creates_pending_then_ready() {
    check_first_adoption(false);
}

fn check_first_adoption(recover_pending: bool) {
    use crate::checkouts::CheckoutRegistry;
    use crate::claim_gate::{HolderKey, TicketGate};
    use crate::managed_completion::SerialCompletion;
    use crate::orchestration::OfflinePolicy;
    use crate::{FsStore, ManagedCompletionMode, STORE_METADATA_FILE, StoreMetadata};
    use hotsheet_model::ProjectTicketRef;

    let fixture = Fixture::with_legacy_owner(false);
    let root = fixture._root.path();
    let code_remote = root.join("first-code.git");
    let issuer = root.join("first-admission-code");
    let unrelated = root.join("other-code-owner");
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
    configure_code(&unrelated, &code_remote);
    // Materialize a distinct clone-local owner for the competing context.
    prepare_script(&unrelated, Ulid::new(), None);
    let code = GithubCodeOrigin::fixture(issuer.clone());
    let other = GithubCodeOrigin::fixture(unrelated);
    let ticket_checkout = fixture.successor.repository();
    let mut metadata = StoreMetadata::new("HS");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    FsStore::init(ticket_checkout, &metadata).unwrap();
    command(ticket_checkout, &["add", "--", STORE_METADATA_FILE]);
    super::commit(ticket_checkout, "Configure synthetic first owner");
    command(ticket_checkout, &["push", "-q", "origin", "HEAD:main"]);

    let checkout = CheckoutRegistry::new(root.join("first-registration.json"))
        .register(&issuer, None, None, vec![ticket_checkout.to_owned()])
        .unwrap();
    let qualified = ProjectTicketRef {
        project_id: checkout.id.clone(),
        connection_id: checkout.sources[0].connection_id.clone(),
        native_id: fixture.request.ticket.to_string(),
    };
    let store_id = &checkout.store_instance_ids[&qualified.connection_id];
    let gate = TicketGate {
        configuration: "synthetic-first-owner".into(),
        cas: crate::gitref_cas::GitRefCas::new(ticket_checkout, "origin"),
        offline: OfflinePolicy::FailClosed,
        holder: HolderKey::Plain,
    };
    let serial = SerialCompletion::bind(&checkout, &qualified, &gate, BRANCH).unwrap();
    let store = fixture.store();
    let second = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let repository_id = 4912;
    let reviewed = |slug: &str| {
        assert_eq!(slug, "example/widget");
        Ok(serde_json::from_value(json!({"id": repository_id, "full_name": slug})).unwrap())
    };
    let original_ticket_refs = fixture.snapshot();
    let code_snapshot = || {
        command(
            &code_remote,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let non_owner_ticket_refs = || {
        fixture
            .snapshot()
            .lines()
            .filter(|line| !line.starts_with(&format!("{OWNER_REF} ")))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let without_owner = non_owner_ticket_refs();
    let operation = Ulid::new();
    let ticket = fixture.request.ticket;
    let seal = store.first_owner_seal(&code, ticket, store_id).unwrap();
    let ticket_origin = store.first_ticket_origin().unwrap();
    let snapshot = store.capture_first_ticket_origin(&ticket_origin).unwrap();
    let store = store.with_first_origin(&snapshot);

    prepare_script(&issuer, operation, None);
    let acquisition = code.prepared_acquisition(operation).unwrap();
    assert!(
        serial
            .adopt_first_paired_owner(&code, repository_id, operation, &ticket_origin, reviewed)
            .is_err()
    );
    assert_eq!(fixture.snapshot(), original_ticket_refs);
    let sent = guarded_code_update(&issuer, &acquisition);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );
    let original_code_refs = code_snapshot();
    assert!(matches!(
        serial.adopt_first_paired_owner(
            &code,
            repository_id + 1,
            operation,
            &ticket_origin,
            reviewed
        ),
        Err(SerialCompletionError::ProviderBinding)
    ));
    assert!(
        serial
            .adopt_first_paired_owner(&code, repository_id, Ulid::new(), &ticket_origin, reviewed)
            .is_err()
    );
    assert_eq!(fixture.snapshot(), original_ticket_refs);

    // An orphaned reservation is not evidence that the store is unowned.
    let orphan = format!("refs/hotsheet/completion-reservations/{}", Ulid::new());
    let ticket_base = command(&fixture.remote, &["rev-parse", BRANCH]);
    command(&fixture.remote, &["update-ref", &orphan, &ticket_base]);
    assert!(matches!(
        serial.adopt_first_paired_owner(&code, repository_id, operation, &ticket_origin, reviewed),
        Err(SerialCompletionError::Completion(
            CompletionError::OwnerBusy
        ))
    ));
    command(&fixture.remote, &["update-ref", "-d", &orphan]);

    if !recover_pending {
        let sibling = "refs/heads/sibling";
        command(
            ticket_checkout,
            &["push", "-q", "origin", &format!("HEAD:{sibling}")],
        );
        command(
            ticket_checkout,
            &["switch", "-q", "--track", "origin/sibling"],
        );
        let sibling_serial = SerialCompletion::bind(&checkout, &qualified, &gate, sibling).unwrap();
        let before = fixture.snapshot();
        assert!(matches!(
            sibling_serial.adopt_first_paired_owner(
                &code,
                repository_id,
                operation,
                &ticket_origin,
                |_| panic!("reject the sibling before using GitHub")
            ),
            Err(SerialCompletionError::Binding)
        ));
        assert_eq!(fixture.snapshot(), before);
        command(ticket_checkout, &["switch", "-q", "main"]);
        let public_nonowner_before = non_owner_ticket_refs();
        let ready = serial
            .adopt_first_paired_owner(&code, repository_id, operation, &ticket_origin, reviewed)
            .unwrap();
        let ready_record = store.read_owner(&ready).unwrap();
        assert_eq!(ready_record.state, OwnerState::Ready);
        let pending = store
            .graph_git(&["show", "-s", "--format=%P", &ready])
            .unwrap()
            .stdout_lossy();
        let pending = pending.trim();
        assert!(crate::managed_completion::valid_oid(pending));
        let pending_record = store.read_owner(pending).unwrap();
        assert_eq!(pending_record.state, OwnerState::Pending);
        assert_eq!(pending_record.paired, ready_record.paired);
        assert!(
            store
                .graph_git(&["show", "-s", "--format=%P", pending])
                .unwrap()
                .stdout_lossy()
                .trim()
                .is_empty()
        );
        assert_eq!(non_owner_ticket_refs(), public_nonowner_before);
        assert_eq!(code_snapshot(), original_code_refs);
        return;
    }

    // Exercise the post-Pending checkpoint without relying on the caller's
    // acknowledgement: keep the actual remote update, then lose the anchor.
    let pending = store
        .begin_first_owner(&code, repository_id, operation, &seal)
        .unwrap();
    let pending_record = store.read_owner(&pending).unwrap();
    assert_eq!(pending_record.state, OwnerState::Pending);
    assert_eq!(
        store
            .graph_git(&["show", "-s", "--format=%P", &pending])
            .unwrap()
            .stdout_lossy()
            .trim(),
        ""
    );
    assert_eq!(non_owner_ticket_refs(), without_owner);
    assert_eq!(code_snapshot(), original_code_refs);

    let anchor = format!("refs/hotsheet/local-completion-acquisitions/{operation}");
    command(&issuer, &["update-ref", "-d", &anchor]);
    let pending_snapshot = fixture.snapshot();
    assert!(
        second
            .recover_paired_owner(&pending, operation, &code, repository_id)
            .is_err()
    );
    assert!(
        second
            .finish_paired_handover(&code, repository_id, operation, &pending)
            .is_err()
    );
    let second_snapshot = second.capture_first_ticket_origin(&ticket_origin).unwrap();
    let second_first = second.with_first_origin(&second_snapshot);
    assert!(
        second_first
            .adopt_first_owner(
                &other,
                repository_id,
                operation,
                ticket,
                store_id,
                &ticket_origin
            )
            .is_err()
    );
    assert!(
        second_first
            .adopt_first_owner(
                &code,
                repository_id,
                Ulid::new(),
                ticket,
                store_id,
                &ticket_origin
            )
            .is_err()
    );
    assert!(
        second_first
            .adopt_first_owner(
                &code,
                repository_id,
                operation,
                ticket,
                "different-store",
                &ticket_origin
            )
            .is_err()
    );
    assert_eq!(fixture.snapshot(), pending_snapshot);

    let ready = serial
        .adopt_first_paired_owner(&code, repository_id, operation, &ticket_origin, reviewed)
        .unwrap();
    let ready_record = store.read_owner(&ready).unwrap();
    assert_eq!(ready_record.state, OwnerState::Ready);
    assert_eq!(ready_record.paired, pending_record.paired);
    assert_eq!(
        store
            .graph_git(&["show", "-s", "--format=%P", &ready])
            .unwrap()
            .stdout_lossy()
            .trim(),
        pending
    );
    // The complete response can be lost as well; the same operation returns
    // the same Ready OID and performs no additional update.
    assert_eq!(
        serial
            .adopt_first_paired_owner(&code, repository_id, operation, &ticket_origin, reviewed)
            .unwrap(),
        ready
    );
    assert!(
        second
            .finish_paired_handover(&code, repository_id, operation, &pending)
            .is_err()
    );
    assert_eq!(non_owner_ticket_refs(), without_owner);
    assert_eq!(code_snapshot(), original_code_refs);
}

#[test]
fn hs2_12befv_refuses_a_moved_code_owner_and_competing_ticket_epochs() {
    let fixture = Fixture::with_legacy_owner(false);
    let root = fixture._root.path();
    let code_remote = root.join("competing-code.git");
    let issuer = root.join("issuer");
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
    let code = GithubCodeOrigin::fixture(issuer.clone());
    let repository_id = 4912;
    let operation = Ulid::new();
    let prepared = prepare_script(&issuer, operation, None);
    let acquisition = code.prepared_acquisition(operation).unwrap();
    let sent = guarded_code_update(&issuer, &acquisition);
    assert!(
        sent.status.success(),
        "{}",
        String::from_utf8_lossy(&sent.stderr)
    );

    let store = fixture.store();
    let ticket = fixture.request.ticket;
    let store_id = "synthetic-first-store";
    let seal = store.first_owner_seal(&code, ticket, store_id).unwrap();
    let ticket_origin = store.first_ticket_origin().unwrap();
    let snapshot = store.capture_first_ticket_origin(&ticket_origin).unwrap();
    let store = store.with_first_origin(&snapshot);
    let pending = store
        .begin_first_owner(&code, repository_id, operation, &seal)
        .unwrap();
    let owner = store.read_owner(&pending).unwrap();
    let ticket_snapshot = fixture.snapshot();

    // A later publication is not the exact acquisition, even for the same
    // local holder and from the same raw code route.
    let successor = crate::gitref_cas::marker_commit(
        &code_remote,
        &json!({
            "version": 1, "owner": prepared["owner"],
            "generation": "44444444-2222-4333-8444-555555555555",
            "publication": {"target": "refs/heads/main", "head": acquisition.oid()}
        }),
        &[acquisition.oid()],
    )
    .unwrap();
    command(&code_remote, &["update-ref", CODE_OWNER_REF, &successor]);
    assert!(
        store
            .adopt_first_owner(
                &code,
                repository_id,
                operation,
                ticket,
                store_id,
                &ticket_origin
            )
            .is_err()
    );
    assert_eq!(fixture.snapshot(), ticket_snapshot);
    assert_eq!(
        command(&code_remote, &["rev-parse", CODE_OWNER_REF]),
        successor
    );
    command(
        &code_remote,
        &["update-ref", CODE_OWNER_REF, acquisition.oid()],
    );

    // Retargeting origin to a copy of the exact old Pending still refuses.
    let alternate = root.join("alternate-tickets.git");
    command(
        root,
        &[
            "clone",
            "-q",
            "--mirror",
            fixture.remote.to_str().unwrap(),
            alternate.to_str().unwrap(),
        ],
    );
    let ticket_repository = fixture.successor.repository();
    let alternate_snapshot = command(
        &alternate,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    );
    let second = CompletionStore::new(&fixture.successor, BRANCH).unwrap();
    let second_snapshot = second.capture_first_ticket_origin(&ticket_origin).unwrap();
    let second_first = second.with_first_origin(&second_snapshot);
    command(
        ticket_repository,
        &["remote", "set-url", "origin", alternate.to_str().unwrap()],
    );
    assert!(
        second_first
            .adopt_first_owner(
                &code,
                repository_id,
                operation,
                ticket,
                store_id,
                &ticket_origin
            )
            .is_err()
    );
    assert_eq!(
        command(
            &alternate,
            &["for-each-ref", "--format=%(refname) %(objectname)"]
        ),
        alternate_snapshot
    );
    command(&alternate, &["update-ref", "-d", OWNER_REF]);
    assert!(matches!(
        second_first.adopt_first_owner(
            &code,
            repository_id,
            operation,
            ticket,
            store_id,
            &ticket_origin
        ),
        Err(SerialCompletionError::Binding)
    ));
    assert!(
        command(
            &alternate,
            &["for-each-ref", "--format=%(objectname)", OWNER_REF]
        )
        .is_empty()
    );
    command(
        ticket_repository,
        &[
            "remote",
            "set-url",
            "origin",
            fixture.remote.to_str().unwrap(),
        ],
    );
    assert_eq!(fixture.snapshot(), ticket_snapshot);

    // Another ticket writer already changed the owner; the old first-intent
    // never replaces either its unrelated Ready or its Reserved state.
    let another_owner =
        crate::managed_completion::Owner::new(BRANCH, Ulid::new(), OwnerState::Ready);
    for changed in [
        another_owner,
        owner.advance(OwnerState::Reserved(Ulid::new())),
    ] {
        let changed = store.marker(&changed, &[&pending]).unwrap();
        command(
            &fixture.remote,
            &[
                "fetch",
                "-q",
                fixture.owner.repository().to_str().unwrap(),
                &format!("+{changed}:{OWNER_REF}"),
            ],
        );
        let changed_snapshot = fixture.snapshot();
        assert!(
            second_first
                .adopt_first_owner(
                    &code,
                    repository_id,
                    operation,
                    ticket,
                    store_id,
                    &ticket_origin
                )
                .is_err()
        );
        assert_eq!(fixture.snapshot(), changed_snapshot);
    }
    assert_eq!(
        command(&code_remote, &["rev-parse", CODE_OWNER_REF]),
        acquisition.oid()
    );
}

#[test]
fn hs2_12befv_first_owner_transport_remains_pinned_after_live_alias_moves() {
    use crate::managed_completion::{Owner, RefUpdate};

    let fixture = Fixture::with_legacy_owner(false);
    let root = fixture._root.path();
    let alternate = root.join("displaced-origin.git");
    command(
        root,
        &[
            "clone",
            "-q",
            "--mirror",
            fixture.remote.to_str().unwrap(),
            alternate.to_str().unwrap(),
        ],
    );
    let snapshot = |remote: &Path| {
        command(
            remote,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let alternate_before = snapshot(&alternate);
    let local = fixture.owner.repository();
    let raw = "synthetic-ticket-origin://reviewed";
    let original_rule = format!("url.{}.insteadOf", fixture.remote.display());
    command(local, &["config", &original_rule, raw]);
    command(local, &["remote", "set-url", "origin", raw]);
    let store = fixture.store();
    let fingerprint = store.first_ticket_origin().unwrap();
    assert!(matches!(
        store.pin_reviewed_ticket_endpoint(alternate.to_str().unwrap(), &fingerprint),
        Err(SerialCompletionError::Binding)
    ));
    let trailing_space = format!("{} ", fixture.remote.display());
    assert!(matches!(
        store.pin_reviewed_ticket_endpoint(&trailing_space, &fingerprint),
        Err(SerialCompletionError::Binding)
    ));
    let origin = store.capture_first_ticket_origin(&fingerprint).unwrap();
    let pinned = store.with_first_origin(&origin);
    pinned.require_first_canonical_branch().unwrap();
    assert!(pinned.refs(&[OWNER_REF]).unwrap().is_empty());

    // Move the live alias after the last validation and before the
    // first-owner transport writes. These exact CAS calls must still use the
    // captured receiver, including their follow-up reads.
    let displaced_rule = format!("url.{}.insteadOf", alternate.display());
    command(local, &["config", "--unset", &original_rule]);
    command(local, &["config", &displaced_rule, raw]);
    command(
        local,
        &["remote", "set-url", "origin", alternate.to_str().unwrap()],
    );
    let old = Owner::new(BRANCH, Ulid::new(), OwnerState::Pending);
    let pending = pinned.write_pending_owner(&old, None).unwrap();
    assert_eq!(pinned.refs(&[OWNER_REF]).unwrap()[OWNER_REF], pending);
    let ready = pinned
        .marker(&old.advance(OwnerState::Ready), &[&pending])
        .unwrap();
    pinned
        .push(&[RefUpdate::change(OWNER_REF, &pending, &ready)])
        .unwrap();
    assert_eq!(pinned.refs(&[OWNER_REF]).unwrap()[OWNER_REF], ready);
    assert_eq!(command(&fixture.remote, &["rev-parse", OWNER_REF]), ready);
    assert_eq!(snapshot(&alternate), alternate_before);
    assert!(pinned.require_first_ticket_origin(&fingerprint).is_err());
}
