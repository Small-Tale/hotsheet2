use hotsheet_model::{Status, Timestamp, Ulid, to_file_string};

use super::tests::{identity, ok, remote_with_two_clones};
use super::{SyncLimits, SyncReport, git_stdout, integrate, lock_git_transaction, sync_once};
use crate::{FsStore, ManagedCompletionMode, StoreMetadata, ops};

#[test]
fn hs2_mrcxpx_checks_late_dirty_ticket_before_replay() {
    let (root, local, peer) = remote_with_two_clones();
    let mut metadata = StoreMetadata::new("CL");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    let peer_store = FsStore::init(&peer, &metadata)
        .unwrap()
        .with_deferred_push();
    let id = Ulid::new();
    let now = Timestamp::new("2026-01-02T00:00:00Z");
    ops::create(
        &peer_store,
        id,
        "CL",
        now.clone(),
        ops::NewTicket {
            title: "Synthetic managed ticket".into(),
            ..Default::default()
        },
    )
    .unwrap();
    peer_store.autocommit("Synthetic managed policy").unwrap();
    ok(&peer, &["push", "--quiet"]);
    ok(&local, &["pull", "--quiet", "--ff-only"]);
    let starting = git_stdout(&local, &["rev-parse", "HEAD"]).unwrap();

    std::fs::write(peer.join("seed.md"), "ordinary peer edit\n").unwrap();
    ok(&peer, &["add", "--", "seed.md"]);
    ok(&peer, &["commit", "--quiet", "-m", "Ordinary peer edit"]);
    ok(&peer, &["push", "--quiet"]);
    ok(&local, &["fetch", "--quiet"]);
    let remote = root.path().join("remote.git");
    let remote_before = git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap();

    // This write reaches the store after the fetch has decided it is only
    // behind. The replay's locked commit step must still review it.
    let store = FsStore::open(&local).unwrap().with_deferred_push();
    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.status = Status::Completed;
    ticket.completed_at = Some(now);
    let path = store.ticket_path(&id);
    let stale = to_file_string(&ticket);
    std::fs::write(&path, &stale).unwrap();
    {
        let _lock = lock_git_transaction(&local).unwrap();
        let (report, detail) = integrate(&local, SyncLimits::default()).unwrap_err();
        assert_eq!(report, SyncReport::Rejected);
        assert!(
            detail
                .reason
                .unwrap()
                .contains("retire, complete, or remove")
        );
    }
    let rejected_head = git_stdout(&local, &["rev-parse", "HEAD"]).unwrap();
    assert_eq!(
        git_stdout(&local, &["rev-parse", "HEAD^"]).unwrap(),
        starting
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), stale);
    assert_eq!(
        git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap(),
        remote_before
    );

    let merge_head = git_stdout(&local, &["rev-parse", "--git-path", "MERGE_HEAD"]).unwrap();
    let merge_head = local.join(merge_head.trim());
    std::fs::write(&merge_head, &remote_before).unwrap();
    assert_eq!(sync_once(&local), SyncReport::RebaseInProgress);
    assert_eq!(std::fs::read_to_string(merge_head).unwrap(), remote_before);
    assert_eq!(
        git_stdout(&local, &["rev-parse", "HEAD"]).unwrap(),
        rejected_head
    );
    assert_eq!(
        git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap(),
        remote_before
    );
}

fn managed_sync_fixture() -> (tempfile::TempDir, std::path::PathBuf) {
    let (root, local, peer) = remote_with_two_clones();
    let mut metadata = StoreMetadata::new("CL");
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    FsStore::init(&peer, &metadata)
        .unwrap()
        .with_deferred_push()
        .autocommit("Synthetic managed policy")
        .unwrap();
    ok(&peer, &["push", "--quiet"]);
    ok(&local, &["pull", "--quiet", "--ff-only"]);
    (root, local)
}

#[test]
fn hs2_mrcxpx_sync_requires_complete_ungrafted_history() {
    let (root, local) = managed_sync_fixture();
    let git_info = local.join(".git/info");
    std::fs::create_dir_all(&git_info).unwrap();
    std::fs::write(git_info.join("grafts"), "").unwrap();
    let remote = root.path().join("remote.git");
    let shallow = root.path().join("shallow");
    ok(
        root.path(),
        &[
            "clone",
            "--quiet",
            "--no-local",
            "--depth",
            "1",
            remote.to_str().unwrap(),
            shallow.to_str().unwrap(),
        ],
    );
    identity(&shallow);
    assert_eq!(
        git_stdout(&shallow, &["rev-parse", "--is-shallow-repository"])
            .unwrap()
            .trim(),
        "true"
    );

    let canonical = git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap();
    for clone in [&local, &shallow] {
        let edit = "ordinary local edit awaiting review\n";
        std::fs::write(clone.join("seed.md"), edit).unwrap();
        ok(clone, &["add", "--", "seed.md"]);
        ok(clone, &["commit", "--quiet", "-m", "Keep this edit local"]);
        let candidate = git_stdout(clone, &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(sync_once(clone), SyncReport::Rejected);
        assert_eq!(
            git_stdout(clone, &["rev-parse", "HEAD"]).unwrap(),
            candidate
        );
        assert_eq!(
            std::fs::read_to_string(clone.join("seed.md")).unwrap(),
            edit
        );
        assert_eq!(
            git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap(),
            canonical
        );
    }
}

#[cfg(unix)]
#[test]
fn hs2_556abr_sync_refuses_an_unresolvable_shallow_entry() {
    let (root, local) = managed_sync_fixture();
    let remote = root.path().join("remote.git");
    let canonical = git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap();
    let edit = "ordinary local edit awaiting review\n";
    std::fs::write(local.join("seed.md"), edit).unwrap();
    ok(&local, &["add", "--", "seed.md"]);
    ok(&local, &["commit", "--quiet", "-m", "Keep this edit local"]);
    let candidate = git_stdout(&local, &["rev-parse", "HEAD"]).unwrap();
    std::os::unix::fs::symlink(
        root.path().join("absent-shallow-marker"),
        local.join(".git/shallow"),
    )
    .unwrap();

    assert_eq!(sync_once(&local), SyncReport::Rejected);
    assert_eq!(
        git_stdout(&local, &["rev-parse", "HEAD"]).unwrap(),
        candidate
    );
    assert_eq!(
        git_stdout(&remote, &["rev-parse", "HEAD"]).unwrap(),
        canonical
    );
    assert_eq!(
        std::fs::read_to_string(local.join("seed.md")).unwrap(),
        edit
    );
}
