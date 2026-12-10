//! Git-native **distributed** claim/lease (`docs/08` §8.5, HS2-84) — the multi-machine
//! regime where independent workers coordinate over a shared git remote with **no central
//! coordinator**. (The single-shared-server regime uses the in-process `ops::claim_*`
//! primitive instead; this layers on top for the no-server case.)
//!
//! One **claim marker per ticket** lives under a reserved ref namespace,
//! `refs/hotsheet/claims/<ULID>`, pointing at a tiny orphan commit whose message carries
//! `{ worker, expires_at, claimed_at }`. The remote serializes pushes, so:
//!
//! - **Claim** = push to *create* the ref. A plain (non-force) push of an orphan commit is
//!   a fast-forward only when the ref doesn't exist yet, so the **first push wins and the
//!   second is rejected** — that rejection *is* the distributed compare-and-swap.
//! - **Renew / steal** = `push --force-with-lease=<ref>:<seen-oid>` — succeeds only if the
//!   marker is still what you last saw, so two workers can't both renew or steal a lease.
//! - **Enumerate** = `ls-remote` the namespace; **sweep** = delete markers whose lease has
//!   passed. Custom refs live outside `main`'s history, the working tree, and normal git
//!   surfaces, so they never clutter anything.
//!
//! Validated by the HS2-63 spike (custom-ref CAS, `--force-with-lease` renew, two-stealer
//! race → exactly one wins, and GitHub accepting the namespace). Shells out to `git` like
//! the rest of the store layer, so it works against any remote.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use hotsheet_model::{Timestamp, Ulid};

use crate::git::{GitError, GitOutput};

/// A distributed-claim error (a real git/remote failure, distinct from a *lost* CAS race,
/// which is reported as [`ClaimResult::Lost`] rather than an error).
#[derive(Debug, thiserror::Error)]
pub enum DistError {
    #[error("no git remote is configured for this store")]
    NoRemote,
    #[error("git {op} failed: {msg}")]
    Git { op: String, msg: String },
    #[error("store: {0}")]
    Store(String),
}

/// The parsed payload of a claim marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimMarker {
    /// The claimed ticket.
    #[serde(skip)]
    pub id: Option<Ulid>,
    /// The worker holding the claim.
    pub worker: String,
    /// When the lease expires (a stealer may reclaim after this).
    pub expires_at: Timestamp,
    /// When the claim was taken.
    pub claimed_at: Timestamp,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    metadata: BTreeMap<String, String>,
    /// HS2-JPW9DZ: the local claim attempt the marker belongs to (the ticket's Claim event
    /// id), the identity an exact claim's gate matches (`docs/36` §36.14). Empty for a
    /// marker taken without one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub claim_id: String,
    /// The remote oid the marker currently points at (for `--force-with-lease`). Filled by
    /// [`list_claims`]; empty on a freshly built payload.
    #[serde(skip)]
    pub oid: String,
}

impl ClaimMarker {
    /// Whether the lease has expired at `now` (reclaimable).
    pub fn is_expired(&self, now: &Timestamp) -> bool {
        self.expires_at.chronological_cmp(now) != Some(std::cmp::Ordering::Greater)
    }
}

/// The outcome of a claim/renew attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimResult {
    /// We hold the marker now (boxed: the marker is far larger than a lost race).
    Won(Box<ClaimMarker>),
    /// Another worker holds it (the push CAS was rejected).
    Lost,
}

/// The ref for a ticket's claim marker.
pub fn claim_ref(id: &Ulid) -> String {
    format!("refs/hotsheet/claims/{id}")
}

/// Attempt to claim `id` for `worker` with a lease until `expires_at`. Push-CAS-create:
/// the first worker wins ([`ClaimResult::Won`]); a rejected push means someone else holds
/// it ([`ClaimResult::Lost`]).
pub fn claim(
    store_path: &Path,
    id: &Ulid,
    worker: &str,
    expires_at: Timestamp,
    now: &Timestamp,
) -> Result<ClaimResult, DistError> {
    claim_attempt(store_path, id, worker, "", expires_at, now)
}

