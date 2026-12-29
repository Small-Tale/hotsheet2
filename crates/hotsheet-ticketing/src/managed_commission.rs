//! Commissioning of the cooperative managed authority on protected receiving remotes
//! (HS2-K4NXF9).
//!
//! The managed authority is shipped default-inactive. Turning it on is safe only when
//! the receiving code and ticket remotes refuse the authority refs and canonical
//! branches to unmanaged writers. Otherwise a client without the cooperative hooks
//! could move them around the fence. This module checks the local readiness
//! preconditions and, on request, probes each receiving remote. It enables managed
//! mode only after every check passes.
//!
//! A protection probe is an atomic push that an unmanaged client would send: local
//! hooks are skipped, and the push targets the protected ref `R` together with a new
//! `R/hotsheet-commission-probe` ref. The two names conflict as a directory and a
//! file, so a receiver that applies the transaction without a policy fails the whole
//! atomic transaction and writes nothing. A receiver that protects `R` refuses it with
//! its own policy reason before the transaction starts. Only that explicit policy
//! refusal counts as verified. Any other outcome stays unverified. An accepted probe
//! is reported as damage, with the exact restore step, because it means the remote
//! is neither protected nor atomic.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hotsheet_model::Ulid;
use serde::Serialize;

use crate::git::{GitError, GitOutput, command_in, completed, run};
use crate::{FsStore, ManagedCompletionMode, StoreError};

/// The code remote's cooperative publication owner (HS2-BZ36JS).
pub const CODE_OWNER_REF: &str = "refs/hotsheet/integration-owner";
/// The ticket remote's paired completion owner (HS2-7J9J01).
pub const TICKET_OWNER_REF: &str = "refs/hotsheet/completion-owner";
/// Ticket-remote ref families written only through the cooperative completion path.
pub const TICKET_REF_FAMILIES: [&str; 4] = [
    "refs/hotsheet/claims/",
    "refs/hotsheet/completion-reservations/",
    "refs/hotsheet/completion-receipts/",
    "refs/hotsheet/completion-admissions/",
];
/// Code branches the managed publication pilot fences; `integration` only when present.
pub const CODE_BRANCHES: [&str; 2] = ["refs/heads/main", "refs/heads/integration"];
/// The ref each probe adds to make an unprotected transaction fail as a whole.
pub const PROBE_CONFLICT: &str = "hotsheet-commission-probe";
const ORIGIN: &str = "origin";
const CODE_OPT_IN: &str = "hotsheet.managedPublication";
const TRACKED_GUARD: &str = ".githooks/pre-push";

/// Git's own transaction and lock failures. They show that the receiver applied no
/// policy of its own, so they never verify protection. Client-side refusals such as
/// `non-fast-forward` or `stale info` mean the probe was not judged by the receiver.
const UNPROTECTED_REASONS: [&str; 9] = [
    "atomic transaction failed",
    "atomic push failure",
    "failed to update ref",
    "failed to lock",
    "cannot lock ref",
    "transaction failed",
    "non-fast-forward",
    "remote failure",
    "missing necessary objects",
];

/// Which receiving remote a check concerns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Code,
    Ticket,
}

impl Side {
    fn label(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Ticket => "ticket",
        }
    }
}

/// The outcome of one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    /// The check could not establish the requirement, so commissioning refuses.
    Unverified,
}

/// One readiness or protection check, with the exact next step when it did not pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub id: String,
    pub side: Side,
    pub status: CheckStatus,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
}

/// What `check` or `enable` found and did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommissionReport {
    /// Whether the protection probes ran.
    pub probed: bool,
    /// Every check passed, the protection probes included.
    pub ready: bool,
    pub code_managed: bool,
    pub ticket_managed: bool,
    /// Whether this run changed the local opt-in or the store policy.
    pub changed: bool,
    pub checks: Vec<Check>,
    /// The numbered, provider-neutral steps that remain, in check order.
    pub next_steps: Vec<String>,
}

/// The two clones to commission and how to reach their receivers.
#[derive(Debug, Clone)]
pub struct CommissionTarget {
    pub code_root: PathBuf,
    pub store_root: PathBuf,
    pub ticket_branch: String,
    /// A URL that authenticates as an unmanaged writer of the code remote.
    pub code_probe_url: Option<String>,
    /// A URL that authenticates as an unmanaged writer of the ticket remote.
    pub ticket_probe_url: Option<String>,
}

