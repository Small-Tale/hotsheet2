//! The Git-ref compare-and-swap that the built-in `git_ref` claim backend uses
//! (HS2-WJF0D8, `docs/36` §36.14). It generalizes [`crate::distclaim`]: one marker ref per
//! resource points at an orphan commit whose message is the claim, and the remote
//! serializes every change.
//!
//! - **Acquire** pushes a new marker. When no ref exists a plain push creates it, and
//!   only the first push wins. When a lapsed or released marker exists, a push with
//!   `--force-with-lease=<ref>:<seen oid>` replaces it, so two takers cannot both win.
//! - **Renew** rewrites the holder's own marker with the same lease check.
//! - **Release** deletes the marker with the same lease check, so it never removes a
//!   claim that replaced the one being released.
//!
//! Markers keep `distclaim`'s `worker`, `expires_at` and `claimed_at` fields, so the
//! distributed work loop and exact claims of the same ticket exclude each other. The
//! clock is the claimer's; machines that share a remote need roughly synchronized clocks.
//! The fencing token is `max(previous + 1, acquire time in ms)`, which keeps increasing
//! across a deleted marker as long as clocks move forward.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use hotsheet_model::Timestamp;

use crate::distclaim::{failure_message, git, git_stdin, looks_like_reject};
use crate::git::{GitError, GitOutput};

/// The ref namespace of ticket claims, shared with [`crate::distclaim`].
pub const TICKET_REF_PREFIX: &str = "refs/hotsheet/claims/";
/// The ref namespace of non-ticket resource claims.
pub const RESOURCE_REF_PREFIX: &str = "refs/hotsheet/resource-claims/";
pub(crate) const COMPLETION_RESERVATION_KEY: &str = "hotsheet.completion-reservation";

/// One claim marker. Unknown fields from a newer writer are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefMarker {
    pub worker: String,
    pub expires_at: Timestamp,
    pub claimed_at: Timestamp,
    /// The claim's identity. A `distclaim` marker has none.
    #[serde(default)]
    pub claim_id: String,
    #[serde(default)]
    pub fencing: u64,
    #[serde(default)]
    pub acquired_at_ms: u64,
    #[serde(default)]
    pub expires_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// SHA-256 of a resource claim's renewal token (a 256-bit random secret, so an
    /// unkeyed digest is not guessable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_digest: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl RefMarker {
    pub fn new(worker: &str, claim_id: &str, acquired_at_ms: u64, expires_at_ms: u64) -> Self {
        Self {
            worker: worker.to_owned(),
            expires_at: timestamp(expires_at_ms),
            claimed_at: timestamp(acquired_at_ms),
            claim_id: claim_id.to_owned(),
            fencing: 0,
            acquired_at_ms,
            expires_at_ms,
            host: None,
            token_digest: None,
            metadata: BTreeMap::new(),
        }
    }

    /// The lease end in ms; a `distclaim` marker carries only `expires_at`.
    pub fn expiry_ms(&self) -> u64 {
        if self.expires_at_ms > 0 {
            return self.expires_at_ms;
        }
        self.expires_at.instant().map_or(0, |at| {
            u64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
        })
    }

    pub fn is_live(&self, now_ms: u64) -> bool {
        self.expiry_ms() > now_ms
    }

    pub fn with_expiry(mut self, expires_at_ms: u64) -> Self {
        self.expires_at_ms = expires_at_ms;
        self.expires_at = timestamp(expires_at_ms);
        self
    }
}

/// Milliseconds since the epoch as an RFC 3339 timestamp.
pub fn timestamp(ms: u64) -> Timestamp {
    let nanos = i128::from(ms) * 1_000_000;
    time::OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .map(Timestamp::from_datetime)
        .unwrap_or_else(|_| Timestamp::new(ms.to_string()))
}

/// Milliseconds since the epoch of a timestamp, or 0.
pub fn millis(at: &Timestamp) -> u64 {
    at.instant().map_or(0, |at| {
        u64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
    })
}

fn parse_marker(refname: &str, message: &str) -> Result<RefMarker, CasError> {
    serde_json::from_str(message.trim())
        .map_err(|error| CasError::Git(format!("unreadable claim marker {refname}: {error}")))
}

