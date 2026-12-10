//! Prune integrated `merge-pending/<SLUG>` remote branches (HS2-ZTG8FD).
//!
//! The ai-playbook workflow (HS2-8HCBA1) keeps completed side-branch work on the remote
//! under `merge-pending/<SLUG>[-<label>]` until its integration ticket lands it on the
//! shipping branch. This headless step finds those branches and deletes one only when
//! every commit it carries is integrated by a named [`IntegrationRule`] **and** its named
//! ticket is closed. It is a dry run unless `apply` is set, and a rerun is a no-op.
//!
//! A commit is integrated when it is already on the shipping branch, or its patch shipped
//! verbatim there (a cherry-pick with a new SHA). HS2-NNFFXA: patch identity is
//! `git patch-id --verbatim`, not `git cherry`'s, which ignores whitespace, so a shipped
//! version that differs only inside a string literal or in indentation is a different
//! patch and the branch stays. A Git without `--verbatim` fails the run before anything is
//! deleted.
//!
//! HS2-R91GM7's own-slug subject rule still names commits whose exact subject, led by the
//! branch ticket's own slug, shipped with a changed patch, as in a conflicted cherry-pick.
//! Since HS2-NNFFXA it only reports them: their branch is kept as `changed_patches` for
//! review, because the subject cannot show that the branch's content shipped. It never
//! matches another ticket's commit carried by a stacked or batch branch.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hotsheet_model::Status;
use serde::Serialize;

/// The remote branch namespace this command owns.
pub const PREFIX: &str = "merge-pending/";

#[derive(Clone, Debug)]
pub struct PruneOptions {
    /// Any checkout of the repository whose remote holds the branches.
    pub project: PathBuf,
    pub remote: String,
    /// Shipping ref to compare against; defaults to `<remote>/HEAD`, else `<remote>/main`.
    pub shipping: Option<String>,
    /// Delete eligible branches; otherwise only report.
    pub apply: bool,
    /// Refresh remote-tracking refs first (`git fetch --prune <remote>`).
    pub fetch: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Eligible; a dry run left it in place.
    WouldDelete,
    Deleted,
    Kept,
    /// Eligible, but `git push --delete` failed; see `error`.
    DeleteFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepReason {
    /// The name is not `merge-pending/<SLUG>[-<label>]`.
    MalformedName,
    /// No ticket with that slug exists in the store.
    UnknownSlug,
    /// Some commits are neither on the shipping branch nor patch-equivalent there.
    UnintegratedCommits,
    /// The named ticket is not completed, verified, archived, or deleted.
    TicketOpen,
    /// The ticket moved to another store, so its completion cannot be read here.
    TicketMoved,
    /// HS2-NNFFXA: some commits shipped only under their own-slug subject with a different
    /// patch, so the branch may hold the only copy of the intended version; review it.
    ChangedPatches,
}

/// How a branch's commits reached the shipping branch (HS2-R91GM7). A branch reports the
/// weakest rule any of its commits needed, in this order from strongest to weakest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationRule {
    /// Every commit is reachable from the shipping branch (merge or fast-forward).
    Ancestor,
    /// Some commits were cherry-picked with new SHAs; their verbatim patch ids shipped.
    PatchId,
    /// Some patches changed during integration; their exact subject, led by the branch
    /// ticket's own slug, is on the shipping branch. Reported, never deleted (HS2-NNFFXA).
    OwnSlugSubject,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BranchVerdict {
    /// Remote branch name, for example `merge-pending/HS2-FZAE4Y-batch-2`.
    pub branch: String,
    pub slug: Option<String>,
    pub ticket_status: Option<Status>,
    /// The rule that showed every commit integrated; `None` while any commit is not.
    pub rule: Option<IntegrationRule>,
    /// Commits off the shipping branch whose verbatim patch id shipped.
    pub patch_equivalent: usize,
    /// Commits matched only by the own-slug subject rule.
    pub subject_matched: usize,
    /// Commits no rule matched.
    pub unintegrated: usize,
    /// `<short sha> <subject>` of each unmatched commit, for human review.
    pub unintegrated_commits: Vec<String>,
    pub action: Action,
    pub reason: Option<KeepReason>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    pub remote: String,
    pub shipping: String,
    pub apply: bool,
    /// Set when refreshing the remote failed; verdicts then use the last fetched refs.
    pub fetch_error: Option<String>,
    pub branches: Vec<BranchVerdict>,
}

/// The ticket slug a `merge-pending/` branch names: `<PREFIX>-<ID>` with an optional
/// `-<label>` suffix, for example `HS2-FZAE4Y` from `HS2-FZAE4Y-batch-2`.
pub fn parse_slug(name: &str) -> Option<String> {
    let rest = name.strip_prefix(PREFIX)?;
    let mut parts = rest.splitn(3, '-');
    let prefix = parts.next()?;
    let id = parts.next()?;
    let label = parts.next();
    let upper_alnum = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    };
    let valid = prefix.starts_with(|c: char| c.is_ascii_uppercase())
        && upper_alnum(prefix)
        && upper_alnum(id)
        && label.is_none_or(|label| !label.is_empty() && !label.contains('/'));
    valid.then(|| format!("{prefix}-{id}"))
}

