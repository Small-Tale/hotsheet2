//! Checkout-local Git observations for branch ticket search and milestone commit reachability.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Stdio;

use serde::Serialize;
use thiserror::Error;

use crate::milestone_project::ProjectMembers;
use crate::search_expression::{
    CommitReferences, commit_reference_texts, mentions_ticket_reference,
};

const LOG_LIMIT: usize = 2_000;
const LOG_FORMAT: &str = "--format=%H%x00%h%x00%cI%x00%s%x00%b";

#[derive(Debug, Error)]
pub enum MilestoneGitError {
    #[error("checkout is not a Git repository")]
    NotRepository,
    #[error("could not read Git evidence: {0}")]
    Git(String),
}

struct ScannedCommit<'a> {
    sha: &'a str,
    short_sha: &'a str,
    committed_at: &'a str,
    subject: &'a str,
    body: &'a str,
}

fn parse_log(output: &str) -> Vec<ScannedCommit<'_>> {
    let mut fields = output.split_terminator('\0');
    std::iter::from_fn(|| {
        Some(ScannedCommit {
            sha: fields.next()?,
            short_sha: fields.next()?,
            committed_at: fields.next()?,
            subject: fields.next()?,
            body: fields.next()?,
        })
    })
    .collect()
}

/// A named local branch or remote-tracking branch and its exact observed tip.
#[derive(PartialEq, Eq)]
struct BranchTip {
    reference: String,
    commit: String,
}

fn branch_tips(root: &Path) -> Result<Vec<BranchTip>, MilestoneGitError> {
    Ok(git_output(
        root,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(symref)",
            "refs/heads/",
            "refs/remotes/",
        ],
    )?
    .lines()
    .filter_map(|line| {
        let mut fields = line.split('\0');
        let reference = fields.next()?;
        let commit = fields.next()?;
        let symbolic = fields.next()?;
        symbolic.is_empty().then(|| BranchTip {
            reference: reference.to_owned(),
            commit: commit.to_owned(),
        })
    })
    .collect())
}

fn branch_tip<'a>(tips: &'a [BranchTip], branch: &str) -> Option<&'a BranchTip> {
    let fully_qualified = branch.starts_with("refs/heads/") || branch.starts_with("refs/remotes/");
    if fully_qualified {
        return tips.iter().find(|tip| tip.reference == branch);
    }
    tips.iter()
        .find(|tip| tip.reference.strip_prefix("refs/heads/") == Some(branch))
        .or_else(|| {
            tips.iter()
                .find(|tip| tip.reference.strip_prefix("refs/remotes/") == Some(branch))
        })
}

fn default_branch_tip<'a>(root: &Path, tips: &'a [BranchTip]) -> Option<&'a BranchTip> {
    let reference = git_output(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .ok()?;
    tips.iter().find(|tip| tip.reference == reference.trim())
}

