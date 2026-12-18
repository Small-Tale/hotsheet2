//! Where a coordination session works, validated against the pool's repository (HS2-F27PB6).
//!
//! A registering process reports its checkout root from its working directory
//! ([`discover_root`]); the pool stores that string unvalidated. Every reader resolves it here
//! before showing anything: the root must be the pool's own repository or a linked worktree of
//! it, proven through the Git common directory and, for a linked worktree, the common
//! directory's back-link to that worktree. Only plain file reads run (no Git subprocess), so a
//! Workers read can resolve every row. A root that fails validation is `unknown` and its path
//! never leaves this module; a shown path is relative to the shipping checkout, never absolute.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A worker's validated location, as the Workers view shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WorkerLocation {
    /// The project's own checkout (`linked: false`) or a linked worktree of it.
    Checkout {
        /// The worktree folder's name.
        folder: String,
        /// The worktree's path relative to the shipping checkout (`.` for the checkout itself).
        path: String,
        linked: bool,
        /// The checked-out branch; `None` while HEAD is detached.
        branch: Option<String>,
        /// The abbreviated commit of a detached HEAD.
        detached_at: Option<String>,
    },
    /// The reported folder no longer exists. Its name is shown only while the repository
    /// still records it as a linked worktree.
    Missing { folder: Option<String> },
    /// The report could not be validated as this project's repository or worktree.
    Unknown,
}

/// The nearest ancestor of `start` (inclusive) that holds a `.git` directory or file: the
/// root of the checkout a process runs in. Canonical, so a symlinked working directory
/// reports the real folder.
pub fn discover_root(start: &Path) -> Option<PathBuf> {
    let start = hotsheet_sync::paths::canonicalize(start).ok()?;
    start
        .ancestors()
        .find(|path| fs::symlink_metadata(path.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

/// Resolve a session's reported root against the pool's Git common directory. Returns the
/// location to show and, when validated, the canonical root a scoped status read may use.
pub fn resolve(common_dir: &Path, reported: &str) -> (WorkerLocation, Option<PathBuf>) {
    let Ok(common) = hotsheet_sync::paths::canonicalize(common_dir) else {
        return (WorkerLocation::Unknown, None);
    };
    let reported = Path::new(reported);
    if !reported.is_absolute() {
        return (WorkerLocation::Unknown, None);
    }
    match fs::symlink_metadata(reported) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (missing(&common, reported), None);
        }
        Err(_) => return (WorkerLocation::Unknown, None),
        Ok(_) => {}
    }
    match validated(&common, reported) {
        Some((root, linked, git_dir)) => {
            let shipping = common.parent().unwrap_or(&common);
            let (branch, detached_at) = head(&git_dir);
            let location = WorkerLocation::Checkout {
                folder: folder_name(&root),
                path: relative(shipping, &root),
                linked,
                branch,
                detached_at,
            };
            (location, Some(root))
        }
        None => (WorkerLocation::Unknown, None),
    }
}

/// The canonical root, whether it is a linked worktree, and its private Git directory, when
/// `reported` is the repository whose common directory is `common` or a linked worktree of it.
fn validated(common: &Path, reported: &Path) -> Option<(PathBuf, bool, PathBuf)> {
    let root = hotsheet_sync::paths::canonicalize(reported).ok()?;
    if !root.is_dir() {
        return None;
    }
    let marker = root.join(".git");
    let metadata = fs::symlink_metadata(&marker).ok()?;
    if metadata.is_dir() {
        // The main worktree: its `.git` is the common directory itself.
        let git_dir = hotsheet_sync::paths::canonicalize(&marker).ok()?;
        return (git_dir == common).then_some((root, false, git_dir));
    }
    if !metadata.is_file() {
        return None;
    }
    let link = fs::read_to_string(&marker).ok()?;
    let target = link.trim().strip_prefix("gitdir:")?.trim();
    let git_dir = hotsheet_sync::paths::canonicalize(root.join(target)).ok()?;
    let common_of_worktree = match fs::read_to_string(git_dir.join("commondir")) {
        Ok(relative) => hotsheet_sync::paths::canonicalize(git_dir.join(relative.trim())).ok()?,
        Err(_) => git_dir.clone(),
    };
    if common_of_worktree != common || git_dir.parent() != Some(&common.join("worktrees")) {
        return None;
    }
    // The back-link: only `git worktree add` records this worktree's `.git` in the common
    // directory, so a foreign folder whose `.git` file merely names it is refused.
    let back = fs::read_to_string(git_dir.join("gitdir")).ok()?;
    let back = hotsheet_sync::paths::canonicalize(Path::new(back.trim())).ok()?;
    let marker = hotsheet_sync::paths::canonicalize(&marker).ok()?;
    (back == marker).then_some((root, true, git_dir))
}

/// A reported folder that is gone. The repository's own worktree records name it only when
/// it was a linked worktree of this repository.
fn missing(common: &Path, reported: &Path) -> WorkerLocation {
    let marker = reported.join(".git");
    let recorded = fs::read_dir(common.join("worktrees"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| fs::read_to_string(entry.path().join("gitdir")).ok())
        .any(|back| Path::new(back.trim()) == marker);
    WorkerLocation::Missing {
        folder: recorded.then(|| folder_name(reported)),
    }
}

/// The branch HEAD names, or the abbreviated commit of a detached HEAD.
fn head(git_dir: &Path) -> (Option<String>, Option<String>) {
    let Ok(head) = fs::read_to_string(git_dir.join("HEAD")) else {
        return (None, None);
    };
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref:") {
        let reference = reference.trim();
        let branch = reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference)
            .to_owned();
        return (Some(branch), None);
    }
    if head.len() >= 7 && head.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (None, Some(head[..7].to_owned()));
    }
    (None, None)
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// `target` relative to `base`, both canonical: `.`, a descendant path, or `..` steps.
fn relative(base: &Path, target: &Path) -> String {
    let base: Vec<_> = base.components().collect();
    let target: Vec<_> = target.components().collect();
    let shared = base
        .iter()
        .zip(&target)
        .take_while(|(left, right)| left == right)
        .count();
    let mut parts: Vec<String> = base[shared..]
        .iter()
        .filter(|component| matches!(component, Component::Normal(_)))
        .map(|_| "..".to_owned())
        .collect();
    parts.extend(
        target[shared..]
            .iter()
            .map(|component| component.as_os_str().to_string_lossy().into_owned()),
    );
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}