#[derive(Debug, thiserror::Error)]
pub enum CasError {
    /// Connection to the remote failed. A push may have published before it failed.
    #[error("{0}")]
    Unreachable(String),
    /// A local Git step failed.
    #[error("git {0}")]
    Git(String),
}

/// What an acquire found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acquired {
    /// This marker now holds the resource.
    Won(RefMarker),
    /// A live marker of another claim holds it.
    Held(RefMarker),
}

/// The marker refs of one repository's remote.
#[derive(Debug, Clone)]
pub struct GitRefCas {
    repository: PathBuf,
    remote: String,
}

pub(crate) const ATTEMPTS: usize = 4;

impl GitRefCas {
    pub fn new(repository: impl Into<PathBuf>, remote: impl Into<String>) -> Self {
        Self {
            repository: repository.into(),
            remote: remote.into(),
        }
    }

    pub fn repository(&self) -> &Path {
        &self.repository
    }

    pub(crate) fn remote(&self) -> &str {
        &self.remote
    }

    pub fn ticket_ref(id: &hotsheet_model::Ulid) -> String {
        format!("{TICKET_REF_PREFIX}{id}")
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        git(&self.repository, args)
    }

    /// The current marker of `refname` and the oid it points at, read from the remote.
    pub fn read(&self, refname: &str) -> Result<Option<(String, RefMarker)>, CasError> {
        self.read_message(refname)?
            .map(|(oid, message)| parse_marker(refname, &message).map(|marker| (oid, marker)))
            .transpose()
    }

    /// The commit message `refname` points at on the remote, with that oid (HS2-3M2CQN).
    pub(crate) fn read_message(&self, refname: &str) -> Result<Option<(String, String)>, CasError> {
        let listed = self.remote_oid(refname)?;
        self.read_listed_message(refname, listed)
    }

    /// Read the message of the commit `refname` was listed at. Listing and fetching are two
    /// network steps, and another worker can release, renew or rewrite the ref between them:
    /// the fetch then finds no remote ref, or brings a newer commit than the listed one. Rather
    /// than report that as an unreachable remote or a local storage error, list the ref again:
    /// a deleted ref reads as absent and a moved one is read at its new oid, a bounded number of
    /// times. Only a failure while the ref still points at the listed oid is reported.
    pub(crate) fn read_listed_message(
        &self,
        refname: &str,
        listed: Option<String>,
    ) -> Result<Option<(String, String)>, CasError> {
        let Some(mut oid) = listed else {
            return Ok(None);
        };
        let mut attempt = 1;
        loop {
            let error = match self.commit_message_at(refname, &oid) {
                Ok(message) => return Ok(Some((oid, message))),
                Err(error) => error,
            };
            match self.remote_oid(refname)? {
                None => return Ok(None),
                Some(current) if current != oid && attempt < ATTEMPTS => {
                    oid = current;
                    attempt += 1;
                }
                Some(_) => return Err(error),
            }
        }
    }

    pub(crate) fn remote_oid(&self, refname: &str) -> Result<Option<String>, CasError> {
        let out = self
            .git(&["ls-remote", &self.remote, refname])
            .map_err(|error| unreachable(&error))?
            .stdout_lossy();
        Ok(out
            .lines()
            .find(|line| line.split_whitespace().nth(1) == Some(refname))
            .and_then(|line| line.split_whitespace().next())
            .map(str::to_owned))
    }

    pub(crate) fn commit_message_at(&self, refname: &str, oid: &str) -> Result<String, CasError> {
        if self
            .git(&["cat-file", "-e", &format!("{oid}^{{commit}}")])
            .is_err()
        {
            self.git(&[
                "fetch",
                "--quiet",
                "--no-tags",
                &self.remote,
                &format!("+{refname}:{refname}"),
            ])
            .map_err(|error| unreachable(&error))?;
        }
        self.git(&["show", "-s", "--format=%B", oid])
            .map(|shown| shown.stdout_lossy())
            .map_err(|error| local_failure("show", &error))
    }

    /// Every marker under `prefix` (a ref namespace ending in `/`), by ref name.
    pub fn list(&self, prefix: &str) -> Result<Vec<(String, RefMarker)>, CasError> {
        let listing = self.remote_listing(prefix)?;
        self.markers_in(&listing)
    }

