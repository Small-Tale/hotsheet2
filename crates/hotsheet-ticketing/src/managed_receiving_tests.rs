//! Disposable Git receiving authorization. These fixtures execute POSIX hooks.
#![cfg(unix)]

use std::fs;
use std::path::Path;

use super::handover::{
    configure_code, executable, guarded_code_update, prepare_script, use_portable_pre_push,
};
use super::{
    BRANCH, CompletionStore, EXPIRY, Fixture, GitRefCas, GithubCodeOrigin, OWNER_REF, OwnerState,
    Ulid, command, receipt_ref, reservation_ref,
};

const CODE_OWNER_REF: &str = "refs/hotsheet/integration-owner";
const REPOSITORY_ID: u64 = 4912;

fn ref_set(refs: &[&str]) -> String {
    let mut refs = refs.to_vec();
    refs.sort_unstable();
    refs.join(",")
}

fn authorize(remote: &Path, refs: &[&str]) {
    fs::write(remote.join("hooks/authorized-refs"), ref_set(refs)).unwrap();
}

fn received(remote: &Path) -> Vec<String> {
    fs::read_to_string(remote.join("hooks/received-refs"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn install_receiver(remote: &Path) {
    let hooks = remote.join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    authorize(remote, &[]);
    fs::write(hooks.join("received-refs"), "").unwrap();
    let hook = hooks.join("pre-receive");
    // Test-owned policy models which ref set an authorized role may submit.
    // The operation under test cannot select its role through request metadata.
    fs::write(
        &hook,
        r#"#!/bin/sh
set -eu
actual=$(awk '{print $3}' | LC_ALL=C sort | paste -s -d ',' -)
printf '%s\n' "$actual" >> hooks/received-refs
expected=$(cat hooks/authorized-refs)
[ -n "$expected" ] && [ "$actual" = "$expected" ]
"#,
    )
    .unwrap();
    executable(&hook);
    command(remote, &["config", "core.hooksPath", "hooks"]);
}

#[test]
fn hs2_m3mk0j_receivers_fence_paired_transfer_and_admitted_completion() {
    let fixture = Fixture::new();
    let root = fixture._root.path();
    let code_remote = root.join("code.git");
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
            code_remote.to_str().unwrap(),
        ],
    );
    configure_code(&first, &code_remote);
    configure_code(&second, &code_remote);
    use_portable_pre_push(&second);
    let first_code = GithubCodeOrigin::fixture(first.clone());
    let second_code = GithubCodeOrigin::fixture(second.clone());
    let first_store = fixture.store();
    let second_store = CompletionStore::new(&fixture.successor, BRANCH).unwrap();

    // Initial pairing is fixture setup. Only the supervised successor uses
    // the receiving authorization being verified here.
    let initial_op = Ulid::new();
    prepare_script(&first, initial_op, None);
    let initial = first_code.prepared_acquisition(initial_op).unwrap();
    let legacy = first_store.refs(&[OWNER_REF]).unwrap()[OWNER_REF].clone();
    let initial_pending = first_store
        .prepare_paired_owner(&first_code, REPOSITORY_ID, &initial, Some(&legacy))
        .unwrap();
    let output = guarded_code_update(&first, &initial);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ready = first_store
        .recover_paired_owner(&initial_pending, initial_op, &first_code, REPOSITORY_ID)
        .unwrap()
        .activate()
        .unwrap();
    command(&second, &["fetch", "--quiet", "origin", CODE_OWNER_REF]);
    let successor_op = Ulid::new();
    prepare_script(&second, successor_op, Some(initial.oid()));
    let successor = second_code.prepared_acquisition(successor_op).unwrap();

    install_receiver(&fixture.remote);
    install_receiver(&code_remote);
    let code_snapshot = || command(&code_remote, &["show-ref"]);
    let snapshot = || (fixture.snapshot(), code_snapshot());
    let prepare =
        || second_store.prepare_paired_owner(&second_code, REPOSITORY_ID, &successor, Some(&ready));
    let before = snapshot();
    assert!(prepare().is_err());
    assert_eq!(received(&fixture.remote), [ref_set(&[OWNER_REF])]);
    assert_eq!(snapshot(), before);

    authorize(&fixture.remote, &[OWNER_REF]);
    let pending = prepare().unwrap();
    let finish =
        || second_store.finish_paired_handover(&second_code, REPOSITORY_ID, successor_op, &pending);
    let before = snapshot();
    assert!(finish().is_err());
    assert_eq!(received(&code_remote), [ref_set(&[CODE_OWNER_REF])]);
    assert_eq!(snapshot(), before);

    authorize(&code_remote, &[CODE_OWNER_REF]);
    let ready = finish().unwrap();
    let owner = second_store
        .inspect_paired_ready_owner(&second_code)
        .unwrap();
    assert_eq!(owner.ticket_marker(), ready);
    assert_eq!(owner.acquisition(), successor.oid());
    assert_eq!(received(&code_remote), vec![ref_set(&[CODE_OWNER_REF]); 2]);

    let mut request = fixture.request.clone();
    request.owner = owner.epoch();
    let claim = GitRefCas::ticket_ref(&request.ticket);
    let reservation = reservation_ref(request.operation);
    let receipt = receipt_ref(request.operation);
    let admission_refs = [OWNER_REF, claim.as_str(), reservation.as_str()];
    let completion_refs = [OWNER_REF, BRANCH, claim.as_str(), receipt.as_str()];
    let admit = || first_store.reserve_inner(&request, || EXPIRY - 1, false, Some(&owner.observed));
    let before = snapshot();
    assert!(admit().is_err());
    assert_eq!(
        received(&fixture.remote).last(),
        Some(&ref_set(&admission_refs))
    );
    assert_eq!(snapshot(), before);

    authorize(&fixture.remote, &admission_refs);
    let (anchor, admitted) = admit().unwrap();
    let (claim_oid, claim_marker) = fixture.owner.read(&claim).unwrap().unwrap();
    assert_eq!(claim_oid, admitted.admitted_claim);
    assert!(!claim_marker.is_live(EXPIRY + 1));
    let observed = first_store
        .observe_paired_owner(&second_code, OwnerState::Reserved(request.operation))
        .unwrap();
    let complete = || {
        first_store.finalize_inner(
            request.owner,
            request.operation,
            Some(&anchor),
            Some(&observed),
        )
    };
    let before = snapshot();
    assert!(complete().is_err());
    assert_eq!(
        received(&fixture.remote).last(),
        Some(&ref_set(&completion_refs))
    );
    assert_eq!(snapshot(), before);

    let code_before_completion = code_snapshot();
    authorize(&fixture.remote, &completion_refs);
    let completed = complete().unwrap();
    assert_eq!(completed.request, request);
    assert_eq!(
        command(&fixture.remote, &["rev-parse", BRANCH]),
        request.completed_ticket
    );
    assert!(fixture.owner.read(&claim).unwrap().is_none());
    assert_eq!(code_snapshot(), code_before_completion);

    authorize(&fixture.remote, &[]);
    authorize(&code_remote, &[]);
    let receipt_attempts = received(&fixture.remote);
    let code_attempts = received(&code_remote);
    let after = snapshot();
    assert_eq!(
        second_store.receipt(request.operation).unwrap(),
        Some(completed.clone())
    );
    assert_eq!(complete().unwrap(), completed);
    assert_eq!(received(&fixture.remote), receipt_attempts);
    assert_eq!(received(&code_remote), code_attempts);
    assert_eq!(snapshot(), after);
}
