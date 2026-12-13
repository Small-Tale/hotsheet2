use super::*;
use std::fs;

pub(super) const ATTACHMENT: &str = "attachments/01ARZ3NDEKTSV4RRFFQ69G5FAV/receipt.bin";

pub(super) fn git_test(root: &Path, args: &[&str]) -> String {
    let mut command = git::command_in(root);
    command
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_NAME", "Synthetic Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Synthetic Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid");
    git::run(&mut command)
        .unwrap_or_else(|error| {
            panic!(
                "synthetic Git command {} failed: {}",
                args.join(" "),
                error.stderr()
            )
        })
        .stdout_lossy()
        .trim()
        .to_owned()
}

pub(super) fn payload_commit(root: &Path, file: &str, body: &[u8]) -> String {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, body).unwrap();
    git_test(root, &["add", "--", file]);
    git_test(root, &["commit", "-m", "Synthetic revision"]);
    git_test(root, &["rev-parse", "HEAD"])
}

#[test]
fn hs2_vyptn0_inventory_hashes_only_the_unpublished_attachment_revisions() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git_test(root, &["init", "-b", "main"]);
    let published = payload_commit(root, ATTACHMENT, &[0; 128]);
    payload_commit(root, ATTACHMENT, &[1; 224]);
    let local = payload_commit(root, ATTACHMENT, &[2; 256]);
    let blobs = inspect_blobs(root, &local, &published, 32).unwrap();
    assert_eq!(blobs.len(), 2);
    assert!(blobs.iter().all(|blob| blob.path == ATTACHMENT));
    assert!(
        blobs.iter().any(
            |blob| blob.size == 224 && blob.sha256 == format!("{:x}", Sha256::digest([1; 224]))
        )
    );
    assert!(
        blobs.iter().any(
            |blob| blob.size == 256 && blob.sha256 == format!("{:x}", Sha256::digest([2; 256]))
        )
    );
    assert_eq!(git_test(root, &["rev-parse", "HEAD"]), local);
    assert!(git_test(root, &["status", "--porcelain"]).is_empty());

    let with_unrelated_blob = payload_commit(root, "synthetic.md", &[3; 256]);
    assert!(inspect_blobs(root, &with_unrelated_blob, &published, 32).is_err());
}

#[test]
fn hs2_vyptn0_review_paths_cannot_expand_into_lfs_globs() {
    assert!(attachment_path_supported(ATTACHMENT));
    for path in [
        ATTACHMENT.replace("receipt.bin", "record,other.bin"),
        ATTACHMENT.replace("receipt.bin", "record*.bin"),
        ATTACHMENT.replace("receipt.bin", "record[ab].bin"),
        ATTACHMENT.replace("receipt.bin", "../record.bin"),
        String::from("attachments/receipt.bin"),
    ] {
        assert!(!attachment_path_supported(&path), "{path}");
    }
}

#[test]
fn hs2_vyptn0_ref_transaction_guards_head_and_preserves_a_dirty_tree() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git_test(root, &["init", "-b", "main"]);
    let old = payload_commit(root, ATTACHMENT, b"original bytes");
    git_test(root, &["switch", "-c", "reviewed"]);
    let new = payload_commit(root, ATTACHMENT, b"new representation");
    git_test(root, &["switch", "main"]);
    git_test(root, &["branch", "other", &old]);

    let transaction =
        ref_update::PreparedRefUpdate::start(root, "refs/heads/main", &old, &new).unwrap();
    assert!(git::run_at(root, &["symbolic-ref", "HEAD", "refs/heads/other"]).is_err());
    assert!(git::run_at(root, &["update-ref", "refs/heads/main", &new, &old]).is_err());
    fs::write(root.join(ATTACHMENT), b"late edit").unwrap();
    assert!(git::run_at(root, &["read-tree", "-m", "-u", &old, &new]).is_err());
    drop(transaction);
    assert_eq!(git_test(root, &["rev-parse", "HEAD"]), old);
    assert_eq!(fs::read(root.join(ATTACHMENT)).unwrap(), b"late edit");

    fs::write(root.join(ATTACHMENT), b"original bytes").unwrap();
    git_test(root, &["switch", "other"]);
    assert!(ref_update::PreparedRefUpdate::start(root, "refs/heads/main", &old, &new).is_err());
    assert_eq!(
        git_test(root, &["symbolic-ref", "HEAD"]),
        "refs/heads/other"
    );
    git_test(root, &["switch", "main"]);
    let transaction =
        ref_update::PreparedRefUpdate::start(root, "refs/heads/main", &old, &new).unwrap();
    git_test(root, &["read-tree", "-m", "-u", &old, &new]);
    transaction.commit().unwrap();
    assert_eq!(git_test(root, &["rev-parse", "HEAD"]), new);
    assert!(git_test(root, &["status", "--porcelain"]).is_empty());
}

