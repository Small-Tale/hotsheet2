//! Adopt a verified candidate with the same write/sync lock order as compaction.

use super::candidate::PreparedCandidate;
use super::ref_update::PreparedRefUpdate;
use super::{
    AttachmentRepairBlob, AttachmentRepairError, AttachmentRepairInventory, Result,
    dedicated_clean_root, git_with_isolated_lfs_hooks, object_id, read_git, read_range,
    read_with_scratch_lfs, unavailable,
};
use crate::git;
use crate::store::{
    NOTE_MUTATION_LOCK_FILE, lock_git_transaction, lock_history_sync, lock_note_mutation,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

const JOURNAL: &str = "hotsheet-attachment-repair.json";
pub(crate) const INTERRUPTED: &str =
    "an unpublished attachment repair was interrupted; recover the local checkout before syncing";
pub(crate) const RECOVERY_ACTION: &str = "Run `hotsheet-cli sync --recover-attachment-repair` on the affected store. Keep the mirror backup until recovery is confirmed.";

#[derive(Debug, Clone, Serialize)]
pub struct AttachmentRepairApplied {
    pub old_head: String,
    pub new_head: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    branch: String,
    old: String,
    new: String,
    old_tree: String,
    new_tree: String,
}

fn git_dir(root: &Path) -> Result<PathBuf> {
    git::absolute_git_dir(root)?.ok_or(AttachmentRepairError::Unavailable(
        "Could not locate the store's private Git directory.",
    ))
}

pub(super) fn pending(root: &Path) -> bool {
    git::absolute_git_dir(root)
        .ok()
        .flatten()
        .is_some_and(|path| path.join(JOURNAL).symlink_metadata().is_ok())
}

pub(super) fn backup_destination(root: &Path, backup: &Path) -> Result<PathBuf> {
    let (parent, name) =
        backup
            .parent()
            .zip(backup.file_name())
            .ok_or(AttachmentRepairError::Unavailable(
                "Choose a new mirror backup directory outside the ticket store.",
            ))?;
    if !backup.is_absolute() {
        return unavailable("Choose an absolute backup path outside the ticket store.");
    }
    let parent = hotsheet_sync::paths::canonicalize(parent)?;
    let git_root = hotsheet_sync::paths::canonicalize(&git_dir(root)?)?;
    let backup = parent.join(name);
    if !parent.is_dir()
        || backup.starts_with(root)
        || backup.starts_with(git_root)
        || backup.symlink_metadata().is_ok()
    {
        return unavailable(
            "Choose a new mirror backup directory outside the ticket store and its Git directory.",
        );
    }
    Ok(backup)
}

fn default_lfs_storage(root: &Path) -> Result<PathBuf> {
    let git_root = hotsheet_sync::paths::canonicalize(&git_dir(root)?)?;
    let expected = git_root.join("lfs");
    let configured = match git::run_at(root, &["config", "--get", "lfs.storage"]) {
        Ok(output) => git_root.join(hotsheet_sync::paths::from_git(
            output.stdout_lossy().trim_end_matches(['\n', '\r']),
        )),
        Err(error) if error.output().and_then(|output| output.status.code()) == Some(1) => {
            expected.clone()
        }
        Err(_) => {
            return unavailable("Could not check the store's configured Git LFS object directory.");
        }
    };
    if configured != expected {
        return unavailable(
            "Configure Git LFS locally for this dedicated store with its default object directory, then open a fresh review.",
        );
    }
    Ok(expected.join("objects"))
}

pub(super) fn verify_destination(
    root: &Path,
    inventory: &AttachmentRepairInventory,
) -> Result<String> {
    let range = &inventory.range;
    let publication = super::publication::review(
        root,
        &range.branch,
        &range.publication_remote,
        &range.publication_ref,
    )?;
    if publication != range.publication {
        return unavailable("The configured publication destination changed. Open a fresh review.");
    }
    default_lfs_storage(root)?;
    let filter = read_git(
        root,
        &["config", "--get", "filter.lfs.process"],
        "Configure Git LFS locally for this dedicated store before reviewing attachment repair.",
    )?;
    if filter.trim_end_matches(['\n', '\r']) != "git-lfs filter-process" {
        return unavailable(
            "Configure Git LFS locally for this dedicated store with its default filter, then open a fresh review.",
        );
    }
    let lfs = read_with_scratch_lfs(
        root,
        &["lfs", "env"],
        "Git LFS is unavailable on the store host.",
    )?;
    // `git lfs env` shows download endpoints. The configuration also describes
    // an independent upload URL, custom transfers, and URL rewriting.
    let lfs_config = read_git(
        root,
        &[
            "config",
            "--null",
            "--get-regexp",
            r"^(filter\.lfs\.|lfs\.|remote\.(lfsdefault|lfspushdefault|.*\.(lfsurl|lfspushurl))$|url\..*\.(insteadof|pushinsteadof)$)",
        ],
        "Could not verify the configured Git LFS upload settings.",
    )?;
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    let mut add = |value: &[u8]| {
        digest.update((value.len() as u64).to_le_bytes());
        digest.update(value);
    };
    add(b"git-remote");
    add(publication.fingerprint().as_bytes());
    add(b"lfs-endpoints");
    for line in lfs
        .lines()
        .filter(|line| line.starts_with("Endpoint") || line.starts_with("  SSH="))
    {
        // LFS learns authentication mode at the endpoint without changing the destination.
        add(line
            .split_once(" (auth=")
            .map_or(line, |(endpoint, _)| endpoint)
            .as_bytes());
    }
    add(b"git-lfs-configuration");
    for entry in lfs_config.split_terminator('\0') {
        let key = entry.split_once('\n').map_or(entry, |(key, _)| key);
        if !key.starts_with("lfs.") || !(key.ends_with(".access") || key.ends_with(".locksverify"))
        {
            add(entry.as_bytes());
        }
    }
    add(b"repository-lfs-configuration");
    let repository_config = root.join(".lfsconfig");
    match repository_config.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => {
            const MAX_LFS_CONFIG_BYTES: u64 = 64 * 1024;
            let mut input = Vec::new();
            File::open(repository_config)?
                .take(MAX_LFS_CONFIG_BYTES + 1)
                .read_to_end(&mut input)?;
            if input.len() as u64 > MAX_LFS_CONFIG_BYTES {
                return unavailable("The store's LFS configuration is too large to review.");
            }
            add(&input);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return unavailable("Could not review the store's LFS configuration file."),
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[derive(Serialize)]
struct MirrorReview<'a> {
    inventory: &'a AttachmentRepairInventory,
    candidate_head: &'a str,
    candidate_tree: &'a str,
    converted: &'a [AttachmentRepairBlob],
    existing_unpublished_lfs: &'a BTreeMap<String, u64>,
}

fn make_backup(
    root: &Path,
    backup: &Path,
    inventory: &AttachmentRepairInventory,
    candidate: &PreparedCandidate,
) -> Result<()> {
    fs::create_dir(backup)?;
    git::run(
        git::command_in(root)
            .args(["clone", "--no-local", "--mirror", "--"])
            .arg(hotsheet_sync::paths::simplified(root).as_os_str())
            .arg(hotsheet_sync::paths::simplified(backup).as_os_str()),
    )
    .map_err(|_| {
        AttachmentRepairError::Unavailable(
            "Could not finish the independent mirror. No history was adopted.",
        )
    })?;
    let backed_up = read_git(
        backup,
        &["rev-parse", &inventory.range.branch],
        "The independent mirror could not verify the old branch.",
    )?;
    if backed_up.trim() != inventory.range.local_head
        || backup.join("objects/info/alternates").exists()
        || !git::succeeds_at(backup, &["fsck", "--connectivity-only"])
    {
        return unavailable(
            "The mirror failed its independent recovery checks. No history was adopted.",
        );
    }
    for blob in &candidate.converted {
        if super::blob_digest(backup, &blob.object_id)? != (blob.size, blob.sha256.clone()) {
            return unavailable(
                "The mirror did not retain a reviewed attachment digest. No history was adopted.",
            );
        }
    }
    if !candidate.existing_lfs.is_empty() {
        let media = default_lfs_storage(root)?;
        let backup_media = backup.join("lfs/objects");
        for (digest, size) in &candidate.existing_lfs {
            let source = existing_lfs_source(&media, digest, *size)?;
            copy_verified_payload(&source, backup, &backup_media, digest, *size)?;
        }
    }
    let mut manifest = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(backup.join("hotsheet-attachment-repair-review.json"))?;
    let review = MirrorReview {
        inventory,
        candidate_head: &candidate.head,
        candidate_tree: &candidate.tree,
        converted: &candidate.converted,
        existing_unpublished_lfs: &candidate.existing_lfs,
    };
    serde_json::to_writer_pretty(&mut manifest, &review).map_err(io::Error::other)?;
    manifest.write_all(b"\n")?;
    manifest.sync_all()?;
    Ok(())
}

fn upload_reviewed_payloads(
    root: &Path,
    remote: &str,
    candidate: &PreparedCandidate,
) -> Result<()> {
    let ids = candidate
        .converted
        .iter()
        .map(|payload| payload.sha256.as_str())
        .collect::<BTreeSet<_>>();
    let mut input = tempfile::tempfile()?;
    for oid in ids {
        writeln!(input, "{oid}")?;
    }
    input.rewind()?;
    // Use the source's normal LFS storage. A command-line storage override can
    // propagate into a local standalone transfer and redirect the receiver's writes.
    git::run(
        git::command_in(root)
            .args(["lfs", "push", "--object-id", remote, "--stdin"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::from(input)),
    )
    .map_err(|_| AttachmentRepairError::Unavailable("The configured Git LFS endpoint did not accept the reviewed objects. Retain the mirror; check LFS access and collaborator support, choose an LFS-capable remote, or export the originals for smaller replacements."))?;
    Ok(())
}

fn object_path(media: &Path, digest: &str) -> PathBuf {
    media.join(&digest[..2]).join(&digest[2..4]).join(digest)
}

fn existing_lfs_source(media: &Path, digest: &str, size: u64) -> Result<PathBuf> {
    let source = object_path(media, digest);
    let canonical = hotsheet_sync::paths::canonicalize(&source).ok();
    if canonical.as_ref() != Some(&source)
        || !source
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == size)
    {
        return unavailable(
            "A pre-existing unpublished Git LFS object is missing from this store's verified cache. Restore it from a trusted copy before reviewing the repair.",
        );
    }
    Ok(source)
}

pub(super) fn verify_existing_lfs(root: &Path, objects: &BTreeMap<String, u64>) -> Result<()> {
    if !objects.is_empty() {
        let media = default_lfs_storage(root)?;
        for (digest, size) in objects {
            existing_lfs_source(&media, digest, *size)?;
        }
    }
    Ok(())
}

fn copy_verified_payloads(media: &Path, candidate: &PreparedCandidate, root: &Path) -> Result<()> {
    let git_root = hotsheet_sync::paths::canonicalize(&git_dir(root)?)?;
    let source = candidate.workspace.repository.join(".git/lfs/objects");
    for payload in &candidate.converted {
        copy_verified_payload(
            &object_path(&source, &payload.sha256),
            &git_root,
            media,
            &payload.sha256,
            payload.size,
        )?;
    }
    Ok(())
}

fn copy_verified_payload(
    source: &Path,
    root: &Path,
    media: &Path,
    digest: &str,
    size: u64,
) -> Result<()> {
    let target = object_path(media, digest);
    let parent = target.parent().unwrap();
    // Create one directory at a time; refuse existing symlinks before following them.
    let mut current = root.to_path_buf();
    for part in parent
        .strip_prefix(root)
        .map_err(|_| {
            AttachmentRepairError::Unavailable("The LFS object directory is outside this store.")
        })?
        .components()
    {
        current.push(part);
        match fs::create_dir(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        if !fs::symlink_metadata(&current)?.is_dir() {
            return unavailable("An LFS object directory is not a real directory.");
        }
    }
    if target
        .symlink_metadata()
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    {
        let mut original = File::open(source)?;
        let mut working = tempfile::NamedTempFile::new_in(parent)?;
        io::copy(&mut original, &mut working)?;
        working.as_file().sync_all()?;
        let verified = crate::repository_compaction::file_hash(working.path()).ok();
        if verified != Some((size, digest.to_owned())) {
            return unavailable("An LFS object did not match its reviewed size and digest.");
        }
        match working.persist_noclobber(&target) {
            Ok(_) => return Ok(()),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.error.into()),
        }
    }
    if !fs::symlink_metadata(&target)?.is_file()
        || crate::repository_compaction::file_hash(&target).ok() != Some((size, digest.to_owned()))
    {
        return unavailable("The LFS cache did not retain a verified attachment payload.");
    }
    Ok(())
}

fn note_lock_ready(root: &Path) -> bool {
    // Never populate managed ignores as a side effect of a reviewed history action.
    git::succeeds_at(root, &["check-ignore", "-q", "--", NOTE_MUTATION_LOCK_FILE])
        && root
            .join(NOTE_MUTATION_LOCK_FILE)
            .symlink_metadata()
            .map_or_else(
                |error| error.kind() == io::ErrorKind::NotFound,
                |metadata| metadata.is_file(),
            )
}

fn read_tree(root: &Path, old: &str, new: &str) -> Result<()> {
    let hooks = tempfile::tempdir()?;
    git::run(git_with_isolated_lfs_hooks(root, hooks.path())
        .args(["read-tree", "-m", "-u", old, new])
        .env_remove("GIT_LFS_SKIP_SMUDGE").env("GIT_TERMINAL_PROMPT", "0"))
        .map_err(|_| AttachmentRepairError::Unavailable("Git refused the checked working-tree move. Preserve late local changes before retrying."))?;
    Ok(())
}

fn checked_tree(root: &Path, tree: &str) -> bool {
    if git::stdout_at(root, &["write-tree"])
        .as_deref()
        .map(str::trim)
        != Some(tree)
    {
        return false;
    }
    tempfile::tempdir().is_ok_and(|hooks| {
        git::run(git_with_isolated_lfs_hooks(root, hooks.path()).args(["diff-files", "--quiet"]))
            .is_ok()
    })
}

fn restore_checked_tree(root: &Path, journal: &Journal) -> Result<bool> {
    let head = read_git(
        root,
        &["rev-parse", "HEAD"],
        "Could not verify the interrupted repair's branch head.",
    )?;
    let symbolic = read_git(
        root,
        &["symbolic-ref", "-q", "HEAD"],
        "Check out the reviewed branch before recovering.",
    )?;
    if symbolic.trim() != journal.branch {
        return unavailable(
            "The current branch differs from the interrupted repair. Keep the backup and preserve local changes before recovery.",
        );
    }
    if head.trim() == journal.new && checked_tree(root, &journal.new_tree) {
        return Ok(true);
    }
    if head.trim() != journal.old {
        return unavailable(
            "The branch advanced after the interrupted repair. Keep the backup; this command will not rewrite the newer branch.",
        );
    }
    if checked_tree(root, &journal.old_tree) {
        return Ok(false);
    }
    if checked_tree(root, &journal.new_tree) {
        read_tree(root, &journal.new, &journal.old)?;
        if checked_tree(root, &journal.old_tree) {
            return Ok(false);
        }
    }
    unavailable(
        "The interrupted repair overlaps local changes. Preserve them and use the independent mirror to review recovery.",
    )
}

fn move_reviewed_head(
    root: &Path,
    inventory: &AttachmentRepairInventory,
    candidate: &PreparedCandidate,
) -> Result<()> {
    let old_tree = read_git(
        root,
        &["rev-parse", "HEAD^{tree}"],
        "Could not verify the old tree before adoption.",
    )?;
    let journal = Journal {
        branch: inventory.range.branch.clone(),
        old: inventory.range.local_head.clone(),
        new: candidate.head.clone(),
        old_tree: old_tree.trim().to_owned(),
        new_tree: candidate.tree.clone(),
    };
    let git_root = git_dir(root)?;
    let marker = git_root.join(JOURNAL);
    let mut file = tempfile::NamedTempFile::new_in(&git_root)?;
    serde_json::to_writer_pretty(&mut file, &journal).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist_noclobber(&marker)
        .map_err(|error| error.error)?;
    let result = (|| {
        let transaction =
            PreparedRefUpdate::start(root, &journal.branch, &journal.old, &journal.new)?;
        read_tree(root, &journal.old, &journal.new)?;
        if !checked_tree(root, &journal.new_tree) {
            return unavailable(
                "The new index or materialized checkout did not match the reviewed tree.",
            );
        }
        candidate.verify_checkout_payloads(root)?;
        transaction.commit()
    })();
    let result = if let Err(error) = result {
        // Git aborts its prepared refs on drop. Preserve late writes by reverting only
        // a fully recognized tree and leaving the journal on an ambiguous interruption.
        if restore_checked_tree(root, &journal)? {
            candidate.verify_checkout_payloads(root)?;
            Ok(())
        } else {
            Err(error)
        }
    } else {
        result
    };
    fs::remove_file(marker)?;
    result
}

pub(super) fn apply(
    root: &Path,
    backup: &Path,
    destination: &str,
    inventory: &AttachmentRepairInventory,
    candidate: &PreparedCandidate,
) -> Result<AttachmentRepairApplied> {
    if !note_lock_ready(root) {
        return unavailable(
            "Update the store's managed ignore rules before reviewing a history repair.",
        );
    }
    let _history = lock_history_sync(root)?;
    if read_range(root)? != inventory.range || verify_destination(root, inventory)? != destination {
        return unavailable(
            "The local or remote review inputs changed. Open a new preview before applying.",
        );
    }
    let _notes = lock_note_mutation(root)?;
    {
        let _git = lock_git_transaction(root)?;
        if dedicated_clean_root(root)? != root
            || read_git(
                root,
                &["rev-parse", "HEAD"],
                "Could not verify the current local head.",
            )?
            .trim()
                != inventory.range.local_head
        {
            return unavailable("The ticket store changed before the backup. Open a new preview.");
        }
        make_backup(root, backup, inventory, candidate)?;
        copy_verified_payloads(&default_lfs_storage(root)?, candidate, root)?;
    }
    // Upload only authorized payloads using the source's normal cache and remote.
    // A failed transfer may leave verified cache objects and the independent mirror.
    if verify_destination(root, inventory)? != destination {
        return unavailable(
            "The publication destination changed after review. Keep the mirror and open a new preview.",
        );
    }
    upload_reviewed_payloads(root, &inventory.range.publication_remote, candidate)?;
    if read_range(root)? != inventory.range || verify_destination(root, inventory)? != destination {
        return unavailable(
            "The local or remote review inputs changed during transfer. No branch was adopted.",
        );
    }
    let _git = lock_git_transaction(root)?;
    if dedicated_clean_root(root)? != root
        || read_git(
            root,
            &["rev-parse", "HEAD"],
            "Could not verify the current local head.",
        )?
        .trim()
            != inventory.range.local_head
    {
        return unavailable("The local branch changed during verification. No branch was adopted.");
    }
    git::run(
        git::command_in(root)
            .args(["fetch", "--no-tags", "--no-write-fetch-head", "--"])
            .arg(hotsheet_sync::paths::simplified(&candidate.workspace.repository).as_os_str())
            .arg(&candidate.head),
    )
    .map_err(|_| {
        AttachmentRepairError::Unavailable(
            "Could not import the verified local candidate. The original branch remains available.",
        )
    })?;
    move_reviewed_head(root, inventory, candidate)?;
    crate::sync_health::attachment_repair_adopted(root);
    Ok(AttachmentRepairApplied {
        old_head: inventory.range.local_head.clone(),
        new_head: candidate.head.clone(),
    })
}

pub(super) fn recover(root: &Path) -> Result<()> {
    if !note_lock_ready(root) {
        return unavailable(
            "The ticket mutation lock is unavailable. Preserve the mirror and inspect the interrupted repair before retrying.",
        );
    }
    let _history = lock_history_sync(root)?;
    let _notes = lock_note_mutation(root)?;
    let _git = lock_git_transaction(root)?;
    let marker = git_dir(root)?.join(JOURNAL);
    match marker.symlink_metadata() {
        Ok(metadata) if metadata.is_file() && metadata.len() <= 32 * 1024 => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        _ => {
            return unavailable(
                "Could not check the interrupted repair journal. Keep the independent mirror for manual recovery.",
            );
        }
    }
    let journal: Journal = serde_json::from_slice(&fs::read(&marker)?)
        .map_err(|_| AttachmentRepairError::Unavailable("The interrupted repair journal is invalid. Keep the independent mirror for manual recovery."))?;
    if ![
        &journal.old,
        &journal.new,
        &journal.old_tree,
        &journal.new_tree,
    ]
    .into_iter()
    .all(|oid| object_id(oid))
    {
        return unavailable("The interrupted repair journal contains invalid Git identities.");
    }
    let adopted = restore_checked_tree(root, &journal)?;
    fs::remove_file(marker)?;
    if adopted {
        crate::sync_health::attachment_repair_adopted(root);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ATTACHMENT, git_test, payload_commit};
    use super::*;
    use crate::{FsStore, StoreError, StoreMetadata};

    #[test]
    fn hs2_vyptn0_recovery_unwinds_the_known_tree_and_refuses_a_later_edit() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        git_test(root, &["init", "-b", "main"]);
        let store = FsStore::init(root, &StoreMetadata::new("HS")).unwrap();
        git_test(root, &["add", "--", ".gitignore", "hotsheet-store.json"]);
        git_test(root, &["commit", "-m", "Initialize synthetic ticket store"]);
        let old = payload_commit(root, ATTACHMENT, b"original bytes");
        git_test(root, &["switch", "-c", "reviewed"]);
        let new = payload_commit(root, ATTACHMENT, b"new representation");
        git_test(root, &["switch", "main"]);
        let journal = Journal {
            branch: "refs/heads/main".into(),
            old_tree: git_test(root, &["rev-parse", &format!("{old}^{{tree}}")]),
            new_tree: git_test(root, &["rev-parse", &format!("{new}^{{tree}}")]),
            old,
            new,
        };
        let marker = git_dir(root).unwrap().join(JOURNAL);
        fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
        read_tree(root, &journal.old, &journal.new).unwrap();
        assert!(pending(root));
        let health = crate::sync_health::health(root);
        assert!(health.attachment_repair_pending);
        assert_eq!(
            health.state,
            crate::sync_health::SyncState::HistoryRecoveryRequired
        );
        assert_eq!(health.next_action.as_deref(), Some(RECOVERY_ACTION));
        assert!(matches!(
            store.with_ticket_transaction(|| Ok::<_, StoreError>(())),
            Err(StoreError::AttachmentRepairRecoveryRequired)
        ));
        recover(root).unwrap();
        assert_eq!(git_test(root, &["rev-parse", "HEAD"]), journal.old);
        assert_eq!(fs::read(root.join(ATTACHMENT)).unwrap(), b"original bytes");
        assert!(!pending(root));
        let health = crate::sync_health::health(root);
        assert!(!health.attachment_repair_pending);
        assert_eq!(health.state, crate::sync_health::SyncState::NoRemote);
        recover(root).unwrap();
        assert_eq!(git_test(root, &["rev-parse", "HEAD"]), journal.old);

        fs::write(&marker, serde_json::to_vec(&journal).unwrap()).unwrap();
        read_tree(root, &journal.old, &journal.new).unwrap();
        fs::write(root.join(ATTACHMENT), b"new local edit to preserve").unwrap();
        assert!(recover(root).is_err());
        assert_eq!(git_test(root, &["rev-parse", "HEAD"]), journal.old);
        assert_eq!(
            fs::read(root.join(ATTACHMENT)).unwrap(),
            b"new local edit to preserve"
        );
        assert!(pending(root));
    }
}
