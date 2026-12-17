//! The store's line-ending policy (HS2-WNPX98, `docs/02` §2.7).
//!
//! Hot Sheet writes every store file with LF line endings, and Git must carry those bytes
//! unchanged between sites. A user's Git configuration can say otherwise: Git for Windows
//! installs `core.autocrlf=true` system-wide, so a rebase, merge, abort, or recovery
//! checkout on Windows rewrote ticket files as CRLF. A Windows site and a macOS or Linux
//! site holding the same store then read different bytes for one ticket.
//!
//! The store owns the policy instead of inheriting it. Each checkout carries
//! [`ATTRIBUTE`] for every path under the store in `<git-dir>/info/attributes`, the
//! attribute file Git always reads and that outranks any committed `.gitattributes`, the
//! user's `core.attributesFile`, `core.autocrlf`, and `core.eol`. `-text` turns off every
//! end-of-line conversion, so Git checks out and commits store files byte for byte. It
//! leaves merges and diffs alone: those detect binary content themselves and take the
//! merge driver from the `merge` attribute. Like the merge driver's registration, it is
//! never committed, so every machine pins it for itself, and [`ensure_pinned`] runs where
//! [`crate::merge_driver::ensure_registered`] does: before every sync integration and when
//! a store is created, linked, opened by the server, or checked by `doctor`. New stores
//! also commit the attribute in their `.gitattributes`, so a plain `git clone` is right
//! before Hot Sheet first opens it.
//!
//! A checkout made before the policy, or by plain Git on Windows, can already hold CRLF
//! copies of files whose committed bytes are LF. Pinning `-text` would make those copies
//! differ from the index, and the next sync would commit the CRLF bytes. So the first
//! pin also repairs the working tree: every tracked file whose index blob has only LF
//! endings and whose working copy has CRLF endings (all or some) gets its CRLF pairs
//! turned back into LF. That is exactly the conversion the old `autocrlf` policy applied
//! when it committed such a file, so pending local edits keep their content and only
//! lose the line endings Git added. Files committed with CRLF, binary files, and
//! untracked files are left as they are.

use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::merge_driver::StoreAttributes;

/// The attribute that turns off Git's end-of-line conversion for store files.
pub const ATTRIBUTE: &str = "-text";

/// The comment written above the attribute line.
const COMMENT: &str = "# Hot Sheet store line endings: byte-exact, never converted (HS2-WNPX98)";

/// The attribute line committed in a new store's own `.gitattributes`, which applies to
/// the directory holding it.
pub const COMMITTED_LINE: &str = "* -text";

/// Whether a checkout's line endings are pinned, as found or after [`ensure_pinned`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEndingStatus {
    /// The attribute was already present. After `ensure_pinned`, the first repair is complete.
    Pinned,
    /// This call added the attribute, repaired local CRLF copies, or both.
    Repaired { repaired: usize },
    /// The pin applies, but this checkout's first repair could not finish.
    RepairPending,
    /// The store is not inside a Git repository, or its attribute file could not be
    /// written; Git's own configuration still decides line endings.
    Missing,
}

impl LineEndingStatus {
    /// Whether Git carries the store's bytes unchanged in this checkout.
    #[must_use]
    pub fn applies(self) -> bool {
        self != Self::Missing
    }
}

/// The `info/attributes` path and the line that covers every path under the store.
fn layout(root: &Path) -> Option<(StoreAttributes, String)> {
    let layout = crate::merge_driver::info_attributes(root)?;
    let line = if layout.prefix.is_empty() {
        format!("* {ATTRIBUTE}")
    } else {
        // A designated root inside a code repository pins only its own directory.
        format!("{}** {ATTRIBUTE}", layout.prefix)
    };
    Some((layout, line))
}

fn has_line(attributes: &Path, line: &str) -> bool {
    std::fs::read_to_string(attributes).is_ok_and(|text| text.lines().any(|l| l.trim() == line))
}

/// The pin's status without changing anything.
#[must_use]
pub fn status(root: &Path) -> LineEndingStatus {
    match layout(root) {
        Some((layout, line)) if has_line(&layout.attributes, &line) => LineEndingStatus::Pinned,
        _ => LineEndingStatus::Missing,
    }
}

/// Pin the store's line endings in this checkout, repairing CRLF working copies the
/// first time (see the module documentation). Idempotent; never commits anything.
pub fn ensure_pinned(root: &Path) -> LineEndingStatus {
    let Some((layout, line)) = layout(root) else {
        return LineEndingStatus::Missing;
    };
    let marker = repair_marker(&layout);
    if marker.is_file() && has_line(&layout.attributes, &line) {
        return LineEndingStatus::Pinned;
    }
    match pin_and_repair(root, &layout.attributes, &line, &marker) {
        Ok(status) => status,
        Err(_) if has_line(&layout.attributes, &line) => LineEndingStatus::RepairPending,
        Err(_) => LineEndingStatus::Missing,
    }
}