/// [`claim`] for the local claim attempt `claim_id` (HS2-JPW9DZ), so the exact-claim gate of
/// a store bound to a `git_ref` configuration recognizes the marker as that attempt's.
pub fn claim_attempt(
    store_path: &Path,
    id: &Ulid,
    worker: &str,
    claim_id: &str,
    expires_at: Timestamp,
    now: &Timestamp,
) -> Result<ClaimResult, DistError> {
    ensure_remote(store_path)?;
    let payload = ClaimMarker {
        id: Some(*id),
        worker: worker.to_string(),
        expires_at,
        claimed_at: now.clone(),
        metadata: BTreeMap::new(),
        claim_id: claim_id.to_owned(),
        oid: String::new(),
    };
    let commit = write_marker_commit(store_path, &payload)?;
    let r = claim_ref(id);
    // Plain (non-force) push: creates the ref if absent, rejected if it already exists.
    match git(store_path, &["push", "origin", &format!("{commit}:{r}")]) {
        Ok(_) => Ok(ClaimResult::Won(Box::new(ClaimMarker {
            oid: commit,
            ..payload
        }))),
        Err(error) => lost_or_failed(&error, "push (claim)"),
    }
}

/// Renew (or steal an expired) claim by force-with-lease against the `seen_oid` you last
/// observed (from [`list_claims`]). Succeeds only if the marker still points there — so two
/// simultaneous renewers/stealers, exactly one wins.
pub fn renew(
    store_path: &Path,
    id: &Ulid,
    worker: &str,
    seen_oid: &str,
    expires_at: Timestamp,
    now: &Timestamp,
) -> Result<ClaimResult, DistError> {
    renew_attempt(store_path, id, worker, "", seen_oid, expires_at, now)
}

/// [`renew`] that keeps the marker's claim attempt `claim_id` (HS2-JPW9DZ).
pub fn renew_attempt(
    store_path: &Path,
    id: &Ulid,
    worker: &str,
    claim_id: &str,
    seen_oid: &str,
    expires_at: Timestamp,
    now: &Timestamp,
) -> Result<ClaimResult, DistError> {
    ensure_remote(store_path)?;
    let payload = ClaimMarker {
        id: Some(*id),
        worker: worker.to_string(),
        expires_at,
        claimed_at: now.clone(),
        metadata: BTreeMap::new(),
        claim_id: claim_id.to_owned(),
        oid: String::new(),
    };
    let commit = write_marker_commit(store_path, &payload)?;
    let r = claim_ref(id);
    let lease = format!("--force-with-lease={r}:{seen_oid}");
    match git(
        store_path,
        &["push", &lease, "origin", &format!("{commit}:{r}")],
    ) {
        Ok(_) => Ok(ClaimResult::Won(Box::new(ClaimMarker {
            oid: commit,
            ..payload
        }))),
        Err(error) => lost_or_failed(&error, "push (renew)"),
    }
}

/// Release a claim by deleting its marker ref, but only while it still points at `seen_oid`,
/// the marker this caller last observed (HS2-0CSJ0Q). The delete is a `--force-with-lease`
/// CAS like [`renew`], so a marker another worker re-took after that observation (a steal of
/// an expired lease) is never deleted. Returns whether this call removed the marker; a marker
/// that is already gone or has moved on is `Ok(false)`.
pub fn release(store_path: &Path, id: &Ulid, seen_oid: &str) -> Result<bool, DistError> {
    ensure_remote(store_path)?;
    let r = claim_ref(id);
    let lease = format!("--force-with-lease={r}:{seen_oid}");
    let Err(error) = git(store_path, &["push", &lease, "origin", &format!(":{r}")]) else {
        return Ok(true);
    };
    let msg = failure_message(&error);
    if msg.contains("remote ref does not exist") || looks_like_reject(&msg) {
        Ok(false)
    } else {
        Err(DistError::Git {
            op: "push (release)".into(),
            msg,
        })
    }
}