    /// The `ls-remote` lines of every ref under `prefix`.
    pub(crate) fn remote_listing(&self, prefix: &str) -> Result<String, CasError> {
        let pattern = format!("{prefix}*");
        Ok(self
            .git(&["ls-remote", &self.remote, &pattern])
            .map_err(|error| unreachable(&error))?
            .stdout_lossy())
    }

    /// The markers of an `ls-remote` listing (HS2-PW4JZJ). Each is read through the
    /// re-listing read (HS2-3M2CQN): a marker released after the listing is left out and a
    /// rewritten one is read at its new commit. Any other failure, such as a remote that stops
    /// answering after the listing, fails the whole list with its typed error, so a partial
    /// list is never returned as complete. Only a commit that was read but is not a marker is
    /// skipped.
    pub(crate) fn markers_in(&self, listing: &str) -> Result<Vec<(String, RefMarker)>, CasError> {
        let mut markers = Vec::new();
        for line in listing.lines() {
            let mut parts = line.split_whitespace();
            let (Some(oid), Some(refname)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Some((_, message)) = self.read_listed_message(refname, Some(oid.to_owned()))?
            else {
                continue;
            };
            if let Ok(marker) = parse_marker(refname, &message) {
                markers.push((refname.to_owned(), marker));
            }
        }
        markers.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(markers)
    }

    fn commit(&self, marker: &RefMarker) -> Result<String, CasError> {
        marker_commit(&self.repository, marker, &[])
    }

    /// Push `spec`, optionally only while `refname` still points at `seen`. `Ok(false)`
    /// is a lost race.
    fn push(&self, spec: &str, refname: &str, seen: Option<&str>) -> Result<bool, CasError> {
        let lease = seen.map(|oid| format!("--force-with-lease={refname}:{oid}"));
        let mut args = vec!["push", "--quiet"];
        if let Some(lease) = &lease {
            args.push(lease);
        }
        args.extend([self.remote.as_str(), spec]);
        match self.git(&args) {
            Ok(_) => Ok(true),
            Err(error) if looks_like_reject(&failure_message(&error)) => Ok(false),
            Err(error) => Err(unreachable(&error)),
        }
    }

    /// Take `refname` for `marker` unless a live marker of another claim holds it. A live
    /// marker of the same claim is kept (an idempotent retry) and its lease extended.
    pub fn acquire(
        &self,
        refname: &str,
        marker: RefMarker,
        now_ms: u64,
    ) -> Result<Acquired, CasError> {
        self.acquire_tracked(refname, marker, now_ms).0
    }

    /// [`Self::acquire`], also saying whether a failure came after a push was attempted
    /// (HS2-Q9HWQC). A push whose answer was lost, or whose failure read as a rejection,
    /// may still have published the marker, so after such a failure the remote may hold
    /// this claim; a failure before any push changed nothing.
    pub fn acquire_tracked(
        &self,
        refname: &str,
        mut marker: RefMarker,
        now_ms: u64,
    ) -> (Result<Acquired, CasError>, bool) {
        let mut pushed = false;
        for _ in 0..ATTEMPTS {
            let current = match self.read(refname) {
                Ok(current) => current,
                Err(error) => return (Err(error), pushed),
            };
            match self.acquire_observed(refname, &mut marker, now_ms, current.as_ref()) {
                Ok(Some(result)) => return (Ok(result), pushed),
                Ok(None) => pushed = true,
                Err(error) => {
                    // Only the push reaches the remote; a commit failure is local.
                    let after_push = matches!(error, CasError::Unreachable(_));
                    return (Err(error), pushed || after_push);
                }
            }
        }
        let outcome = match self.read(refname) {
            Ok(Some((_, held))) if held.claim_id != marker.claim_id => Ok(Acquired::Held(held)),
            Ok(_) => Err(CasError::Git(format!("{refname} kept changing; try again"))),
            Err(error) => Err(error),
        };
        (outcome, pushed)
    }

    /// HS2-1SXBK9: attempt publication once against the result of `read`.
    /// `None` means the update was not confirmed. A caller handing off an existing
    /// claim cannot retry acquisition, since the first push might have succeeded
    /// and its holder might already have released it.
    pub fn acquire_observed(
        &self,
        refname: &str,
        marker: &mut RefMarker,
        now_ms: u64,
        current: Option<&(String, RefMarker)>,
    ) -> Result<Option<Acquired>, CasError> {
        let seen = match current {
            Some((_, held)) if held.is_live(now_ms) && held.claim_id != marker.claim_id => {
                return Ok(Some(Acquired::Held(held.clone())));
            }
            Some((oid, held))
                if held.claim_id == marker.claim_id && !marker.claim_id.is_empty() =>
            {
                marker.fencing = held.fencing;
                marker.acquired_at_ms = held.acquired_at_ms;
                marker.claimed_at = held.claimed_at.clone();
                if let Some(reservation) = held.metadata.get(COMPLETION_RESERVATION_KEY) {
                    marker
                        .metadata
                        .insert(COMPLETION_RESERVATION_KEY.into(), reservation.clone());
                }
                Some(oid.as_str())
            }
            Some((oid, held)) => {
                marker.fencing = (held.fencing + 1).max(now_ms);
                Some(oid.as_str())
            }
            None => {
                marker.fencing = now_ms.max(1);
                None
            }
        };
        let commit = self.commit(marker)?;
        Ok(self
            .push(&format!("{commit}:{refname}"), refname, seen)?
            .then(|| Acquired::Won(marker.clone())))
    }

    /// Replace the marker of `claim_id` with `next` (same claim). `Ok(None)` when no
    /// marker of that claim exists any more; `Ok(Some(other))` when another claim holds
    /// the ref.
    pub fn renew(
        &self,
        refname: &str,
        claim_id: &str,
        expires_at_ms: u64,
    ) -> Result<Result<RefMarker, Option<RefMarker>>, CasError> {
        for _ in 0..ATTEMPTS {
            let Some((oid, held)) = self.read(refname)? else {
                return Ok(Err(None));
            };
            if held.claim_id != claim_id {
                return Ok(Err(Some(held)));
            }
            let next = held.with_expiry(expires_at_ms);
            let commit = self.commit(&next)?;
            if self.push(&format!("{commit}:{refname}"), refname, Some(&oid))? {
                return Ok(Ok(next));
            }
        }
        Err(CasError::Git(format!("{refname} kept changing; try again")))
    }

    /// Delete the marker of `claim_id`. `Ok(false)` when it is not (any longer) there.
    pub fn release(&self, refname: &str, claim_id: &str) -> Result<bool, CasError> {
        for _ in 0..ATTEMPTS {
            let Some((oid, held)) = self.read(refname)? else {
                return Ok(false);
            };
            if held.claim_id != claim_id {
                return Ok(false);
            }
            if self.push(&format!(":{refname}"), refname, Some(&oid))? {
                let _ = self.git(&["update-ref", "-d", refname]);
                return Ok(true);
            }
        }
        Err(CasError::Git(format!("{refname} kept changing; try again")))
    }
}

/// Write metadata into an empty-tree commit. A parent lets an atomic transaction
/// advance a ref while preserving the previous marker and its exact lease.
pub(crate) fn marker_commit(
    repository: &Path,
    marker: &impl Serialize,
    parents: &[&str],
) -> Result<String, CasError> {
    let json = serde_json::to_string(marker).map_err(|e| CasError::Git(e.to_string()))?;
    let tree = git_stdin(repository, &["mktree"], "")
        .map_err(|error| local_failure("mktree", &error))?
        .stdout_lossy();
    let mut args = vec![
        "-c",
        "user.name=Hot Sheet",
        "-c",
        "user.email=hotsheet@localhost",
        "commit-tree",
        tree.trim(),
    ];
    for parent in parents {
        args.extend(["-p", parent]);
    }
    args.extend(["-m", &json]);
    let commit = git(repository, &args)
        .map_err(|error| local_failure("commit-tree", &error))?
        .stdout_lossy();
    Ok(commit.trim().to_owned())
}

/// A remote step's failure: Git's trimmed stderr, or the bare io error.
fn unreachable(error: &GitError) -> CasError {
    CasError::Unreachable(failure_message(error).trim().to_owned())
}

/// A local `step`'s failure, as `<step>: <trimmed stderr or io error>`.
fn local_failure(step: &str, error: &GitError) -> CasError {
    CasError::Git(format!("{step}: {}", failure_message(error).trim()))
}

#[cfg(test)]
#[path = "gitref_cas_tests.rs"]
mod tests;