/// Exact proven reachability of a code commit from the observed default branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultBranchReachability {
    Merged,
    Unmerged,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MilestoneCommit {
    pub sha: String,
    pub short_sha: String,
    pub subject: String,
    pub committed_at: String,
    pub tickets: Vec<String>,
    pub default_branch_state: DefaultBranchReachability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MilestoneCommitPage {
    pub items: Vec<MilestoneCommit>,
    pub next_cursor: Option<usize>,
    pub default_branch: Option<String>,
    pub history_truncated: bool,
    pub unavailable_sources: usize,
}

fn default_branch_reachability(
    root: &Path,
    commit: &str,
    tip: Option<&BranchTip>,
    shallow: bool,
) -> DefaultBranchReachability {
    let Some(tip) = tip else {
        return DefaultBranchReachability::Unknown;
    };
    let code = crate::git::command()
        .arg("-C")
        .arg(root)
        .args(["merge-base", "--is-ancestor", "--", commit, &tip.commit])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .and_then(|status| status.code());
    match code {
        Some(0) => DefaultBranchReachability::Merged,
        Some(1) if !shallow => DefaultBranchReachability::Unmerged,
        _ => DefaultBranchReachability::Unknown,
    }
}

/// A bounded branch history using a tip enumerated by Git. User input selects a
/// branch by equality and never enters a revision expression.
pub fn branch_commit_references(
    root: &Path,
    branches: &[String],
) -> Result<BTreeMap<String, CommitReferences>, MilestoneGitError> {
    if !git_success(root, &["rev-parse", "--git-dir"]) {
        return Err(MilestoneGitError::NotRepository);
    }
    let tips = branch_tips(root)?;
    let limit = LOG_LIMIT.to_string();
    let format = LOG_FORMAT;
    branches
        .iter()
        .filter_map(|branch| branch_tip(&tips, branch).map(|tip| (branch, tip)))
        .map(|(branch, tip)| {
            let output = git_output(
                root,
                &["log", "-z", "-n", &limit, format, &tip.commit, "--"],
            )?;
            let texts = parse_log(&output)
                .iter()
                .flat_map(|commit| commit_reference_texts(commit.subject, commit.body))
                .map(str::to_owned)
                .collect();
            Ok((branch.clone(), CommitReferences::new(texts)))
        })
        .collect()
}

pub fn milestone_commit_page(
    root: &Path,
    members: &ProjectMembers,
    milestone: &str,
    cursor: usize,
    requested: usize,
) -> Result<MilestoneCommitPage, MilestoneGitError> {
    if !git_success(root, &["rev-parse", "--git-dir"]) {
        return Err(MilestoneGitError::NotRepository);
    }
    let ticket_slugs: BTreeSet<_> = members
        .members
        .iter()
        .filter(|row| row.milestone.as_deref() == Some(milestone))
        .filter(|row| !matches!(row.status.as_deref(), Some("moved" | "deleted")))
        .map(|row| row.slug.as_str())
        .collect();
    let tips = branch_tips(root)?;
    let default_branch = default_branch_tip(root, &tips);
    let shallow = git_output(root, &["rev-parse", "--is-shallow-repository"])
        .map_or(true, |result| result.trim() != "false");
    let limit = (LOG_LIMIT + 1).to_string();
    let format = LOG_FORMAT;
    let mut args = vec!["log", "-z", "-n", &limit, format, "--branches", "--remotes"];
    let has_head = git_success(root, &["rev-parse", "--verify", "HEAD"]);
    if has_head {
        args.push("HEAD");
    }
    args.push("--");
    let output = if (!has_head && tips.is_empty()) || ticket_slugs.is_empty() {
        String::new()
    } else {
        git_output(root, &args)?
    };
    let commits = parse_log(&output);
    let requested = requested.clamp(1, 100);
    let mut matching = commits
        .iter()
        .take(LOG_LIMIT)
        .filter(|commit| {
            matches!(commit.sha.len(), 40 | 64)
                && commit.sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        .filter_map(|commit| {
            let tickets: Vec<_> = ticket_slugs
                .iter()
                .filter(|slug| {
                    commit_reference_texts(commit.subject, commit.body)
                        .any(|text| mentions_ticket_reference(text, slug))
                })
                .map(|slug| (*slug).to_owned())
                .collect();
            (!tickets.is_empty()).then_some((commit, tickets))
        })
        .skip(cursor)
        .take(requested + 1)
        .collect::<Vec<_>>();
    let next_cursor = (matching.len() > requested).then(|| cursor + requested);
    matching.truncate(requested);
    let items = matching
        .into_iter()
        .map(|(commit, tickets)| MilestoneCommit {
            default_branch_state: default_branch_reachability(
                root,
                commit.sha,
                default_branch,
                shallow,
            ),
            sha: commit.sha.to_owned(),
            short_sha: commit.short_sha.to_owned(),
            subject: commit.subject.to_owned(),
            committed_at: commit.committed_at.to_owned(),
            tickets,
        })
        .collect();
    Ok(MilestoneCommitPage {
        items,
        next_cursor,
        default_branch: default_branch
            .map(|tip| tip.reference.trim_start_matches("refs/remotes/").to_owned()),
        history_truncated: commits.len() > LOG_LIMIT || shallow,
        unavailable_sources: members.unavailable.len(),
    })
}

fn git_output(root: &Path, args: &[&str]) -> Result<String, MilestoneGitError> {
    let output = crate::git::command()
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| MilestoneGitError::Git(error.to_string()))?;
    if !output.status.success() {
        return Err(MilestoneGitError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_success(root: &Path, args: &[&str]) -> bool {
    crate::git::command()
        .arg("-C")
        .arg(root)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