/// Enumerate the live claim markers on the remote (`ls-remote` the namespace, then read
/// each marker's payload). Sorted by ticket id.
pub fn list_claims(store_path: &Path) -> Result<Vec<ClaimMarker>, DistError> {
    ensure_remote(store_path)?;
    let out = git(
        store_path,
        &["ls-remote", "origin", "refs/hotsheet/claims/*"],
    )
    .map_err(|error| DistError::Git {
        op: "ls-remote".into(),
        msg: failure_message(&error),
    })?
    .stdout_lossy();
    // Fetch the marker objects so their commit messages are readable locally.
    let _ = git(
        store_path,
        &[
            "fetch",
            "--quiet",
            "origin",
            "refs/hotsheet/claims/*:refs/hotsheet/claims/*",
        ],
    );

    let mut markers = Vec::new();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(oid), Some(refname)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(id) = refname
            .rsplit('/')
            .next()
            .and_then(|s| Ulid::from_string(s).ok())
        else {
            continue;
        };
        let Ok(shown) = git(store_path, &["show", "-s", "--format=%B", oid]) else {
            continue;
        };
        let msg = shown.stdout_lossy();
        if let Ok(mut m) = serde_json::from_str::<ClaimMarker>(msg.trim()) {
            m.id = Some(id);
            m.oid = oid.to_string();
            markers.push(m);
        }
    }
    markers.sort_by_key(|m| m.id);
    Ok(markers)
}

/// Delete every marker whose lease has expired at `now` (the periodic cleanup sweep).
/// Each delete is conditional on the marker the sweep read, so one re-taken between the
/// expiry read and the delete survives (HS2-0CSJ0Q). Returns how many were reaped.
pub fn sweep_expired(store_path: &Path, now: &Timestamp) -> Result<usize, DistError> {
    let mut reaped = 0;
    for m in list_claims(store_path)? {
        // HS2-7J9J01: wall-clock expiry alone must not undo an admitted completion.
        // A new claimant may still replace the exact old marker using its lease.
        if m.is_expired(now)
            && !m
                .metadata
                .contains_key(crate::gitref_cas::COMPLETION_RESERVATION_KEY)
            && let Some(id) = m.id
            && release(store_path, &id, &m.oid)?
        {
            reaped += 1;
        }
    }
    Ok(reaped)
}

// ---- git plumbing ----------------------------------------------------------------

/// Create an orphan commit (empty tree) whose message is the marker payload; return its oid.
fn write_marker_commit(store_path: &Path, payload: &ClaimMarker) -> Result<String, DistError> {
    let json = serde_json::to_string(payload).map_err(|e| DistError::Git {
        op: "serialize".into(),
        msg: e.to_string(),
    })?;
    // Empty tree (hash-algorithm-agnostic: let git compute it from empty input).
    let tree = git_stdin(store_path, &["mktree"], "")
        .map_err(|error| DistError::Git {
            op: "mktree".into(),
            msg: failure_message(&error),
        })?
        .stdout_lossy();
    // A bot identity so `commit-tree` works even in a repo with no configured user.
    let commit = git(
        store_path,
        &[
            "-c",
            "user.name=Hot Sheet",
            "-c",
            "user.email=hotsheet@localhost",
            "commit-tree",
            tree.trim(),
            "-m",
            &json,
        ],
    )
    .map_err(|error| DistError::Git {
        op: "commit-tree".into(),
        msg: failure_message(&error),
    })?
    .stdout_lossy();
    Ok(commit.trim().to_string())
}

fn ensure_remote(store_path: &Path) -> Result<(), DistError> {
    // Whatever the exit status: a failed `git remote` names no remote.
    let out = crate::git::completed(git(store_path, &["remote"]))
        .map(|output| output.stdout_lossy())
        .unwrap_or_default();
    if out.trim().is_empty() {
        Err(DistError::NoRemote)
    } else {
        Ok(())
    }
}

