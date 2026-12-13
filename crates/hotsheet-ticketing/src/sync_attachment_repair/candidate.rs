//! Create and independently verify the disposable candidate before the store can change.

use super::{
    AttachmentRepairBlob, AttachmentRepairError, AttachmentRepairInventory, Result, blob_digest,
    object_id, oversized_objects, unavailable,
};
use crate::git;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAX_INCLUDE_BYTES: usize = 16_000;
const MAX_VERIFICATION_BYTES: u64 = 64 * 1024 * 1024;
const LFS_POINTER_VERSION: &str = "version https://git-lfs.github.com/spec/v1";
const REVIEW_BASE: &str = "refs/hotsheet/attachment-review-base";

pub(super) struct RepairWorkspace {
    scratch: tempfile::TempDir,
    pub(super) repository: PathBuf,
}

impl RepairWorkspace {
    fn new(source: &Path, inventory: &AttachmentRepairInventory) -> Result<Self> {
        let scratch = tempfile::Builder::new()
            .prefix("hotsheet-lfs-repair-")
            .tempdir()?;
        let repository = scratch.path().join("candidate");
        let workspace = Self {
            scratch,
            repository,
        };
        File::create(workspace.scratch.path().join("git-config"))?;
        let mut clone = workspace.command(workspace.scratch.path());
        clone
            .args(["clone", "--no-local", "--no-checkout", "--"])
            .arg(hotsheet_sync::paths::simplified(source).as_os_str())
            .arg(hotsheet_sync::paths::simplified(&workspace.repository).as_os_str());
        git::run(&mut clone).map_err(|_| AttachmentRepairError::Unavailable(
            "Could not make an independent disposable candidate from the reviewed ticket store.",
        ))?;
        if workspace.text(&["rev-parse", "HEAD"])? != inventory.range.local_head {
            return unavailable(
                "The ticket branch changed while preparing the review. Open a new preview.",
            );
        }
        workspace.text(&["update-ref", REVIEW_BASE, &inventory.range.upstream_head])?;
        workspace.text(&["lfs", "install", "--local", "--skip-repo"])?;
        workspace.text(&["checkout", "--force", "HEAD", "--", "."])?;
        Ok(workspace)
    }