/// Errors that stop commissioning before a report can be produced.
#[derive(Debug, thiserror::Error)]
pub enum CommissionError {
    #[error("the canonical ticket branch must be a full refs/heads/ name")]
    TicketBranch,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Git(#[from] GitError),
}

/// Run the readiness checks and, with `probe`, the protection probes. Without `probe`
/// the protection checks are reported as unverified and nothing is pushed.
pub fn check(target: &CommissionTarget, probe: bool) -> Result<CommissionReport, CommissionError> {
    if !target.ticket_branch.starts_with("refs/heads/") || target.ticket_branch.len() <= 11 {
        return Err(CommissionError::TicketBranch);
    }
    let mut checks = Vec::new();
    let code = Remote::read(Side::Code, &target.code_root, &mut checks);
    let ticket = Remote::read(Side::Ticket, &target.store_root, &mut checks);
    checks.push(guard_check(&target.code_root));
    if let Some(ticket) = &ticket {
        checks.push(branch_check(ticket, &target.ticket_branch));
    }
    let mut protected = Vec::new();
    for (remote, probe_url) in [
        (&code, &target.code_probe_url),
        (&ticket, &target.ticket_probe_url),
    ] {
        let Some(remote) = remote else { continue };
        let url = probe_url.as_deref().unwrap_or(&remote.url);
        let atomic = atomic_check(remote, url);
        let atomic_passed = atomic.status == CheckStatus::Passed;
        checks.push(atomic);
        let targets = protected_refs(remote, url, &target.ticket_branch);
        for reference in targets {
            protected.push(if probe && atomic_passed {
                probe_check(remote, url, &reference)
            } else {
                unprobed(remote.side, &reference, atomic_passed)
            });
        }
    }
    checks.extend(protected);
    let report = CommissionReport {
        probed: probe,
        ready: checks
            .iter()
            .all(|check| check.status == CheckStatus::Passed),
        code_managed: code_opted_in(&target.code_root),
        ticket_managed: ticket_opted_in(&target.store_root),
        changed: false,
        next_steps: next_steps(&checks),
        checks,
    };
    Ok(report)
}

/// Probe both receivers and, only when every check passes, enable managed mode: the
/// code clone's local opt-in and the store's `managedCompletion` policy, committed
/// locally for the next sync to publish. An identical rerun changes nothing, and a
/// report that is not ready changes nothing either.
pub fn enable(target: &CommissionTarget) -> Result<CommissionReport, CommissionError> {
    let mut report = check(target, true)?;
    if !report.ready {
        return Ok(report);
    }
    if !report.code_managed {
        run(command_in(&target.code_root).args(["config", "--local", CODE_OPT_IN, "true"]))?;
        report.code_managed = true;
        report.changed = true;
    }
    if !report.ticket_managed {
        let store = FsStore::open(&target.store_root)?;
        store.set_managed_completion(ManagedCompletionMode::CooperativeGit)?;
        report.ticket_managed = true;
        report.changed = true;
    }
    Ok(report)
}

/// A clone's single reviewed origin.
struct Remote {
    side: Side,
    root: PathBuf,
    url: String,
}

impl Remote {
    fn read(side: Side, root: &Path, checks: &mut Vec<Check>) -> Option<Self> {
        let history = crate::git::managed_history_directory(root).is_some();
        checks.push(if history {
            passed(side, "history", "the clone has complete Git history")
        } else {
            failed(
                side,
                "history",
                "the clone is not a Git repository, or it has a shallow boundary or graft file",
                format!(
                    "Use a complete {} clone: run `git fetch --unshallow origin` and remove any \
                     info/grafts file, or clone again without --depth.",
                    side.label()
                ),
            )
        });
        let urls = |push: bool| {
            let mut args = vec!["remote", "get-url", "--all"];
            if push {
                args.push("--push");
            }
            args.push(ORIGIN);
            run(command_in(root).args(&args))
                .ok()
                .map(|output| output.stdout_lossy())
        };
        let single = match (urls(false), urls(true)) {
            (Some(fetch), Some(push)) if fetch.lines().count() == 1 && fetch == push => {
                Some(fetch.trim().to_owned())
            }
            _ => None,
        };
        let Some(url) = single.filter(|url| !url.is_empty()) else {
            checks.push(failed(
                side,
                "origin",
                "origin is missing or has more than one fetch or push URL",
                format!(
                    "Give the {} clone one `origin` whose fetch and push URLs are the same \
                     reviewed receiving remote (`git remote set-url origin <url>` and remove \
                     extra pushurl entries).",
                    side.label()
                ),
            ));
            return None;
        };
        checks.push(passed(
            side,
            "origin",
            "origin has one matching fetch and push URL",
        ));
        Some(Self {
            side,
            root: root.to_owned(),
            url,
        })
    }