fn git(project: &Path, args: &[&str]) -> Result<String> {
    let output = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(project)
        .args(args)
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn shipping_ref(options: &PruneOptions) -> Result<String> {
    let shipping = match &options.shipping {
        Some(shipping) => shipping.clone(),
        None => git(
            &options.project,
            &[
                "rev-parse",
                "--abbrev-ref",
                &format!("{}/HEAD", options.remote),
            ],
        )
        .map(|name| name.trim().to_owned())
        .unwrap_or_else(|_| format!("{}/main", options.remote)),
    };
    git(
        &options.project,
        &["rev-parse", "--verify", &format!("{shipping}^{{commit}}")],
    )
    .with_context(|| format!("shipping ref {shipping} does not resolve to a commit"))?;
    Ok(shipping)
}

/// Per-branch commit classification by [`IntegrationRule`].
#[derive(Debug, Default)]
struct Integration {
    patch_equivalent: usize,
    subject_matched: usize,
    unintegrated: Vec<String>,
}

impl Integration {
    fn rule(&self) -> Option<IntegrationRule> {
        if !self.unintegrated.is_empty() {
            None
        } else if self.subject_matched > 0 {
            Some(IntegrationRule::OwnSlugSubject)
        } else if self.patch_equivalent > 0 {
            Some(IntegrationRule::PatchId)
        } else {
            Some(IntegrationRule::Ancestor)
        }
    }
}

/// Whether `subject` is led by exactly `slug` as its first whitespace-separated token.
pub fn subject_leads_with_slug(subject: &str, slug: &str) -> bool {
    subject.split_whitespace().next() == Some(slug)
}

/// `git patch-id --verbatim` over `input` (HS2-NNFFXA): `(patch id, commit id)` pairs.
/// Verbatim ids keep whitespace, so a whitespace-only change is a different patch. A Git
/// without `--verbatim` fails here, and the caller refuses rather than falling back.
fn verbatim_patch_ids(project: &Path, input: Vec<u8>) -> Result<Vec<(String, String)>> {
    use std::io::Write;
    use std::process::Stdio;
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let mut child = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(project)
        .args(["patch-id", "--verbatim"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running git patch-id")?;
    let mut stdin = child.stdin.take().context("git patch-id has no stdin")?;
    // Write from a thread so a large patch stream cannot deadlock against the output pipe.
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().context("running git patch-id")?;
    let written = writer
        .join()
        .map_err(|_| anyhow::anyhow!("git patch-id input writer panicked"))?;
    if !output.status.success() {
        bail!(
            "git patch-id --verbatim: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    written.context("writing to git patch-id")?;
    Ok(String::from_utf8(output.stdout)?
        .lines()
        .filter_map(|line| {
            let (patch, commit) = line.split_once(' ')?;
            Some((patch.to_owned(), commit.trim().to_owned()))
        })
        .collect())
}

fn git_bytes(project: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(project)
        .args(args)
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// Verbatim patch ids of every non-merge commit on `base..shipping`, cached per base.
fn shipped_patch_ids<'a>(
    project: &Path,
    shipping: &str,
    base: &str,
    cache: &'a mut std::collections::HashMap<String, std::collections::HashSet<String>>,
) -> Result<&'a std::collections::HashSet<String>> {
    if !cache.contains_key(base) {
        let log = git_bytes(
            project,
            &[
                "log",
                "--no-merges",
                "--format=commit %H",
                "-p",
                "--binary",
                &format!("{base}..{shipping}"),
            ],
        )?;
        let ids = verbatim_patch_ids(project, log)?
            .into_iter()
            .map(|(patch, _)| patch)
            .collect();
        cache.insert(base.to_owned(), ids);
    }
    Ok(&cache[base])
}

/// The verbatim patch id of one commit, or `None` when it has no patch to compare.
fn commit_patch_id(project: &Path, commit: &str) -> Result<Option<String>> {
    let mut diff = git_bytes(project, &["show", "--format=", "--binary", commit])?;
    if diff.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    diff.push(b'\n');
    Ok(verbatim_patch_ids(project, diff)?
        .into_iter()
        .next()
        .map(|(patch, _)| patch))
}

/// Classify every commit of `branch` (a full ref) that is not on `shipping`.
fn classify(
    project: &Path,
    shipping: &str,
    branch: &str,
    slug: Option<&str>,
    cache: &mut std::collections::HashMap<String, std::collections::HashSet<String>>,
) -> Result<Integration> {
    let mut integration = Integration::default();
    let mut missing = Vec::new();
    let commits = git(
        project,
        &[
            "log",
            "--reverse",
            "--format=%H %P%x09%s",
            &format!("{shipping}..{branch}"),
        ],
    )?;
    if !commits.trim().is_empty() {
        let base = git(project, &["merge-base", shipping, branch])?
            .trim()
            .to_owned();
        for line in commits.lines().filter(|line| !line.is_empty()) {
            let (ids, subject) = line.split_once('\t').unwrap_or((line, ""));
            let mut ids = ids.split_whitespace();
            let sha = ids.next().unwrap_or_default().to_owned();
            // HS2-NNFFXA: a merge commit's own changes are never judged by patch identity.
            let merge = ids.count() > 1;
            let shipped = !merge
                && match commit_patch_id(project, &sha)? {
                    Some(patch) => {
                        shipped_patch_ids(project, shipping, &base, cache)?.contains(&patch)
                    }
                    None => false,
                };
            if shipped {
                integration.patch_equivalent += 1;
            } else {
                missing.push((sha, subject.to_owned()));
            }
        }
    }
    // HS2-R91GM7: only the branch ticket's own slug may vouch for a changed patch.
    let candidates = slug.is_some_and(|slug| {
        missing
            .iter()
            .any(|(_, subject)| subject_leads_with_slug(subject, slug))
    });
    let shipped_subjects: std::collections::HashSet<String> = if candidates {
        git(
            project,
            &[
                "log",
                "--no-merges",
                "--format=%s",
                &format!("{branch}..{shipping}"),
            ],
        )?
        .lines()
        .map(str::to_owned)
        .collect()
    } else {
        Default::default()
    };
    for (sha, subject) in missing {
        let own = slug.is_some_and(|slug| subject_leads_with_slug(&subject, slug));
        if own && shipped_subjects.contains(&subject) {
            integration.subject_matched += 1;
        } else {
            let short: String = sha.chars().take(12).collect();
            integration.unintegrated.push(format!("{short} {subject}"));
        }
    }
    Ok(integration)
}

fn is_closed(status: Status) -> bool {
    matches!(
        status,
        Status::Completed | Status::Verified | Status::Archive | Status::Deleted
    )
}

/// Evaluate, and with `apply` delete, every `<remote>/merge-pending/*` branch.
/// `status_of` resolves a slug to its ticket status, or `None` for an unknown slug.
pub fn prune(
    options: &PruneOptions,
    status_of: &dyn Fn(&str) -> Result<Option<Status>>,
) -> Result<PruneReport> {
    let fetch_error = options
        .fetch
        .then(|| {
            git(
                &options.project,
                &["fetch", "--prune", "--quiet", &options.remote],
            )
            .err()
        })
        .flatten()
        .map(|error| error.to_string());
    let shipping = shipping_ref(options)?;
    let tracking = format!("refs/remotes/{}/", options.remote);
    let refs = git(
        &options.project,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("{tracking}{PREFIX}"),
        ],
    )?;
    let mut branches = Vec::new();
    let mut shipped_ids = std::collections::HashMap::new();
    for full in refs.lines().filter(|line| !line.is_empty()) {
        let branch = full.strip_prefix(&tracking).unwrap_or(full).to_owned();
        let slug = parse_slug(&branch);
        let integration = classify(
            &options.project,
            &shipping,
            full,
            slug.as_deref(),
            &mut shipped_ids,
        )?;
        let unintegrated = integration.unintegrated.len();
        let ticket_status = match &slug {
            Some(slug) => status_of(slug)?,
            None => None,
        };
        let reason = match (&slug, ticket_status) {
            (None, _) => Some(KeepReason::MalformedName),
            (Some(_), None) => Some(KeepReason::UnknownSlug),
            _ if unintegrated > 0 => Some(KeepReason::UnintegratedCommits),
            (Some(_), Some(Status::Moved)) => Some(KeepReason::TicketMoved),
            (Some(_), Some(status)) if !is_closed(status) => Some(KeepReason::TicketOpen),
            // HS2-NNFFXA: a subject cannot prove the branch's content shipped.
            _ if integration.subject_matched > 0 => Some(KeepReason::ChangedPatches),
            _ => None,
        };
        let (action, error) = match (reason, options.apply) {
            (Some(_), _) => (Action::Kept, None),
            (None, false) => (Action::WouldDelete, None),
            (None, true) => match git(
                &options.project,
                &["push", "--quiet", &options.remote, "--delete", &branch],
            ) {
                Ok(_) => (Action::Deleted, None),
                Err(error) => (Action::DeleteFailed, Some(error.to_string())),
            },
        };
        branches.push(BranchVerdict {
            branch,
            slug,
            ticket_status,
            rule: integration.rule(),
            patch_equivalent: integration.patch_equivalent,
            subject_matched: integration.subject_matched,
            unintegrated,
            unintegrated_commits: integration.unintegrated,
            action,
            reason,
            error,
        });
    }
    Ok(PruneReport {
        remote: options.remote.clone(),
        shipping,
        apply: options.apply,
        fetch_error,
        branches,
    })
}

#[cfg(test)]
#[path = "merge_pending_tests.rs"]
mod tests;
