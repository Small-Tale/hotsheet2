//! Refuse ordinary publication of local terminal transitions in managed Git stores.

use std::io::ErrorKind;
use std::path::Path;

use hotsheet_model::{Status, Ticket, Ulid, parse_file};
use serde::Deserialize;

use crate::ops::is_open;
use crate::sync::{GitRun, git_run, git_run_command, git_stdout};
use crate::{ManagedCompletionMode, STORE_METADATA_FILE};

#[derive(Debug, thiserror::Error)]
pub(crate) enum ManagedSyncError {
    #[error("could not verify the exact managed Git store branch and its outgoing changes")]
    Evidence,
    #[error(
        "managed Git sync requires accessible Git history without local grafts or shallow boundaries"
    )]
    Graph,
    #[error("ordinary publication cannot change the active managed Git store identity or policy")]
    Policy,
    #[error("ordinary publication cannot retire, complete, or remove a managed ticket")]
    Lifecycle,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Policy {
    managed_completion: Option<ManagedCompletionMode>,
    instance_id: Option<String>,
}

impl Policy {
    fn managed(&self) -> bool {
        self.managed_completion == Some(ManagedCompletionMode::CooperativeGit)
    }
}

struct Branches {
    head: Option<String>,
    upstream: Option<String>,
    managed: bool,
}

fn branches(store: &Path) -> Result<Branches, ManagedSyncError> {
    let revision = |name| {
        git_stdout(
            store,
            &["--no-replace-objects", "rev-parse", "--verify", name],
        )
        .map(|oid| oid.trim().to_owned())
    };
    let head = revision("HEAD^{commit}");
    let upstream = revision("@{u}^{commit}");
    let local = match std::fs::read_to_string(store.join(STORE_METADATA_FILE)) {
        Ok(text) => Some(parse_policy(&text)?),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(_) => return Err(ManagedSyncError::Evidence),
    };
    let committed = policy_at(store, head.as_deref())?;
    let canonical = policy_at(store, upstream.as_deref())?;
    let managed = [local, committed, canonical]
        .iter()
        .flatten()
        .any(Policy::managed);
    Ok(Branches {
        head,
        upstream,
        managed,
    })
}

/// Keep publication with the guarded sync cycle when local policy or the last
/// fetched upstream opts in. An unreadable policy leaves the commit local.
pub(crate) fn requires_guarded_sync(store: &Path) -> bool {
    branches(store).map_or(true, |branches| branches.managed)
}

pub(crate) struct ReviewedManagedPush {
    head: String,
    upstream: String,
    branch: String,
    remote: RemoteSnapshot,
}

impl ReviewedManagedPush {
    pub(crate) fn push(self, store: &Path) -> GitRun {
        let lease = format!("--force-with-lease={}:{}", self.branch, self.upstream);
        let update = format!("{}:{}", self.head, self.branch);
        git_run_command(self.remote.command(store).args([
            "--no-replace-objects",
            "push",
            "--quiet",
            "--no-follow-tags",
            &lease,
            "--",
            &self.remote.name,
            &update,
        ]))
    }
}

fn managed_branch_ids(store: &Path) -> Result<Option<(String, String)>, ManagedSyncError> {
    let branches = branches(store)?;
    if !branches.managed {
        return Ok(None);
    }
    crate::git::managed_history_directory(store).ok_or(ManagedSyncError::Graph)?;
    let head = branches.head.ok_or(ManagedSyncError::Evidence)?;
    let upstream = branches.upstream.ok_or(ManagedSyncError::Evidence)?;
    Ok(Some((head, upstream)))
}

/// Check the exact outgoing commits before replay. A pull-only clone needs no
/// push configuration to receive a canonical receipt.
pub(crate) fn check_replay(store: &Path) -> Result<(), ManagedSyncError> {
    if let Some((head, upstream)) = managed_branch_ids(store)? {
        check_outgoing(store, &head, &upstream)?;
    }
    Ok(())
}

