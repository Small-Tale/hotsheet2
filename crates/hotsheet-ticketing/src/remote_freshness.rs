//! Read-only remote-tip freshness for a code checkout (HS2-QFCZFM).
//!
//! Repository status compares HEAD with the *last-fetched* remote-tracking ref, so a push
//! from another machine stays invisible until someone fetches. This module asks the
//! configured upstream remote for its branch tip with `git ls-remote` and compares it with
//! that tracking ref. It never fetches, downloads objects, or writes a ref: an explicit
//! `git fetch` remains the way to learn exact divergence.
//!
//! The check is event-driven (the maintainer's choice on HS2-QFCZFM): the server runs it
//! once when a project opens and on an explicit refresh; HS2-1XZ36Z adds remote-change
//! hints. There is no timer. A differing tip is "changed since the last fetch", never
//! "behind": without the missing objects the ancestry is unknown.

use std::path::Path;

use serde::Serialize;

/// The checkout branch's configured upstream, from `branch.<name>.remote` and
/// `branch.<name>.merge`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    /// The remote's name, as configured (not its URL).
    pub remote: String,
    /// The branch ref on the remote, such as `refs/heads/main`.
    pub remote_ref: String,
    /// The local remote-tracking ref, such as `refs/remotes/origin/main`.
    pub tracking_ref: String,
}

/// Why no remote check applies to the checkout right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    /// HEAD is detached, so there is no branch to follow.
    Detached,
    /// The branch has no configured upstream.
    NoUpstream,
    /// The upstream is another local branch (`branch.<name>.remote = .`).
    LocalUpstream,
    /// The remote answered, but it has no such branch.
    RemoteBranchMissing,
}

/// The upstream lookup for the checkout's current branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamLookup {
    Ready(Upstream),
    Unavailable(Unavailable),
}

/// What one `git ls-remote` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// The remote branch's current tip.
    Tip(String),
    /// The remote has no such branch.
    Missing,
    /// The remote could not be read; a redacted, one-line reason.
    Failed(String),
}

/// The last remote answer the server holds for one upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub remote: String,
    pub remote_ref: String,
    /// The last remote tip successfully read, kept through later failures.
    pub remote_tip: Option<String>,
    /// The last successful read found no such remote branch.
    pub missing: bool,
    /// When the last check finished, successful or not.
    pub checked_at_ms: i64,
    /// When a check last succeeded.
    pub last_success_ms: Option<i64>,
    /// The last check's failure, cleared by the next success.
    pub error: Option<String>,
}

impl Observation {
    /// Whether this observation reads the same upstream as `upstream`.
    #[must_use]
    pub fn reads(&self, upstream: &Upstream) -> bool {
        self.remote == upstream.remote && self.remote_ref == upstream.remote_ref
    }

    /// Whether `other` would show clients the same result: the same upstream, tip,
    /// branch presence, and success or failure. Check times alone never count, so a
    /// repeated check of an unchanged tip publishes nothing.
    #[must_use]
    pub fn same_result(&self, other: &Self) -> bool {
        self.remote == other.remote
            && self.remote_ref == other.remote_ref
            && self.remote_tip == other.remote_tip
            && self.missing == other.missing
            && self.error.is_some() == other.error.is_some()
    }
}

/// The freshness state a client shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FreshnessState {
    /// The remote tip equals the last-fetched tracking ref.
    Current,
    /// The remote tip differs from the last-fetched tracking ref.
    Changed,
    /// The last check failed; the previous tip and success time are kept.
    Unknown,
    /// The upstream has not been checked yet.
    Unchecked,
    /// No remote check applies; `reason` says why.
    Unavailable,
}

/// A checkout's remote freshness, as the repository status overview carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoteFreshness {
    pub state: FreshnessState,
    pub reason: Option<Unavailable>,
    pub remote: Option<String>,
    pub remote_ref: Option<String>,
    pub remote_tip: Option<String>,
    pub tracking_tip: Option<String>,
    pub checked_at_ms: Option<i64>,
    pub last_success_ms: Option<i64>,
    pub error: Option<String>,
}

