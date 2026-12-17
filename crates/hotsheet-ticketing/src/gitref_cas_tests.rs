//! HS2-WJF0D8: the Git-ref compare-and-swap against a real bare remote and two clones.

use std::path::{Path, PathBuf};

use super::*;

fn repos() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("remote.git");
    let run = |args: &[&str]| {
        assert!(
            crate::git::command().args(args).status().unwrap().success(),
            "{args:?}"
        );
    };
    run(&[
        "init",
        "--quiet",
        "--bare",
        "-b",
        "main",
        bare.to_str().unwrap(),
    ]);
    let mut clones = Vec::new();
    for name in ["a", "b"] {
        let path = dir.path().join(name);
        run(&["init", "--quiet", path.to_str().unwrap()]);
        run(&[
            "-C",
            path.to_str().unwrap(),
            "remote",
            "add",
            "origin",
            bare.to_str().unwrap(),
        ]);
        run(&[
            "-C",
            path.to_str().unwrap(),
            "config",
            "maintenance.auto",
            "false",
        ]);
        clones.push(path);
    }
    run(&[
        "-C",
        bare.to_str().unwrap(),
        "config",
        "maintenance.auto",
        "false",
    ]);
    let b = clones.pop().unwrap();
    let a = clones.pop().unwrap();
    (dir, a, b)
}

const REF: &str = "refs/hotsheet/resource-claims/vm/runner";

fn won(result: Acquired) -> RefMarker {
    match result {
        Acquired::Won(marker) => marker,
        Acquired::Held(holder) => panic!("held by {holder:?}"),
    }
}

#[test]
fn hs2_wjf0d8_first_acquire_wins_and_a_live_claim_is_held() {
    let (_d, a, b) = repos();
    let (a, b) = (GitRefCas::new(a, "origin"), GitRefCas::new(b, "origin"));
    let first = won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    assert_eq!(first.fencing, 1_000);
    match b
        .acquire(REF, RefMarker::new("w-b", "c2", 2_000, 60_000), 2_000)
        .unwrap()
    {
        Acquired::Held(holder) => assert_eq!(holder.claim_id, "c1"),
        Acquired::Won(_) => panic!("a live claim must refuse another"),
    }
    // The same claim again is an idempotent retry that keeps its fencing token.
    let retry = won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 3_000, 90_000), 3_000)
        .unwrap());
    assert_eq!((retry.fencing, retry.expiry_ms()), (1_000, 90_000));
}

#[test]
fn hs2_wjf0d8_a_lapsed_claim_is_taken_with_a_larger_fencing_token() {
    let (_d, a, b) = repos();
    let (a, b) = (GitRefCas::new(a, "origin"), GitRefCas::new(b, "origin"));
    won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 5_000), 1_000)
        .unwrap());
    let taken = won(b
        .acquire(REF, RefMarker::new("w-b", "c2", 4_000, 9_000), 6_000)
        .unwrap());
    assert!(taken.fencing > 1_000);
    // The lapsed holder can neither renew nor release the new claim.
    assert!(matches!(a.renew(REF, "c1", 20_000).unwrap(), Err(Some(m)) if m.claim_id == "c2"));
    assert!(!a.release(REF, "c1").unwrap());
    assert!(b.release(REF, "c2").unwrap());
    assert!(a.read(REF).unwrap().is_none());
    // After a deletion the next grant still gets a larger token from its clock.
    let again = won(a
        .acquire(REF, RefMarker::new("w-a", "c3", 7_000, 9_000), 7_000)
        .unwrap());
    assert!(again.fencing > taken.fencing);
}

#[test]
fn hs2_wjf0d8_renew_moves_the_expiry_and_list_reads_every_marker() {
    let (_d, a, _b) = repos();
    let a = GitRefCas::new(a, "origin");
    won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 5_000), 1_000)
        .unwrap());
    let other = "refs/hotsheet/resource-claims/vm/other";
    won(a
        .acquire(other, RefMarker::new("w-a", "c9", 1_000, 5_000), 1_000)
        .unwrap());
    let renewed = a.renew(REF, "c1", 50_000).unwrap().unwrap();
    assert_eq!(renewed.expiry_ms(), 50_000);
    let listed = a.list("refs/hotsheet/resource-claims/vm/").unwrap();
    assert_eq!(listed.len(), 2);
    assert!(matches!(
        a.renew("refs/hotsheet/resource-claims/vm/none", "c1", 1)
            .unwrap(),
        Err(None)
    ));
}