    fn command(&self, root: &Path) -> Command {
        let mut command = git::command_in(root);
        command
            .env("GIT_CONFIG_GLOBAL", self.scratch.path().join("git-config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LFS_SKIP_SMUDGE", "1");
        command
    }

    fn text(&self, args: &[&str]) -> Result<String> {
        let result = git::run(self.command(&self.repository).args(args))
            .map_err(|_| AttachmentRepairError::Unavailable("Could not prepare the disposable LFS candidate. Check the attachment paths and local Git LFS support."))?;
        Ok(String::from_utf8(result.stdout)
            .map_err(|_| {
                AttachmentRepairError::Unavailable("Could not parse the disposable LFS candidate.")
            })?
            .trim_end_matches(['\n', '\r'])
            .to_owned())
    }

    fn migrate(&self, inventory: &AttachmentRepairInventory) -> Result<BTreeMap<String, String>> {
        let unique: BTreeSet<_> = inventory
            .blobs
            .iter()
            .map(|blob| blob.path.as_str())
            .collect();
        let paths = unique.into_iter().collect::<Vec<_>>().join(",");
        if paths.len() > MAX_INCLUDE_BYTES {
            return unavailable(
                "The approved attachment paths exceed the safe migration command size. Preserve the originals and arrange a separately reviewed repair.",
            );
        }
        let mapping = self.scratch.path().join("commit-map");
        git::run(self.command(&self.repository)
            .args(["lfs", "migrate", "import", "--skip-fetch"])
            .arg(format!("--include-ref={}", inventory.range.branch))
            .arg(format!("--exclude-ref={REVIEW_BASE}"))
            .arg(format!("--include={paths}"))
            .arg(format!("--object-map={}", mapping.display())))
            .map_err(|_| AttachmentRepairError::Unavailable("Git LFS could not rewrite the reviewed unpublished range. No ticket-store history changed."))?;
        fs::read_to_string(mapping)?
            .lines()
            .map(|line| {
                let (old, new) = line
                    .split_once(',')
                    .filter(|(old, new)| object_id(old) && object_id(new))
                    .ok_or(AttachmentRepairError::Unavailable(
                        "Git LFS produced an invalid commit map.",
                    ))?;
                Ok((old.to_owned(), new.to_owned()))
            })
            .collect()
    }
}

fn verify_candidate_topology(
    workspace: &RepairWorkspace,
    inventory: &AttachmentRepairInventory,
    mapping: &BTreeMap<String, String>,
    candidate: &str,
) -> Result<()> {
    if mapping
        .get(&inventory.range.local_head)
        .is_none_or(|mapped| mapped != candidate)
    {
        return unavailable("Git LFS did not map the reviewed local head to the candidate.");
    }
    let old_range = format!(
        "{}..{}",
        inventory.range.upstream_head, inventory.range.local_head
    );
    let new_range = format!("{}..{candidate}", inventory.range.upstream_head);
    let old_graph = workspace.text(&["rev-list", "--parents", &old_range])?;
    let new_graph = workspace.text(&["rev-list", "--parents", &new_range])?;
    let mut expected = BTreeSet::new();
    let mut mapped = 0;
    for row in old_graph.lines() {
        let mut ids = row.split_ascii_whitespace();
        let old = ids.next().ok_or(AttachmentRepairError::Unavailable(
            "Could not read the reviewed commit graph.",
        ))?;
        // Git LFS omits unchanged IDs from its object map. Require their exact
        // identity and parent order in the candidate graph just the same.
        let new = mapping.get(old);
        mapped += usize::from(new.is_some());
        let parents = ids.map(|id| mapping.get(id).map_or(id, String::as_str));
        expected.insert(
            std::iter::once(new.map_or(old, String::as_str))
                .chain(parents)
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if mapped != mapping.len()
        || !expected
            .iter()
            .map(String::as_str)
            .eq(new_graph.lines().collect::<BTreeSet<_>>())
    {
        return unavailable(
            "The candidate commit ancestry differs from the reviewed unpublished range.",
        );
    }
    if !git::succeeds_at(
        &workspace.repository,
        &[
            "merge-base",
            "--is-ancestor",
            &inventory.range.upstream_head,
            candidate,
        ],
    ) {
        return unavailable(
            "The candidate is not a fast-forward from the reviewed published head.",
        );
    }
    verify_commit_metadata(workspace, mapping)
}

fn bounded_diffs(
    workspace: &RepairWorkspace,
    mapping: &BTreeMap<String, String>,
) -> Result<Vec<u8>> {
    let mut input = tempfile::tempfile()?;
    for (old, new) in mapping {
        writeln!(input, "{new} {old}")?;
    }
    input.rewind()?;
    bounded_output(
        workspace,
        &[
            "diff-tree",
            "--stdin",
            "--always",
            "-r",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-z",
        ],
        input,
    )
}

fn bounded_output(workspace: &RepairWorkspace, args: &[&str], input: File) -> Result<Vec<u8>> {
    let mut child = workspace
        .command(&workspace.repository)
        .args(args)
        .stdin(Stdio::from(input))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let output = child
        .stdout
        .take()
        .ok_or(AttachmentRepairError::Unavailable(
            "Could not compare the candidate history.",
        ))?;
    let read = output
        .take(MAX_VERIFICATION_BYTES + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_VERIFICATION_BYTES {
        let _ = child.kill(); // Stop the owned producer after the bounded read has failed.
        let _ = child.wait(); // Reap the producer while returning the original comparison failure.
        return unavailable(
            "The candidate exceeds the bounded history comparison. Keep the original history and narrow the repair.",
        );
    }
    if !child.wait()?.success() {
        return unavailable("Could not compare the candidate history.");
    }
    Ok(bytes)
}

fn verify_commit_metadata(
    workspace: &RepairWorkspace,
    mapping: &BTreeMap<String, String>,
) -> Result<()> {
    let mut input = tempfile::tempfile()?;
    for (old, new) in mapping {
        writeln!(input, "{old}\n{new}")?;
    }
    input.rewind()?;
    let commits = bounded_output(workspace, &["cat-file", "--batch"], input)?;
    let mut rest = commits.as_slice();
    for (old, new) in mapping {
        let before = take_commit(&mut rest, old);
        let after = take_commit(&mut rest, new);
        let Some((headers, message)) = before else {
            return unavailable("Could not read the original metadata of a reviewed commit.");
        };
        if headers
            .iter()
            .any(|header| header.starts_with(b"gpgsig ") || header.starts_with(b"gpgsig-sha256 "))
        {
            return unavailable(
                "A signed unpublished commit would need a new signature. Preserve the originals and arrange a separately reviewed repair that can re-sign it.",
            );
        }
        if Some((headers, message)) != after {
            return unavailable(
                "The candidate changed metadata or the message of a reviewed commit.",
            );
        }
    }
    if !rest.is_empty() {
        return unavailable("The candidate commit metadata did not match the reviewed range.");
    }
    Ok(())
}

fn take_commit<'a>(input: &mut &'a [u8], oid: &str) -> Option<(Vec<&'a [u8]>, &'a [u8])> {
    let header_end = input.iter().position(|byte| *byte == b'\n')?;
    let header = std::str::from_utf8(input.get(..header_end)?).ok()?;
    let mut fields = header.split_ascii_whitespace();
    if fields.next()? != oid || fields.next()? != "commit" {
        return None;
    }
    let size: usize = fields.next()?.parse().ok()?;
    let end = (header_end + 1).checked_add(size)?;
    let object = input.get(header_end + 1..end)?;
    if input.get(end) != Some(&b'\n') {
        return None;
    }
    *input = input.get(end + 1..)?;
    let message = object.windows(2).position(|pair| pair == b"\n\n")?;
    let metadata = object[..message]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.starts_with(b"tree ") && !line.starts_with(b"parent "))
        .collect();
    Some((metadata, &object[message + 2..]))
}

fn parsed_pointer(text: &str) -> Option<(&str, u64)> {
    let mut lines = text.lines();
    if lines.next()? != LFS_POINTER_VERSION {
        return None;
    }
    let sha256 = lines.next()?.strip_prefix("oid sha256:")?;
    let size = lines.next()?.strip_prefix("size ")?.parse().ok()?;
    (sha256.len() == 64 && object_id(sha256) && lines.next().is_none()).then_some((sha256, size))
}

fn verify_attributes(
    workspace: &RepairWorkspace,
    paths: &BTreeSet<&str>,
    old: &str,
    new: &str,
) -> Result<()> {
    let read_attributes = |oid| {
        super::read_git(
            &workspace.repository,
            &["cat-file", "blob", oid],
            "Could not read the candidate's Git storage attributes.",
        )
    };
    let before = if old.bytes().all(|byte| byte == b'0') {
        String::new()
    } else {
        read_attributes(old)?
    };
    let after = read_attributes(new)?;
    let remaining = after
        .strip_prefix(before.as_str())
        .and_then(|remaining| {
            if before.is_empty() || before.ends_with('\n') {
                Some(remaining)
            } else {
                remaining.strip_prefix('\n')
            }
        })
        .ok_or(AttachmentRepairError::Unavailable(
            "Git LFS changed existing storage attributes. The candidate was refused.",
        ))?;
    for line in remaining.lines() {
        let pattern = line
            .strip_suffix(" filter=lfs diff=lfs merge=lfs -text")
            .map(|path| {
                path.strip_prefix('"')
                    .and_then(|path| path.strip_suffix('"'))
                    .unwrap_or(path)
            })
            .map(|path| path.strip_prefix('/').unwrap_or(path));
        if !pattern.is_some_and(|path| paths.contains(path)) {
            return unavailable(
                "Git LFS changed storage attributes outside the approved paths. The candidate was refused.",
            );
        }
    }
    Ok(())
}

fn verify_candidate_trees(
    workspace: &RepairWorkspace,
    inventory: &AttachmentRepairInventory,
    mapping: &BTreeMap<String, String>,
) -> Result<Vec<AttachmentRepairBlob>> {
    let paths = inventory
        .blobs
        .iter()
        .map(|blob| blob.path.as_str())
        .collect::<BTreeSet<_>>();
    let raw = bounded_diffs(workspace, mapping)?;
    let text = std::str::from_utf8(&raw).map_err(|_| {
        AttachmentRepairError::Unavailable("The candidate contains a path that cannot be reviewed.")
    })?;
    let mut records = text.split_terminator('\0');
    let mut verified = BTreeMap::new();
    let mut attributes = BTreeSet::new();
    while let Some(record) = records.next() {
        if object_id(record) {
            continue;
        }
        let metadata: Vec<_> = record
            .strip_prefix(':')
            .unwrap_or_default()
            .split_ascii_whitespace()
            .collect();
        let [old_mode, new_mode, old, new, action] = metadata.as_slice() else {
            return unavailable("Could not verify a candidate tree change.");
        };
        let path = records.next().ok_or(AttachmentRepairError::Unavailable(
            "A candidate tree change had no path.",
        ))?;
        if path == ".gitattributes" && *new_mode == "100644" && matches!(*action, "A" | "M") {
            if attributes.insert((*old, *new)) {
                verify_attributes(workspace, &paths, old, new)?;
            }
            continue;
        }
        if !paths.contains(path) || *action != "M" || *old_mode != "100644" || old_mode != new_mode
        {
            return unavailable(
                "The candidate changed content or file modes outside the approved attachment conversion.",
            );
        }
        let key = (path, *old, *new);
        if verified.contains_key(&key) {
            continue;
        }
        let pointer = workspace.text(&["cat-file", "blob", new])?;
        let (sha, size) = parsed_pointer(&pointer).ok_or(AttachmentRepairError::Unavailable(
            "The converted attachment did not contain a valid LFS pointer.",
        ))?;
        let cache = workspace
            .repository
            .join(".git/lfs/objects")
            .join(&sha[..2])
            .join(&sha[2..4])
            .join(sha);
        let original = blob_digest(&workspace.repository, old)?;
        let payload = crate::repository_compaction::file_hash(&cache).map_err(|_| {
            AttachmentRepairError::Unavailable(
                "Could not verify the materialized LFS attachment in scratch storage.",
            )
        })?;
        if original != payload || payload != (size, sha.to_owned()) {
            return unavailable(
                "A converted attachment did not retain the original payload digest.",
            );
        }
        verified.insert(
            key,
            AttachmentRepairBlob {
                path: path.to_owned(),
                object_id: (*old).to_owned(),
                size,
                sha256: sha.to_owned(),
            },
        );
    }
    if inventory
        .blobs
        .iter()
        .any(|blob| !verified.values().any(|item| item == blob))
    {
        return unavailable(
            "The candidate did not convert every reviewed oversized attachment object.",
        );
    }
    Ok(verified.into_values().collect())
}

// The two-ref Git LFS scan includes earlier and deleted pointers in the exact
// unpublished range, even when the path no longer exists at local HEAD.
fn unpublished_lfs_objects(
    workspace: &RepairWorkspace,
    inventory: &AttachmentRepairInventory,
) -> Result<BTreeMap<String, u64>> {
    #[derive(Deserialize)]
    struct Listing {
        files: Option<Vec<Pointer>>,
    }
    #[derive(Deserialize)]
    struct Pointer {
        oid: String,
        oid_type: String,
        size: u64,
    }

    let bytes = bounded_output(
        workspace,
        &[
            "lfs",
            "ls-files",
            "--json",
            "--include=",
            "--exclude=",
            &inventory.range.upstream_head,
            &inventory.range.local_head,
        ],
        tempfile::tempfile()?,
    )?;
    let listing: Listing = serde_json::from_slice(&bytes).map_err(|_| {
        AttachmentRepairError::Unavailable("Could not verify existing unpublished Git LFS objects.")
    })?;
    let mut objects = BTreeMap::new();
    for pointer in listing.files.into_iter().flatten() {
        if pointer.oid_type != "sha256" || pointer.oid.len() != 64 || !object_id(&pointer.oid) {
            return unavailable("A reviewed Git LFS pointer has an unsupported object identity.");
        }
        if objects
            .insert(pointer.oid, pointer.size)
            .is_some_and(|size| size != pointer.size)
        {
            return unavailable("The unpublished Git LFS pointers disagree on a payload size.");
        }
    }
    Ok(objects)
}

pub(super) struct PreparedCandidate {
    pub workspace: RepairWorkspace,
    pub head: String,
    pub tree: String,
    pub converted: Vec<AttachmentRepairBlob>,
    pub existing_lfs: BTreeMap<String, u64>,
}

impl PreparedCandidate {
    pub(super) fn verify_checkout_payloads(&self, root: &Path) -> Result<()> {
        let paths: BTreeSet<_> = self
            .converted
            .iter()
            .map(|payload| payload.path.as_str())
            .collect();
        let mut args = vec![
            "--literal-pathspecs",
            "ls-tree",
            "-r",
            "-z",
            self.head.as_str(),
            "--",
        ];
        args.extend(paths.iter().copied());
        let listed = self.workspace.text(&args)?;
        let mut present = BTreeSet::new();
        for entry in listed.split_terminator('\0') {
            let (metadata, path) =
                entry
                    .split_once('\t')
                    .ok_or(AttachmentRepairError::Unavailable(
                        "Could not verify the candidate's final attachment paths.",
                    ))?;
            let fields: Vec<_> = metadata.split_ascii_whitespace().collect();
            let ["100644", "blob", oid] = fields.as_slice() else {
                return unavailable(
                    "The candidate's final attachment path is not a regular Git blob.",
                );
            };
            if !paths.contains(path) {
                return unavailable("The candidate's final attachment path was outside review.");
            }
            present.insert(path);
            let pointer = self.workspace.text(&["cat-file", "blob", oid])?;
            let (sha, size) =
                parsed_pointer(&pointer).ok_or(AttachmentRepairError::Unavailable(
                    "The candidate's final attachment was missing its reviewed LFS pointer.",
                ))?;
            let target = root.join(path);
            if !target
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_file())
                || crate::repository_compaction::file_hash(&target).ok()
                    != Some((size, sha.to_owned()))
            {
                return unavailable(
                    "The restored working-tree attachment did not match the reviewed LFS payload.",
                );
            }
        }
        for path in paths.difference(&present) {
            if !root
                .join(path)
                .symlink_metadata()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            {
                return unavailable(
                    "The working tree contains an attachment that was absent in the reviewed candidate.",
                );
            }
        }
        Ok(())
    }
}

pub(super) fn prepare(
    root: &Path,
    inventory: &AttachmentRepairInventory,
) -> Result<PreparedCandidate> {
    let workspace = RepairWorkspace::new(root, inventory)?;
    let existing_lfs = unpublished_lfs_objects(&workspace, inventory)?;
    let mapping = workspace.migrate(inventory)?;
    let head = workspace.text(&["rev-parse", "HEAD"])?;
    let tree = workspace.text(&["rev-parse", "HEAD^{tree}"])?;
    verify_candidate_topology(&workspace, inventory, &mapping, &head)?;
    let converted = verify_candidate_trees(&workspace, inventory, &mapping)?;
    if !oversized_objects(
        &workspace.repository,
        &head,
        &inventory.range.upstream_head,
        inventory.range.limit_bytes,
    )?
    .is_empty()
    {
        return unavailable(
            "The candidate still contains oversized unpublished objects. The original store was not changed.",
        );
    }
    Ok(PreparedCandidate {
        workspace,
        head,
        tree,
        converted,
        existing_lfs,
    })
}