/// HS2-5XEKZ8: registration is common, but preexisting CRLF copies belong to one
/// checkout. Key the completion record by the store prefix within that checkout.
fn repair_marker(layout: &StoreAttributes) -> PathBuf {
    let digest = Sha256::digest(layout.prefix.as_bytes());
    layout
        .worktree_git_dir
        .join("hotsheet-line-endings-v1")
        .join(format!("{digest:x}"))
}

fn pin_and_repair(
    root: &Path,
    attributes: &Path,
    line: &str,
    marker: &Path,
) -> io::Result<LineEndingStatus> {
    // Only the marker folder: a store removed after `layout` stays removed (HS2-070XT5).
    crate::merge_driver::create_git_admin_dir(
        marker.parent().expect("marker has a Git-admin directory"),
    )?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(marker.with_extension("lock"))?;
    let _checkout_lock = crate::FileLock::acquire(lock)?;
    let added = if has_line(attributes, line) {
        if marker.is_file() {
            return Ok(LineEndingStatus::Pinned);
        }
        false
    } else {
        match std::fs::remove_file(marker) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        // This releases the common attributes lock before scanning the checkout.
        crate::merge_driver::append_info_attribute(attributes, COMMENT, line)?
    };
    let repaired = repair_working_tree(root)?;
    crate::store::write_file_atomically(marker, b"")?;
    if added || repaired > 0 {
        Ok(LineEndingStatus::Repaired { repaired })
    } else {
        Ok(LineEndingStatus::Pinned)
    }
}

/// Tracked files under `root` whose index blob has only LF endings and whose working
/// copy has some CRLF endings, relative to `root`.
fn converted_copies(root: &Path) -> io::Result<Vec<PathBuf>> {
    let out = crate::git::run_at(root, &["ls-files", "--eol", "-z"]).map_err(io::Error::other)?;
    Ok(out
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let entry = std::str::from_utf8(entry).ok()?;
            let (info, path) = entry.split_once('\t')?;
            let mut fields = info.split_whitespace();
            let index = fields.next()?;
            let worktree = fields.next()?;
            (index == "i/lf" && matches!(worktree, "w/crlf" | "w/mixed"))
                .then(|| PathBuf::from(path))
        })
        .collect())
}

/// Turn every CRLF pair back into LF in each [`converted_copies`] file; returns how many
/// files changed. A file that cannot be read or written keeps its CRLF copy, which Git
/// then reports as a modification.
///
/// The index still records each repaired file's old (CRLF) size, and Git reports a size
/// change as a modification without reading the file. So each repaired file whose
/// content now equals its index blob is re-added, which only refreshes its stat data;
/// a file with a pending edit is left unstaged, as it was. Best-effort: an add that
/// loses `index.lock` to a concurrent commit leaves only stat-dirty entries, which the
/// next `git add` clears without changing any blob.
fn repair_working_tree(root: &Path) -> io::Result<usize> {
    let mut repaired = Vec::new();
    let mut failure = None;
    for relative in converted_copies(root)? {
        match normalize_copy(&root.join(&relative)) {
            Ok(true) => repaired.push(relative),
            Ok(false) => {}
            Err(error) => failure = Some(error),
        }
    }
    if repaired.is_empty() {
        return failure.map_or(Ok(0), Err);
    }
    // `git diff` compares content, so it lists only the files that really differ.
    let edited: Vec<PathBuf> = crate::git::run_at(
        root,
        &["diff", "--name-only", "--relative", "-z", "--", "."],
    )
    .map_err(io::Error::other)?
    .stdout
    .split(|byte| *byte == 0)
    .filter(|path| !path.is_empty())
    .map(|path| PathBuf::from(String::from_utf8_lossy(path).into_owned()))
    .collect();
    let mut pathspecs = Vec::new();
    for path in repaired.iter().filter(|path| !edited.contains(path)) {
        pathspecs.extend_from_slice(path.to_string_lossy().as_bytes());
        pathspecs.push(0);
    }
    if !pathspecs.is_empty() {
        add_pathspecs(root, &pathspecs).map_err(io::Error::other)?;
    }
    failure.map_or(Ok(repaired.len()), Err)
}

fn add_pathspecs(
    root: &Path,
    pathspecs: &[u8],
) -> Result<crate::git::GitOutput, crate::git::GitError> {
    crate::git::run_with_stdin(
        crate::git::command().arg("-C").arg(root).args([
            "--literal-pathspecs",
            "add",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ]),
        pathspecs,
    )
}

fn normalize_copy(path: &Path) -> io::Result<bool> {
    let bytes = std::fs::read(path)?;
    let normalized = crlf_to_lf(&bytes);
    if normalized == bytes {
        return Ok(false);
    }
    crate::store::write_file_atomically(path, &normalized)?;
    Ok(true)
}

/// `bytes` with each CRLF pair replaced by LF; a lone CR is kept, as Git's own
/// conversion keeps it.
#[must_use]
pub fn crlf_to_lf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter().peekable();
    while let Some(&byte) = iter.next() {
        if byte == b'\r' && iter.peek() == Some(&&b'\n') {
            continue;
        }
        out.push(byte);
    }
    out
}

#[cfg(test)]
#[path = "line_endings_tests.rs"]
mod tests;