#[test]
fn hs2_vyptn0_effective_publication_refuses_redirects_and_forced_refspecs() {
    use crate::{FsStore, StoreMetadata};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("tickets");
    let remote = directory.path().join("origin.git");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&remote).unwrap();
    git_test(&root, &["init", "-b", "main"]);
    git_test(&remote, &["init", "--bare", "-b", "main"]);
    FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
    git_test(&root, &["add", "--", ".gitignore", "hotsheet-store.json"]);
    git_test(
        &root,
        &["commit", "-m", "Initialize synthetic ticket store"],
    );
    let head = git_test(&root, &["rev-parse", "HEAD"]);
    let url = url::Url::from_file_path(&remote).unwrap();
    git_test(&root, &["remote", "add", "origin", url.as_str()]);
    git_test(&root, &["remote", "add", "alternate", url.as_str()]);
    git_test(&root, &["push", "-u", "origin", "main"]);
    let branch = "refs/heads/main";
    let review = || publication::review(&root, branch, "origin", branch);
    assert!(review().is_ok());
    for (configured, expected) in [
        (
            "https://review-user:review-pass@example.invalid/store.git?fixture=secret#fragment",
            "https://example.invalid/store.git",
        ),
        ("ssh:opaque", "Configured Git repository"),
    ] {
        git_test(
            &root,
            &["remote", "set-url", "--push", "origin", configured],
        );
        assert_eq!(review().unwrap().safe_destination(), expected);
    }
    git_test(
        &root,
        &["config", "--local", "--unset", "remote.origin.pushurl"],
    );
    for (key, value) in [
        ("branch.main.pushRemote", "alternate"),
        ("remote.origin.mirror", "true"),
        ("push.followTags", "true"),
        ("push.default", "matching"),
        ("remote.origin.push", "+refs/heads/main:refs/heads/main"),
        ("remote.origin.push", "refs/heads/main:refs/heads/another"),
    ] {
        git_test(&root, &["config", "--local", key, value]);
        assert!(review().is_err(), "{key}={value}");
        git_test(&root, &["config", "--local", "--unset", key]);
    }
    git_test(
        &root,
        &[
            "config",
            "--local",
            "remote.origin.push",
            "HEAD:refs/heads/main",
        ],
    );
    assert!(review().is_ok());
    git_test(
        &root,
        &[
            "config",
            "--local",
            "--add",
            "remote.origin.push",
            "refs/heads/main:refs/heads/another",
        ],
    );
    assert!(review().is_err());
    assert_eq!(git_test(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(git_test(&remote, &["rev-parse", "HEAD"]), head);
    assert!(git_test(&root, &["status", "--porcelain"]).is_empty());
}

#[cfg(unix)]
#[test]
#[ignore = "requires the official Git LFS executable; run with the native attachment-repair fixture"]
fn hs2_vyptn0_real_bare_remote_repair_preserves_history_payloads_and_backup() {
    use crate::store::{FsStore, StoreMetadata};
    use crate::sync::{SyncLimits, SyncReport, sync_once_with};
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("tickets");
    let remote = directory.path().join("origin.git");
    let backup = directory.path().join("backup.git");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&remote).unwrap();
    git_test(&root, &["init", "-b", "main"]);
    git_test(&remote, &["init", "--bare", "-b", "main"]);
    FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
    git_test(&root, &["add", "-A"]);
    git_test(
        &root,
        &["commit", "-m", "Initialize synthetic ticket store"],
    );
    let published = git_test(&root, &["rev-parse", "HEAD"]);
    let url = url::Url::from_file_path(&remote).unwrap();
    git_test(&root, &["remote", "add", "origin", url.as_str()]);
    git_test(&root, &["push", "-u", "origin", "main"]);
    let publication_url = format!(
        "{}./origin.git",
        url.as_str().strip_suffix("origin.git").unwrap()
    );
    git_test(
        &root,
        &["remote", "set-url", "--push", "origin", &publication_url],
    );
    git_test(&root, &["lfs", "install", "--local", "--skip-repo"]);

    let configured_hooks = directory.path().join("configured-hooks");
    fs::create_dir(&configured_hooks).unwrap();
    git_test(
        &root,
        &[
            "config",
            "--local",
            "core.hooksPath",
            configured_hooks.to_str().unwrap(),
        ],
    );
    let pre_push = configured_hooks.join("pre-push");
    let host_hook = b"#!/bin/sh\nprintf 'configured hook ran\\n' > \"$(dirname \"$0\")/ran\"\n";
    fs::write(&pre_push, host_hook).unwrap();
    fs::set_permissions(&pre_push, fs::Permissions::from_mode(0o700)).unwrap();

    let hook = remote.join("hooks/pre-receive");
    fs::write(&hook, r#"#!/bin/sh
set -eu
while read -r old new ref; do
  if git rev-list --objects --no-object-names "$new" --not --all | git cat-file --batch-check='%(objecttype) %(objectsize)' | awk '$1 == "blob" && $2 > 1024 { exit 1 }'; then
    continue
  fi
  echo 'synthetic rejection: oversized Git blob' >&2
  exit 1
done
"#).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    let unrelated = payload_commit(&root, "synthetic.md", b"Unrelated unpublished bytes");
    let first = payload_commit(&root, ATTACHMENT, &[3; 4097]);
    let second = payload_commit(&root, ATTACHMENT, &[4; 4098]);
    let limits = SyncLimits {
        oversized_bytes: 1024,
        ..SyncLimits::default()
    };
    assert_eq!(sync_once_with(&root, limits), SyncReport::Rejected);
    let hook_result = configured_hooks.join("ran");
    assert!(hook_result.is_file());
    fs::remove_file(&hook_result).unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    let configuration = fs::read(root.join(".git/config")).unwrap();
    assert!(!root.join(".git/lfs").exists());
    let review = preview_attachment_repair(&root, &backup).unwrap();
    assert_eq!(review.inventory.range.local_head, second);
    assert_eq!(review.inventory.range.upstream_head, published);
    assert_eq!(review.converted.len(), 2);
    assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    assert_eq!(fs::read(root.join(".git/config")).unwrap(), configuration);
    assert!(!root.join(".git/lfs").exists());
    let learned_access = format!("lfs.{}.access", url.as_str());
    git_test(&root, &["config", "--local", &learned_access, "basic"]);
    assert_eq!(
        preview_attachment_repair(&root, &backup)
            .unwrap()
            .confirmation,
        review.confirmation
    );
    git_test(&root, &["config", "--local", "--unset", &learned_access]);
    assert!(!backup.exists());
    assert!(apply_attachment_repair(&root, &backup, &review.confirmation, false).is_err());
    assert!(apply_attachment_repair(&root, &backup, "stale review", true).is_err());
    assert_eq!(git_test(&root, &["rev-parse", "HEAD"]), second);
    assert_eq!(git_test(&remote, &["rev-parse", "HEAD"]), published);
    assert!(!backup.exists());

    let unsupported_mirror = directory.path().join("unsupported-backup.git");
    let bad_lfs =
        url::Url::from_file_path(directory.path().join("unsupported-lfs-endpoint")).unwrap();
    git_test(
        &root,
        &["config", "--local", "lfs.pushurl", bad_lfs.as_str()],
    );
    assert_ne!(
        preview_attachment_repair(&root, &backup)
            .unwrap()
            .confirmation,
        review.confirmation
    );
    let unsupported = preview_attachment_repair(&root, &unsupported_mirror).unwrap();
    assert!(
        apply_attachment_repair(&root, &unsupported_mirror, &unsupported.confirmation, true)
            .unwrap_err()
            .to_string()
            .contains("did not accept the reviewed objects")
    );
    assert_eq!(
        git_test(&unsupported_mirror, &["rev-parse", "HEAD"]),
        second
    );
    assert_eq!(git_test(&root, &["rev-parse", "HEAD"]), second);
    assert_eq!(git_test(&remote, &["rev-parse", "HEAD"]), published);
    assert_eq!(fs::read(root.join(ATTACHMENT)).unwrap(), vec![4; 4098]);
    assert!(!repair_pending(&root));
    git_test(&root, &["config", "--local", "--unset", "lfs.pushurl"]);

    git_test(
        &root,
        &["commit", "--allow-empty", "-m", "Concurrent local change"],
    );
    let changed = git_test(&root, &["rev-parse", "HEAD"]);
    assert!(apply_attachment_repair(&root, &backup, &review.confirmation, true).is_err());
    assert_eq!(git_test(&root, &["rev-parse", "HEAD"]), changed);
    assert!(!backup.exists());
    git_test(&root, &["update-ref", "HEAD", &second, &changed]);

    git_test(
        &remote,
        &["update-ref", "-d", "refs/heads/main", &published],
    );
    assert!(apply_attachment_repair(&root, &backup, &review.confirmation, true).is_err());
    assert_eq!(git_test(&root, &["rev-parse", "HEAD"]), second);
    assert!(!backup.exists());
    git_test(&remote, &["update-ref", "refs/heads/main", &published]);

    let applied = apply_attachment_repair(&root, &backup, &review.confirmation, true).unwrap();
    assert_eq!(applied.old_head, second);
    assert_eq!(applied.new_head, review.candidate_head);
    assert_eq!(git_test(&remote, &["rev-parse", "HEAD"]), published);
    assert_eq!(git_test(&backup, &["rev-parse", "HEAD"]), second);
    assert_eq!(
        blob_digest(
            &backup,
            &git_test(&backup, &["rev-parse", &format!("{first}:{ATTACHMENT}")])
        )
        .unwrap(),
        (4097, format!("{:x}", Sha256::digest([3; 4097])))
    );
    assert!(!backup.join("objects/info/alternates").exists());
    assert_eq!(fs::read(root.join(ATTACHMENT)).unwrap(), vec![4; 4098]);
    assert_eq!(fs::read(&pre_push).unwrap(), host_hook);
    assert_eq!(fs::read_dir(&configured_hooks).unwrap().count(), 1);
    let status = git_test(&root, &["status", "--porcelain"]);
    assert!(
        status.is_empty(),
        "after adoption: {status:?}; tracked changes: {}; attachment attributes: {}",
        git_test(&root, &["diff", "--name-status"]),
        git_test(&root, &["check-attr", "--all", "--", ATTACHMENT])
    );
    let new_parent = git_test(&root, &["rev-parse", "HEAD~2"]);
    let changes = git_test(&root, &["diff", "--name-only", &unrelated, &new_parent]);
    assert!(
        changes.is_empty() || changes == ".gitattributes",
        "{changes}"
    );
    assert_eq!(
        fs::read(root.join("synthetic.md")).unwrap(),
        b"Unrelated unpublished bytes"
    );

    assert_eq!(
        sync_once_with(&root, limits),
        SyncReport::Synced {
            pulled: false,
            pushed: true
        }
    );
    assert_eq!(fs::read(&hook_result).unwrap(), b"configured hook ran\n");
    assert_eq!(fs::read(&pre_push).unwrap(), host_hook);
    assert_eq!(
        git_test(&remote, &["rev-parse", "HEAD"]),
        review.candidate_head
    );
    git_test(
        &remote,
        &["merge-base", "--is-ancestor", &published, "HEAD"],
    );
    let reader = directory.path().join("reader");
    git_test(
        directory.path(),
        &[
            "clone",
            "--no-local",
            "--no-checkout",
            url.as_str(),
            reader.to_str().unwrap(),
        ],
    );
    assert!(!reader.join(".git/lfs/objects").exists());
    git_test(&reader, &["lfs", "install", "--local", "--skip-repo"]);
    git_test(&reader, &["checkout", "--force", "HEAD", "--", "."]);
    assert_eq!(fs::read(reader.join(ATTACHMENT)).unwrap(), vec![4; 4098]);
    git_test(&reader, &["checkout", "--detach", "HEAD^"]);
    assert_eq!(fs::read(reader.join(ATTACHMENT)).unwrap(), vec![3; 4097]);
}

#[cfg(unix)]
#[test]
#[ignore = "requires the official Git LFS executable; run with the native attachment-repair fixture"]
fn hs2_vyptn0_mirror_restores_preexisting_unpublished_lfs_bytes() {
    use crate::store::{FsStore, StoreMetadata};
    use crate::sync::SyncReport;
    use crate::sync_health::{CycleDetail, OversizedObject, record_outcome};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("tickets");
    let remote = directory.path().join("origin.git");
    let backup = directory.path().join("backup.git");
    let reader = directory.path().join("reader");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&remote).unwrap();
    git_test(&root, &["init", "-b", "main"]);
    git_test(&remote, &["init", "--bare", "-b", "main"]);
    FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
    git_test(&root, &["lfs", "install", "--local", "--skip-repo"]);
    git_test(&root, &["lfs", "track", "published.bin", "retained.bin"]);
    git_test(
        &root,
        &[
            "add",
            "--",
            ".gitignore",
            ".gitattributes",
            "hotsheet-store.json",
        ],
    );
    let published = payload_commit(&root, "published.bin", &[1; 211]);
    let remote_url = url::Url::from_file_path(&remote).unwrap();
    git_test(&root, &["remote", "add", "origin", remote_url.as_str()]);
    git_test(&root, &["push", "-u", "origin", "main"]);
    let retained = [2; 237];
    let historical = payload_commit(&root, "retained.bin", &retained);
    git_test(&root, &["rm", "--", "retained.bin"]);
    git_test(&root, &["commit", "-m", "Remove historical LFS fixture"]);
    let before = payload_commit(&root, ATTACHMENT, &[3; 4097]);
    record_outcome(
        &root,
        SyncReport::Rejected,
        CycleDetail {
            oversized: vec![OversizedObject {
                path: ATTACHMENT.into(),
                bytes: 4097,
                limit_bytes: 1024,
            }],
            ..CycleDetail::default()
        },
    );
    let lfs_path = |git: &Path, oid: &str| {
        git.join("lfs/objects")
            .join(&oid[..2])
            .join(&oid[2..4])
            .join(oid)
    };
    let digest = format!("{:x}", Sha256::digest(retained));
    let published_digest = format!("{:x}", Sha256::digest([1; 211]));
    assert!(lfs_path(&root.join(".git"), &digest).is_file());
    assert!(!lfs_path(&remote, &digest).exists());
    let review = preview_attachment_repair(&root, &backup).unwrap();
    assert!(!backup.exists());
    let source = lfs_path(&root.join(".git"), &digest);
    let held = directory.path().join("held-payload");
    fs::rename(&source, &held).unwrap();
    let error = apply_attachment_repair(&root, &backup, &review.confirmation, true).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("pre-existing unpublished Git LFS object")
    );
    assert!(!backup.exists());
    assert_eq!(git_test(&root, &["rev-parse", "HEAD"]), before);
    fs::rename(&held, &source).unwrap();
    let applied = apply_attachment_repair(&root, &backup, &review.confirmation, true).unwrap();
    assert_eq!(applied.old_head, before);
    assert_eq!(git_test(&remote, &["rev-parse", "HEAD"]), published);
    assert!(!lfs_path(&backup, &published_digest).exists());
    assert_eq!(
        fs::read(lfs_path(&backup, &digest))
            .expect("independent backup retains the historical LFS bytes"),
        retained
    );
    let backup_url = url::Url::from_file_path(&backup).unwrap();
    git_test(
        directory.path(),
        &[
            "clone",
            "--no-local",
            "--no-checkout",
            backup_url.as_str(),
            reader.to_str().unwrap(),
        ],
    );
    git_test(&reader, &["lfs", "install", "--local", "--skip-repo"]);
    git_test(
        &reader,
        &[
            "lfs",
            "fetch",
            "--include=retained.bin",
            "origin",
            &historical,
        ],
    );
    git::run(
        git::command_in(&reader)
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .args(["checkout", "--detach", &historical]),
    )
    .unwrap();
    git_test(&reader, &["lfs", "checkout", "retained.bin"]);
    assert_eq!(fs::read(reader.join("retained.bin")).unwrap(), retained);
}