/// Prepare the exact protected fast-forward after any required replay.
pub(crate) fn prepare_push(store: &Path) -> Result<Option<ReviewedManagedPush>, ManagedSyncError> {
    let Some((head, upstream)) = managed_branch_ids(store)? else {
        return Ok(None);
    };
    if !git_run(
        store,
        &[
            "--no-replace-objects",
            "merge-base",
            "--is-ancestor",
            &upstream,
            &head,
        ],
    )
    .ok
    {
        return Err(ManagedSyncError::Evidence);
    }
    let local_ref = read_git(store, &["symbolic-ref", "--quiet", "HEAD"])?;
    let local_ref = local_ref.trim();
    let upstream_config = read_git(
        store,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)",
            local_ref,
        ],
    )?;
    let fields = upstream_config.trim_end().split('\0').collect::<Vec<_>>();
    let [resolved, tracking_ref, "origin", branch] = fields.as_slice() else {
        return Err(ManagedSyncError::Evidence);
    };
    if *resolved != local_ref || !branch.starts_with("refs/heads/") {
        return Err(ManagedSyncError::Evidence);
    }
    let tracked = read_git(store, &["rev-parse", "--verify", tracking_ref])?;
    let local = read_git(store, &["rev-parse", "--verify", local_ref])?;
    if tracked.trim() != upstream || local.trim() != head {
        return Err(ManagedSyncError::Evidence);
    }
    let remote = remote_snapshot(store)?;
    check_outgoing(store, &head, &upstream)?;
    Ok(Some(ReviewedManagedPush {
        head,
        upstream,
        branch: (*branch).to_owned(),
        remote,
    }))
}

fn check_outgoing(store: &Path, head: &str, upstream: &str) -> Result<(), ManagedSyncError> {
    let commits = read_git(
        store,
        &[
            "rev-list",
            "--topo-order",
            "--reverse",
            head,
            &format!("^{upstream}"),
        ],
    )?;
    for commit in commits.lines() {
        check_commit(store, commit, upstream)?;
    }
    Ok(())
}

pub(crate) struct RemoteSnapshot {
    pub(crate) name: String,
    settings: Vec<(String, String)>,
}

impl RemoteSnapshot {
    /// Use one rewrite from a unique private transport spelling to the
    /// already-reviewed effective endpoint. Passing the effective URL to Git
    /// as the original spelling could apply a configured rewrite again.
    pub(crate) fn pin_endpoint(mut self, effective: &str) -> Self {
        let path = format!("hotsheet-pinned://{}", self.name);
        let fetch = format!("remote.{}.url", self.name);
        let push = format!("remote.{}.pushurl", self.name);
        self.settings
            .retain(|(key, _)| key != &fetch && key != &push);
        // An explicit push URL prevents a separate pushInsteadOf rule.
        self.settings.extend([
            (fetch, path.clone()),
            (push, path.clone()),
            (format!("url.{effective}.insteadOf"), path),
        ]);
        self
    }

    pub(crate) fn command(&self, repository: &Path) -> std::process::Command {
        let mut command = crate::git::command_in(repository);
        command.env("GIT_CONFIG_COUNT", self.settings.len().to_string());
        for (index, (key, value)) in self.settings.iter().enumerate() {
            command.env(format!("GIT_CONFIG_KEY_{index}"), key);
            command.env(format!("GIT_CONFIG_VALUE_{index}"), value);
        }
        command
    }
}

pub(crate) fn remote_snapshot(store: &Path) -> Result<RemoteSnapshot, ManagedSyncError> {
    let fetch = read_git(store, &["remote", "get-url", "--all", "origin"])?;
    let push = read_git(store, &["remote", "get-url", "--push", "--all", "origin"])?;
    if fetch.lines().count() != 1 || fetch != push {
        return Err(ManagedSyncError::Evidence);
    }

    // Keep the raw settings so Git resolves each URL once. An explicit
    // pushurl also keeps named-remote pushInsteadOf semantics.
    let name = format!("hotsheet-managed-sync-{}", Ulid::new());
    let mut settings = Vec::new();
    for key in [
        "url",
        "pushurl",
        "uploadpack",
        "receivepack",
        "proxy",
        "proxyauthmethod",
        "serveroption",
    ] {
        let values = remote_config(store, key)?;
        if (key == "url" && values.len() != 1) || (key == "pushurl" && values.len() > 1) {
            return Err(ManagedSyncError::Evidence);
        }
        for value in values {
            settings.push((format!("remote.{name}.{key}"), value));
        }
    }
    let current = read_git(store, &["remote", "get-url", "--push", "--all", "origin"])?;
    if current != push {
        return Err(ManagedSyncError::Evidence);
    }
    Ok(RemoteSnapshot { name, settings })
}

fn remote_config(store: &Path, key: &str) -> Result<Vec<String>, ManagedSyncError> {
    let result = crate::git::command_in(store)
        .args([
            "config",
            "--null",
            "--get-all",
            &format!("remote.origin.{key}"),
        ])
        .output()
        .map_err(|_| ManagedSyncError::Evidence)?;
    if result.status.code() == Some(1) && result.stdout.is_empty() && result.stderr.is_empty() {
        return Ok(Vec::new());
    }
    if !result.status.success() || !result.stdout.ends_with(&[0]) {
        return Err(ManagedSyncError::Evidence);
    }
    let raw = String::from_utf8(result.stdout).map_err(|_| ManagedSyncError::Evidence)?;
    if matches!(key, "url" | "pushurl") && raw.split_terminator('\0').any(str::is_empty) {
        return Err(ManagedSyncError::Evidence);
    }
    Ok(raw.split_terminator('\0').map(str::to_owned).collect())
}