    fn git(&self, args: &[&str]) -> std::io::Result<GitOutput> {
        let mut command = command_in(&self.root);
        command.env("GIT_TERMINAL_PROMPT", "0").args(args);
        completed(run(&mut command))
    }

    /// The remote's refs matching `patterns`, by name.
    fn refs(&self, url: &str, patterns: &[&str]) -> Option<BTreeMap<String, String>> {
        let mut args = vec!["ls-remote", "--refs", url];
        args.extend_from_slice(patterns);
        let output = self.git(&args).ok()?;
        if !output.status.success() {
            return None;
        }
        Some(
            output
                .stdout_lossy()
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .map(|(oid, name)| (name.to_owned(), oid.to_owned()))
                .collect(),
        )
    }
}

fn passed(side: Side, id: &str, detail: &str) -> Check {
    Check {
        id: id.to_owned(),
        side,
        status: CheckStatus::Passed,
        detail: detail.to_owned(),
        next_step: None,
    }
}

fn failed(side: Side, id: &str, detail: &str, next_step: String) -> Check {
    Check {
        id: id.to_owned(),
        side,
        status: CheckStatus::Failed,
        detail: detail.to_owned(),
        next_step: Some(next_step),
    }
}

/// The code clone must run the tracked publication guard as its pre-push hook.
fn guard_check(root: &Path) -> Check {
    let tracked = run(command_in(root).args(["show", &format!("HEAD:{TRACKED_GUARD}")]))
        .ok()
        .map(|output| output.stdout);
    let installed = run(command_in(root).args([
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "hooks/pre-push",
    ]))
    .ok()
    .and_then(|output| std::fs::read(output.stdout_lossy().trim_end()).ok());
    match (tracked, installed) {
        (Some(tracked), Some(installed)) if tracked == installed => passed(
            Side::Code,
            "hooks",
            "the installed pre-push hook matches the tracked publication guard",
        ),
        (None, _) => failed(
            Side::Code,
            "hooks",
            "the code checkout does not track the publication guard",
            format!("Check out a commit that tracks {TRACKED_GUARD} in the code clone."),
        ),
        _ => failed(
            Side::Code,
            "hooks",
            "the installed pre-push hook is missing or differs from the tracked guard",
            "Install the tracked hooks in the code clone: `git config core.hooksPath .githooks`."
                .to_owned(),
        ),
    }
}

/// The canonical ticket branch must already exist on the ticket remote.
fn branch_check(ticket: &Remote, branch: &str) -> Check {
    match ticket.refs(&ticket.url, &[branch]) {
        Some(refs) if refs.contains_key(branch) => passed(
            Side::Ticket,
            "canonical-branch",
            "the canonical ticket branch exists on the ticket remote",
        ),
        Some(_) => failed(
            Side::Ticket,
            "canonical-branch",
            "the ticket remote has no canonical ticket branch",
            format!(
                "Publish the established ticket store to {branch} on the ticket remote with \
                 `hotsheet-cli sync`, then rerun the check."
            ),
        ),
        None => unreachable_remote(Side::Ticket, "canonical-branch"),
    }
}

fn unreachable_remote(side: Side, id: &str) -> Check {
    Check {
        id: id.to_owned(),
        side,
        status: CheckStatus::Unverified,
        detail: format!("the {} remote could not be read", side.label()),
        next_step: Some(format!(
            "Make the {} remote reachable with non-interactive credentials, then rerun the \
             check.",
            side.label()
        )),
    }
}

/// A receiver without atomic push cannot hold the managed authority.
fn atomic_check(remote: &Remote, url: &str) -> Check {
    let Some(probe) = probe_commit(remote, None) else {
        return unreachable_remote(remote.side, "atomic-push");
    };
    let target = format!("{probe}:refs/hotsheet/{PROBE_CONFLICT}/{}", Ulid::new());
    // A dry run sends nothing; it reads the receiver's advertised capabilities.
    let output = remote.git(&[
        "push",
        "--dry-run",
        "--atomic",
        "--porcelain",
        "--no-verify",
        url,
        &target,
    ]);
    match output {
        Ok(output) if output.status.success() => passed(
            remote.side,
            "atomic-push",
            "the receiver supports atomic push",
        ),
        Ok(output) if output.stderr_lossy().contains("does not support --atomic") => failed(
            remote.side,
            "atomic-push",
            "the receiver does not support atomic push",
            format!(
                "Serve the {} remote from a receiver that advertises atomic push \
                 (for Git, `receive.advertiseAtomic true`).",
                remote.side.label()
            ),
        ),
        _ => unreachable_remote(remote.side, "atomic-push"),
    }
}

/// The refs a remote must refuse to unmanaged writers. Families get a fresh probe name.
fn protected_refs(remote: &Remote, url: &str, ticket_branch: &str) -> Vec<String> {
    match remote.side {
        Side::Code => {
            let present = remote.refs(url, &[CODE_BRANCHES[1]]).unwrap_or_default();
            let mut refs = vec![CODE_OWNER_REF.to_owned(), CODE_BRANCHES[0].to_owned()];
            if present.contains_key(CODE_BRANCHES[1]) {
                refs.push(CODE_BRANCHES[1].to_owned());
            }
            refs
        }
        Side::Ticket => {
            let mut refs = vec![TICKET_OWNER_REF.to_owned()];
            refs.extend(
                TICKET_REF_FAMILIES
                    .iter()
                    .map(|family| format!("{family}{PROBE_CONFLICT}")),
            );
            refs.push(ticket_branch.to_owned());
            refs
        }
    }
}

fn protection_step(side: Side, reference: &str) -> String {
    let scope = reference
        .strip_suffix(PROBE_CONFLICT)
        .map_or_else(|| reference.to_owned(), |family| format!("{family}*"));
    format!(
        "On the {} remote, allow only the trusted managed writer to create, update or delete \
         {scope}; unmanaged writers must be refused by the receiver. Then rerun with --probe.",
        side.label()
    )
}

fn unprobed(side: Side, reference: &str, atomic: bool) -> Check {
    Check {
        id: format!("protects:{reference}"),
        side,
        status: CheckStatus::Unverified,
        detail: if atomic {
            "protection was not probed".to_owned()
        } else {
            "protection cannot be probed without atomic push".to_owned()
        },
        next_step: Some(if atomic {
            format!(
                "Rerun with --probe to verify that the {} remote refuses {reference} to \
                 unmanaged writers.",
                side.label()
            )
        } else {
            protection_step(side, reference)
        }),
    }
}

/// A local commit the probe can push. With `parent` it fast-forwards that commit, so a
/// probe against an existing branch is never refused for being a rewrite.
fn probe_commit(remote: &Remote, parent: Option<&str>) -> Option<String> {
    let tree = remote.git(&["mktree"]).ok()?;
    let tree = tree.stdout_lossy();
    let tree = parent.map_or_else(
        || tree.trim().to_owned(),
        |parent| format!("{parent}^{{tree}}"),
    );
    let mut args = vec![
        "-c",
        "user.name=Hot Sheet commissioning",
        "-c",
        "user.email=commissioning@hotsheet.invalid",
        "commit-tree",
        "-m",
        "Hot Sheet commissioning probe (never published)",
    ];
    if let Some(parent) = parent {
        args.extend(["-p", parent]);
    }
    args.push(&tree);
    let output = remote.git(&args).ok()?;
    output
        .status
        .success()
        .then(|| output.stdout_lossy().trim().to_owned())
}

/// The remote's current value of `reference` and, when that is a commit, the same
/// commit fetched locally so the probe can fast-forward it. `Ok(None)` when absent;
/// `Err` when the ref could not be read or fetched.
fn current_value(
    remote: &Remote,
    url: &str,
    reference: &str,
) -> Result<Option<(String, bool)>, ()> {
    let refs = remote.refs(url, &[reference]).ok_or(())?;
    let Some(oid) = refs.get(reference) else {
        return Ok(None);
    };
    let fetched = remote
        .git(&["fetch", "--quiet", "--no-write-fetch-head", url, reference])
        .map_err(|_| ())?;
    let kind = remote.git(&["cat-file", "-t", oid]).map_err(|_| ())?;
    if !fetched.status.success() || !kind.status.success() {
        return Err(());
    }
    Ok(Some((oid.clone(), kind.stdout_lossy().trim() == "commit")))
}

fn probe_check(remote: &Remote, url: &str, reference: &str) -> Check {
    let Ok(prior) = current_value(remote, url, reference) else {
        return unreachable_remote(remote.side, &format!("protects:{reference}"));
    };
    let parent = prior
        .as_ref()
        .and_then(|(oid, commit)| commit.then_some(oid.as_str()));
    let Some(probe) = probe_commit(remote, parent) else {
        return unreachable_remote(remote.side, &format!("protects:{reference}"));
    };
    let conflict = format!("{reference}/{PROBE_CONFLICT}");
    let refspecs = [
        format!("+{probe}:{reference}"),
        format!("+{probe}:{conflict}"),
    ];
    // The probe deliberately skips local hooks: it models a client without the
    // cooperative guard, which is exactly what the receiver must refuse.
    let output = remote.git(&[
        "push",
        "--atomic",
        "--porcelain",
        "--no-verify",
        url,
        &refspecs[0],
        &refspecs[1],
    ]);
    let stdout = output
        .map(|output| output.stdout_lossy())
        .unwrap_or_default();
    classify_probe(
        remote.side,
        reference,
        prior.as_ref().map(|(oid, _)| oid.as_str()),
        &stdout,
    )
}

/// Judge one probe push from its porcelain report. `prior` is the ref's value before
/// the probe, so an accepted probe can name its exact restore step.
fn classify_probe(side: Side, reference: &str, prior: Option<&str>, stdout: &str) -> Check {
    let id = format!("protects:{reference}");
    let conflict = format!("{reference}/{PROBE_CONFLICT}");
    let statuses = porcelain(stdout);
    let accepted: Vec<&str> = [reference, conflict.as_str()]
        .into_iter()
        .filter(|name| {
            statuses
                .get(*name)
                .is_some_and(|status| !status.starts_with('!'))
        })
        .collect();
    if !accepted.is_empty() {
        let restore = match prior {
            Some(prior) => format!("restore {reference} to {prior}"),
            None => format!("delete {reference}"),
        };
        return Check {
            id,
            side,
            status: CheckStatus::Failed,
            detail: format!(
                "the receiver accepted an unmanaged probe of {}",
                accepted.join(" and ")
            ),
            next_step: Some(format!(
                "The {} remote is neither protected nor atomic. As the trusted writer, \
                 {restore} and delete {conflict}; then protect the ref and rerun with --probe.",
                side.label()
            )),
        };
    }
    match statuses.get(reference).map(|status| policy_refusal(status)) {
        Some(Some(reason)) => Check {
            id,
            side,
            status: CheckStatus::Passed,
            detail: format!("the receiver refused an unmanaged update ({reason})"),
            next_step: None,
        },
        Some(None) => Check {
            id,
            side,
            status: CheckStatus::Unverified,
            detail: "the receiver applied no policy to an unmanaged update".to_owned(),
            next_step: Some(protection_step(side, reference)),
        },
        None => unreachable_remote(side, &id),
    }
}

/// `git push --porcelain` status lines by destination ref: the flag, summary and reason.
fn porcelain(stdout: &str) -> BTreeMap<String, String> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let flag = fields.next()?;
            let (_, destination) = fields.next()?.split_once(':')?;
            let summary = fields.next()?;
            (flag.len() == 1).then(|| (destination.to_owned(), format!("{flag}{summary}")))
        })
        .collect()
}