#[test]
fn hs2_wjf0d8_a_distclaim_marker_and_an_exact_claim_exclude_each_other() {
    let (_d, a, b) = repos();
    let id = hotsheet_model::Ulid::new();
    let far = Timestamp::new("2999-01-01T00:00:00Z");
    crate::distclaim::claim(
        &a,
        &id,
        "loop-worker",
        far,
        &Timestamp::new("2026-01-01T00:00:00Z"),
    )
    .unwrap();
    let cas = GitRefCas::new(&b, "origin");
    match cas
        .acquire(
            &GitRefCas::ticket_ref(&id),
            RefMarker::new("w-b", "c1", 1_000, 60_000),
            1_000,
        )
        .unwrap()
    {
        Acquired::Held(holder) => assert_eq!(holder.worker, "loop-worker"),
        Acquired::Won(_) => panic!("the work loop's claim must hold"),
    }
}

#[test]
fn hs2_wjf0d8_an_unreachable_remote_is_reported_as_such() {
    let (dir, a, _b) = repos();
    let cas = GitRefCas::new(&a, dir.path().join("gone.git").to_str().unwrap());
    assert!(matches!(cas.read(REF), Err(CasError::Unreachable(_))));
    assert!(matches!(
        cas.acquire(REF, RefMarker::new("w", "c", 1, 2), 1),
        Err(CasError::Unreachable(_))
    ));
}

fn set_config(repo: &Path, key: &str, value: &str) {
    assert!(
        crate::git::command()
            .arg("-C")
            .arg(repo)
            .args(["config", key, value])
            .status()
            .unwrap()
            .success(),
        "git config {key}"
    );
}

fn unreachable_text(result: Result<impl std::fmt::Debug, CasError>) -> String {
    match result {
        Err(error @ CasError::Unreachable(_)) => {
            let text = error.to_string();
            let CasError::Unreachable(message) = error else {
                unreachable!()
            };
            assert_eq!(text, message, "Unreachable displays its message alone");
            message
        }
        other => panic!("expected Unreachable, got {other:?}"),
    }
}

