//! HS2-JV4N4M: drop local registry commits the upstream already has.
//!
//! The group-only publisher (HS2-HPP3GV) pushes a rebuilt copy of a stranded local registry
//! commit onto the upstream tip. The original stays on the local branch, which then diverges
//! from its upstream until the user's next `git pull --rebase`. When every local commit since
//! the merge base is such a duplicate, this moves the branch to the upstream with
//! `git reset --keep`, which keeps unrelated unstaged and untracked work and refuses a file
//! with local edits that the move would change. Because `reset --keep` would unstage staged
//! work, anything staged also keeps the branch in place. In every other case nothing moves
//! and the reason is reported.

use std::collections::BTreeSet;

use super::*;

/// Reflog action recorded for the move, so `git reflog` explains it.
const REFLOG_ACTION: &str = "hotsheet: drop published registry duplicate";

/// Markers of a Git operation in progress, in the worktree's Git directory.
const BUSY_MARKERS: [(&str, &str); 7] = [
    ("MERGE_HEAD", "a merge"),
    ("rebase-merge", "a rebase"),
    ("rebase-apply", "a rebase"),
    ("CHERRY_PICK_HEAD", "a cherry-pick"),
    ("REVERT_HEAD", "a revert"),
    ("sequencer", "a cherry-pick or revert sequence"),
    ("BISECT_LOG", "a bisect"),
];

/// What one pass did about published duplicates.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Advance {
    /// No local registry commit is already upstream (or the branch is not ahead).
    Nothing,
    /// The branch moved from `from` to `to`, dropping `dropped` local commits.
    Dropped {
        branch: String,
        from: String,
        to: String,
        dropped: usize,
    },
    /// A published duplicate is on the branch, but it stays because of the reason.
    Kept(String),
    /// The move happened against a different `HEAD` than the one inspected.
    Raced { previous: String },
}

struct LocalCommit {
    registry_only: bool,
    upstream: bool,
}

/// Move the checked-out branch to its upstream when every local commit is a registry-only
/// commit already upstream and no local edit conflicts with the move.
pub(super) fn drop_published_duplicates(checkout: &Checkout) -> Advance {
    let Some(upstream) = checkout.upstream() else {
        return Advance::Nothing;
    };
    let Some(top) = stdout(&checkout.root, &["rev-parse", "--show-toplevel"])
        .map(|top| PathBuf::from(top.trim()))
    else {
        return Advance::Nothing;
    };
    // Registry commits, the ticket store, and sync hold this lock while they move `HEAD`.
    let Ok(_lock) = crate::store::lock_git_transaction(&checkout.root) else {
        return Advance::Nothing;
    };
    let resolve = |reference: &str| {
        stdout(&top, &["rev-parse", "--verify", "--quiet", reference])
            .map(|sha| sha.trim().to_owned())
    };
    let (Some(head), Some(tip)) = (resolve("HEAD"), resolve(&upstream.tracking)) else {
        return Advance::Nothing;
    };
    if head == tip {
        return Advance::Nothing;
    }
    let commits = match local_commits(checkout, &top, &head, &tip) {
        Some(commits) if !commits.is_empty() => commits,
        _ => return Advance::Nothing,
    };
    if !commits
        .iter()
        .any(|commit| commit.registry_only && commit.upstream)
    {
        return Advance::Nothing;
    }
    if let Some(reason) = refusal(checkout, &top, &upstream, &commits, &head, &tip) {
        return Advance::Kept(reason);
    }
    let Some(output) = completed(
        git(&top)
            .env("GIT_REFLOG_ACTION", REFLOG_ACTION)
            .args(["reset", "--quiet", "--keep", &tip]),
    ) else {
        return Advance::Kept("Git could not be run".into());
    };
    if !output.status.success() {
        return Advance::Kept(format!("Git refused to move the branch: {}", tail(&output)));
    }
    match resolve("ORIG_HEAD") {
        Some(previous) if previous == head => Advance::Dropped {
            branch: upstream
                .branch
                .strip_prefix("refs/heads/")
                .unwrap_or(&upstream.branch)
                .to_owned(),
            from: head,
            to: tip,
            dropped: commits.len(),
        },
        previous => Advance::Raced {
            previous: previous.unwrap_or_default(),
        },
    }
}

