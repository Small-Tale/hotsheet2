//! Bounded checkout history for ticket commit evidence and code review.

use std::collections::HashMap;
use std::path::Path;

use crate::git::{self, GitError, GitOutput};
use crate::search_expression::{CommitReferences, commit_reference_texts};

pub const LOG_LIMIT: usize = 2_000;
const FIELD_SEPARATOR: char = '\u{1f}';
const RECORD_SEPARATOR: char = '\u{1e}';
type ReadGit = fn(&Path, &[&str]) -> Result<GitOutput, GitError>;

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("this checkout is not a readable Git repository")]
    NotRepository,
    #[error("could not inspect the Git repository: {0}")]
    Git(String),
}

/// The fields shared by the read-only evidence and code-review presentation.
pub struct CommitRecord<'a> {
    pub sha: &'a str,
    pub short_sha: &'a str,
    pub parents: &'a str,
    pub committed_at: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
    pub decorations: &'a str,
    pub source: Option<&'a str>,
}

pub struct UnmergedLog {
    pub output: String,
    pub worktrees: HashMap<String, String>,
}

/// One bounded history snapshot for ticket commit search. Only the subject and explicit
/// Refs lines establish an association.
pub fn commit_references(root: &Path) -> Result<CommitReferences, HistoryError> {
    commit_references_with(root, git::run_at)
}

/// Local evidence from exactly this checkout. A directory inside another repository
/// does not confer authority to read the enclosing checkout's history.
pub fn local_checkout_commit_references(root: &Path) -> Result<CommitReferences, HistoryError> {
    use hotsheet_sync::paths::{canonicalize, from_git};

    let root = canonicalize(root).map_err(|_| HistoryError::NotRepository)?;
    // Both ordinary checkouts and linked worktrees own a .git marker.
    if !root.join(".git").exists() {
        return Err(HistoryError::NotRepository);
    }
    let top = read_git_locally(&root, &["rev-parse", "--show-toplevel"])
        .map_err(|_| HistoryError::NotRepository)?
        .stdout_lossy();
    let top = canonicalize(from_git(top.trim_end_matches(['\n', '\r'])))
        .map_err(|_| HistoryError::NotRepository)?;
    if top != root {
        return Err(HistoryError::NotRepository);
    }
    commit_references_with(&root, read_git_locally)
}

fn read_git_locally(root: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    // Disable lazy fetch on partial clones. An empty transport allowlist also
    // prevents remote access on Git versions that ignore GIT_NO_LAZY_FETCH.
    git::run(
        git::command()
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", ""),
    )
}

fn commit_references_with(root: &Path, read: ReadGit) -> Result<CommitReferences, HistoryError> {
    let head = head_log_with(root, read)?;
    let unmerged = unmerged_log_with(root, read);
    let texts = parse_log(&head)
        .chain(unmerged.iter().flat_map(|log| parse_log(&log.output)))
        .flat_map(|commit| commit_reference_texts(commit.subject, commit.body))
        .map(str::to_owned)
        .collect();
    Ok(CommitReferences::new(texts))
}

/// Read the commits reachable from this checkout's HEAD, newest first.
/// An unborn HEAD has no history.
pub fn head_log(root: &Path) -> Result<String, HistoryError> {
    head_log_with(root, git::run_at)
}

fn head_log_with(root: &Path, read: ReadGit) -> Result<String, HistoryError> {
    if read(root, &["rev-parse", "--git-dir"]).is_err() {
        return Err(HistoryError::NotRepository);
    }
    match read(
        root,
        &[
            "log",
            "-n",
            &LOG_LIMIT.to_string(),
            "--decorate=short",
            &log_format(),
            "HEAD",
        ],
    ) {
        Ok(output) => Ok(output.stdout_lossy()),
        Err(_) if read(root, &["rev-parse", "--verify", "HEAD"]).is_err() => Ok(String::new()),
        Err(GitError::Spawn { source, .. }) => Err(HistoryError::Git(source.to_string())),
        Err(error) => Err(HistoryError::Git(error.stderr().trim().to_owned())),
    }
}