/// HS2-J1FHYM: an unreachable remote is `CasError::Unreachable` carrying Git's trimmed
/// stderr, for the listing and for a push whose URL alone is unreachable.
#[test]
fn hs2_j1fhym_unreachable_carries_trimmed_stderr() {
    let (dir, a, _b) = repos();
    let gone = dir.path().join("gone.git");
    let missing = GitRefCas::new(&a, gone.to_str().unwrap());
    for message in [
        unreachable_text(missing.read(REF)),
        unreachable_text(missing.list("refs/hotsheet/resource-claims/")),
    ] {
        assert!(message.starts_with("fatal: "), "{message:?}");
        assert_eq!(message, message.trim(), "{message:?}");
    }

    let cas = GitRefCas::new(&a, "origin");
    won(cas
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    set_config(&a, "remote.origin.pushurl", gone.to_str().unwrap());
    let other = "refs/hotsheet/resource-claims/vm/other";
    for message in [
        unreachable_text(cas.acquire(other, RefMarker::new("w-a", "c2", 1_000, 60_000), 1_000)),
        unreachable_text(cas.renew(REF, "c1", 90_000)),
        unreachable_text(cas.release(REF, "c1")),
    ] {
        assert!(message.starts_with("fatal: "), "{message:?}");
        assert!(
            message.contains("does not appear to be a git repository"),
            "{message:?}"
        );
        assert_eq!(message, message.trim(), "{message:?}");
    }
    assert_eq!(cas.read(REF).unwrap().unwrap().1.claim_id, "c1");
}

/// HS2-J1FHYM: a push the remote refuses every time reads as a lost race on each attempt,
/// so acquire, renew and release each end with "kept changing".
#[cfg(unix)]
#[test]
fn hs2_j1fhym_a_refused_push_is_a_lost_race_until_attempts_run_out() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, a, _b) = repos();
    let cas = GitRefCas::new(&a, "origin");
    won(cas
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    let hook = dir.path().join("remote.git/hooks/pre-receive");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
    let other = "refs/hotsheet/resource-claims/vm/other";
    let kept_changing = |error: CasError, refname: &str| {
        assert!(matches!(error, CasError::Git(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!("git {refname} kept changing; try again")
        );
    };
    kept_changing(
        cas.acquire(other, RefMarker::new("w-a", "c2", 1_000, 60_000), 1_000)
            .unwrap_err(),
        other,
    );
    kept_changing(cas.renew(REF, "c1", 90_000).unwrap_err(), REF);
    kept_changing(cas.release(REF, "c1").unwrap_err(), REF);
    assert_eq!(cas.read(REF).unwrap().unwrap().1.expiry_ms(), 60_000);
    assert!(cas.read(other).unwrap().is_none());
}

/// HS2-J1FHYM: a marker whose commit is not a claim is fetched, then reported as
/// unreadable by `read` and skipped by `list`.
#[test]
fn hs2_j1fhym_an_unreadable_marker_is_fetched_then_reported() {
    let (_dir, a, b) = repos();
    let tree =
        crate::git::run_with_stdin(crate::git::command().arg("-C").arg(&b).arg("mktree"), b"")
            .unwrap()
            .stdout_lossy();
    let commit = crate::git::run_at(
        &b,
        &[
            "-c",
            "user.name=Synthetic",
            "-c",
            "user.email=synthetic@localhost",
            "commit-tree",
            tree.trim(),
            "-m",
            "not a claim",
        ],
    )
    .unwrap()
    .stdout_lossy();
    crate::git::run_at(
        &b,
        &[
            "push",
            "--quiet",
            "origin",
            &format!("{}:{REF}", commit.trim()),
        ],
    )
    .unwrap();
    let cas = GitRefCas::new(&a, "origin");
    match cas.read(REF) {
        Err(CasError::Git(message)) => assert!(
            message.starts_with(&format!("unreadable claim marker {REF}: ")),
            "{message}"
        ),
        other => panic!("expected an unreadable marker, got {other:?}"),
    }
    assert!(crate::git::succeeds_at(&a, &["rev-parse", "--verify", REF]));
    assert!(
        cas.list("refs/hotsheet/resource-claims/")
            .unwrap()
            .is_empty()
    );
}

/// HS2-J1FHYM: release deletes the local copy of the marker a read fetched.
#[test]
fn hs2_j1fhym_release_drops_the_fetched_local_marker_ref() {
    let (_dir, a, b) = repos();
    won(GitRefCas::new(&a, "origin")
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    let other = GitRefCas::new(&b, "origin");
    assert_eq!(other.read(REF).unwrap().unwrap().1.claim_id, "c1");
    assert!(crate::git::succeeds_at(&b, &["rev-parse", "--verify", REF]));
    assert!(other.release(REF, "c1").unwrap());
    assert!(!crate::git::succeeds_at(
        &b,
        &["rev-parse", "--verify", REF]
    ));
    assert!(other.read(REF).unwrap().is_none());
}

/// HS2-3M2CQN: worker B lists the ref, then worker A releases it before B fetches. B reads it as
/// absent, not as an unreachable remote, so a claim gate takes the free ticket exclusively.
#[test]
fn hs2_3m2cqn_a_release_between_listing_and_fetching_reads_as_absent() {
    let (_dir, a, b) = repos();
    let (a, b) = (GitRefCas::new(&a, "origin"), GitRefCas::new(&b, "origin"));
    won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    let listed = b.remote_oid(REF).unwrap();
    assert!(listed.is_some());
    assert!(a.release(REF, "c1").unwrap());
    assert!(b.read_listed_message(REF, listed).unwrap().is_none());
    // The next reads and a fresh acquire see the free ref.
    assert!(b.read(REF).unwrap().is_none());
    assert_eq!(
        won(b
            .acquire(REF, RefMarker::new("w-b", "c2", 2_000, 60_000), 2_000)
            .unwrap())
        .claim_id,
        "c2"
    );
}

/// HS2-3M2CQN: worker A renews the claim between B's listing and fetching. B reads the renewed
/// marker at its new oid instead of failing to show the commit it listed.
#[test]
fn hs2_3m2cqn_a_renewal_between_listing_and_fetching_reads_the_new_marker() {
    let (_dir, a, b) = repos();
    let (a, b) = (GitRefCas::new(&a, "origin"), GitRefCas::new(&b, "origin"));
    won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 5_000), 1_000)
        .unwrap());
    let listed = b.remote_oid(REF).unwrap();
    let renewed = a.renew(REF, "c1", 50_000).unwrap().unwrap();
    let current = a.remote_oid(REF).unwrap().unwrap();
    assert_ne!(listed.as_deref(), Some(current.as_str()));
    let (oid, message) = b.read_listed_message(REF, listed).unwrap().unwrap();
    assert_eq!(oid, current);
    let marker: RefMarker = serde_json::from_str(message.trim()).unwrap();
    assert_eq!(marker, renewed);
    assert_eq!(marker.expiry_ms(), 50_000);
}

