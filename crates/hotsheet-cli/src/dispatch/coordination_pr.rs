//! Headless PR-review integration commands (HS2-SHA5NM): `pr-open`, `pr-sync`, `pr-merge`
//! and `pr-list`. Git and GitHub facts are read here; the fenced transitions and the
//! pull request ledger live in `hotsheet_cli::coordination::pull_request`.
//!
//! The review branch carries the worker's exact verified handoff commit: `pr-open` pushes
//! `<commit>:refs/heads/review/<SLUG>` and GitHub computes the merge against the current
//! base, so nothing is rebuilt or re-gated locally. A correction assignment after a review
//! return pushes its corrected commit to the same branch (a lease-checked force push of
//! that review branch only) and so updates the same pull request.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use hotsheet_cli::coordination::pull_request::{
    PullRequestObservation, PullRequestOutcome, PullRequestRecord, PullRequestState, review_branch,
};
use hotsheet_cli::coordination::{Coordinator, Phase};
use hotsheet_extsync::github::UreqGitHubTransport;
use hotsheet_extsync::github_pulls::{
    GitHubPulls, MergeMethod, PullRequest, ReviewDecision, review_decision,
};
use serde_json::json;

use super::super::job_github::{DEFAULT_API, UreqGithubApi};
use super::{CoordinationCmd, Ctx, git_output};

/// `--method` of `pr-merge`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum PrMergeMethod {
    /// A merge commit: the reviewed head commit reaches main unchanged.
    #[default]
    Merge,
    Squash,
    Rebase,
}

impl From<PrMergeMethod> for MergeMethod {
    fn from(method: PrMergeMethod) -> Self {
        match method {
            PrMergeMethod::Merge => Self::Merge,
            PrMergeMethod::Squash => Self::Squash,
            PrMergeMethod::Rebase => Self::Rebase,
        }
    }
}

/// The code host of the project's remote, with credentials held in memory only.
struct Host {
    repository: String,
    api_base: String,
    token: hotsheet_sync::secret::SecretString,
}

impl Host {
    fn pulls<'a>(&'a self, transport: &'a UreqGitHubTransport) -> GitHubPulls<'a> {
        GitHubPulls::new(transport, &self.api_base, self.token.expose())
    }
}

