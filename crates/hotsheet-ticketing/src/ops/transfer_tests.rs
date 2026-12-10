//! HS2-52EM6V: a cross-store copy or move commits the attachments it carries in each
//! store's own commit, and a failure part-way never leaves one ULID live in two stores
//! (`docs/02` §2.13). Local-only Git stores, synthetic content only.

use std::path::Path;

use super::*;
use crate::store::StoreMetadata;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = crate::git::command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// A store that is its own local-only Git repository, with everything committed.
fn repo_store(prefix: &str) -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(
        dir.path(),
        &["config", "user.email", "synthetic@example.test"],
    );
    git(dir.path(), &["config", "user.name", "Synthetic"]);
    let store = FsStore::init(dir.path(), &StoreMetadata::new(prefix)).unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "init"]);
    (dir, store)
}

fn clean(store: &FsStore) -> String {
    git(
        store.root(),
        &["status", "--porcelain", "--untracked-files=all"],
    )
}

fn ticket_with_attachment(store: &FsStore) -> (Ulid, Ulid) {
    let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
    create(
        store,
        id,
        "HS",
        Timestamp::new("2026-12-01T00:00:00Z"),
        NewTicket {
            title: "carries a file".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let attachment = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
    store
        .write_attachment(
            &id,
            attachment,
            Timestamp::new("2026-12-01T00:01:00Z"),
            "proof.txt",
            b"synthetic proof",
        )
        .unwrap();
    assert_eq!(clean(store), "", "the fixture starts committed");
    (id, attachment)
}

fn in_head(store: &FsStore, path: &Path) -> bool {
    let relative = path.strip_prefix(store.root()).unwrap();
    !git(
        store.root(),
        &[
            "ls-tree",
            "-r",
            "--name-only",
            "HEAD",
            "--",
            relative.to_str().unwrap(),
        ],
    )
    .trim()
    .is_empty()
}

#[test]
fn hs2_52em6v_a_copy_commits_its_attachments_with_the_new_ticket() {
    let (_s, src) = repo_store("HS");
    let (_d, dest) = repo_store("SEC");
    let (id, attachment) = ticket_with_attachment(&src);
    let new_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB7").unwrap();
    copy_ticket(
        &src,
        &dest,
        &id,
        new_id,
        Timestamp::new("2026-12-01T00:02:00Z"),
    )
    .unwrap();
    assert_eq!(clean(&dest), "", "the destination is committed");
    assert_eq!(clean(&src), "", "the source is untouched");
    let file = dest
        .attachment_dir(&new_id)
        .join(attachment.to_string())
        .join("proof.txt");
    assert!(
        in_head(&dest, &file),
        "the attachment is in the destination's HEAD"
    );
    assert!(in_head(&dest, &dest.ticket_path(&new_id)));
}

/// HS2-TM3JDS: a move records the destination's instance id, assigning one to a legacy
/// destination (committed with it), and never a filesystem path.
#[test]
fn hs2_tm3jds_a_move_records_the_destination_instance_id_not_a_path() {
    let (_s, src) = repo_store("HS");
    let (_d, dest) = repo_store("SEC");
    // A legacy destination without an identity.
    let metadata_path = dest.root().join("hotsheet-store.json");
    let mut legacy: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&metadata_path).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("instanceId");
    std::fs::write(&metadata_path, format!("{legacy:#}\n")).unwrap();
    git(dest.root(), &["commit", "-q", "-am", "legacy metadata"]);
    assert_eq!(dest.metadata().unwrap().instance_id, None);
    let (id, _) = ticket_with_attachment(&src);
    let out = move_ticket(&src, &dest, &id, Timestamp::new("2026-12-01T00:02:00Z")).unwrap();
    let instance = dest
        .metadata()
        .unwrap()
        .instance_id
        .expect("assigned by the move");
    assert_eq!(
        out.tombstone.moved_to_store.as_deref(),
        Some(instance.as_str())
    );
    let stored = src.read_ticket(&id).unwrap().moved_to_store.unwrap();
    assert_eq!(stored, instance);
    let root = dest.root().display().to_string();
    assert!(!stored.contains('/') && !stored.contains('\\') && !root.contains(&stored));
    assert_eq!(clean(&dest), "", "the assigned identity is committed");
}

#[test]
fn hs2_52em6v_a_move_commits_the_attachments_and_their_removal() {
    let (_s, src) = repo_store("HS");
    let (_d, dest) = repo_store("SEC");
    let (id, attachment) = ticket_with_attachment(&src);
    let source_file = src
        .attachment_dir(&id)
        .join(attachment.to_string())
        .join("proof.txt");
    assert!(in_head(&src, &source_file));
    move_ticket(&src, &dest, &id, Timestamp::new("2026-12-01T00:02:00Z")).unwrap();
    assert_eq!(clean(&dest), "", "the destination is committed");
    assert_eq!(
        clean(&src),
        "",
        "the source tombstone and removal are committed"
    );
    let dest_file = dest
        .attachment_dir(&id)
        .join(attachment.to_string())
        .join("proof.txt");
    assert!(in_head(&dest, &dest_file));
    assert!(
        !in_head(&src, &source_file),
        "the removal is in the source's HEAD"
    );
    assert_eq!(src.read_ticket(&id).unwrap().status, Status::Moved);
}

/// A move that cannot copy its attachments writes no destination ticket, so the ULID
/// stays live in the source alone; a file already at the destination path is kept.
#[test]
fn hs2_52em6v_an_attachment_copy_failure_leaves_one_live_ticket() {
    let (_s, src) = repo_store("HS");
    let (_d, dest) = repo_store("SEC");
    let (id, _) = ticket_with_attachment(&src);
    // Something that is not a directory already holds the destination attachment path.
    let blocker = dest.attachment_dir(&id);
    std::fs::create_dir_all(blocker.parent().unwrap()).unwrap();
    std::fs::write(&blocker, b"not a directory").unwrap();
    let error = move_ticket(&src, &dest, &id, Timestamp::new("2026-12-01T00:02:00Z"));
    assert!(error.is_err());
    assert!(!dest.ticket_path(&id).exists(), "no destination ticket");
    assert!(dest.read_ticket(&id).is_err());
    let source = src.read_ticket(&id).unwrap();
    assert_ne!(source.status, Status::Moved, "the source stays live");
    assert!(
        src.attachment_dir(&id).is_dir(),
        "the source keeps its attachments"
    );
    assert_eq!(std::fs::read(&blocker).unwrap(), b"not a directory");

    let new_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB7").unwrap();
    let blocker = dest.attachment_dir(&new_id);
    std::fs::write(&blocker, b"not a directory").unwrap();
    assert!(
        copy_ticket(
            &src,
            &dest,
            &id,
            new_id,
            Timestamp::new("2026-12-01T00:03:00Z")
        )
        .is_err()
    );
    assert!(!dest.ticket_path(&new_id).exists(), "no half-made copy");
}

/// A move whose tombstone cannot be written takes the destination copy back out, so the
/// ULID is never live in both stores.
#[cfg(unix)]
#[test]
fn hs2_52em6v_a_tombstone_failure_takes_the_destination_back_out() {
    use std::os::unix::fs::PermissionsExt;

    let (_s, src) = repo_store("HS");
    let (_d, dest) = repo_store("SEC");
    let (id, _) = ticket_with_attachment(&src);
    let shard = src.ticket_path(&id).parent().unwrap().to_path_buf();
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o500)).unwrap();
    let result = move_ticket(&src, &dest, &id, Timestamp::new("2026-12-01T00:02:00Z"));
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.is_err(), "the tombstone write fails");
    assert!(
        !dest.ticket_path(&id).exists(),
        "the destination copy is gone"
    );
    assert!(!dest.attachment_dir(&id).exists(), "its attachments too");
    assert_ne!(src.read_ticket(&id).unwrap().status, Status::Moved);
    assert!(src.attachment_dir(&id).is_dir());
    assert_eq!(
        clean(&dest),
        "",
        "nothing of the failed move is left to commit"
    );
}