/// HS2-3M2CQN: re-listing never hides a real outage. When the remote cannot be reached after
/// listing, the read still reports it as unreachable.
#[test]
fn hs2_3m2cqn_an_outage_after_listing_is_still_unreachable() {
    let (dir, a, b) = repos();
    won(GitRefCas::new(&a, "origin")
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    let cas = GitRefCas::new(&b, "origin");
    let listed = cas.remote_oid(REF).unwrap();
    set_config(
        &b,
        "remote.origin.url",
        dir.path().join("missing.git").to_str().unwrap(),
    );
    assert!(matches!(
        cas.read_listed_message(REF, listed),
        Err(CasError::Unreachable(_))
    ));
}

/// HS2-3M2CQN: a listed commit that is gone by the time it is fetched (the ref was rewritten in
/// between) is not reported as a storage error: the read follows the ref to its current commit.
#[test]
fn hs2_3m2cqn_a_rewritten_ref_is_read_at_its_current_commit() {
    let (_dir, a, b) = repos();
    let marker = won(GitRefCas::new(&a, "origin")
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    let cas = GitRefCas::new(&b, "origin");
    // An oid no clone or remote holds stands in for the rewritten-away commit.
    let gone = "0".repeat(40);
    let (oid, message) = cas.read_listed_message(REF, Some(gone)).unwrap().unwrap();
    assert_eq!(Some(oid), cas.remote_oid(REF).unwrap());
    assert_eq!(
        serde_json::from_str::<RefMarker>(message.trim()).unwrap(),
        marker
    );
}

const PREFIX: &str = "refs/hotsheet/resource-claims/vm/";

fn two_markers(a: &Path) -> GitRefCas {
    let a = GitRefCas::new(a, "origin");
    won(a
        .acquire(REF, RefMarker::new("w-a", "c1", 1_000, 60_000), 1_000)
        .unwrap());
    won(a
        .acquire(
            &format!("{PREFIX}other"),
            RefMarker::new("w-a", "c2", 1_000, 60_000),
            1_000,
        )
        .unwrap());
    a
}

/// HS2-PW4JZJ: a remote that stops answering after `ls-remote` fails the whole list as
/// unreachable instead of returning the markers this clone happened to have, and the list is
/// complete again once the remote answers.
#[test]
fn hs2_pw4jzj_a_remote_lost_mid_list_fails_the_list_as_unreachable() {
    let (dir, a, b) = repos();
    two_markers(&a);
    let cas = GitRefCas::new(&b, "origin");
    // B has already read one marker, so only the other needs a fetch.
    assert_eq!(cas.read(REF).unwrap().unwrap().1.claim_id, "c1");
    let listing = cas.remote_listing(PREFIX).unwrap();
    assert_eq!(listing.lines().count(), 2);
    let url = crate::git::run_at(&b, &["config", "remote.origin.url"])
        .unwrap()
        .stdout_lossy();
    set_config(
        &b,
        "remote.origin.url",
        dir.path().join("missing.git").to_str().unwrap(),
    );
    assert!(matches!(
        cas.markers_in(&listing),
        Err(CasError::Unreachable(_))
    ));
    assert!(matches!(cas.list(PREFIX), Err(CasError::Unreachable(_))));
    set_config(&b, "remote.origin.url", url.trim());
    let listed: Vec<_> = cas
        .list(PREFIX)
        .unwrap()
        .into_iter()
        .map(|(_, marker)| marker.claim_id)
        .collect();
    assert_eq!(listed, ["c2", "c1"]);
}

/// HS2-PW4JZJ: a marker released between the listing and its read is left out; the rest of the
/// list is complete.
#[test]
fn hs2_pw4jzj_a_marker_released_mid_list_is_left_out() {
    let (_dir, a, b) = repos();
    let a = two_markers(&a);
    let cas = GitRefCas::new(&b, "origin");
    let listing = cas.remote_listing(PREFIX).unwrap();
    assert!(a.release(REF, "c1").unwrap());
    let listed = cas.markers_in(&listing).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, format!("{PREFIX}other"));
    assert_eq!(listed[0].1.claim_id, "c2");
}