/// A rejected push (the marker already exists / stale lease / non-fast-forward) — the CAS
/// lost the race, not a transport failure.
pub(crate) fn looks_like_reject(stderr: &str) -> bool {
    let s = stderr.to_lowercase();
    s.contains("rejected")
        || s.contains("fetch first")
        || s.contains("already exists")
        || s.contains("non-fast-forward")
        || s.contains("stale info")
        || s.contains("failed to push")
}

/// A rejected push is a lost race ([`ClaimResult::Lost`]); any other failure is a
/// [`DistError::Git`] for `op`.
fn lost_or_failed(error: &GitError, op: &str) -> Result<ClaimResult, DistError> {
    let msg = failure_message(error);
    if looks_like_reject(&msg) {
        Ok(ClaimResult::Lost)
    } else {
        Err(DistError::Git { op: op.into(), msg })
    }
}

/// Run `git -C store_path <args>`: the claim modules' runner (HS2-J1FHYM).
pub(crate) fn git(store_path: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    crate::git::run_at(store_path, args)
}

/// Like [`git`] but feeds `stdin` to the command.
pub(crate) fn git_stdin(
    store_path: &Path,
    args: &[&str],
    stdin: &str,
) -> Result<GitOutput, GitError> {
    crate::git::run_with_stdin(
        crate::git::command().arg("-C").arg(store_path).args(args),
        stdin.as_bytes(),
    )
}