fn check_commit(store: &Path, commit: &str, upstream: &str) -> Result<(), ManagedSyncError> {
    let parents = read_git(store, &["show", "-s", "--format=%P", commit])?;
    let mut parents = parents.split_whitespace();
    let parent = parents.next();
    let is_merge = parents.next().is_some();
    let mut args = vec![
        "diff-tree",
        "--no-commit-id",
        "--name-only",
        "--no-renames",
        "-z",
        "-r",
    ];
    args.extend([
        parent.unwrap_or("--root"),
        commit,
        "--",
        STORE_METADATA_FILE,
        "tickets/",
    ]);
    let paths = read_git(store, &args)?;
    for path in paths.split_terminator('\0') {
        if path != STORE_METADATA_FILE && !path.ends_with(".md") {
            continue;
        }
        let before = blob_at(store, parent, path)?;
        let after = blob_at(store, Some(commit), path)?;
        if before == after || (is_merge && after == blob_at(store, Some(upstream), path)?) {
            continue;
        }
        if path == STORE_METADATA_FILE {
            check_policy_change(before.as_deref(), after.as_deref())?;
        } else {
            check_ticket_change(path, before.as_deref(), after.as_deref())?;
        }
    }
    Ok(())
}

fn check_policy_change(before: Option<&str>, after: Option<&str>) -> Result<(), ManagedSyncError> {
    if let Some(before) = before.map(parse_policy).transpose()?
        && before.managed()
        && !after
            .map(parse_policy)
            .transpose()?
            .is_some_and(|after| after.managed() && after.instance_id == before.instance_id)
    {
        return Err(ManagedSyncError::Policy);
    }
    Ok(())
}

fn check_ticket_change(
    path: &str,
    before: Option<&str>,
    after: Option<&str>,
) -> Result<(), ManagedSyncError> {
    let parse = |text| parse_file(text).map_err(|_| ManagedSyncError::Evidence);
    let before = before.map(parse).transpose()?;
    let after = parse(after.ok_or(ManagedSyncError::Lifecycle)?)?;
    let id = after.id.to_string();
    if path != format!("tickets/{}/{id}.md", &id[24..])
        || before.as_ref().is_some_and(|old| old.id != after.id)
    {
        return Err(ManagedSyncError::Evidence);
    }
    let was_finished = before.as_ref().is_some_and(finished_ticket);
    let was_open = before.as_ref().is_none_or(is_open);
    let closed_open = is_open(&after)
        && after.closed_at.is_some()
        && before
            .as_ref()
            .is_none_or(|old| old.closed_at != after.closed_at);
    if (!was_finished && finished_ticket(&after)) || (was_open && !is_open(&after)) || closed_open {
        return Err(ManagedSyncError::Lifecycle);
    }
    Ok(())
}

fn finished_ticket(ticket: &Ticket) -> bool {
    matches!(ticket.status, Status::Completed | Status::Verified)
}

fn policy_at(store: &Path, commit: Option<&str>) -> Result<Option<Policy>, ManagedSyncError> {
    blob_at(store, commit, STORE_METADATA_FILE)?
        .as_deref()
        .map(parse_policy)
        .transpose()
}

fn parse_policy(text: &str) -> Result<Policy, ManagedSyncError> {
    serde_json::from_str(text).map_err(|_| ManagedSyncError::Evidence)
}

fn blob_at(
    store: &Path,
    commit: Option<&str>,
    path: &str,
) -> Result<Option<String>, ManagedSyncError> {
    let Some(commit) = commit else {
        return Ok(None);
    };
    if let Some(text) = git_stdout(
        store,
        &["--no-replace-objects", "show", &format!("{commit}:{path}")],
    ) {
        return Ok(Some(text));
    }
    if read_git(store, &["ls-tree", "-z", commit, "--", path])?.is_empty() {
        return Ok(None);
    }
    Err(ManagedSyncError::Evidence)
}

fn read_git(store: &Path, args: &[&str]) -> Result<String, ManagedSyncError> {
    let mut immutable = vec!["--no-replace-objects"];
    immutable.extend_from_slice(args);
    git_stdout(store, &immutable).ok_or(ManagedSyncError::Evidence)
}