/// Look up the upstream of `branch` (none when HEAD is detached) and its last-fetched tip.
/// Local only: reads configuration and refs, never the network.
#[must_use]
pub fn local_upstream(root: &Path, branch: Option<&str>) -> (UpstreamLookup, Option<String>) {
    let Some(branch) = branch else {
        return (UpstreamLookup::Unavailable(Unavailable::Detached), None);
    };
    let format = "%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)";
    let line = crate::git::stdout_at(
        root,
        &[
            "for-each-ref",
            &format!("--format={format}"),
            &format!("refs/heads/{branch}"),
        ],
    )
    .unwrap_or_default();
    let lookup = parse_upstream(line.trim_end_matches(['\n', '\r']));
    let tracking_tip = match &lookup {
        UpstreamLookup::Ready(upstream) => crate::git::stdout_at(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{}^{{commit}}", upstream.tracking_ref),
            ],
        )
        .map(|tip| tip.trim().to_owned())
        .filter(|tip| !tip.is_empty()),
        UpstreamLookup::Unavailable(_) => None,
    };
    (lookup, tracking_tip)
}

/// The upstream of the branch HEAD names right now, local only and without reading the
/// working tree (HS2-1XZ36Z): a remote-change hint for another branch is not a reason to
/// contact the remote.
#[must_use]
pub fn current_upstream(root: &Path) -> UpstreamLookup {
    let branch = crate::git::stdout_at(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map(|branch| branch.trim().to_owned())
        .filter(|branch| !branch.is_empty());
    local_upstream(root, branch.as_deref()).0
}

/// Whether a hint about `ref_name` concerns the checkout's upstream: only a hint for the
/// branch the checkout follows starts a check (HS2-1XZ36Z).
#[must_use]
pub fn hint_concerns(lookup: &UpstreamLookup, ref_name: &str) -> bool {
    matches!(lookup, UpstreamLookup::Ready(upstream) if upstream.remote_ref == ref_name)
}

/// Parse one `for-each-ref` line of `remotename NUL remoteref NUL upstream`.
#[must_use]
pub fn parse_upstream(line: &str) -> UpstreamLookup {
    let mut fields = line.split('\0');
    let (remote, remote_ref, tracking_ref) = (
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default(),
    );
    if remote == "." {
        return UpstreamLookup::Unavailable(Unavailable::LocalUpstream);
    }
    if remote.is_empty() || remote_ref.is_empty() || tracking_ref.is_empty() {
        return UpstreamLookup::Unavailable(Unavailable::NoUpstream);
    }
    UpstreamLookup::Ready(Upstream {
        remote: remote.to_owned(),
        remote_ref: remote_ref.to_owned(),
        tracking_ref: tracking_ref.to_owned(),
    })
}

/// Ask the upstream remote for its branch tip. Read-only: `ls-remote` transfers no objects
/// and writes no refs. Prompts are disabled so an unattended check cannot hang on input,
/// and a stalled HTTP transfer gives up after 30 seconds.
#[must_use]
pub fn probe(root: &Path, upstream: &Upstream) -> Probe {
    if upstream.remote.starts_with('-') {
        return Probe::Failed("the upstream remote name is not supported".into());
    }
    let result = crate::git::run(
        crate::git::command()
            .arg("-C")
            .arg(root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .args([
                "-c",
                "http.lowSpeedLimit=1",
                "-c",
                "http.lowSpeedTime=30",
                "ls-remote",
                "--exit-code",
                &upstream.remote,
                &upstream.remote_ref,
            ]),
    );
    match result {
        Ok(output) => parse_ls_remote(&output.stdout_lossy(), &upstream.remote_ref),
        // `--exit-code`: 2 means the remote answered without a matching ref.
        Err(error) if error.exit_code() == Some(2) => Probe::Missing,
        Err(crate::git::GitError::Exit { output, .. }) => Probe::Failed(redacted_reason(
            &output.stderr_lossy(),
            output.status.code(),
        )),
        Err(crate::git::GitError::Spawn { source, .. }) => {
            Probe::Failed(format!("git could not be started: {source}"))
        }
    }
}

/// The tip `ls-remote` printed for exactly `remote_ref`.
#[must_use]
pub fn parse_ls_remote(stdout: &str, remote_ref: &str) -> Probe {
    stdout
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, name)| *name == remote_ref)
        .map_or(Probe::Missing, |(tip, _)| Probe::Tip(tip.trim().to_owned()))
}

/// A one-line failure reason with any URL credentials removed.
#[must_use]
pub fn redacted_reason(stderr: &str, code: Option<i32>) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(redact_userinfo);
    let reason = line.unwrap_or_else(|| match code {
        Some(code) => format!("git ls-remote exited with status {code}"),
        None => "git ls-remote was stopped".into(),
    });
    reason.chars().take(200).collect()
}