/// Read commits reachable from local branches or detached worktrees outside HEAD.
/// A missing HEAD or failed unmerged scan contributes no evidence.
pub fn unmerged_log(root: &Path) -> Option<UnmergedLog> {
    unmerged_log_with(root, git::run_at)
}

fn unmerged_log_with(root: &Path, read: ReadGit) -> Option<UnmergedLog> {
    if read(root, &["rev-parse", "--verify", "HEAD"]).is_err() {
        return None;
    }
    let worktrees = read(root, &["worktree", "list", "--porcelain"])
        .map(|output| parse_worktrees(&output.stdout_lossy()))
        .unwrap_or_default();
    let limit = LOG_LIMIT.to_string();
    let format = format!(
        "{}{FIELD_SEPARATOR}%S{RECORD_SEPARATOR}",
        log_format_fields()
    );
    let mut args = vec![
        "log",
        "-n",
        &limit,
        "--decorate=short",
        "--source",
        &format,
        "--branches",
    ];
    // Detached worktree HEADs are not branches. Ask this repository for their tips.
    args.extend(
        worktrees
            .keys()
            .filter(|tip| !tip.starts_with("refs/"))
            .map(String::as_str),
    );
    args.extend(["--not", "HEAD"]);
    Some(UnmergedLog {
        output: read(root, &args).ok()?.stdout_lossy(),
        worktrees,
    })
}

/// Map each linked worktree's branch or detached commit to its path.
fn parse_worktrees(output: &str) -> HashMap<String, String> {
    let mut tips = HashMap::new();
    for block in output.split("\n\n") {
        let mut path = None;
        let mut head = None;
        let mut branch = None;
        for line in block.lines() {
            if let Some(value) = line.strip_prefix("worktree ") {
                path = Some(value.to_owned());
            } else if let Some(value) = line.strip_prefix("HEAD ") {
                head = Some(value.to_owned());
            } else if let Some(value) = line.strip_prefix("branch ") {
                branch = Some(value.to_owned());
            }
        }
        if let (Some(path), Some(tip)) = (path, branch.or(head)) {
            tips.insert(tip, path);
        }
    }
    tips
}

pub fn log_format() -> String {
    format!("{}{RECORD_SEPARATOR}", log_format_fields())
}

fn log_format_fields() -> String {
    format!(
        "--format=%H{FIELD_SEPARATOR}%h{FIELD_SEPARATOR}%P{FIELD_SEPARATOR}%cI{FIELD_SEPARATOR}%s{FIELD_SEPARATOR}%b{FIELD_SEPARATOR}%D"
    )
}