/// What a claim step reports for a failed run, and what reject detection reads: Git's
/// stderr exactly as printed for a non-zero exit, or the bare io error (without the
/// `could not run` prefix of [`GitError`]'s display) when Git could not be started.
pub(crate) fn failure_message(error: &GitError) -> String {
    match error {
        GitError::Spawn { source, .. } => source.to_string(),
        GitError::Exit { output, .. } => output.stderr_lossy(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-BZD7Q4: a failed run keeps what it printed on both streams (reject detection
    /// reads stderr), and a spawn failure reports its io error as the failure message.
    #[test]
    fn hs2_bzd7q4_git_keeps_a_failures_output_and_the_spawn_error() {
        let dir = tempfile::tempdir().unwrap();
        let failed = git(
            dir.path(),
            &[
                "-c",
                "alias.r=!echo partial; echo ' ! [rejected]' >&2; exit 1",
                "r",
            ],
        )
        .unwrap_err();
        assert_eq!(failed.output().unwrap().stdout_lossy(), "partial\n");
        let err = failure_message(&failed);
        assert_eq!(err, " ! [rejected]\n", "stderr is kept untrimmed");
        assert!(looks_like_reject(&err), "{err}");
        let fed = git_stdin(dir.path(), &["-c", "alias.c=!cat", "c"], "fed").unwrap();
        assert_eq!(fed.stdout_lossy(), "fed");
        assert!(fed.stderr.is_empty());
        let missing =
            crate::git::run(crate::git::command_in(dir.path().join("missing")).arg("status"))
                .unwrap_err();
        assert!(missing.output().is_none());
        assert!(!failure_message(&missing).is_empty());
    }

    /// HS2-XH61WC: a spawn failure's message is the bare io error, which neither reject
    /// detection nor the release's missing-ref check matches (pinned before the adapter
    /// returned `Result<GitOutput, GitError>`).
    #[test]
    fn hs2_xh61wc_a_spawn_failure_message_is_the_bare_io_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let io = crate::git::command()
            .current_dir(&missing)
            .output()
            .expect_err("no directory to start in");
        let failed = crate::git::run(crate::git::command_in(&missing).arg("status")).unwrap_err();
        assert!(failed.output().is_none());
        let err = failure_message(&failed);
        assert_eq!(err, io.to_string());
        assert!(matches!(
            lost_or_failed(&failed, "push (claim)"),
            Err(DistError::Git { op, msg }) if op == "push (claim)" && msg == err
        ));
        assert!(!looks_like_reject(&err));
        assert!(!err.contains("remote ref does not exist"));
    }

    fn ts(s: &str) -> Timestamp {
        Timestamp::new(format!("2026-08-22T00:00:{s}Z"))
    }
    fn id(hex: &str) -> Ulid {
        Ulid::from_string(hex).unwrap()
    }

    /// A bare remote + two clones ("workers"), each a real git repo with `origin` set.
    fn two_workers() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("remote.git");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let run = |args: &[&str]| {
            let ok = crate::git::command().args(args).status().unwrap().success();
            assert!(ok, "git {args:?}");
        };
        run(&[
            "init",
            "--quiet",
            "--bare",
            "-b",
            "main",
            bare.to_str().unwrap(),
        ]);
        run(&[
            "clone",
            "--quiet",
            bare.to_str().unwrap(),
            a.to_str().unwrap(),
        ]);
        run(&[
            "clone",
            "--quiet",
            bare.to_str().unwrap(),
            b.to_str().unwrap(),
        ]);
        // HS2-6Q3E18: fetch, push and receive-pack otherwise start detached
        // `git maintenance run --auto` children that can outlive the test (a nextest LEAK).
        // Repository config reaches receive-pack, which drops inherited GIT_CONFIG_* values.
        for repo in [&bare, &a, &b] {
            run(&[
                "-C",
                repo.to_str().unwrap(),
                "config",
                "maintenance.auto",
                "false",
            ]);
        }
        (dir, a, b)
    }

    #[test]
    fn first_claim_wins_second_loses_then_renew_release_sweep() {
        let (_d, a, b) = two_workers();
        let t = id("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        let future = ts("30");
        let now = ts("00");

        // First worker wins the push-CAS; the second is rejected → Lost.
        let won = match claim(&a, &t, "worker-a", future.clone(), &now).unwrap() {
            ClaimResult::Won(m) => m,
            ClaimResult::Lost => panic!("first claim should win"),
        };
        assert_eq!(won.worker, "worker-a");
        assert_eq!(
            claim(&b, &t, "worker-b", future.clone(), &now).unwrap(),
            ClaimResult::Lost,
            "second claim loses the CAS"
        );

        // Enumerate sees exactly one live marker.
        let claims = list_claims(&b).unwrap();
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].worker, "worker-a");
        assert_eq!(claims[0].id, Some(t));

        // The holder renews with the oid it last saw (force-with-lease matches) → Won.
        let renewed = match renew(&a, &t, "worker-a", &won.oid, ts("40"), &now).unwrap() {
            ClaimResult::Won(m) => m,
            ClaimResult::Lost => panic!("holder renew should win"),
        };
        // A different worker renewing against the STALE oid it once saw → Lost.
        assert_eq!(
            renew(&b, &t, "worker-b", &won.oid, ts("50"), &now).unwrap(),
            ClaimResult::Lost,
            "a stale force-with-lease is rejected"
        );
        assert_ne!(renewed.oid, won.oid, "renew advanced the marker");

        // Releasing against the stale oid is refused; the current marker releases, and
        // releasing again is idempotent (no error, nothing removed).
        assert!(
            !release(&a, &t, &won.oid).unwrap(),
            "a stale release is refused"
        );
        assert_eq!(list_claims(&a).unwrap().len(), 1);
        assert!(release(&a, &t, &renewed.oid).unwrap());
        assert!(list_claims(&a).unwrap().is_empty());
        assert!(!release(&a, &t, &renewed.oid).unwrap()); // already gone — must not error
    }

    #[test]
    fn hs2_6q3e18_fixture_repositories_never_start_detached_maintenance() {
        let (dir, a, b) = two_workers();
        for repo in [dir.path().join("remote.git"), a, b] {
            let output = crate::git::command()
                .arg("-C")
                .arg(&repo)
                .args(["config", "--local", "--get", "maintenance.auto"])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                "false",
                "{}",
                repo.display()
            );
        }
    }

    #[test]
    fn sweep_reaps_only_expired_markers() {
        let (_d, a, _b) = two_workers();
        let live = id("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        let dead = id("01ARZ3NDEKTSV4RRFFQ69G5FB1");
        let now = ts("30");

        // One lease in the future (live), one already past (dead).
        claim(&a, &live, "w", ts("59"), &now).unwrap();
        claim(&a, &dead, "w", ts("10"), &now).unwrap();

        let reaped = sweep_expired(&a, &now).unwrap();
        assert_eq!(reaped, 1, "only the expired marker is reaped");
        let left = list_claims(&a).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, Some(live));
    }

    /// HS2-0CSJ0Q: a sweep reads an expired marker, another worker steals it before the
    /// sweep's delete lands, and the delete must leave the stealer's live marker alone.
    #[test]
    fn hs2_0csj0q_a_sweep_never_deletes_a_marker_re_taken_after_its_read() {
        let (_d, a, b) = two_workers();
        let t = id("01ARZ3NDEKTSV4RRFFQ69G5FB2");
        let now = ts("30");
        let ClaimResult::Won(expired) = claim(&a, &t, "worker-a", ts("10"), &now).unwrap() else {
            panic!("first claim should win");
        };
        // The sweeper observes the expired marker...
        let seen = list_claims(&a).unwrap();
        assert!(seen[0].is_expired(&now));
        // ...then worker B steals it with a fresh lease before the sweeper deletes.
        let ClaimResult::Won(stolen) =
            renew(&b, &t, "worker-b", &expired.oid, ts("59"), &now).unwrap()
        else {
            panic!("an expired lease can be stolen");
        };
        assert!(
            !release(&a, &t, &seen[0].oid).unwrap(),
            "the sweep's delete is conditional on what it read"
        );
        let left = list_claims(&b).unwrap();
        assert_eq!(left.len(), 1, "the re-taken marker survives");
        assert_eq!(left[0].worker, "worker-b");
        assert_eq!(left[0].oid, stolen.oid);
        // A fresh sweep reads the live marker and keeps it.
        assert_eq!(sweep_expired(&a, &now).unwrap(), 0);
        assert_eq!(list_claims(&a).unwrap().len(), 1);
    }

    #[test]
    fn a_store_without_a_remote_reports_no_remote() {
        let dir = tempfile::tempdir().unwrap();
        crate::git::command()
            .args(["init", "--quiet", dir.path().to_str().unwrap()])
            .status()
            .unwrap();
        // HS2-6Q3E18: no detached auto-maintenance child may outlive the test.
        crate::git::command()
            .arg("-C")
            .arg(dir.path())
            .args(["config", "maintenance.auto", "false"])
            .status()
            .unwrap();
        let t = id("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        assert!(matches!(
            claim(dir.path(), &t, "w", ts("30"), &ts("00")),
            Err(DistError::NoRemote)
        ));
    }

    /// HS2-J1FHYM: `git remote` in a directory that does not exist prints nothing, which
    /// reads as no remote rather than a Git failure.
    #[test]
    fn hs2_j1fhym_a_missing_store_directory_reports_no_remote() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let t = id("01ARZ3NDEKTSV4RRFFQ69G5FC0");
        assert!(matches!(
            claim(&missing, &t, "w", ts("30"), &ts("00")),
            Err(DistError::NoRemote)
        ));
        assert!(matches!(list_claims(&missing), Err(DistError::NoRemote)));
        assert!(matches!(
            release(&missing, &t, "0000"),
            Err(DistError::NoRemote)
        ));
    }

    fn set_config(repo: &Path, key: &str, value: &Path) {
        let ok = crate::git::command()
            .arg("-C")
            .arg(repo)
            .args(["config", key])
            .arg(value)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git config {key}");
    }

    /// The op and message of a [`DistError::Git`]; panics on anything else.
    fn git_failure<T: std::fmt::Debug>(result: Result<T, DistError>) -> (String, String, String) {
        match result {
            Err(error @ DistError::Git { .. }) => {
                let text = error.to_string();
                let DistError::Git { op, msg } = error else {
                    unreachable!()
                };
                (op, msg, text)
            }
            other => panic!("expected a Git failure, got {other:?}"),
        }
    }

    /// HS2-J1FHYM: a push or listing that cannot reach the remote is a `DistError::Git`
    /// naming the step and carrying Git's stderr exactly as printed (untrimmed), never a
    /// lost race.
    #[test]
    fn hs2_j1fhym_an_unreachable_remote_is_a_git_error_with_raw_stderr() {
        let (d, a, _b) = two_workers();
        let t = id("01ARZ3NDEKTSV4RRFFQ69G5FC1");
        let now = ts("00");
        let ClaimResult::Won(held) = claim(&a, &t, "w", ts("30"), &now).unwrap() else {
            panic!("first claim should win");
        };
        let gone = d.path().join("gone.git");
        set_config(&a, "remote.origin.pushurl", &gone);
        let other = id("01ARZ3NDEKTSV4RRFFQ69G5FC2");
        for (expected_op, result) in [
            (
                "push (claim)",
                git_failure(claim(&a, &other, "w", ts("30"), &now)),
            ),
            (
                "push (renew)",
                git_failure(renew(&a, &t, "w", &held.oid, ts("40"), &now)),
            ),
            ("push (release)", git_failure(release(&a, &t, &held.oid))),
        ] {
            let (op, msg, text) = result;
            assert_eq!(op, expected_op);
            assert!(msg.starts_with("fatal: "), "{msg:?}");
            assert!(
                msg.contains("does not appear to be a git repository"),
                "{msg:?}"
            );
            assert!(msg.ends_with('\n'), "stderr is kept untrimmed: {msg:?}");
            assert!(!looks_like_reject(&msg), "{msg:?}");
            assert_eq!(text, format!("git {expected_op} failed: {msg}"));
        }
        // Listing still reads the fetch URL, which works.
        assert_eq!(list_claims(&a).unwrap().len(), 1);
        set_config(&a, "remote.origin.url", &gone);
        let (op, msg, text) = git_failure(list_claims(&a));
        assert_eq!(op, "ls-remote");
        assert!(msg.starts_with("fatal: ") && msg.ends_with('\n'), "{msg:?}");
        assert_eq!(text, format!("git ls-remote failed: {msg}"));
    }

    /// HS2-J1FHYM: a push the remote refuses (here a declining pre-receive hook) reads as
    /// a lost compare-and-swap: claim and renew are `Lost`, release removes nothing.
    #[cfg(unix)]
    #[test]
    fn hs2_j1fhym_a_refused_push_is_a_lost_race() {
        use std::os::unix::fs::PermissionsExt;
        let (d, a, _b) = two_workers();
        let t = id("01ARZ3NDEKTSV4RRFFQ69G5FC3");
        let now = ts("00");
        let ClaimResult::Won(held) = claim(&a, &t, "w", ts("30"), &now).unwrap() else {
            panic!("first claim should win");
        };
        let hook = d.path().join("remote.git/hooks/pre-receive");
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
        let other = id("01ARZ3NDEKTSV4RRFFQ69G5FC4");
        assert_eq!(
            claim(&a, &other, "w", ts("30"), &now).unwrap(),
            ClaimResult::Lost
        );
        assert_eq!(
            renew(&a, &t, "w", &held.oid, ts("40"), &now).unwrap(),
            ClaimResult::Lost
        );
        assert!(!release(&a, &t, &held.oid).unwrap());
        let left = list_claims(&a).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].oid, held.oid);
    }
}