/// The receiver's own refusal reason, or `None` when the refusal does not prove a
/// policy (a client-side refusal, or Git's transaction and lock failures).
fn policy_refusal(status: &str) -> Option<String> {
    let rest = status.strip_prefix("![remote rejected]")?.trim();
    let reason = rest
        .strip_prefix('(')
        .and_then(|reason| reason.strip_suffix(')'))
        .unwrap_or(rest)
        .trim();
    let lower = reason.to_ascii_lowercase();
    (!reason.is_empty()
        && !UNPROTECTED_REASONS
            .iter()
            .any(|known| lower.contains(known)))
    .then(|| reason.to_owned())
}

fn next_steps(checks: &[Check]) -> Vec<String> {
    let mut unique: Vec<&str> = Vec::new();
    for step in checks.iter().filter_map(|check| check.next_step.as_deref()) {
        if !unique.contains(&step) {
            unique.push(step);
        }
    }
    unique
        .iter()
        .enumerate()
        .map(|(index, step)| format!("{}. {step}", index + 1))
        .collect()
}

fn code_opted_in(root: &Path) -> bool {
    run(command_in(root).args(["config", "--local", "--type=bool", "--get-all", CODE_OPT_IN]))
        .is_ok_and(|output| output.stdout_lossy().trim() == "true")
}

fn ticket_opted_in(root: &Path) -> bool {
    FsStore::open(root)
        .and_then(|store| store.metadata())
        .is_ok_and(|metadata| {
            metadata.managed_completion == Some(ManagedCompletionMode::CooperativeGit)
        })
}

#[cfg(test)]
#[path = "managed_commission_tests.rs"]
mod tests;
