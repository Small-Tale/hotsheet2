//! Guided recovery for an oversized object in unpublished ticket-store history (HS2-VYPTN0).

use crate::git;
use crate::repository_compaction::{git_output_bounded, historical_attachment_path};
use crate::sync_health::{SyncState, integration_in_progress, read_record};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

mod adopt;
mod candidate;
mod publication;
mod ref_update;

const MAX_INVENTORY_OBJECTS: usize = 200_000;

#[derive(Debug, thiserror::Error)]
pub enum AttachmentRepairError {
    #[error("{0}")]
    Unavailable(&'static str),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Store(#[from] crate::store::StoreError),
}

type Result<T> = std::result::Result<T, AttachmentRepairError>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttachmentRepairBlob {
    pub path: String,
    pub object_id: String,
    pub size: u64,
    pub sha256: String,
}

/// The exact rejected range and attachment bytes reviewed for recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttachmentRepairInventory {
    #[serde(flatten)]
    pub range: AttachmentRepairRange,
    pub blobs: Vec<AttachmentRepairBlob>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttachmentRepairRange {
    pub branch: String,
    pub publication_remote: String,
    pub publication_ref: String,
    pub publication_destination: String,
    pub local_head: String,
    pub upstream_head: String,
    pub limit_bytes: u64,
    #[serde(skip)]
    published: BTreeMap<String, String>,
    #[serde(skip)]
    push_published: BTreeMap<String, String>,
    #[serde(skip)]
    publication: publication::Publication,
    #[serde(skip)]
    tracking_tips: BTreeSet<String>,
}

fn unavailable<T>(message: &'static str) -> Result<T> {
    Err(AttachmentRepairError::Unavailable(message))
}

fn read_git(root: &Path, args: &[&str], message: &'static str) -> Result<String> {
    let output =
        git::run_at(root, args).map_err(|_| AttachmentRepairError::Unavailable(message))?;
    String::from_utf8(output.stdout).map_err(|_| AttachmentRepairError::Unavailable(message))
}

fn git_with_isolated_lfs_hooks(root: &Path, hooks: &Path) -> std::process::Command {
    // Only the LFS filter child gets a scratch hook directory. The enclosing
    // Git command retains the checkout's configured Git hooks.
    const FILTER: &str = r#"filter.lfs.process=git -c core.hooksPath="$HOTSHEET_ATTACHMENT_FILTER_HOOKS" lfs filter-process"#;
    let mut command = git::command_in(root);
    command
        .args(["-c", FILTER])
        .env("HOTSHEET_ATTACHMENT_FILTER_HOOKS", hooks);
    command
}

fn read_with_scratch_lfs(root: &Path, args: &[&str], message: &'static str) -> Result<String> {
    // A Git LFS read can initialize storage, and a clean filter can install hooks.
    let scratch = tempfile::tempdir()?;
    let cache = format!("lfs.storage={}", scratch.path().join("lfs").display());
    let output = git::run(
        git_with_isolated_lfs_hooks(root, &scratch.path().join("hooks"))
            .args(["-c", &cache])
            .args(args),
    )
    .map_err(|_| AttachmentRepairError::Unavailable(message))?;
    String::from_utf8(output.stdout).map_err(|_| AttachmentRepairError::Unavailable(message))
}

fn object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn stored_rejection_limit(root: &Path) -> Result<u64> {
    read_record(root)
        .filter(|record| record.outcome == Some(SyncState::Rejected))
        .and_then(|record| {
            record
                .oversized
                .into_iter()
                .map(|blob| blob.limit_bytes)
                .min()
        })
        .filter(|limit| *limit != 0)
        .ok_or(AttachmentRepairError::Unavailable(
            "There is no recorded oversized push rejection. Refresh the store's sync status first.",
        ))
}

fn dedicated_clean_root(root: &Path) -> Result<PathBuf> {
    let canonical = hotsheet_sync::paths::canonicalize(root)?;
    let top = read_git(
        &canonical,
        &["rev-parse", "--show-toplevel"],
        "Attachment repair requires a dedicated Git ticket store.",
    )?;
    if hotsheet_sync::paths::canonicalize(Path::new(top.trim_end_matches(['\n', '\r'])))?
        != canonical
        || !crate::sync::publishes_to_remote(&canonical)
    {
        return unavailable("Attachment repair requires a dedicated Git ticket store.");
    }
    if !canonical
        .join(".git")
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
    {
        return unavailable(
            "Attachment repair requires the store's dedicated Git checkout with its own Git directory. Preserve the originals and arrange a separately reviewed repair for shared Git directories.",
        );
    }
    if !git::has_complete_managed_history(&canonical.join(".git"))
        || !read_git(
            &canonical,
            &["replace", "-l"],
            "Could not inspect local Git history overrides.",
        )?
        .is_empty()
    {
        return unavailable(
            "Attachment repair requires the full Git graph without replacement refs, grafts, or shallow boundaries. Preserve the originals and open a review in a full dedicated clone.",
        );
    }
    if read_git(
        &canonical,
        &["config", "--local", "--get", "lfs.repositoryformatversion"],
        "Configure Git LFS locally for this dedicated store before reviewing attachment repair.",
    )?
    .trim()
        != "0"
    {
        return unavailable(
            "The store's local Git LFS format is unsupported. Preserve the originals and arrange a separately reviewed repair.",
        );
    }
    if integration_in_progress(&canonical).is_some()
        || crate::repository_compaction::recovery_required(&canonical)
        || repair_pending(&canonical)
        || !read_with_scratch_lfs(
            &canonical,
            &["status", "--porcelain", "--untracked-files=normal"],
            "Could not check the ticket store's working state.",
        )?
        .is_empty()
    {
        return unavailable(
            "Finish the active recovery and preserve uncommitted changes before reviewing attachment repair.",
        );
    }
    Ok(canonical)
}

fn attachment_path_supported(path: &str) -> bool {
    historical_attachment_path(path)
        && !path.bytes().any(|byte| {
            byte.is_ascii_control() || matches!(byte, b',' | b'*' | b'?' | b'[' | b']' | b'\\')
        })
}

fn blob_digest(root: &Path, oid: &str) -> Result<(u64, String)> {
    let mut child = git::spawn(
        git::command_in(root)
            .args(["cat-file", "blob", oid])
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )?;
    let mut digest = Sha256::new();
    let mut size = 0;
    let mut buffer = [0; 64 * 1024];
    let mut output = child
        .stdout
        .take()
        .ok_or(AttachmentRepairError::Unavailable(
            "Could not read a reviewed attachment object.",
        ))?;
    let read = (|| -> io::Result<()> {
        loop {
            let count = output.read(&mut buffer)?;
            if count == 0 {
                return Ok(());
            }
            digest.update(&buffer[..count]);
            size += count as u64;
        }
    })();
    drop(output);
    if read.is_err() {
        let _ = child.kill(); // The failed object read already determines the result.
    }
    if !child.wait()?.success() || read.is_err() {
        return unavailable("Could not read a reviewed attachment object.");
    }
    Ok((size, format!("{:x}", digest.finalize())))
}

fn oversized_objects(
    root: &Path,
    local_head: &str,
    upstream_head: &str,
    limit_bytes: u64,
) -> Result<Vec<(String, String, u64)>> {
    let range = format!("{upstream_head}..{local_head}");
    let objects = git_output_bounded(root, &["rev-list", "--objects", &range]).map_err(|_| {
        AttachmentRepairError::Unavailable(
            "The unpublished attachment inventory could not be bounded.",
        )
    })?;
    let text = String::from_utf8(objects).map_err(|_| {
        AttachmentRepairError::Unavailable(
            "Unpublished Git paths must be readable to review this repair.",
        )
    })?;
    let mut names = BTreeMap::new();
    for (oid, path) in text.lines().filter_map(|line| line.split_once(' ')) {
        if !object_id(oid) || names.len() >= MAX_INVENTORY_OBJECTS {
            return unavailable("The unpublished attachment inventory exceeds the review limit.");
        }
        names.insert(oid, path);
    }
    let mut input = tempfile::tempfile()?;
    for oid in names.keys() {
        writeln!(input, "{oid}")?;
    }
    input.rewind()?;
    let output = git::run(
        git::command_in(root)
            .arg("cat-file")
            .arg("--batch-check=%(objectname) %(objecttype) %(objectsize)")
            .stdin(Stdio::from(input)),
    )
    .map_err(|_| {
        AttachmentRepairError::Unavailable("Could not inspect unpublished Git objects.")
    })?;
    let details = String::from_utf8(output.stdout).map_err(|_| {
        AttachmentRepairError::Unavailable("Could not inspect unpublished Git objects.")
    })?;
    let mut oversized = Vec::new();
    for line in details.lines() {
        let fields: Vec<_> = line.split(' ').collect();
        let [oid, kind, size] = fields.as_slice() else {
            return unavailable(
                "An unpublished Git object became unavailable. Refresh before retrying.",
            );
        };
        let size = size.parse::<u64>().map_err(|_| {
            AttachmentRepairError::Unavailable(
                "Could not read the size of an unpublished Git object.",
            )
        })?;
        if *kind != "blob" || size <= limit_bytes {
            continue;
        }
        let path = names.get(oid).ok_or(AttachmentRepairError::Unavailable(
            "An unpublished Git object became unavailable. Refresh before retrying.",
        ))?;
        oversized.push(((*oid).to_owned(), (*path).to_owned(), size));
    }
    Ok(oversized)
}

fn inspect_blobs(
    root: &Path,
    local_head: &str,
    upstream_head: &str,
    limit_bytes: u64,
) -> Result<Vec<AttachmentRepairBlob>> {
    let mut oversized = Vec::new();
    for (oid, path, size) in oversized_objects(root, local_head, upstream_head, limit_bytes)? {
        if !attachment_path_supported(&path) {
            return unavailable(
                "The rejected history contains an oversized file outside the supported attachment paths. Preserve the originals and arrange a separately reviewed repair.",
            );
        }
        let (actual_size, sha256) = blob_digest(root, &oid)?;
        if actual_size != size {
            return unavailable("A reviewed attachment object changed or could not be verified.");
        }
        oversized.push(AttachmentRepairBlob {
            path,
            object_id: oid,
            size,
            sha256,
        });
    }
    if oversized.is_empty() {
        return unavailable(
            "There are no longer oversized attachment objects in the unpublished range. Refresh sync status.",
        );
    }
    oversized
        .sort_by(|left, right| (&left.path, &left.object_id).cmp(&(&right.path, &right.object_id)));
    Ok(oversized)
}

fn read_range(root: &Path) -> Result<AttachmentRepairRange> {
    let root = dedicated_clean_root(root)?;
    let limit_bytes = stored_rejection_limit(&root)?;
    let branch = read_git(
        &root,
        &["symbolic-ref", "-q", "HEAD"],
        "Check out the ticket store's branch first.",
    )?;
    let branch = branch.trim();
    if !branch.starts_with("refs/heads/") {
        return unavailable("Check out the ticket store's branch first.");
    }
    let target = read_git(
        &root,
        &[
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream:remoteref)",
            branch,
        ],
        "Could not resolve the ticket store's upstream branch.",
    )?;
    let (remote, remote_ref) = target
        .trim_end_matches(['\n', '\r'])
        .split_once('\0')
        .filter(|(remote, name)| {
            !remote.is_empty()
                && *remote != "."
                && !remote.starts_with('-')
                && name.starts_with("refs/heads/")
        })
        .ok_or(AttachmentRepairError::Unavailable(
            "Configure a named upstream branch before reviewing attachment repair.",
        ))?;
    let local_head = read_git(
        &root,
        &["rev-parse", "HEAD"],
        "Could not read the local branch head.",
    )?;
    let local_head = local_head.trim();
    let upstream = read_git(
        &root,
        &["rev-parse", "@{upstream}"],
        "Fetch the configured upstream before reviewing attachment repair.",
    )?;
    let publication = publication::review(&root, branch, remote, remote_ref)?;
    let (published, push_published) = publication.refs(&root, remote)?;
    let upstream_head = published
        .get(remote_ref)
        .ok_or(AttachmentRepairError::Unavailable(
            "The upstream branch could not be found. Refresh the remote before reviewing a repair.",
        ))?;
    if !object_id(local_head)
        || upstream.trim() != upstream_head
        || push_published.get(remote_ref) != Some(upstream_head)
        || !git::succeeds_at(
            &root,
            &["merge-base", "--is-ancestor", upstream_head, local_head],
        )
    {
        return unavailable(
            "The local branch is not a fast-forward from the exact published head. Integrate the remote changes before reviewing a repair.",
        );
    }
    let tracking_tips = read_git(
        &root,
        &["for-each-ref", "--format=%(objectname)", "refs/remotes"],
        "Could not verify local remote-tracking refs.",
    )?
    .lines()
    .map(str::to_owned)
    .collect();
    Ok(AttachmentRepairRange {
        branch: branch.to_owned(),
        publication_remote: remote.to_owned(),
        publication_ref: remote_ref.to_owned(),
        publication_destination: publication.safe_destination(),
        local_head: local_head.to_owned(),
        upstream_head: upstream_head.to_owned(),
        limit_bytes,
        published,
        push_published,
        publication,
        tracking_tips,
    })
}