/// Remove `user[:password]@` from every `scheme://` URL in `text`.
fn redact_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let authority_end = tail.find(['/', ' ', '\'', '"']).unwrap_or(tail.len());
        let authority = &tail[..authority_end];
        out.push_str(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        rest = &tail[authority_end..];
    }
    out.push_str(rest);
    out
}

/// Fold one probe into the previous observation of the same upstream. A failure keeps the
/// last known tip and success time and records the reason.
#[must_use]
pub fn observe(
    previous: Option<&Observation>,
    upstream: &Upstream,
    probe: Probe,
    now_ms: i64,
) -> Observation {
    let previous = previous.filter(|observation| observation.reads(upstream));
    let base = |remote_tip, missing, last_success_ms, error| Observation {
        remote: upstream.remote.clone(),
        remote_ref: upstream.remote_ref.clone(),
        remote_tip,
        missing,
        checked_at_ms: now_ms,
        last_success_ms,
        error,
    };
    match probe {
        Probe::Tip(tip) => base(Some(tip), false, Some(now_ms), None),
        Probe::Missing => base(None, true, Some(now_ms), None),
        Probe::Failed(reason) => base(
            previous.and_then(|observation| observation.remote_tip.clone()),
            previous.is_some_and(|observation| observation.missing),
            previous.and_then(|observation| observation.last_success_ms),
            Some(reason),
        ),
    }
}

/// The freshness a client shows, from the current upstream, its last-fetched tip, and the
/// server's last observation. Recomputed on every status read, so a fetch that moves the
/// tracking ref turns `changed` into `current` without another remote check.
#[must_use]
pub fn view(
    lookup: &UpstreamLookup,
    tracking_tip: Option<&str>,
    observation: Option<&Observation>,
) -> RemoteFreshness {
    let upstream = match lookup {
        UpstreamLookup::Unavailable(reason) => {
            return RemoteFreshness {
                state: FreshnessState::Unavailable,
                reason: Some(*reason),
                remote: None,
                remote_ref: None,
                remote_tip: None,
                tracking_tip: None,
                checked_at_ms: None,
                last_success_ms: None,
                error: None,
            };
        }
        UpstreamLookup::Ready(upstream) => upstream,
    };
    let observation = observation.filter(|observation| observation.reads(upstream));
    let (state, reason) = match observation {
        None => (FreshnessState::Unchecked, None),
        Some(observation) if observation.error.is_some() => (FreshnessState::Unknown, None),
        Some(observation) if observation.missing => (
            FreshnessState::Unavailable,
            Some(Unavailable::RemoteBranchMissing),
        ),
        Some(observation) if observation.remote_tip.as_deref() == tracking_tip => {
            (FreshnessState::Current, None)
        }
        Some(_) => (FreshnessState::Changed, None),
    };
    RemoteFreshness {
        state,
        reason,
        remote: Some(upstream.remote.clone()),
        remote_ref: Some(upstream.remote_ref.clone()),
        remote_tip: observation.and_then(|observation| observation.remote_tip.clone()),
        tracking_tip: tracking_tip.map(str::to_owned),
        checked_at_ms: observation.map(|observation| observation.checked_at_ms),
        last_success_ms: observation.and_then(|observation| observation.last_success_ms),
        error: observation.and_then(|observation| observation.error.clone()),
    }
}

/// Run one remote check for the checkout at `root`: look up the upstream, probe it, and
/// fold the answer into `previous`. Returns the lookup, the last-fetched tip, and the new
/// observation (none when no check applies).
pub fn check(
    root: &Path,
    previous: Option<&Observation>,
    now_ms: impl FnOnce() -> i64,
) -> Result<
    (UpstreamLookup, Option<String>, Option<Observation>),
    crate::repository_status::RepositoryStatusError,
> {
    let status = crate::repository_status::snapshot(root)?;
    let (lookup, tracking_tip) = local_upstream(root, status.branch.as_deref());
    let observation = match &lookup {
        UpstreamLookup::Ready(upstream) => {
            let answer = probe(root, upstream);
            Some(observe(previous, upstream, answer, now_ms()))
        }
        UpstreamLookup::Unavailable(_) => None,
    };
    Ok((lookup, tracking_tip, observation))
}

#[cfg(test)]
#[path = "remote_freshness_tests.rs"]
mod tests;