/// The host part of a Git remote URL (`scheme://[user@]host[:port]/…` or `user@host:…`).
fn remote_host(url: &str) -> Option<String> {
    let url = url.trim();
    let authority = match url.split_once("://") {
        Some((_, rest)) => rest.split('/').next()?,
        None => url.split_once(':')?.0,
    };
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The API host of a configured API root, for GitHub Enterprise Server remotes.
fn api_host(base: &str) -> Option<String> {
    remote_host(base)
}

/// Resolve the GitHub repository of `remote` and the API credentials the CI watch uses.
/// Only GitHub remotes are supported: github.com, or the host of a configured
/// `HOTSHEET_GITHUB_API_URL` (GitHub Enterprise Server).
fn host(project: &Path, remote: &str) -> Result<Host> {
    // The raw configured URL, before any `insteadOf` rewrite, names the code host.
    let output = git_output(
        project,
        &["config", "--get", &format!("remote.{remote}.url")],
    )?;
    ensure!(
        output.status.success(),
        "remote {remote} is not configured in this checkout"
    );
    let url = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let unsupported = || {
        anyhow::anyhow!(
            "unsupported code host for remote {remote}: pr-review integration supports GitHub remotes only (HS2-SHA5NM)"
        )
    };
    let remote_host = remote_host(&url).ok_or_else(unsupported)?;
    let repository = hotsheet_jobs::repo_from_remote(&url).ok_or_else(unsupported)?;
    let Host {
        api_base, token, ..
    } = api(String::new())?;
    let github = remote_host == "github.com";
    let enterprise = api_base != DEFAULT_API && api_host(&api_base).as_ref() == Some(&remote_host);
    if !github && !enterprise {
        return Err(unsupported());
    }
    Ok(Host {
        repository,
        api_base,
        token,
    })
}

/// The API root and token, resolved like the CI watch's, for an already validated
/// `repository` (a ledger record's).
fn api(repository: String) -> Result<Host> {
    let mut api = UreqGithubApi::new(&hotsheet_plugins::hotsheet_home());
    let (api_base, token) = api.credentials().ok_or_else(|| {
        anyhow::anyhow!(
            "GitHub credentials unavailable: set GH_TOKEN or GITHUB_TOKEN, or sign in with `gh auth login`; \
             HOTSHEET_GITHUB_API_URL must be HTTPS"
        )
    })?;
    Ok(Host {
        repository,
        api_base,
        token,
    })
}

fn git_text(project: &Path, args: &[&str]) -> Result<String> {
    let output = git_output(project, args)?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Push `commit` to `branch` on `remote`, replacing an older review head only with a lease.
fn push_review_branch(project: &Path, remote: &str, branch: &str, commit: &str) -> Result<()> {
    git_text(
        project,
        &["cat-file", "-e", &format!("{commit}^{{commit}}")],
    )
    .with_context(|| format!("handoff commit {commit} is not in this checkout"))?;
    let reference = format!("refs/heads/{branch}");
    let listed = git_text(project, &["ls-remote", remote, &reference])?;
    let current = listed.split_whitespace().next().map(str::to_owned);
    if current.as_deref() == Some(commit) {
        return Ok(());
    }
    let refspec = format!("{commit}:{reference}");
    let lease = format!(
        "--force-with-lease={reference}:{}",
        current.as_deref().unwrap_or("")
    );
    git_text(project, &["push", "--quiet", &lease, remote, &refspec])?;
    Ok(())
}

fn body(preflight: &hotsheet_cli::coordination::pull_request::PullRequestPreflight) -> String {
    let a = &preflight.assignment;
    let scope = if a.scope.is_empty() {
        "- No declared path scope (legacy assignment); review the full diff.".to_owned()
    } else {
        a.scope
            .iter()
            .map(|path| format!("- `{path}`"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "Hot Sheet ticket: {slug} (`{ticket}`)\n\n\
         ## Scope\n\n{scope}\n\n\
         ## Gate evidence\n\n\
         - Verified handoff commit: `{commit}`\n\
         - Assignment `{id}` by worker `{worker}`; the ticket's integration handoff note \
         records the gate that passed.\n\n\
         Opened by the Hot Sheet integrator under the pr-review integration strategy \
         (HS2-SHA5NM). Merge only after approval and the required checks.",
        slug = a.slug,
        ticket = a.ticket.qualified(),
        commit = a.commit.as_deref().unwrap_or_default(),
        id = a.id,
        worker = a.worker,
    )
}

/// One authoritative read: the pull request and its reviews, reduced to a state.
fn observe(
    host: &Host,
    transport: &UreqGitHubTransport,
    record: &PullRequestRecord,
    signal: Option<String>,
) -> Result<(PullRequest, PullRequestObservation)> {
    let pulls = host.pulls(transport);
    let pull = pulls.get(&record.repository, record.number)?;
    let state = if pull.merged {
        PullRequestState::Merged
    } else if pull.state == "closed" {
        PullRequestState::Closed
    } else {
        match review_decision(
            &pulls.reviews(&record.repository, record.number)?,
            &pull.head_sha,
        ) {
            ReviewDecision::ChangesRequested => PullRequestState::ChangesRequested,
            ReviewDecision::Approved => PullRequestState::Approved,
            ReviewDecision::Pending => PullRequestState::Open,
        }
    };
    let observation = PullRequestObservation {
        number: pull.number,
        state,
        head_sha: pull.head_sha.clone(),
        merge_commit: pull.merge_commit_sha.clone().filter(|_| pull.merged),
        updated_at: pull.updated_at.clone(),
        signal,
    };
    Ok((pull, observation))
}

/// Apply one read and carry its decision out: a review return for requested changes or a
/// closed pull request; the shipping commit for a merged one.
fn apply(
    coordinator: &Coordinator,
    ctx: &Ctx,
    project: &Path,
    integrator: &super::Identity,
    now: i64,
    id: &str,
    observation: PullRequestObservation,
) -> Result<serde_json::Value> {
    let (record, outcome) = coordinator.pull_request_observed(
        &integrator.id,
        &integrator.session,
        now,
        id,
        observation,
    )?;
    let mut report = json!({"assignment": id, "outcome": outcome, "pull_request": record});
    match outcome {
        PullRequestOutcome::ReturnNeeded => {
            let returned = coordinator.pull_request_review_return(
                &integrator.id,
                &integrator.session,
                time::OffsetDateTime::now_utc(),
                id,
                hotsheet_ticketing::actor::note_actor(ctx.actor.as_ref()),
            )?;
            report["pull_request"] = serde_json::to_value(&returned)?;
            // HS2-K3D6CP: after the durable return, retire an admitted handoff's admission.
            // A failure here leaves the return recorded; `review-return` with the same
            // evidence note repeats the abandonment.
            if let Some(admission) = super::super::managed_completion::abandon_left_admission(
                coordinator,
                project,
                id,
                super::super::managed_completion::DEFAULT_TICKET_BRANCH,
            )? {
                report["admission"] = admission;
            }
            report["next"] = json!(
                "the handoff is review-returned: assign its correction; the correction's pr-open updates the same review branch"
            );
        }
        PullRequestOutcome::Merged => {
            report["shipping_commit"] = json!(record.merge_commit);
            report["next"] = json!(
                "record the integration of the shipping commit (scripts/integration-record.mjs), then complete after the covering main CI is green"
            );
        }
        PullRequestOutcome::Recorded | PullRequestOutcome::Stale => {}
    }
    Ok(report)
}

pub(super) fn run(
    coordinator: &Coordinator,
    ctx: &Ctx,
    project: &Path,
    command: CoordinationCmd,
    now: i64,
) -> Result<serde_json::Value> {
    let transport = UreqGitHubTransport;
    let home = hotsheet_plugins::hotsheet_home();
    Ok(match command {
        CoordinationCmd::PrOpen {
            integrator,
            assignment,
            base,
            remote,
        } => {
            let preflight = coordinator.pull_request_preflight(
                &integrator.id,
                &integrator.session,
                now,
                &assignment,
            )?;
            if let Some(existing) = preflight.existing {
                return Ok(json!({"opened": false, "pull_request": existing}));
            }
            let a = &preflight.assignment;
            let commit = a
                .commit
                .clone()
                .ok_or_else(|| anyhow::anyhow!("assignment {assignment} has no handoff commit"))?;
            let branch = review_branch(&a.slug)?;
            // Another assignment's pull request still integrating owns this review branch.
            let state = coordinator.state()?;
            if let Some(ledger) = coordinator.pull_request_ledger()? {
                for other in ledger.pull_requests.values() {
                    let integrating = state
                        .assignments
                        .get(&other.assignment)
                        .is_some_and(|o| o.phase == Phase::Integrating);
                    if other.branch == branch && other.assignment != assignment && integrating {
                        bail!(
                            "review branch {branch} belongs to assignment {} (pull request #{}), which is still integrating",
                            other.assignment,
                            other.number
                        );
                    }
                }
            }
            let host = host(project, &remote)?;
            push_review_branch(project, &remote, &branch, &commit)?;
            let pulls = host.pulls(&transport);
            let pull = match pulls.find_open(&host.repository, &branch)? {
                Some(pull) => pull,
                None => pulls.create(
                    &host.repository,
                    &branch,
                    &base,
                    &format!("{} {}", a.slug, preflight.title),
                    &body(&preflight),
                )?,
            };
            let record = PullRequestRecord {
                assignment: assignment.clone(),
                ticket: a.ticket.clone(),
                slug: a.slug.clone(),
                repository: host.repository.clone(),
                branch,
                base,
                number: pull.number,
                url: pull.html_url,
                head_sha: commit,
                state: PullRequestState::Open,
                merge_commit: None,
                provider_updated_at: Some(pull.updated_at),
                opened_at: now,
                last_synced_at: None,
                last_signal: None,
                review_return_note: None,
            };
            let stored = coordinator.pull_request_opened(
                &integrator.id,
                &integrator.session,
                now,
                record,
            )?;
            json!({"opened": true, "pull_request": stored})
        }
        CoordinationCmd::PrSync {
            integrator,
            assignment,
        } => {
            let Some(ledger) = coordinator.pull_request_ledger()? else {
                return Ok(json!({"synced": []}));
            };
            let state = coordinator.state()?;
            let targets: Vec<PullRequestRecord> = ledger
                .pull_requests
                .into_values()
                .filter(|record| match &assignment {
                    Some(id) => &record.assignment == id,
                    None => state
                        .assignments
                        .get(&record.assignment)
                        .is_some_and(|a| a.phase == Phase::Integrating),
                })
                .collect();
            if let Some(id) = &assignment {
                ensure!(!targets.is_empty(), "assignment {id} has no pull request");
            }
            let mut synced = Vec::new();
            let mut errors = Vec::new();
            for record in targets {
                let host = api(record.repository.clone())?;
                // Read the signal first: a delivery after this read stays pending.
                let signal =
                    hotsheet_ticketing::pr_signals::read(&home, &record.repository, record.number)
                        .map(|signal| signal.delivery);
                let result =
                    observe(&host, &transport, &record, signal).and_then(|(_, observation)| {
                        apply(
                            coordinator,
                            ctx,
                            project,
                            &integrator,
                            now,
                            &record.assignment,
                            observation,
                        )
                    });
                match result {
                    Ok(report) => synced.push(report),
                    Err(error) => errors.push(format!(
                        "{} (pull request #{}): {error:#}",
                        record.assignment, record.number
                    )),
                }
            }
            if !errors.is_empty() {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"synced": synced}))?
                );
                bail!("pr-sync could not sync: {}", errors.join("; "));
            }
            json!({"synced": synced})
        }
        CoordinationCmd::PrMerge {
            integrator,
            assignment,
            method,
        } => {
            let record = coordinator
                .pull_request_ledger()?
                .and_then(|ledger| ledger.pull_requests.get(&assignment).cloned())
                .ok_or_else(|| anyhow::anyhow!("assignment {assignment} has no pull request"))?;
            let host = api(record.repository.clone())?;
            let (pull, observation) = observe(&host, &transport, &record, None)?;
            let report = apply(
                coordinator,
                ctx,
                project,
                &integrator,
                now,
                &assignment,
                observation,
            )?;
            let outcome: PullRequestOutcome = serde_json::from_value(report["outcome"].clone())?;
            let phase = coordinator
                .state()?
                .assignments
                .get(&assignment)
                .map(|a| a.phase);
            if outcome == PullRequestOutcome::Merged
                || matches!(phase, Some(Phase::Ci | Phase::Done))
            {
                // Already merged: report what the read did; nothing merges twice.
                return Ok(report);
            }
            ensure!(
                phase == Some(Phase::Integrating),
                "assignment {assignment} is {phase:?}, not integrating; nothing to merge"
            );
            let current: PullRequestRecord =
                serde_json::from_value(report["pull_request"].clone())?;
            ensure!(
                current.state == PullRequestState::Approved,
                "pull request #{} is {}; pr-merge needs an approved pull request with no outstanding change request",
                current.number,
                current.state
            );
            ensure!(
                pull.head_sha == current.head_sha,
                "pull request #{} head is {}, not the reviewed handoff {}; sync the review branch first",
                current.number,
                pull.head_sha,
                current.head_sha
            );
            let mergeable = pull.mergeable_state.as_deref().unwrap_or("unknown");
            ensure!(
                mergeable == "clean",
                "GitHub reports pull request #{} as {mergeable}, not clean: its required reviews or checks are not satisfied yet. \
                 Wait for them and run pr-merge again; never bypass branch protection",
                current.number
            );
            let pulls = host.pulls(&transport);
            let merged = pulls.merge(
                &host.repository,
                current.number,
                &current.head_sha,
                method.into(),
            )?;
            let after = pulls.get(&host.repository, current.number)?;
            let observation = PullRequestObservation {
                number: current.number,
                state: PullRequestState::Merged,
                head_sha: current.head_sha.clone(),
                merge_commit: Some(
                    after
                        .merge_commit_sha
                        .filter(|_| after.merged)
                        .unwrap_or(merged),
                ),
                updated_at: after.updated_at,
                signal: None,
            };
            apply(
                coordinator,
                ctx,
                project,
                &integrator,
                now,
                &assignment,
                observation,
            )?
        }
        CoordinationCmd::PrList => match coordinator.pull_request_ledger()? {
            Some(ledger) => serde_json::to_value(ledger)?,
            None => serde_json::to_value(
                hotsheet_cli::coordination::pull_request::PullRequestLedger::default(),
            )?,
        },
        _ => unreachable!("only pull request commands are routed here"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_sha5nm_remote_hosts_are_read_from_every_usual_spelling() {
        for (url, host) in [
            ("git@github.com:acme/widgets.git", "github.com"),
            ("https://github.com/acme/widgets", "github.com"),
            ("ssh://git@GitHub.com:22/acme/widgets.git", "github.com"),
            (
                "https://token@ghe.example.test/acme/widgets",
                "ghe.example.test",
            ),
            ("https://ghe.example.test/api/v3", "ghe.example.test"),
            ("https://gitlab.com/acme/widgets.git", "gitlab.com"),
        ] {
            assert_eq!(remote_host(url).as_deref(), Some(host), "{url}");
        }
        for url in ["", "/local/path/origin.git"] {
            assert_eq!(remote_host(url), None, "{url}");
        }
    }
}