/// Inspect the current rejected range without changing the original store or remote.
pub fn inventory_attachment_repair(root: &Path) -> Result<AttachmentRepairInventory> {
    let range = read_range(root)?;
    range.publication.validate_history(root)?;
    let blobs = inspect_blobs(
        root,
        &range.local_head,
        &range.upstream_head,
        range.limit_bytes,
    )?;
    // Reject a conversion if another published ref already owns any of the commits or
    // attachments under review, including known refs from other configured remotes.
    let other_tips: BTreeSet<_> = range
        .published
        .values()
        .chain(range.push_published.values())
        .chain(&range.tracking_tips)
        .filter(|tip| *tip != &range.upstream_head)
        .map(String::as_str)
        .collect();
    if !other_tips.is_empty() {
        let local = read_git(
            root,
            &[
                "rev-list",
                &format!("{}..{}", range.upstream_head, range.local_head),
            ],
            "Could not inspect the reviewed unpublished commit range.",
        )?;
        let mut protected = local.lines().collect::<BTreeSet<_>>();
        protected.extend(blobs.iter().map(|blob| blob.object_id.as_str()));
        let exclude = format!("^{}", range.upstream_head);
        let mut args = vec![
            "rev-list",
            "--objects",
            "--no-object-names",
            exclude.as_str(),
        ];
        args.extend(other_tips);
        let objects = git_output_bounded(root, &args).map_err(|_| {
            AttachmentRepairError::Unavailable(
                "Could not verify other published refs. Fetch them and review again.",
            )
        })?;
        let objects = String::from_utf8(objects).map_err(|_| {
            AttachmentRepairError::Unavailable("Could not verify other published refs.")
        })?;
        if objects.lines().any(|id| protected.contains(id)) {
            return unavailable(
                "The review overlaps commits or attachments already published on another ref. Keep the existing history and arrange a separately reviewed repair.",
            );
        }
    }
    Ok(AttachmentRepairInventory { range, blobs })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttachmentRepairPreview {
    pub inventory: AttachmentRepairInventory,
    pub candidate_head: String,
    pub candidate_tree: String,
    /// All changed attachment revisions, including small versions on the same approved paths.
    pub converted: Vec<AttachmentRepairBlob>,
    pub confirmation: String,
}

pub use adopt::AttachmentRepairApplied;
pub(crate) use adopt::{INTERRUPTED, RECOVERY_ACTION};

#[must_use]
pub fn repair_pending(root: &Path) -> bool {
    adopt::pending(root)
}

/// Resolve an interrupted local attachment adoption without publishing or overwriting newer work.
pub fn recover_attachment_repair(root: &Path) -> Result<()> {
    adopt::recover(root)
}

struct PreparedReview {
    root: PathBuf,
    backup: PathBuf,
    destination: String,
    preview: AttachmentRepairPreview,
    candidate: candidate::PreparedCandidate,
}

fn prepare_review(root: &Path, backup: &Path) -> Result<PreparedReview> {
    if !git::succeeds_at(root, &["lfs", "version"]) {
        return unavailable(
            "Git LFS is unavailable. Install it for the host and confirm that the remote and collaborators can use it, or retain the originals and arrange a separately reviewed smaller replacement.",
        );
    }
    let root = dedicated_clean_root(root)?;
    let backup = adopt::backup_destination(&root, backup)?;
    let inventory = inventory_attachment_repair(&root)?;
    let destination = adopt::verify_destination(&root, &inventory)?;
    let candidate = candidate::prepare(&root, &inventory)?;
    adopt::verify_existing_lfs(&root, &candidate.existing_lfs)?;
    if read_range(&root)? != inventory.range
        || adopt::verify_destination(&root, &inventory)? != destination
    {
        return unavailable(
            "The original store or remote moved while preparing the review. Open a new preview.",
        );
    }
    let review = serde_json::to_vec(&(
        root.as_os_str().as_encoded_bytes(),
        backup.as_os_str().as_encoded_bytes(),
        &destination,
        &inventory,
        &inventory.range.published,
        &inventory.range.push_published,
        &inventory.range.publication.fingerprint(),
        &inventory.range.tracking_tips,
        &candidate.head,
        &candidate.tree,
        &candidate.converted,
        &candidate.existing_lfs,
    ))
    .map_err(io::Error::other)?;
    let confirmation = format!(
        "repair {} {:x}",
        inventory.range.branch.trim_start_matches("refs/heads/"),
        Sha256::digest(review)
    );
    let preview = AttachmentRepairPreview {
        inventory,
        candidate_head: candidate.head.clone(),
        candidate_tree: candidate.tree.clone(),
        converted: candidate.converted.clone(),
        confirmation,
    };
    Ok(PreparedReview {
        root,
        backup,
        destination,
        preview,
        candidate,
    })
}

/// Construct and verify a review in a disposable clone. Does not publish or adopt history.
pub fn preview_attachment_repair(root: &Path, backup: &Path) -> Result<AttachmentRepairPreview> {
    Ok(prepare_review(root, backup)?.preview)
}

/// Upload the reviewed payloads and adopt only the verified unpublished candidate.
/// Any Git branch publication is left to ordinary fast-forward sync.
pub fn apply_attachment_repair(
    root: &Path,
    backup: &Path,
    confirmation: &str,
    collaborators_can_use_lfs: bool,
) -> Result<AttachmentRepairApplied> {
    if !collaborators_can_use_lfs {
        return unavailable(
            "Confirm that collaborators can retrieve Git LFS attachments, or export the originals and arrange a separately reviewed smaller replacement.",
        );
    }
    let review = prepare_review(root, backup)?;
    if review.preview.confirmation != confirmation {
        return unavailable(
            "The confirmation does not match the current repair review. Open a new preview.",
        );
    }
    adopt::apply(
        &review.root,
        &review.backup,
        &review.destination,
        &review.preview.inventory,
        &review.candidate,
    )
}

#[cfg(test)]
mod tests;