/// Parse the preserved log framing for both consumers, without copying commit fields.
pub fn parse_log(output: &str) -> impl Iterator<Item = CommitRecord<'_>> {
    output.split(RECORD_SEPARATOR).filter_map(|record| {
        let record = record.trim_start_matches(['\r', '\n']);
        if record.is_empty() {
            return None;
        }
        let mut fields = record.splitn(8, FIELD_SEPARATOR);
        Some(CommitRecord {
            sha: fields.next()?,
            short_sha: fields.next()?,
            parents: fields.next()?,
            committed_at: fields.next()?,
            subject: fields.next()?,
            body: fields.next()?.trim_end_matches(['\r', '\n']),
            decorations: fields.next().unwrap_or("").trim_matches(['\r', '\n']),
            source: fields
                .next()
                .map(|source| source.trim_matches(['\r', '\n']))
                .filter(|source| !source.is_empty()),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) -> String {
        git::run(
            git::command_in(root)
                .args([
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args),
        )
        .unwrap()
        .stdout_lossy()
    }

    #[test]
    fn hs2_xztej8_scans_only_the_prior_checkout_history_windows() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        assert!(matches!(
            commit_references(root),
            Err(HistoryError::NotRepository)
        ));
        git(
            root,
            &["init", "--quiet", "--template=", "--initial-branch=main"],
        );
        assert!(commit_references(root).unwrap().texts().is_empty());
        git(
            root,
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "HS-HEAD Work",
                "-m",
                "Body only HS-BODY\n\nRefs: HS-REF",
            ],
        );
        git(root, &["switch", "--quiet", "-c", "topic"]);
        git(
            root,
            &["commit", "--quiet", "--allow-empty", "-m", "HS-BRANCH Work"],
        );
        git(root, &["switch", "--quiet", "main"]);
        let detached = root.join("detached");
        git(
            root,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                detached.to_str().unwrap(),
                "HEAD",
            ],
        );
        git(
            &detached,
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "HS-DETACHED Work",
            ],
        );
        let remote_only = git(
            root,
            &[
                "commit-tree",
                "HEAD^{tree}",
                "-p",
                "HEAD",
                "-m",
                "HS-REMOTE Work",
            ],
        );
        git(
            root,
            &["update-ref", "refs/remotes/origin/only", remote_only.trim()],
        );

        let evidence = commit_references(root).unwrap();
        for present in ["HS-HEAD", "hs-ref", "HS-BRANCH", "HS-DETACHED"] {
            assert!(evidence.contains(present), "{present}");
        }
        for absent in ["HS-HEA", "HS-BODY", "HS-REMOTE"] {
            assert!(!evidence.contains(absent), "{absent}");
        }
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let inherited = commit_references(&nested).unwrap();
        assert_eq!(inherited.texts(), evidence.texts());

        assert!(matches!(
            local_checkout_commit_references(&nested),
            Err(HistoryError::NotRepository)
        ));
        let local = local_checkout_commit_references(root).unwrap();
        assert_eq!(local.texts(), evidence.texts());
        assert!(
            local_checkout_commit_references(&detached)
                .unwrap()
                .contains("HS-DETACHED")
        );
    }

    #[test]
    fn hs2_sr4vek_does_not_fetch_a_missing_promisor_commit() {
        let fixture = tempfile::tempdir().unwrap();
        let origin = fixture.path().join("origin");
        let checkout = fixture.path().join("checkout");
        std::fs::create_dir(&origin).unwrap();
        git(
            &origin,
            &["init", "--quiet", "--template=", "--initial-branch=main"],
        );
        git(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "HS-PARENT Work"],
        );
        git(
            &origin,
            &["commit", "--quiet", "--allow-empty", "-m", "HS-HEAD Work"],
        );
        git(
            fixture.path(),
            &[
                "clone",
                "--quiet",
                "--no-hardlinks",
                origin.to_str().unwrap(),
                checkout.to_str().unwrap(),
            ],
        );
        git(&checkout, &["config", "remote.origin.promisor", "true"]);
        git(&checkout, &["config", "protocol.file.allow", "always"]);
        let parent = git(&origin, &["rev-parse", "HEAD^"]);
        let (prefix, rest) = parent.trim().split_at(2);
        let missing = checkout.join(".git/objects").join(prefix).join(rest);
        std::fs::remove_file(&missing).unwrap();

        assert!(local_checkout_commit_references(&checkout).is_err());
        assert!(read_git_locally(&checkout, &["cat-file", "-e", parent.trim()]).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn worktree_porcelain_maps_only_real_tips() {
        let sha = "a".repeat(40);
        let porcelain = format!(
            "worktree /repo\nHEAD {b}\nbranch refs/heads/main\n\n\
             worktree /wt/feature\nHEAD {c}\nbranch refs/heads/feature\n\n\
             worktree /wt/detached\nHEAD {sha}\ndetached\n\n\
             worktree /wt/bare\nbare\n",
            b = "b".repeat(40),
            c = "c".repeat(40),
        );
        let tips = parse_worktrees(&porcelain);
        assert_eq!(tips.get("refs/heads/feature").unwrap(), "/wt/feature");
        assert_eq!(tips.get(&sha).unwrap(), "/wt/detached");
        assert_eq!(tips.len(), 3);
    }
}