/// The commits on `head` that `tip` does not contain, oldest first. `None` when Git could
/// not list them.
fn local_commits(
    checkout: &Checkout,
    top: &Path,
    head: &str,
    tip: &str,
) -> Option<Vec<LocalCommit>> {
    let range = format!("{tip}..{head}");
    let listing = stdout(top, &["rev-list", "--reverse", "--parents", &range])?;
    // `git cherry` marks a commit whose patch is already upstream with `-`.
    let cherry = stdout(top, &["cherry", tip, head])?;
    let published = cherry
        .lines()
        .filter_map(|line| line.strip_prefix("- "))
        .map(str::trim)
        .collect::<BTreeSet<_>>();
    let mut commits = Vec::new();
    for line in listing.lines().filter(|line| !line.trim().is_empty()) {
        let mut shas = line.split_ascii_whitespace();
        let sha = shas.next()?;
        if shas.count() != 1 {
            // A merge is never dropped, so the branch stays.
            commits.push(LocalCommit {
                registry_only: false,
                upstream: false,
            });
            continue;
        }
        let paths = stdout(
            top,
            &[
                "diff-tree",
                "--no-commit-id",
                "--name-only",
                "--no-renames",
                "-r",
                "-z",
                sha,
            ],
        )?;
        let paths = paths
            .split('\0')
            .filter(|path| !path.is_empty())
            .collect::<Vec<_>>();
        let registry_only = !paths.is_empty() && checkout.only_registry_paths(&paths.join("\n"));
        // A rebuilt commit can coalesce several local commits, so a different patch still
        // counts as published when each path it touched already has the local entry upstream.
        let upstream = published.contains(sha)
            || (registry_only && {
                let mut args = vec!["--literal-pathspecs", "diff", "--quiet", head, tip, "--"];
                args.extend(paths.iter().copied());
                succeeds(top, &args)
            });
        commits.push(LocalCommit {
            registry_only,
            upstream,
        });
    }
    Some(commits)
}

/// Why the branch must stay where it is, if it must.
fn refusal(
    checkout: &Checkout,
    top: &Path,
    upstream: &Upstream,
    commits: &[LocalCommit],
    head: &str,
    tip: &str,
) -> Option<String> {
    if commits.iter().any(|commit| !commit.registry_only) {
        return Some("other local commits on this branch are not registry-only".into());
    }
    if commits.iter().any(|commit| !commit.upstream) {
        return Some("another local registry commit is not published yet".into());
    }
    if let Some(git_dir) = stdout(&checkout.root, &["rev-parse", "--absolute-git-dir"]) {
        let git_dir = Path::new(git_dir.trim());
        for (marker, what) in BUSY_MARKERS {
            if git_dir.join(marker).exists() {
                return Some(format!("{what} is in progress"));
            }
        }
    } else {
        return Some("the Git directory could not be read".into());
    }
    if stdout(&checkout.root, &["symbolic-ref", "-q", "HEAD"])
        .is_none_or(|branch| branch.trim() != upstream.branch)
    {
        return Some("the checked-out branch changed".into());
    }
    let names = |args: &[&str]| {
        stdout(top, args).map(|listing| {
            listing
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        })
    };
    let (Some(moving), Some(unstaged), Some(staged), Some(untracked)) = (
        names(&["diff", "--name-only", "--no-renames", "-z", head, tip]),
        names(&["diff", "--name-only", "--no-renames", "-z", head]),
        names(&[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            head,
        ]),
        names(&[
            "ls-files",
            "-z",
            "--others",
            "--exclude-standard",
            "--full-name",
        ]),
    ) else {
        return Some("local changes could not be listed".into());
    };
    // `reset --keep` would unstage them, so staged work keeps the branch where it is.
    if !staged.is_empty() {
        return Some("changes are staged in the index".into());
    }
    let conflicting = moving
        .iter()
        .filter(|path| unstaged.contains(*path) || untracked.contains(*path))
        .count();
    (conflicting > 0).then(|| {
        format!(
            "{conflicting} locally changed file{} would be changed by the upstream",
            if conflicting == 1 { "" } else { "s" }
        )
    })
}

/// Fold what [`drop_published_duplicates`] did into a `synced` status.
pub(super) fn report(status: &mut RegistrySyncStatus, advance: Advance) {
    match advance {
        Advance::Nothing => {}
        Advance::Dropped {
            branch,
            from,
            to,
            dropped,
        } => {
            status.detail = format!(
                "{}; dropped {dropped} published duplicate registry commit{} by moving {branch} \
                 from {from} to {to}",
                status.detail,
                if dropped == 1 { "" } else { "s" }
            );
        }
        Advance::Kept(reason) => {
            status.detail = format!(
                "{}; a published duplicate registry commit stays on this branch because {reason}; \
                 `git pull --rebase` drops it",
                status.detail
            );
        }
        Advance::Raced { previous } => {
            status.state = RegistrySyncState::Failed;
            status.detail = format!(
                "the branch moved while Hot Sheet dropped a published registry duplicate; \
                 `git reset --keep {previous}` restores it"
            );
        }
    }
}
