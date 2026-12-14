//! Automatic repo sync (`docs/02` §2.12, HS2-19) — one aggressive **fetch → integrate →
//! push** cycle per git-remote store, so a user effectively never runs git by hand.
//!
//! Incoming changes are integrated by **rebase through the semantic merge driver** (§2.7,
//! HS2-18): git consults the registered `merge=hotsheet-ticket` driver for ticket files, so
//! pulls land automatically and a conflict surfaces only in the rare same-paragraph body
//! case. The cycle is **offline-tolerant** (an unreachable remote never blocks local work)
//! and leaves a **clean working tree** on an unresolved conflict (the rebase is aborted).
//!
//! [`sync_once`] is a single cycle — the caller drives cadence/backoff (a periodic +
//! event-driven loop lands with the server, HS2-19 follow-up). Local edits already
//! auto-commit ([`crate::store`]), so this focuses on the remote half; a `local-only` store
//! reports [`SyncReport::NoRemote`].
//!
//! Every remote-backed cycle records its outcome in the store's durable sync health
//! ([`crate::sync_health`], HS2-ADHFKZ). A push the remote *refuses* is
//! [`SyncReport::Rejected`] (with the oversized unpublished objects named), not
//! [`SyncReport::Offline`]; an in-progress or abandoned rebase that needs a decision stops
//! the cycle before it touches the tree; and a recorded conflict on the same
//! `(HEAD, upstream)` pair is not replayed again.
//!
//! Local commits are replayed outside the live working tree ([`crate::sync_replay`],
//! HS2-QR1K8R), so a ticket write that lands during a replay can neither make Git
//! reschedule a pick nor be committed onto a detached `HEAD`. An unfinished rebase that
//! needs no judgment is continued by the next cycle.
//!
//! A Git lock file left by a crashed or killed Git process (`index.lock`, a ref's
//! `.lock`) is [`SyncReport::Blocked`] (HS2-6ACT5Y), never a conflict or an outage: the
//! cycle checks for the locks it needs before any Git step and reads lock failures from
//! each step's output, naming the lock files in the health reason ([`crate::sync_locks`]).
//! A lock the pre-check finds is moved aside first when it is provably stale: old, and no
//! process has the store's Git directory open (HS2-T0V269, [`crate::sync_stale_locks`]).
//!
//! A push that loses a race to another pusher is a normal conflict in a store several
//! machines share, not an outage (HS2-R2BC3N): the cycle fetches, integrates, and pushes
//! again at once, a bounded number of times with a short jittered pause, and reports
//! [`SyncReport::PushRaced`] only when every attempt lost.
//!
//! A fetch that loses the compare-and-swap on its own remote-tracking ref to another Git
//! process in the same clone (a headless autocommit's background push updates that ref
//! too) is the same kind of local race, never an outage (HS2-ZJQYZH): the remote answered,
//! so the cycle retries it within the same bounded loop.
//!
//! A fetch or push whose output names a local lock file that is gone moments later lost
//! the same kind of race: another Git process in the clone (that background push updating
//! the remote-tracking ref) held the lock briefly (HS2-8BSDBA). The cycle re-checks the
//! named locks for a short bounded window and retries within the loop when they are gone;
//! a lock that stays is still [`SyncReport::Blocked`].

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use crate::git::{GitError, GitOutput};
use crate::store::{lock_git_transaction, lock_history_sync};
use crate::sync_health::{
    CycleDetail, MergeRepairOutcome, MergeRepairTrigger, OVERSIZED_OBJECT_BYTES, OversizedObject,
    integration_in_progress, record_attempt_start, record_merge_repair, record_outcome,
    recorded_conflict,
};
use crate::sync_replay::{
    BranchMove, Continued, MAX_REPLAY_ATTEMPTS, ReplayError, continue_unfinished,
    isolated_replay_supported, merge_onto_upstream, move_branch_to, replay_onto_upstream,
    unmerged_paths,
};

/// The outcome of one [`sync_once`] cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncReport {
    /// No git remote configured (a local-only store), or a designated root whose enclosing
    /// repository owns its remotes (HS2-V6JEBR) — nothing to fetch or push.
    NoRemote,
    /// Local and remote already agree — nothing to do.
    UpToDate,
    /// Integrated remote changes and/or pushed local commits.
    Synced { pulled: bool, pushed: bool },
    /// The remote was unreachable or refused authentication — kept working locally; the
    /// next cycle retries after a backoff.
    Offline,
    /// Another pusher moved the remote during every push attempt of the cycle
    /// (HS2-R2BC3N), or another Git process in the clone moved the remote-tracking ref
    /// during every fetch (HS2-ZJQYZH). The remote was reachable and nothing is wrong; the
    /// local commits stay unpublished until the next pass, which runs promptly instead of
    /// backing off.
    PushRaced,
    /// The remote refused the push (HS2-ADHFKZ): a hook, branch protection, or a file over
    /// the host's size limit. Retrying the same history cannot succeed.
    Rejected,
    /// The merge driver couldn't auto-resolve; the rebase was aborted so the working tree
    /// is clean, and the conflict is left for the user (the rare same-paragraph body case).
    Conflict,
    /// A Git lock file in the store stopped a local step (HS2-6ACT5Y): a crashed or killed
    /// Git process left `index.lock` or a ref's `.lock` behind, or another Git process is
    /// running. Nothing was merged; the next cycle retries once the lock is gone.
    Blocked,
    /// A rebase or merge is in progress or was abandoned in the store and needs a decision
    /// (HS2-ADHFKZ); the cycle did nothing so it never stacks a second replay on top of
    /// it. An unfinished rebase with nothing to decide is continued instead (HS2-QR1K8R).
    RebaseInProgress,
    /// A history rewrite replaced the remote; the store must be recovered before it may
    /// sync again (HS2-RFJ1GN).
    HistoryRecoveryRequired,
}

pub(crate) fn history_recovery_reason(root: &Path) -> Option<&'static str> {
    if crate::sync_attachment_repair::repair_pending(root) {
        Some(crate::sync_attachment_repair::INTERRUPTED)
    } else if crate::repository_compaction::recovery_required(root) {
        Some("a history rewrite replaced the remote; recover this checkout before syncing")
    } else {
        None
    }
}

/// Limits a cycle checks against; tests shrink them to stay fast.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SyncLimits {
    pub merge_threshold: u32,
    pub oversized_bytes: u64,
    pub replay: ReplayMode,
    /// Further fetch-integrate-push attempts after a push loses a race (HS2-R2BC3N).
    pub push_race_retries: u32,
    /// The pause unit before a raced retry; see [`push_race_pause`].
    pub push_race_pause: std::time::Duration,
    /// How long a lock named by a failed fetch or push may take to disappear before the
    /// step is reported [`SyncReport::Blocked`] rather than retried (HS2-8BSDBA).
    pub lock_race_settle: std::time::Duration,
}

/// Further attempts after a push loses a race to another pusher (HS2-R2BC3N). An attempt
/// usually loses to a push that landed, so a handful of machines pushing at once
/// normally all publish within one cycle.
pub const PUSH_RACE_RETRIES: u32 = 4;

/// The pause unit before a raced retry (HS2-R2BC3N); see [`push_race_pause`].
pub const PUSH_RACE_PAUSE: std::time::Duration = std::time::Duration::from_millis(100);

/// How long a lock named by a failed network step may take to disappear before the cycle
/// reports it [`SyncReport::Blocked`] (HS2-8BSDBA). Git itself retries a ref lock for
/// `core.filesRefLockTimeout` (100 ms by default) before failing, so a lock named in its
/// output was held longer than that; another Git process's ref update on a loaded machine
/// still releases it well within this window, while a stale or long-held lock outlasts it.
pub const LOCK_RACE_SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

/// The interval between re-checks of a lock named by a failed network step.
const LOCK_RACE_RECHECK: std::time::Duration = std::time::Duration::from_millis(25);

impl Default for SyncLimits {
    fn default() -> Self {
        Self {
            merge_threshold: MAX_REPLAY_COMMITS,
            oversized_bytes: OVERSIZED_OBJECT_BYTES,
            replay: ReplayMode::Auto,
            push_race_retries: PUSH_RACE_RETRIES,
            push_race_pause: PUSH_RACE_PAUSE,
            lock_race_settle: LOCK_RACE_SETTLE,
        }
    }
}

/// The pause before raced retry `attempt` (1-based): equal jitter over a doubling window,
/// between `unit * 2^(attempt-1)` and twice that (the floor stops at 8 units), so racers that lost
/// together spread out instead of colliding again. `random` picks the point in the window.
#[must_use]
pub fn push_race_pause(
    unit: std::time::Duration,
    attempt: u32,
    random: u64,
) -> std::time::Duration {
    let floor = unit.saturating_mul(1 << attempt.saturating_sub(1).min(3));
    let span = u64::try_from(floor.as_nanos()).unwrap_or(u64::MAX);
    floor + std::time::Duration::from_nanos(random % span.saturating_add(1))
}

fn random_u64() -> u64 {
    let mut bytes = [0u8; 8];
    // Without OS randomness every racer pauses the window's floor, which still retries.
    let _ = getrandom::fill(&mut bytes);
    u64::from_le_bytes(bytes)
}

/// How a cycle replays local commits onto the upstream (HS2-QR1K8R).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplayMode {
    /// Outside the working tree when the installed Git supports it, else `git rebase`.
    Auto,
    /// Explicit bounded merge repair, shared by the CLI and graphical action.
    Merge,
    /// `git rebase` in the working tree: the path for a Git older than 2.40 and for a
    /// history the isolated replay does not handle. Tests select it to cover that path.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "HS2-QR1K8R selected by tests only")
    )]
    LiveRebase,
}

/// Run one sync cycle for the store at `root`, recording its outcome in the store's
/// durable sync health.
pub fn sync_once(root: &Path) -> SyncReport {
    sync_once_with(root, SyncLimits::default())
}

/// A larger divergence uses one merge instead of per-commit replay (HS2-XJC62Z).
pub const MAX_REPLAY_COMMITS: u32 = 256;

/// Try one bounded cycle using the merge path for a divergence. This never rewrites
/// either published history and retains all ordinary sync admission/publication guards.
pub fn repair_sync(root: &Path) -> SyncReport {
    sync_once_with(
        root,
        SyncLimits {
            replay: ReplayMode::Merge,
            ..SyncLimits::default()
        },
    )
}

pub(crate) fn sync_once_with(root: &Path, limits: SyncLimits) -> SyncReport {
    // HS2-V6JEBR: a designated root's remotes and branch belong to the enclosing code
    // repository. Hot Sheet never commits its other paths, rebases it, or pushes it.
    if !publishes_to_remote(root) {
        return SyncReport::NoRemote;
    }
    record_attempt_start(root);
    let (report, detail, moved) = cycle(root, limits);
    record_outcome(root, report, detail);
    if matches!(report, SyncReport::Synced { pulled: true, .. }) {
        reconcile_claims(root);
    }
    crate::sync_health::record_stale_lock_recovery(root, moved);
    report
}

/// HS2-WJF0D8: a pull may have merged another machine's claim over one this host holds.
/// For a store bound to a claim backend, check this host's live claims against it now,
/// so the losing session's ticket names the real holder and the conflict is recorded.
fn reconcile_claims(root: &Path) {
    let Ok(store) = crate::FsStore::open_without_maintenance(root) else {
        return;
    };
    let now = hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc());
    // HS2-H80D6P: a skipped file or a failed pass is reported, never silently dropped.
    match crate::claim_gate::reconcile(&store, &now) {
        Ok(reconciled) => {
            for corrupt in &reconciled.skipped {
                eprintln!(
                    "warning: claim reconciliation skipped unreadable ticket {} ({}): {}",
                    corrupt.path.display(),
                    corrupt.error_code,
                    corrupt.error
                );
            }
        }
        Err(error) => eprintln!("warning: claim reconciliation failed: {error}"),
    }
}

/// Whether the store publishes to a Git remote of its own: it has a remote and is not a
/// designated root inside a code repository (HS2-V6JEBR).
#[must_use]
pub fn publishes_to_remote(root: &Path) -> bool {
    has_remote(root)
        && !matches!(
            crate::FsStore::git_owner_at(root),
            crate::store_git::StoreGitOwner::Designated { .. }
        )
}

fn failed(report: SyncReport, reason: impl Into<String>) -> (SyncReport, CycleDetail) {
    (
        report,
        CycleDetail {
            reason: Some(reason.into()),
            ..CycleDetail::default()
        },
    )
}

/// Why a cycle stopped at an in-progress or abandoned rebase or merge.
pub const STALLED_INTEGRATION_REASON: &str = "a rebase or merge is in progress or was \
     abandoned in the store; sync will not start another until it is finished or aborted";

/// One cycle, with the stale Git locks its pre-check moved aside (HS2-T0V269), which the
/// reason names after whatever the cycle reports, so a failure still leads its reason.
fn cycle(
    root: &Path,
    limits: SyncLimits,
) -> (
    SyncReport,
    CycleDetail,
    Vec<crate::sync_stale_locks::MovedLock>,
) {
    let mut moved = Vec::new();
    let (report, mut detail) = cycle_steps(root, limits, &mut moved);
    if !moved.is_empty() {
        let line = crate::sync_stale_locks::moved_line(&moved);
        detail.reason = Some(match detail.reason.take() {
            Some(reason) => format!("{reason}\n{line}"),
            None => line,
        });
    }
    (report, detail, moved)
}

fn cycle_steps(
    root: &Path,
    limits: SyncLimits,
    moved: &mut Vec<crate::sync_stale_locks::MovedLock>,
) -> (SyncReport, CycleDetail) {
    // HS2-RFJ1GN: never replay an old local branch after compaction replaced origin.
    if let Some(reason) = history_recovery_reason(root) {
        return failed(SyncReport::HistoryRecoveryRequired, reason);
    }
    // A sync that already passed its entry check must finish before a rewrite
    // starts; one waiting behind a rewrite must see its recovery guard (HS2-RFJ1GN).
    let Ok(_history) = lock_history_sync(root) else {
        return failed(SyncReport::Offline, "could not lock the store for sync");
    };
    if let Some(reason) = history_recovery_reason(root) {
        return failed(SyncReport::HistoryRecoveryRequired, reason);
    }
    // Belt-and-suspenders: commit any stray working-tree changes so the tree is clean for a
    // rebase (Hot Sheet edits already auto-commit, but an external edit may not have).
    // Every local Git transaction holds the store's autocommit lock (HS2-V454FB) so a
    // concurrent path-scoped autocommit never collides on `index.lock`; the network
    // steps (fetch/push) run unlocked so a slow remote never blocks local writes.
    {
        let Ok(_lock) = lock_git_transaction(root) else {
            return failed(SyncReport::Offline, "could not lock the store for sync");
        };
        // HS2-6ACT5Y: a stale Git lock fails every local step; say so before one starts,
        // so a rebase never stops half-way on it and nothing reads as a merge conflict.
        // HS2-T0V269: a provably stale one is moved aside first, under this lock.
        if let Some(blocked) = held_lock_failure(root, moved) {
            return blocked;
        }
        // HS2-9TV6A2: every replay and continue below goes through the semantic merge
        // driver, whatever the merged trees' `.gitattributes` say.
        let driver = crate::merge_driver::ensure_registered(root, None);
        crate::sync_health::record_merge_driver(root, driver);
        // HS2-WNPX98: and every checkout below carries the store's bytes unchanged,
        // whatever the user's `core.autocrlf` says. The first pin also turns CRLF copies
        // an older checkout left back into the committed LF bytes, before the pending
        // commit below could record them.
        crate::line_endings::ensure_pinned(root);
        // HS2-ADHFKZ: never commit into, or stack a replay on top of, an unfinished
        // rebase or merge. HS2-QR1K8R: one that needs no judgment is continued first.
        match integration_in_progress(root) {
            Some(kind) => {
                if crate::sync_managed::requires_guarded_sync(root) {
                    return failed(
                        SyncReport::RebaseInProgress,
                        "review the unfinished managed Git replay before continuing or aborting it",
                    );
                }
                if let Continued::Stalled { reason } = continue_unfinished(root, kind) {
                    return failed(SyncReport::RebaseInProgress, reason);
                }
            }
            None => crate::sync_health::clear_continue_attempts(root),
        }
        if let Err(blocked) = commit_pending_checked(root) {
            return blocked;
        }
    }

    // HS2-R2BC3N: a push that loses a race to another pusher fetches, integrates and
    // pushes again at once, a bounded number of times, instead of ending the cycle.
    let mut pulled = false;
    let mut attempt = 0;
    loop {
        match exchange(root, limits) {
            Exchange::Finished(report, detail) => {
                let report = match report {
                    SyncReport::Synced {
                        pulled: now,
                        pushed,
                    } => SyncReport::Synced {
                        pulled: pulled || now,
                        pushed,
                    },
                    // An earlier attempt integrated incoming commits.
                    SyncReport::UpToDate if pulled => SyncReport::Synced {
                        pulled: true,
                        pushed: false,
                    },
                    other => other,
                };
                return (report, detail);
            }
            Exchange::Raced {
                pulled: now,
                reason,
            } => {
                pulled |= now;
                if attempt >= limits.push_race_retries {
                    return failed(SyncReport::PushRaced, reason);
                }
                attempt += 1;
                std::thread::sleep(push_race_pause(
                    limits.push_race_pause,
                    attempt,
                    random_u64(),
                ));
            }
        }
    }
}

/// How one fetch-integrate-push attempt ended.
enum Exchange {
    /// The cycle's outcome, whatever it is, except a lost push race.
    Finished(SyncReport, CycleDetail),
    /// Another pusher moved the remote between this attempt's fetch and its push, or
    /// another local Git process moved the remote-tracking ref during the fetch
    /// (HS2-ZJQYZH) or briefly held a lock the fetch or push needed (HS2-8BSDBA).
    /// `reason` is recorded if every attempt races.
    Raced { pulled: bool, reason: &'static str },
}

/// Fetch, integrate incoming commits, and push local ones once.
fn exchange(root: &Path, limits: SyncLimits) -> Exchange {
    let finished = |(report, detail)| Exchange::Finished(report, detail);
    // Fetch; an unreachable remote is not an error — stay offline-tolerant.
    if let Err(failure) = git_run(root, &["fetch", "--quiet"]) {
        let stderr = failure_text(&failure);
        // HS2-ZJQYZH: the remote answered; a local Git process won the ref update.
        if fetch_ref_raced(&stderr) {
            return Exchange::Raced {
                pulled: false,
                reason: FETCH_RACE_REASON,
            };
        }
        // HS2-8BSDBA: a lock another local Git process held for a moment is a race too.
        if transient_lock_raced(root, &stderr, limits) {
            return Exchange::Raced {
                pulled: false,
                reason: LOCK_RACE_REASON,
            };
        }
        if let Some(blocked) = lock_failure(root, "fetch", &stderr) {
            return finished(blocked);
        }
        return finished(failed(
            SyncReport::Offline,
            transport_reason("fetch", &stderr),
        ));
    }

    // Without an upstream tracking branch we can't compare/rebase; try to publish instead.
    // A raced first publish is reported as such: without an upstream, a retry cannot
    // integrate what the other pusher published.
    if !git_ok(root, &["rev-parse", "--verify", "--quiet", "@{u}"]) {
        if crate::sync_managed::requires_guarded_sync(root) {
            return finished(failed(
                SyncReport::Rejected,
                "managed Git sync requires an established canonical origin branch",
            ));
        }
        let push = git_run(root, &["push", "--quiet", "-u", "origin", "HEAD"]);
        return finished(match push {
            Ok(_) => (
                SyncReport::Synced {
                    pulled: false,
                    pushed: true,
                },
                CycleDetail::default(),
            ),
            Err(failure) => classify_push_failure(root, &failure_text(&failure), limits),
        });
    }

    let (ahead, behind) = ahead_behind(root);
    // Integrate incoming commits by replaying local ones onto the upstream (through the
    // merge driver).
    let mut pulled = false;
    if behind > 0 {
        let Ok(_lock) = lock_git_transaction(root) else {
            return finished(failed(
                SyncReport::Offline,
                "could not lock the store for sync",
            ));
        };
        if let Err(stopped) = integrate(root, limits) {
            return finished(stopped);
        }
        pulled = true;
    }

    // Push local commits (recompute ahead after a rebase may have replayed them).
    let mut pushed = false;
    if ahead > 0 || pulled {
        let (ahead_now, _) = ahead_behind(root);
        if ahead_now > 0 {
            let push = match crate::sync_managed::prepare_push(root) {
                Ok(Some(candidate)) => candidate.push(root),
                Ok(None) => git_run(root, &["push", "--quiet"]),
                Err(error) => return finished(failed(SyncReport::Rejected, error.to_string())),
            };
            if let Err(failure) = push {
                let (report, detail) = classify_push_failure(root, &failure_text(&failure), limits);
                if report == SyncReport::PushRaced {
                    let reason = if detail.reason.as_deref() == Some(LOCK_RACE_REASON) {
                        LOCK_RACE_REASON
                    } else {
                        PUSH_RACE_REASON
                    };
                    return Exchange::Raced { pulled, reason };
                }
                // A refusal or an outage is reported as such; the next cycle re-fetches.
                return finished((report, detail));
            }
            pushed = true;
        }
    }

    finished((
        if pulled || pushed {
            SyncReport::Synced { pulled, pushed }
        } else {
            SyncReport::UpToDate
        },
        CycleDetail::default(),
    ))
}

/// Replay local commits onto the fetched upstream and move the branch there. The caller
/// holds the Git transaction lock.
fn integrate(root: &Path, limits: SyncLimits) -> Result<(), (SyncReport, CycleDetail)> {
    let isolated = limits.replay != ReplayMode::LiveRebase && isolated_replay_supported();
    for _ in 0..MAX_REPLAY_ATTEMPTS {
        // A Hot Sheet write that landed its file while fetch ran (or while an earlier
        // replay of this cycle ran) commits only once it takes the lock; commit it here
        // so the replay includes it.
        commit_pending_checked(root)?;
        crate::sync_managed::check_replay(root)
            .map_err(|error| failed(SyncReport::Rejected, error.to_string()))?;
        let heads = current_heads(root);
        let previous_conflict = heads.is_some() && recorded_conflict(root) == heads;
        let (ahead, _) = ahead_behind(root);
        let merge_trigger = if ahead > 0 && limits.replay == ReplayMode::Merge {
            Some(MergeRepairTrigger::Requested)
        } else if ahead > limits.merge_threshold {
            Some(MergeRepairTrigger::LargeDivergence)
        } else if previous_conflict {
            Some(MergeRepairTrigger::ReplayConflict)
        } else {
            None
        };
        if let Some(trigger) = merge_trigger {
            match merge_integration(root, heads.clone(), trigger, isolated)? {
                BranchMove::Moved => return Ok(()),
                BranchMove::Locked(locks) => {
                    return Err(blocked(root, "the branch update", &locks));
                }
                BranchMove::Refused => continue,
            }
        }
        if !isolated {
            return live_rebase(root, heads);
        }
        match replay_onto_upstream(root) {
            Ok(tip) => {
                let head = heads.as_ref().map_or("", |(head, _)| head.as_str());
                match move_branch_to(root, head, &tip) {
                    BranchMove::Moved => return Ok(()),
                    BranchMove::Locked(locks) => {
                        return Err(blocked(root, "the branch update", &locks));
                    }
                    // A write touched a path the incoming commits change. Nothing moved:
                    // commit it and replay again.
                    BranchMove::Refused => {}
                }
            }
            Err(ReplayError::Conflict(_)) => {
                match merge_integration(root, heads, MergeRepairTrigger::ReplayConflict, isolated)?
                {
                    BranchMove::Moved => return Ok(()),
                    BranchMove::Locked(locks) => {
                        return Err(blocked(root, "the branch update", &locks));
                    }
                    BranchMove::Refused => {}
                }
            }
            Err(ReplayError::Unsupported(_)) => return live_rebase(root, heads),
        }
    }
    Err(failed(
        SyncReport::Offline,
        "local writes kept changing files the incoming changes touch; the next sync retries",
    ))
}

fn merge_integration(
    root: &Path,
    heads: Option<(String, String)>,
    trigger: MergeRepairTrigger,
    supported: bool,
) -> Result<BranchMove, (SyncReport, CycleDetail)> {
    let Some((head, upstream)) = heads else {
        return Err(failed(
            SyncReport::Offline,
            "could not read the divergence heads",
        ));
    };
    let previous = crate::sync_health::read_record(root).and_then(|record| record.merge_repair);
    if trigger != MergeRepairTrigger::Requested
        && previous.as_ref().is_some_and(|repair| {
            repair.head == head
                && repair.upstream == upstream
                && matches!(
                    repair.outcome,
                    MergeRepairOutcome::Started
                        | MergeRepairOutcome::Conflict
                        | MergeRepairOutcome::Unsupported
                )
        })
    {
        return Err(conflict(Some((head, upstream)), &[]));
    }
    let record =
        |outcome, commit| record_merge_repair(root, &head, &upstream, trigger, outcome, commit);
    if !supported {
        record(MergeRepairOutcome::Unsupported, None);
        return Err(failed(
            SyncReport::Conflict,
            "bounded merge repair requires Git 2.40 or newer; update Git and run hotsheet-cli sync --repair",
        ));
    }
    record(MergeRepairOutcome::Started, None);
    let tip = match merge_onto_upstream(root, &head, &upstream) {
        Ok(tip) => tip,
        Err(ReplayError::Conflict(paths)) => {
            record(MergeRepairOutcome::Conflict, None);
            return Err(conflict(Some((head, upstream)), &paths));
        }
        Err(ReplayError::Unsupported(reason)) => {
            record(MergeRepairOutcome::Unsupported, None);
            return Err(failed(
                SyncReport::Conflict,
                format!("bounded merge repair stopped: {reason}"),
            ));
        }
    };
    let moved = move_branch_to(root, &head, &tip);
    let outcome = match &moved {
        BranchMove::Moved => MergeRepairOutcome::Merged,
        BranchMove::Locked(_) => MergeRepairOutcome::Locked,
        BranchMove::Refused => MergeRepairOutcome::ConcurrentWrite,
    };
    record(outcome, Some(tip));
    Ok(moved)
}

/// Picks of one live rebase whose only conflict is a machine-local root file
/// (HS2-1M8E9D) that are resolved before the conflict is reported instead.
const MAX_LOCAL_ONLY_RESOLUTIONS: usize = 8;

/// `git rebase` in the working tree, for a Git without the isolated replay. A write that
/// lands during it can make Git refuse and reschedule a pick; that is continued here
/// rather than aborted, because the abort would discard the write (HS2-QR1K8R).
fn live_rebase(
    root: &Path,
    heads: Option<(String, String)>,
) -> Result<(), (SyncReport, CycleDetail)> {
    let mut rebase = git_run(root, &["rebase", "--quiet", "@{u}"]);
    // HS2-1M8E9D: an older client's commit changed a machine-local root file a local
    // commit untracks. Keep it untracked and continue; any other conflict stops below.
    for _ in 0..MAX_LOCAL_ONLY_RESOLUTIONS {
        match &rebase {
            Ok(_) => break,
            Err(failure) if lock_failure(root, "the rebase", &failure_text(failure)).is_some() => {
                break;
            }
            Err(_) => {}
        }
        let unmerged = unmerged_paths(root);
        if unmerged.is_empty()
            || !unmerged
                .iter()
                .all(|path| crate::store::LOCAL_ONLY_ROOT_FILES.contains(&path.as_str()))
        {
            break;
        }
        let mut untrack = vec!["rm", "-q", "-f", "--cached", "--ignore-unmatch", "--"];
        untrack.extend(unmerged.iter().map(String::as_str));
        if git_run(root, &untrack).is_err() {
            break;
        }
        rebase = git_run(root, &["-c", "core.editor=true", "rebase", "--continue"]);
    }
    let Err(failure) = rebase else {
        return Ok(());
    };
    // HS2-6ACT5Y: a lock another Git process took after the pre-check. Never abort here: an
    // abort that cannot lock the branch leaves `HEAD` detached. A rebase Git started is
    // continued by a later cycle once the lock is gone.
    if let Some(blocked) = lock_failure(root, "the rebase", &failure_text(&failure)) {
        return Err(blocked);
    }
    if unmerged_paths(root).is_empty() {
        return match integration_in_progress(root) {
            Some(kind) => match continue_unfinished(root, kind) {
                Continued::Finished { .. } => Ok(()),
                Continued::Stalled { reason } => Err(failed(SyncReport::RebaseInProgress, reason)),
            },
            // Git refused before it started (for example a foreign `index.lock`).
            None => Err(failed(
                SyncReport::Offline,
                "the store was busy when the rebase started; the next sync retries",
            )),
        };
    }
    // Unresolved conflict → abort so the tree stays clean, surface it to the user.
    let paths = unmerged_paths(root);
    git_ok(root, &["rebase", "--abort"]);
    if integration_in_progress(root).is_some() {
        return Err(failed(
            SyncReport::RebaseInProgress,
            "a conflicting rebase could not be aborted; sync will not start another until it \
             is finished or aborted",
        ));
    }
    Err(conflict(heads, &paths))
}

/// HS2-WWH6Q3: the conflict report names what changed on both sides. A ticket's prose is
/// the usual cause; any other path (the `people.json` roster when its driver could not
/// read a side, or a file outside Hot Sheet's merge drivers) is named instead.
fn conflict(heads: Option<(String, String)>, paths: &[String]) -> (SyncReport, CycleDetail) {
    let others: Vec<String> = paths
        .iter()
        .filter(|path| {
            !(path.ends_with(".md") && (path.starts_with("tickets/") || path.contains("/tickets/")))
        })
        .map(|path| format!("`{path}`"))
        .collect();
    let reason = if others.is_empty() {
        "a ticket body changed on both sides and could not be merged automatically".to_string()
    } else {
        format!(
            "{} changed on both sides and could not be merged automatically",
            others.join(", ")
        )
    };
    (
        SyncReport::Conflict,
        CycleDetail {
            reason: Some(reason),
            conflict_heads: heads,
            ..CycleDetail::default()
        },
    )
}

/// `(HEAD, upstream)` commit ids.
fn current_heads(root: &Path) -> Option<(String, String)> {
    let head = git_stdout(root, &["rev-parse", "HEAD"])?;
    let upstream = git_stdout(root, &["rev-parse", "@{u}"])?;
    Some((head.trim().to_string(), upstream.trim().to_string()))
}

/// Whether Git's push output says the remote *refused* the update, as opposed to a
/// transport/auth failure or a race with another pusher (which a re-fetch fixes).
#[must_use]
pub fn push_was_refused(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    let refused = lower.contains("[remote rejected]")
        || lower.contains("pre-receive hook declined")
        || lower.contains("exceeds github's file size limit")
        || lower.contains("large files detected")
        || lower.contains("[rejected]");
    refused && !push_raced(&lower)
}

/// The recorded reason of a [`SyncReport::PushRaced`] cycle (HS2-457FGS, HS2-R2BC3N).
pub const PUSH_RACE_REASON: &str = "another pusher moved the remote during every push \
     attempt of this sync; the next sync integrates it and retries promptly";

/// The recorded reason of a [`SyncReport::PushRaced`] cycle whose every fetch lost its
/// remote-tracking ref update to another local Git process (HS2-ZJQYZH).
pub const FETCH_RACE_REASON: &str = "another Git process in this checkout moved the \
     remote-tracking branch during every fetch of this sync; the next sync retries promptly";

/// The recorded reason of a [`SyncReport::PushRaced`] cycle whose every fetch or push found
/// a local lock file another Git process released moments later (HS2-8BSDBA).
pub const LOCK_RACE_REASON: &str = "another Git process in this checkout briefly held a \
     lock this sync's fetch or push needed, during every attempt; the next sync retries \
     promptly";

/// Whether a failed fetch or push stopped only on local lock files that another Git process
/// in the clone held for a moment (HS2-8BSDBA): its output names at least one local lock,
/// and every named lock is gone within [`SyncLimits::lock_race_settle`]. A headless
/// write's background `git push` holds the remote-tracking ref's lock this way. A lock
/// that stays is not a race: [`lock_failure`] reports it as [`SyncReport::Blocked`], and
/// the next cycle's pre-check recovers it when it is provably stale (HS2-T0V269).
fn transient_lock_raced(root: &Path, stderr: &str, limits: SyncLimits) -> bool {
    let locks: Vec<std::path::PathBuf> = crate::sync_locks::locks_in_output(stderr)
        .into_iter()
        .map(|lock| {
            if lock.is_relative() {
                root.join(lock)
            } else {
                lock
            }
        })
        .collect();
    !locks.is_empty() && locks_released_within(&locks, limits.lock_race_settle)
}

/// Whether every lock in `locks` is absent now or disappears within `settle`, re-checked
/// every [`LOCK_RACE_RECHECK`].
fn locks_released_within(locks: &[std::path::PathBuf], settle: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + settle;
    loop {
        // `symlink_metadata`: a lock is a plain file; never follow anything else.
        if locks
            .iter()
            .all(|lock| std::fs::symlink_metadata(lock).is_err())
        {
            return true;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep(LOCK_RACE_RECHECK.min(deadline - now));
    }
}

/// Whether a failed fetch lost the compare-and-swap on a local ref it was updating: Git
/// read the ref, another process in the clone moved it, and the update's expected old
/// value no longer matched (`cannot lock ref '<ref>': is at <a> but expected <b>`). The
/// remote answered, so this is a local race, never an outage (HS2-ZJQYZH). A lock file
/// that exists is not this: [`lock_failure`] reports it as [`SyncReport::Blocked`].
fn fetch_ref_raced(stderr: &str) -> bool {
    stderr.lines().any(|line| {
        let lower = line.trim().to_ascii_lowercase();
        !lower.starts_with("remote:")
            && lower.contains("cannot lock ref")
            && lower.contains("but expected")
    }) && crate::sync_locks::locks_in_output(stderr).is_empty()
}

/// Another pusher moved the remote branch first; a re-fetch and retry fixes it.
fn push_raced(lower: &str) -> bool {
    lower.contains("fetch first")
        || lower.contains("non-fast-forward")
        || lower.contains("stale info")
        || lower.contains("cannot lock ref")
}

fn classify_push_failure(
    root: &Path,
    stderr: &str,
    limits: SyncLimits,
) -> (SyncReport, CycleDetail) {
    // HS2-8BSDBA: a lock another local Git process held for a moment is a race.
    if transient_lock_raced(root, stderr, limits) {
        return failed(SyncReport::PushRaced, LOCK_RACE_REASON);
    }
    if let Some(blocked) = lock_failure(root, "push", stderr) {
        return blocked;
    }
    // HS2-R2BC3N: a lost race is not an outage; a re-fetch and retry fixes it.
    if push_raced(&stderr.to_ascii_lowercase()) {
        return failed(SyncReport::PushRaced, PUSH_RACE_REASON);
    }
    if !push_was_refused(stderr) {
        return failed(SyncReport::Offline, transport_reason("push", stderr));
    }
    let oversized = oversized_unpublished_objects(root, limits.oversized_bytes);
    let reason = rejection_lines(stderr);
    (
        SyncReport::Rejected,
        CycleDetail {
            reason: Some(if reason.is_empty() {
                "the remote rejected the push".to_string()
            } else {
                reason
            }),
            oversized,
            ..CycleDetail::default()
        },
    )
}

/// The lines of Git's push output that explain a refusal (remote messages, errors, and
/// the rejected ref), without progress noise.
fn rejection_lines(stderr: &str) -> String {
    stderr
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with("remote:") || line.starts_with("error:") || line.starts_with('!')
        })
        .filter(|line| *line != "remote:" && !line.starts_with("error: failed to push some refs"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn transport_reason(step: &str, stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("authentication failed")
        || lower.contains("permission denied")
        || lower.contains("could not read username")
        || lower.contains("403")
    {
        format!("the remote refused authentication during {step}")
    } else {
        let detail = stderr
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("fatal:") || line.starts_with("error:"))
            .unwrap_or("");
        if detail.is_empty() {
            format!("the remote could not be reached during {step}")
        } else {
            format!("the remote could not be reached during {step}: {detail}")
        }
    }
}

/// Unpublished blobs (reachable from `HEAD` but from no remote-tracking ref) larger than
/// `limit` bytes, with the path that introduced each. Runs only after a refused push, so
/// the walk cost is paid once per rejection rather than per cycle.
#[must_use]
pub fn oversized_unpublished_objects(root: &Path, limit: u64) -> Vec<OversizedObject> {
    let Some(listing) = git_stdout(
        root,
        &["rev-list", "--objects", "HEAD", "--not", "--remotes"],
    ) else {
        return Vec::new();
    };
    let mut paths = std::collections::HashMap::new();
    let mut ids = String::new();
    for line in listing.lines() {
        if let Some((id, path)) = line.split_once(' ')
            && !path.is_empty()
        {
            paths
                .entry(id.to_string())
                .or_insert_with(|| path.to_string());
            ids.push_str(id);
            ids.push('\n');
        }
    }
    if ids.is_empty() {
        return Vec::new();
    }
    let Ok(mut child) = crate::git::command()
        .arg("-C")
        .arg(root)
        .args([
            "cat-file",
            "--batch-check=%(objecttype) %(objectname) %(objectsize)",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        // A writer thread keeps a large listing from deadlocking on a full stdout pipe.
        let writer = std::thread::spawn(move || stdin.write_all(ids.as_bytes()));
        let Ok(output) = child.wait_with_output() else {
            return Vec::new();
        };
        let _ = writer.join(); // a panicked worker has nothing left to undo
        let mut found: Vec<OversizedObject> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.split(' ');
                let (kind, id, size) = (parts.next()?, parts.next()?, parts.next()?);
                let bytes: u64 = size.parse().ok()?;
                (kind == "blob" && bytes > limit).then(|| OversizedObject {
                    path: paths.get(id).cloned().unwrap_or_default(),
                    bytes,
                    limit_bytes: limit,
                })
            })
            .collect();
        found.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
        found
    } else {
        Vec::new()
    }
}

/// `(upstream name, ahead, behind)` against the last *fetched* upstream — no network. A
/// branch without an upstream counts commits no remote-tracking ref contains.
#[must_use]
pub fn local_divergence(root: &Path) -> (Option<String>, u32, u32) {
    let upstream = git_stdout(
        root,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .map(|name| name.trim().to_string())
    .filter(|name| !name.is_empty());
    if upstream.is_some() {
        let (ahead, behind) = ahead_behind(root);
        return (upstream, ahead, behind);
    }
    let ahead = git_stdout(root, &["rev-list", "--count", "HEAD", "--not", "--remotes"])
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0);
    (None, ahead, 0)
}

/// What [`abort_stalled_integration`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StalledIntegrationAbort {
    /// The rebase or merge that was aborted.
    pub aborted: crate::sync_health::IntegrationInProgress,
    /// A ref keeping the commit `HEAD` pointed at before the abort, so nothing made during
    /// the stalled rebase is unreachable.
    pub backup_ref: String,
    /// The branch commit after the abort.
    pub head: String,
    /// Ticket writes whose commits were deferred while the rebase or merge was unfinished
    /// (HS2-JGH11Q): kept across the abort and committed on the branch.
    pub saved_writes: usize,
    /// A ref keeping those writes as they were before the abort, when there were any.
    pub saved_writes_ref: Option<String>,
    /// Whether the kept writes were committed on the branch. When not, they stay in the
    /// working tree for the next commit.
    pub saved_writes_committed: bool,
}

/// Errors from [`abort_stalled_integration`].
#[derive(Debug, thiserror::Error)]
pub enum StalledIntegrationError {
    #[error("no rebase or merge is in progress in this store")]
    NothingInProgress,
    #[error("could not lock the store: {0}")]
    Lock(#[from] crate::StoreError),
    #[error("git {step} failed: {detail}")]
    Git { step: &'static str, detail: String },
}

/// Abort a rebase or merge left in progress in the store (HS2-ADHFKZ), the explicit
/// recovery for [`SyncReport::RebaseInProgress`]. First records a backup ref at the
/// current `HEAD`, then restores the branch to its pre-rebase commit; local commits on
/// the branch are kept and nothing is pushed.
///
/// HS2-JGH11Q: ticket writes made while it was unfinished were saved with their commits
/// deferred. `git rebase --abort` resets the tree hard, so those writes are first
/// recorded under a second backup ref, set aside, and written back and committed on the
/// branch after the abort. The rebase's own staged or conflicted content is discarded,
/// as an abort should.
pub fn abort_stalled_integration(
    root: &Path,
) -> Result<StalledIntegrationAbort, StalledIntegrationError> {
    let _history = lock_history_sync(root)?;
    let _git = lock_git_transaction(root)?;
    let Some(kind) = integration_in_progress(root) else {
        return Err(StalledIntegrationError::NothingInProgress);
    };
    let (_head, backup_ref) = record_backup_ref(root)?;
    let saved = crate::sync_saved_writes::save(root)?;
    if let Some(saved) = &saved
        && let Err(error) = crate::sync_saved_writes::set_aside(saved)
    {
        // The set-aside error is the one to return; a failed write-back is reported with
        // the backup ref that still holds every saved write (HS2-68JAY3).
        if let Err(restore) = crate::sync_saved_writes::restore(saved) {
            eprintln!(
                "warning: could not write back saved ticket writes after a failed set-aside \
                 ({restore}); they remain in {}",
                saved.backup_ref
            );
        }
        return Err(error);
    }
    let args: &[&str] = match kind {
        crate::sync_health::IntegrationInProgress::Rebase => &["rebase", "--abort"],
        crate::sync_health::IntegrationInProgress::Merge => &["merge", "--abort"],
    };
    let abort = git_run(root, args);
    let restored = saved.as_ref().map(crate::sync_saved_writes::restore);
    if abort.is_err() || integration_in_progress(root).is_some() {
        return Err(StalledIntegrationError::Git {
            step: "abort",
            detail: step_text(&abort).trim().to_string(),
        });
    }
    if let (Some(saved), Some(Err(error))) = (&saved, restored) {
        return Err(StalledIntegrationError::Git {
            step: "restore saved writes",
            detail: format!("{error}; they are kept at {}", saved.backup_ref),
        });
    }
    let saved_writes_committed = saved
        .as_ref()
        .is_some_and(|saved| crate::sync_saved_writes::commit(saved).unwrap_or(false));
    let after = git_stdout(root, &["rev-parse", "HEAD"])
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    Ok(StalledIntegrationAbort {
        aborted: kind,
        backup_ref,
        head: after,
        saved_writes: saved
            .as_ref()
            .map_or(0, crate::sync_saved_writes::SavedWrites::len),
        saved_writes_ref: saved.map(|saved| saved.backup_ref),
        saved_writes_committed,
    })
}

/// Write back and commit the stranded writes of one saved-writes backup (HS2-RDPT34): a
/// recovery that set them aside and then stopped before restoring them left them only in
/// that ref. Idempotent: paths the branch or working tree already carry, or that a later
/// commit touched, are left alone. Refuses while a rebase or merge is unfinished, since
/// the commit would land on it. Never pushes.
pub fn restore_saved_writes(
    root: &Path,
    backup_ref: &str,
) -> Result<crate::sync_saved_writes::RestoredSavedWrites, StalledIntegrationError> {
    let _history = lock_history_sync(root)?;
    let _git = lock_git_transaction(root)?;
    if integration_in_progress(root).is_some() {
        return Err(StalledIntegrationError::Git {
            step: "restore saved writes",
            detail: "a rebase or merge is unfinished in the store; finish it or run \
                     `hotsheet-cli sync --abort-stalled-rebase` first"
                .to_string(),
        });
    }
    crate::sync_saved_writes::restore_stranded(root, backup_ref)
}

/// Record `refs/hotsheet/sync-backup/<timestamp>` at the current `HEAD`, so no commit is
/// unreachable after a recovery step. Returns `(HEAD, ref name)`.
pub(crate) fn record_backup_ref(root: &Path) -> Result<(String, String), StalledIntegrationError> {
    let head = git_stdout(root, &["rev-parse", "HEAD"])
        .map(|value| value.trim().to_string())
        .ok_or_else(|| StalledIntegrationError::Git {
            step: "rev-parse",
            detail: "HEAD is not a commit".to_string(),
        })?;
    let stamp = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    let backup_ref = format!("refs/hotsheet/sync-backup/{stamp}");
    if let Err(failure) = git_run(root, &["update-ref", &backup_ref, &head]) {
        return Err(StalledIntegrationError::Git {
            step: "update-ref",
            detail: failure_text(&failure).trim().to_string(),
        });
    }
    Ok((head, backup_ref))
}

/// What [`adopt_resolved_history`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adopted {
    /// A ref keeping the commit `HEAD` pointed at before the branch moved.
    pub backup_ref: String,
    /// The branch commit now.
    pub head: String,
}

/// Why [`adopt_resolved_history`] refused.
#[derive(Debug, thiserror::Error)]
pub enum AdoptError {
    #[error("a rebase or merge is in progress in the store; finish it there instead of adopting")]
    InProgress,
    #[error("{0} is not a commit in this store")]
    NotACommit(String),
    #[error("the store's branch has no upstream to adopt onto")]
    NoUpstream,
    #[error("{0} does not contain the fetched upstream; rebase it onto the upstream first")]
    NotOnUpstream(String),
    #[error(
        "{commit} is missing {missing} of the store's local commits; every local commit must \
         be replayed (same author, date, and subject) before it can be adopted"
    )]
    MissingLocalCommits { commit: String, missing: usize },
    #[error("{commit} still has conflict markers in: {}", .paths.join(", "))]
    ConflictMarkers { commit: String, paths: Vec<String> },
    #[error(
        "the store has uncommitted changes in files the adopted commit changes; run \
         `hotsheet-cli sync --adopt` again once Hot Sheet commits them"
    )]
    Busy,
    #[error("{reason} {action}", reason = .0, action = crate::sync_locks::LOCK_RECOVERY_ACTION)]
    Locked(String),
    #[error("could not lock the store: {0}")]
    Lock(#[from] crate::StoreError),
    #[error(transparent)]
    Backup(#[from] StalledIntegrationError),
}

/// Move the store's branch to `commit`, a history an AI or a person rebased onto the
/// upstream in a temporary worktree to resolve a `conflict` (HS2-QR1K8R), so nobody runs
/// `git rebase` in the live store. Refuses unless `commit` contains the fetched upstream
/// and replays every local commit (matched by author, author date, and subject, the
/// identity a rebase keeps) or has `HEAD` as an ancestor, and has no conflict markers.
/// Records a backup ref first and moves the branch with the checked two-tree update, so
/// uncommitted ticket writes are never discarded. Never pushes.
pub fn adopt_resolved_history(root: &Path, commit: &str) -> Result<Adopted, AdoptError> {
    let _history = lock_history_sync(root)?;
    let _git = lock_git_transaction(root)?;
    if integration_in_progress(root).is_some() {
        return Err(AdoptError::InProgress);
    }
    let resolve = |name: &str| {
        git_stdout(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{name}^{{commit}}"),
            ],
        )
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
    };
    let target = resolve(commit).ok_or_else(|| AdoptError::NotACommit(commit.to_string()))?;
    let upstream = resolve("@{u}").ok_or(AdoptError::NoUpstream)?;
    let head = resolve("HEAD").ok_or_else(|| AdoptError::NotACommit("HEAD".to_string()))?;
    if !git_ok(root, &["merge-base", "--is-ancestor", &upstream, &target]) {
        return Err(AdoptError::NotOnUpstream(commit.to_string()));
    }
    if !git_ok(root, &["merge-base", "--is-ancestor", &head, &target]) {
        let identities = |range: &str, extra: &[&str]| {
            let mut args = vec![
                "log",
                "--no-merges",
                "--date=raw",
                "--format=%an%x1f%ae%x1f%ad%x1f%s",
            ];
            args.extend_from_slice(extra);
            args.push(range);
            git_stdout(root, &args)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let local = identities(
            &format!("{upstream}...{head}"),
            &["--cherry-pick", "--right-only"],
        );
        let mut replayed = identities(&format!("{upstream}..{target}"), &[]);
        let missing = local
            .iter()
            .filter(|identity| {
                replayed
                    .iter()
                    .position(|candidate| candidate == *identity)
                    .map(|at| replayed.swap_remove(at))
                    .is_none()
            })
            .count();
        if missing > 0 {
            return Err(AdoptError::MissingLocalCommits {
                commit: commit.to_string(),
                missing,
            });
        }
    }
    let markers = git_stdout(
        root,
        &["grep", "-l", "-E", "^(<<<<<<<|>>>>>>>)( |$)", &target, "--"],
    )
    .unwrap_or_default();
    let paths: Vec<String> = markers
        .lines()
        .map(|line| {
            line.split_once(':')
                .map_or(line, |(_, path)| path)
                .to_string()
        })
        .collect();
    if !paths.is_empty() {
        return Err(AdoptError::ConflictMarkers {
            commit: commit.to_string(),
            paths,
        });
    }
    let (_, backup_ref) = record_backup_ref(root)?;
    match move_branch_to(root, &head, &target) {
        BranchMove::Moved => {}
        BranchMove::Refused => return Err(AdoptError::Busy),
        BranchMove::Locked(locks) => {
            return Err(AdoptError::Locked(crate::sync_locks::blocked_reason(
                root,
                "the branch update",
                &locks,
            )));
        }
    }
    Ok(Adopted {
        backup_ref,
        head: target,
    })
}

/// Whether the store's git repo has any remote configured.
fn has_remote(root: &Path) -> bool {
    git_stdout(root, &["remote"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

/// Auto-commit any pending working-tree changes (no-op when the tree is clean).
pub(crate) fn commit_pending(root: &Path) {
    let _ = commit_pending_checked(root);
}

/// [`commit_pending`], stopping with [`SyncReport::Blocked`] when a Git lock refused the
/// stage or the commit (HS2-6ACT5Y). Other failures stay best-effort, as before.
fn commit_pending_checked(root: &Path) -> Result<(), (SyncReport, CycleDetail)> {
    // HS2-457FGS: an older client may have committed a lasting machine-local lock. Drop
    // it from the index only; the working file stays, so a holder keeps its inode, and
    // the managed `.gitignore` keeps `add -A` from staging it again. A store last
    // opened by an older client gets the current list before anything is staged.
    if let Ok(store) = crate::FsStore::open_without_maintenance(root)
        && let Err(error) = store.ensure_managed_gitignore()
    {
        eprintln!("warning: could not maintain store .gitignore: {error}");
    }
    // HS2-1M8E9D: keep this machine's copy of a legacy store-root provider
    // configuration before that file leaves the index.
    crate::provider::seed_before_untrack(root);
    let mut untrack = vec!["rm", "-q", "-f", "--cached", "--ignore-unmatch", "--"];
    untrack.extend(crate::store::LOCAL_ONLY_ROOT_FILES);
    if let Err(failure) = git_run(root, &untrack)
        && let Some(blocked) = lock_failure(root, "the local commit", &failure_text(&failure))
    {
        return Err(blocked);
    }
    if let Err(failure) = git_run(root, &["add", "-A"])
        && let Some(blocked) = lock_failure(root, "the local commit", &failure_text(&failure))
    {
        return Err(blocked);
    }
    if !git_ok(root, &["diff", "--cached", "--quiet"])
        && let Err(failure) = git_run(
            root,
            &["commit", "--quiet", "-m", "Hot Sheet: sync local changes"],
        )
        && let Some(blocked) = lock_failure(root, "the local commit", &failure_text(&failure))
    {
        return Err(blocked);
    }
    Ok(())
}

/// How many times the pre-check looks again before it reports a held lock: a Git command
/// that runs alongside sync (a `git status` refreshing the index) holds its lock for
/// milliseconds, and should not make the pass fail.
const HELD_LOCK_CHECKS: u32 = 4;
const HELD_LOCK_RECHECK: std::time::Duration = std::time::Duration::from_millis(100);

/// The locks the cycle needs that are held now and stay held across a few brief re-checks.
fn settled_held_locks(root: &Path) -> Vec<std::path::PathBuf> {
    let mut locks = crate::sync_locks::held_locks(root);
    for _ in 1..HELD_LOCK_CHECKS {
        if locks.is_empty() {
            break;
        }
        std::thread::sleep(HELD_LOCK_RECHECK);
        locks = crate::sync_locks::held_locks(root);
    }
    locks
}

/// [`SyncReport::Blocked`] when a lock the cycle needs stays held. Each held lock that is
/// provably stale is moved aside once (HS2-T0V269) and added to `moved`; a lock still held
/// after that (one never proven stale, or one another process took again) blocks the pass
/// with the reason it was kept. The caller holds the Git transaction lock.
fn held_lock_failure(
    root: &Path,
    moved: &mut Vec<crate::sync_stale_locks::MovedLock>,
) -> Option<(SyncReport, CycleDetail)> {
    let locks = settled_held_locks(root);
    if locks.is_empty() {
        return None;
    }
    let recovery = crate::sync_stale_locks::recover(root, &locks);
    moved.extend(recovery.moved.iter().cloned());
    let remaining = crate::sync_locks::held_locks(root);
    if remaining.is_empty() {
        return None;
    }
    let mut reason = crate::sync_locks::blocked_reason(root, "the pre-sync check", &remaining);
    for line in recovery.kept_lines() {
        reason.push('\n');
        reason.push_str(&line);
    }
    Some(failed(SyncReport::Blocked, reason))
}

/// What a headless stale-lock recovery found (HS2-T0V269).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaleLockPass {
    /// The locks the cycle needs that were held when the pass started.
    pub held: Vec<String>,
    pub recovery: crate::sync_stale_locks::Recovery,
    /// The locks still held afterwards.
    pub remaining: Vec<String>,
}

/// Move aside the provably stale locks a sync cycle needs, with the cycle's own checks and
/// under the same store locks, without fetching, committing, or pushing (HS2-T0V269). The
/// headless twin of the automatic recovery a sync pass runs first.
pub fn recover_stale_locks(root: &Path) -> Result<StaleLockPass, crate::StoreError> {
    let _history = lock_history_sync(root)?;
    let _git = lock_git_transaction(root)?;
    let shown = |locks: &[std::path::PathBuf]| {
        locks
            .iter()
            .map(|lock| crate::sync_locks::display_path(root, lock))
            .collect::<Vec<_>>()
    };
    let locks = settled_held_locks(root);
    if locks.is_empty() {
        return Ok(StaleLockPass::default());
    }
    let recovery = crate::sync_stale_locks::recover(root, &locks);
    crate::sync_health::record_stale_lock_recovery(root, recovery.moved.clone());
    Ok(StaleLockPass {
        held: shown(&locks),
        remaining: shown(&crate::sync_locks::held_locks(root)),
        recovery,
    })
}

/// [`SyncReport::Blocked`] when a failed Git step's output names a local lock file.
fn lock_failure(root: &Path, step: &str, stderr: &str) -> Option<(SyncReport, CycleDetail)> {
    let locks = crate::sync_locks::locks_in_output(stderr);
    (!locks.is_empty()).then(|| blocked(root, step, &locks))
}

fn blocked(root: &Path, step: &str, locks: &[std::path::PathBuf]) -> (SyncReport, CycleDetail) {
    failed(
        SyncReport::Blocked,
        crate::sync_locks::blocked_reason(root, step, locks),
    )
}

/// `(ahead, behind)` relative to the upstream — how many commits local has that the remote
/// doesn't, and vice-versa. `(0, 0)` if it can't be determined.
fn ahead_behind(root: &Path) -> (u32, u32) {
    let out = git_stdout(
        root,
        &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
    );
    out.and_then(|s| {
        let mut parts = s.split_whitespace();
        let ahead = parts.next()?.parse().ok()?;
        let behind = parts.next()?.parse().ok()?;
        Some((ahead, behind))
    })
    .unwrap_or((0, 0))
}

/// One sync Git step, `git -C root <args>` run in `root` (HS2-XH61WC).
pub(crate) fn git_run(root: &Path, args: &[&str]) -> Result<GitOutput, GitError> {
    crate::git::run(crate::git::command_in(root).args(args))
}

/// The text sync's failure classifiers ([`lock_failure`], [`transport_reason`],
/// [`classify_push_failure`], [`fetch_ref_raced`]) and recorded reasons read for a failed
/// step: the raw, untrimmed stderr of a run that exited non-zero, or `error: {io error}`
/// when Git could not be started, so a spawn failure reads like Git's own error line
/// (HS2-XH61WC, pinned in `sync/failure_text_tests.rs`).
pub(crate) fn failure_text(failure: &GitError) -> String {
    match failure {
        GitError::Spawn { source, .. } => format!("error: {source}"),
        GitError::Exit { output, .. } => output.stderr_lossy(),
    }
}

/// A finished step's stderr, or its [`failure_text`]: for a step whose success alone does
/// not settle the outcome (an abort that left the integration in progress).
pub(crate) fn step_text(result: &Result<GitOutput, GitError>) -> String {
    match result {
        Ok(output) => output.stderr_lossy(),
        Err(failure) => failure_text(failure),
    }
}

// HS2-BZD7Q4: one `git -C root <args>` exit-status and stdout query for the whole crate.
pub(crate) use crate::git::{stdout_at as git_stdout, succeeds_at as git_ok};

#[cfg(test)]
mod failure_text_tests;
#[cfg(test)]
mod line_endings_tests;
#[cfg(test)]
mod local_lock_tests;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod machine_provider_tests;
#[cfg(test)]
#[path = "sync_managed_tests.rs"]
mod managed_tests;
#[cfg(test)]
mod merge_driver_tests;
#[cfg(test)]
mod merge_repair_tests;
#[cfg(test)]
mod push_race_tests;
#[cfg(test)]
mod ref_lock_race_tests;
#[cfg(test)]
mod saved_writes_tests;
// The process scan these cycles rely on exists on Unix only (HS2-T0V269); Windows
// refusal is covered in `sync_stale_locks`.
#[cfg(all(test, unix))]
mod stale_lock_tests;
#[cfg(test)]
mod stall_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// HS2-BZD7Q4: a sync step keeps a failed run's raw stderr, and a spawn failure's error.
    #[test]
    fn hs2_bzd7q4_git_run_keeps_stderr_and_the_spawn_error() {
        let dir = tempfile::tempdir().unwrap();
        let failed = git_run(dir.path(), &["-c", "alias.f=!echo why >&2; exit 2", "f"]);
        assert_eq!(failure_text(failed.as_ref().unwrap_err()), "why\n");
        assert_eq!(step_text(&failed), "why\n");
        let passed = git_run(dir.path(), &["-c", "alias.p=!echo note >&2", "p"]);
        assert_eq!(step_text(&passed), "note\n");
        assert_eq!(passed.unwrap().stderr_lossy(), "note\n");
        let missing = git_run(&dir.path().join("missing"), &["status"]);
        let text = failure_text(missing.as_ref().unwrap_err());
        assert!(text.starts_with("error: "), "{text}");
        assert_eq!(step_text(&missing), text);
    }

    #[test]
    fn a_store_without_a_remote_reports_no_remote() {
        let dir = tempfile::tempdir().unwrap();
        assert!(git_ok(dir.path(), &["init", "--quiet"]));
        assert_eq!(sync_once(dir.path()), SyncReport::NoRemote);
    }

    /// HS2-V6JEBR: a designated root's remote is the enclosing code repository's. Sync
    /// must not commit the user's other changes, rebase that repository, or push it.
    #[test]
    fn hs2_v6jebr_sync_leaves_a_designated_roots_enclosing_repository_alone() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let ident = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        assert!(git_ok(repo, &["init", "--quiet", "-b", "main"]));
        let store = repo.join("tickets");
        crate::FsStore::init(&store, &crate::StoreMetadata::new("HS")).unwrap();
        assert!(git_ok(repo, &["add", "--", "tickets/hotsheet-store.json"]));
        let mut commit = ident.to_vec();
        commit.extend(["commit", "-q", "-m", "track"]);
        assert!(git_ok(repo, &commit));
        assert!(git_ok(
            repo,
            &["remote", "add", "origin", "/no/such/repo.git"]
        ));
        std::fs::write(repo.join("staged.txt"), "user work\n").unwrap();
        assert!(git_ok(repo, &["add", "--", "staged.txt"]));
        std::fs::write(repo.join("loose.txt"), "untracked\n").unwrap();
        let before = git_stdout(repo, &["rev-parse", "HEAD"]);

        assert_eq!(sync_once(&store), SyncReport::NoRemote);
        assert_eq!(git_stdout(repo, &["rev-parse", "HEAD"]), before);
        let status = git_stdout(repo, &["status", "--porcelain"]).unwrap();
        assert!(status.contains("A  staged.txt"), "{status}");
        assert!(status.contains("?? loose.txt"), "{status}");
    }

    #[test]
    fn an_unreachable_remote_is_offline_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(git_ok(dir.path(), &["init", "--quiet"]));
        assert!(git_ok(
            dir.path(),
            &["remote", "add", "origin", "/no/such/repo.git"],
        ));
        assert_eq!(sync_once(dir.path()), SyncReport::Offline);
    }

    pub(crate) fn ok(root: &Path, args: &[&str]) {
        assert!(
            git_ok(root, args),
            "git {args:?} failed in {}",
            root.display()
        );
    }

    pub(crate) fn identity(root: &Path) {
        ok(root, &["config", "user.name", "Sync Test"]);
        ok(root, &["config", "user.email", "sync@test.invalid"]);
    }

    /// A bare remote with one commit, plus two clones of it: `store` (the synced store)
    /// and `peer` (another collaborator).
    pub(crate) fn remote_with_two_clones()
    -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let remote = dir.path().join("remote.git");
        let store = dir.path().join("store");
        let peer = dir.path().join("peer");
        let remote_arg = remote.to_str().unwrap();
        ok(dir.path(), &["init", "--quiet", "--bare", remote_arg]);
        ok(
            dir.path(),
            &["clone", "--quiet", remote_arg, peer.to_str().unwrap()],
        );
        identity(&peer);
        std::fs::write(peer.join("seed.md"), "seed\n").unwrap();
        ok(&peer, &["add", "-A"]);
        ok(&peer, &["commit", "--quiet", "-m", "seed"]);
        ok(&peer, &["push", "--quiet", "-u", "origin", "HEAD"]);
        ok(
            dir.path(),
            &["clone", "--quiet", remote_arg, store.to_str().unwrap()],
        );
        identity(&store);
        (dir, store, peer)
    }

    pub(crate) fn head(root: &Path) -> String {
        git_stdout(root, &["rev-parse", "HEAD"]).unwrap()
    }

    pub(crate) fn clean(root: &Path) -> bool {
        git_stdout(root, &["status", "--porcelain"])
            .unwrap()
            .is_empty()
    }

    pub(crate) fn peer_pushes(peer: &Path, file: &str) {
        std::fs::write(peer.join(file), "from peer\n").unwrap();
        ok(peer, &["add", "-A"]);
        ok(peer, &["commit", "--quiet", "-m", file]);
        // The store may push concurrently (sync or a best-effort autocommit push), so a
        // collaborator integrates and retries like a real one would.
        for _ in 0..20 {
            ok(peer, &["pull", "--quiet", "--rebase"]);
            if git_ok(peer, &["push", "--quiet"]) {
                return;
            }
        }
        panic!("peer could not push {file}");
    }

    /// Run `sync_once` on a thread while the test holds the store's Git transaction
    /// lock; `held_check` runs while sync is blocked, before the lock is released.
    fn sync_while_locked(store: &Path, held_check: impl FnOnce()) -> SyncReport {
        use std::sync::mpsc::{RecvTimeoutError, sync_channel};
        use std::time::Duration;

        let held = lock_git_transaction(store).unwrap();
        let (sender, receiver) = sync_channel(1);
        let root = store.to_path_buf();
        let worker = std::thread::spawn(move || sender.send(sync_once(&root)).unwrap());
        assert!(matches!(
            receiver.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout)
        ));
        held_check();
        drop(held);
        let report = receiver.recv_timeout(Duration::from_secs(30)).unwrap();
        worker.join().unwrap();
        report
    }

    #[test]
    fn the_pending_commit_waits_for_the_autocommit_lock() {
        let (_dir, store, _peer) = remote_with_two_clones();
        let before = head(&store);
        std::fs::write(store.join("external.md"), "edited outside Hot Sheet\n").unwrap();
        let report = sync_while_locked(&store, || {
            // Still blocked on the lock: nothing staged, nothing committed.
            assert_eq!(head(&store), before);
            assert!(git_ok(&store, &["diff", "--cached", "--quiet"]));
            assert!(!store.join(".git/index.lock").exists());
        });
        assert_eq!(
            report,
            SyncReport::Synced {
                pulled: false,
                pushed: true
            }
        );
        assert_ne!(head(&store), before);
        assert!(clean(&store));
    }

    #[test]
    fn the_rebase_waits_for_the_autocommit_lock() {
        let (_dir, store, peer) = remote_with_two_clones();
        // A local commit plus an incoming one forces a real rebase.
        std::fs::write(store.join("local.md"), "local\n").unwrap();
        ok(&store, &["add", "-A"]);
        ok(&store, &["commit", "--quiet", "-m", "local"]);
        peer_pushes(&peer, "incoming.md");
        let before = head(&store);
        let report = sync_while_locked(&store, || {
            assert_eq!(
                head(&store),
                before,
                "sync moved HEAD while the lock was held"
            );
            assert!(!store.join(".git/rebase-merge").exists());
            assert!(!store.join(".git/rebase-apply").exists());
            // A Hot Sheet write lands its file while sync waits; the rebase must not
            // fail on the now-dirty tree.
            std::fs::write(store.join("late.md"), "written while sync waited\n").unwrap();
        });
        assert_eq!(
            report,
            SyncReport::Synced {
                pulled: true,
                pushed: true
            }
        );
        assert!(store.join("incoming.md").is_file());
        assert!(clean(&store));
        ok(&peer, &["pull", "--quiet"]);
        assert!(peer.join("local.md").is_file());
        assert!(peer.join("late.md").is_file());
    }

    /// Adversarial interleaving: path-scoped autocommits race repeated sync cycles
    /// (pending commit, fetch, rebase, push) against a remote that keeps moving. Every
    /// autocommit must commit, the tree must end clean, and the remote must receive
    /// every write.
    #[test]
    fn concurrent_autocommits_and_sync_cycles_never_lose_or_fail_a_write() {
        let (_dir, store_root, peer) = remote_with_two_clones();
        let store =
            crate::store::FsStore::init(&store_root, &crate::store::StoreMetadata::new("HS"))
                .unwrap();
        assert!(store.autocommit("init store").unwrap());
        let writes = 12;
        let writer = {
            let root = store_root.clone();
            std::thread::spawn(move || {
                for n in 0..writes {
                    let path = root.join(format!("write-{n}.md"));
                    std::fs::write(&path, format!("write {n}\n")).unwrap();
                    // A sync cycle's pending commit may already have taken the file; the
                    // write must still succeed either way.
                    store
                        .autocommit_paths(&format!("write {n}"), &[path])
                        .unwrap();
                }
            })
        };
        let mut cycles = 0;
        let mut unexpected = None;
        while !writer.is_finished() || cycles < 3 {
            if cycles % 2 == 0 {
                peer_pushes(&peer, &format!("peer-{cycles}.md"));
            }
            let report = sync_once(&store_root);
            // HS2-KXH2ZV: a background autocommit push can update origin's
            // tracking ref during fetch. Offline is a retryable sync result.
            // Keep the repository alive until the writer has joined, even if
            // an unexpected result needs to fail the test.
            if !matches!(
                report,
                SyncReport::Synced { .. } | SyncReport::UpToDate | SyncReport::Offline
            ) {
                unexpected = Some((cycles, report));
                break;
            }
            cycles += 1;
        }
        writer.join().unwrap();
        assert!(
            unexpected.is_none(),
            "unexpected sync result: {unexpected:?}"
        );
        let mut settled = SyncReport::Offline;
        for _ in 0..20 {
            settled = sync_once(&store_root);
            if !matches!(settled, SyncReport::Offline) {
                break;
            }
        }
        assert!(
            matches!(settled, SyncReport::Synced { .. } | SyncReport::UpToDate),
            "sync did not settle after the writer finished: {settled:?}"
        );
        assert!(clean(&store_root));
        ok(&peer, &["pull", "--quiet"]);
        for n in 0..writes {
            assert!(
                peer.join(format!("write-{n}.md")).is_file(),
                "write {n} never reached the remote"
            );
        }
    }

    // ---- HS2-ADHFKZ: sync health transition matrix (synthetic bare remotes only) ----

    use crate::sync_health::{SyncState, health, read_record};

    #[cfg(unix)]
    fn small_limits() -> SyncLimits {
        SyncLimits {
            oversized_bytes: 1_024,
            ..SyncLimits::default()
        }
    }

    pub(crate) fn commit_file(root: &Path, file: &str, body: &str) {
        std::fs::write(root.join(file), body).unwrap();
        ok(root, &["add", "-A"]);
        ok(root, &["commit", "--quiet", "-m", file]);
    }

    pub(crate) fn reflog_len(root: &Path) -> usize {
        git_stdout(root, &["reflog", "show", "--format=%H", "HEAD"])
            .unwrap_or_default()
            .lines()
            .count()
    }

    #[cfg(unix)]
    fn install_rejecting_hook(remote: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let hook = remote.join("hooks").join("pre-receive");
        std::fs::write(
            &hook,
            "#!/bin/sh\necho 'error: GH001: Large files detected. You may want to try Git Large File Storage.' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn hs2_adhfkz_push_refusals_are_told_apart_from_transport_failures_and_races() {
        let github = "remote: error: GH001: Large files detected.\nremote: error: File \
                      attachments/a.bin is 113.46 MB; this exceeds GitHub's file size limit of \
                      100.00 MB\n ! [remote rejected] main -> main (pre-receive hook declined)\n\
                      error: failed to push some refs to 'https://github.com/o/r.git'";
        assert!(push_was_refused(github));
        assert!(push_was_refused(
            " ! [remote rejected] main -> main (protected branch hook declined)"
        ));
        assert!(!push_was_refused(
            " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs"
        ));
        assert!(!push_was_refused(
            " ! [rejected]        main -> main (non-fast-forward)"
        ));
        assert!(!push_was_refused(
            "fatal: Authentication failed for 'https://github.com/o/r.git/'"
        ));
        assert!(!push_was_refused(
            "fatal: unable to access 'https://github.com/o/r.git/': Could not resolve host"
        ));
        assert_eq!(
            transport_reason("push", "fatal: Authentication failed for 'x'"),
            "the remote refused authentication during push"
        );
        // HS2-R2BC3N: a lost race is its own outcome, never an outage or a refusal.
        let (_dir, store, _peer) = remote_with_two_clones();
        for raced in [
            " ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs",
            " ! [rejected]        main -> main (non-fast-forward)",
            " ! [rejected]        main -> main (stale info)",
            "remote: error: cannot lock ref 'refs/heads/main': is at a but expected b\n \
             ! [remote rejected] main -> main (failed to update ref)",
        ] {
            let (report, detail) = classify_push_failure(&store, raced, SyncLimits::default());
            assert_eq!(report, SyncReport::PushRaced, "{raced}");
            assert_eq!(detail.reason.as_deref(), Some(PUSH_RACE_REASON));
        }
        let (report, _) = classify_push_failure(
            &store,
            "fatal: unable to access 'x': Could not resolve host",
            SyncLimits::default(),
        );
        assert_eq!(report, SyncReport::Offline);
        let lines = rejection_lines(github);
        assert!(lines.contains("GH001"), "{lines}");
        assert!(!lines.contains("To "), "{lines}");
    }

    #[test]
    fn hs2_adhfkz_an_unreachable_remote_records_a_persistent_offline_state() {
        let dir = tempfile::tempdir().unwrap();
        ok(dir.path(), &["init", "--quiet"]);
        ok(
            dir.path(),
            &["remote", "add", "origin", "/no/such/repo.git"],
        );
        assert_eq!(sync_once(dir.path()), SyncReport::Offline);
        assert_eq!(sync_once(dir.path()), SyncReport::Offline);
        let health = health(dir.path());
        assert_eq!(health.state, SyncState::Offline);
        assert_eq!(health.consecutive_failures, 2);
        assert!(health.last_success_at.is_none());
        assert!(!health.syncing);
        assert!(
            health
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("could not be reached")),
            "{health:?}"
        );
        assert!(health.next_action.is_some());
    }

    /// Ahead → behind → diverged → up to date, each settling with nothing unpublished
    /// and a fresh last-success time; a no-op pass keeps the store up to date.
    #[test]
    fn hs2_adhfkz_ahead_behind_and_diverged_stores_settle_synced() {
        let (_dir, store, peer) = remote_with_two_clones();

        commit_file(&store, "ahead.md", "local\n");
        assert_eq!(health(&store).unpublished_commits, 1);
        assert_eq!(health(&store).state, SyncState::Pending);
        assert_eq!(
            sync_once(&store),
            SyncReport::Synced {
                pulled: false,
                pushed: true
            }
        );
        let after_ahead = health(&store);
        assert_eq!(after_ahead.state, SyncState::Synced);
        assert_eq!(after_ahead.unpublished_commits, 0);
        assert!(after_ahead.last_success_at.is_some());

        peer_pushes(&peer, "behind.md");
        assert_eq!(
            sync_once(&store),
            SyncReport::Synced {
                pulled: true,
                pushed: false
            }
        );

        commit_file(&store, "diverged-local.md", "local\n");
        peer_pushes(&peer, "diverged-peer.md");
        assert_eq!(
            sync_once(&store),
            SyncReport::Synced {
                pulled: true,
                pushed: true
            }
        );
        assert_eq!(sync_once(&store), SyncReport::UpToDate);
        let settled = health(&store);
        assert_eq!(settled.state, SyncState::UpToDate);
        assert_eq!(
            (settled.unpublished_commits, settled.incoming_commits),
            (0, 0)
        );
        assert_eq!(settled.consecutive_failures, 0);
        assert!(settled.next_action.is_none());
        assert!(clean(&store));
    }

    /// A refused push is `Rejected` (never `Offline`), names the oversized unpublished
    /// object, keeps every local commit, persists across repeated passes, and clears once
    /// the remote accepts the history again.
    #[cfg(unix)]
    #[test]
    fn hs2_adhfkz_a_rejected_push_keeps_local_work_and_names_the_oversized_object() {
        let (dir, store, _peer) = remote_with_two_clones();
        let remote = dir.path().join("remote.git");
        install_rejecting_hook(&remote);
        let payload = vec![7u8; 4_096];
        std::fs::create_dir_all(store.join("attachments")).unwrap();
        std::fs::write(store.join("attachments").join("big.bin"), &payload).unwrap();
        ok(&store, &["add", "-A"]);
        ok(&store, &["commit", "--quiet", "-m", "synthetic attachment"]);
        commit_file(&store, "small.md", "small\n");
        let local_head = head(&store);

        for pass in 1..=2 {
            assert_eq!(sync_once_with(&store, small_limits()), SyncReport::Rejected);
            assert_eq!(head(&store), local_head, "local commits must survive");
            let health = health(&store);
            assert_eq!(health.state, SyncState::Rejected);
            assert_eq!(health.consecutive_failures, pass);
            assert_eq!(health.unpublished_commits, 2);
            assert_eq!(health.oversized.len(), 1, "{health:?}");
            assert_eq!(health.oversized[0].path, "attachments/big.bin");
            assert_eq!(health.oversized[0].bytes, 4_096);
            let reason = health.reason.unwrap();
            assert!(reason.contains("GH001"), "{reason}");
            assert!(!reason.contains(remote.to_str().unwrap()), "{reason}");
            assert!(health.next_action.unwrap().contains("Git LFS"));
        }
        // The record survives a "restart": a fresh read sees the same durable state.
        let record = read_record(&store).unwrap();
        assert_eq!(record.outcome, Some(SyncState::Rejected));

        // Recovery: the remote accepts the history again.
        std::fs::remove_file(remote.join("hooks").join("pre-receive")).unwrap();
        assert_eq!(
            sync_once_with(&store, small_limits()),
            SyncReport::Synced {
                pulled: false,
                pushed: true
            }
        );
        let recovered = health(&store);
        assert_eq!(recovered.state, SyncState::Synced);
        assert_eq!(recovered.consecutive_failures, 0);
        assert!(recovered.oversized.is_empty());
        assert!(recovered.reason.is_none());
        assert_eq!(recovered.unpublished_commits, 0);
    }

    /// A rebase left stopped in the store is detected before any work: repeated passes
    /// neither commit into it nor start another replay. The explicit abort keeps a backup
    /// ref and local commits; the real conflict is then reported once per divergence.
    #[test]
    fn hs2_adhfkz_a_stalled_rebase_is_never_replayed_and_aborts_safely() {
        let (_dir, store, peer) = remote_with_two_clones();
        commit_file(&store, "shared.md", "local body\n");
        let local_head = head(&store);
        std::fs::write(peer.join("shared.md"), "peer body\n").unwrap();
        ok(&peer, &["add", "-A"]);
        ok(&peer, &["commit", "--quiet", "-m", "peer shared"]);
        ok(&peer, &["push", "--quiet"]);
        ok(&store, &["fetch", "--quiet"]);
        assert!(!git_ok(&store, &["rebase", "--quiet", "@{u}"]));
        assert!(crate::sync_health::integration_in_progress(&store).is_some());
        let stopped_at = head(&store);
        let reflog = reflog_len(&store);

        for _ in 0..3 {
            assert_eq!(sync_once(&store), SyncReport::RebaseInProgress);
        }
        assert_eq!(head(&store), stopped_at);
        assert_eq!(
            reflog_len(&store),
            reflog,
            "sync must not restart the replay"
        );
        let stalled = health(&store);
        assert_eq!(stalled.state, SyncState::RebaseInProgress);
        assert_eq!(stalled.consecutive_failures, 3);
        assert!(
            stalled
                .next_action
                .unwrap()
                .contains("--abort-stalled-rebase")
        );

        let aborted = abort_stalled_integration(&store).unwrap();
        assert_eq!(
            aborted.aborted,
            crate::sync_health::IntegrationInProgress::Rebase
        );
        assert_eq!(aborted.head, local_head.trim());
        assert_eq!(
            git_stdout(&store, &["rev-parse", &aborted.backup_ref])
                .unwrap()
                .trim(),
            stopped_at.trim()
        );
        assert!(crate::sync_health::integration_in_progress(&store).is_none());
        assert!(matches!(
            abort_stalled_integration(&store),
            Err(StalledIntegrationError::NothingInProgress)
        ));
        // Resolved live condition: health waits for the next cycle.
        assert_eq!(health(&store).state, SyncState::Pending);

        // The genuine conflict is tried once, then not replayed for the same heads.
        assert_eq!(sync_once(&store), SyncReport::Conflict);
        let after_first = reflog_len(&store);
        assert_eq!(sync_once(&store), SyncReport::Conflict);
        assert_eq!(sync_once(&store), SyncReport::Conflict);
        assert_eq!(
            reflog_len(&store),
            after_first,
            "the same conflict must not be replayed"
        );
        assert_eq!(head(&store), local_head);
        assert!(clean(&store));
        assert_eq!(health(&store).state, SyncState::Conflict);

        // The upstream moving is a new divergence, so it is tried again. The replay runs
        // outside the working tree (HS2-QR1K8R), so the reflog does not show it; the
        // recorded divergence does.
        let recorded = read_record(&store).unwrap().conflict_heads;
        peer_pushes(&peer, "more.md");
        assert_eq!(sync_once(&store), SyncReport::Conflict);
        assert_ne!(read_record(&store).unwrap().conflict_heads, recorded);
        assert_eq!(reflog_len(&store), after_first);
        assert_eq!(head(&store), local_head);

        // The user resolves by taking the remote body; sync settles.
        ok(&store, &["reset", "--quiet", "--hard", "@{u}"]);
        assert_eq!(sync_once(&store), SyncReport::UpToDate);
        let settled = health(&store);
        assert_eq!(settled.state, SyncState::UpToDate);
        assert_eq!(settled.consecutive_failures, 0);
    }

    #[test]
    fn hs2_adhfkz_an_abandoned_merge_is_detected_too() {
        let (_dir, store, peer) = remote_with_two_clones();
        commit_file(&store, "shared.md", "local body\n");
        std::fs::write(peer.join("shared.md"), "peer body\n").unwrap();
        ok(&peer, &["add", "-A"]);
        ok(&peer, &["commit", "--quiet", "-m", "peer shared"]);
        ok(&peer, &["push", "--quiet"]);
        ok(&store, &["fetch", "--quiet"]);
        assert!(!git_ok(&store, &["merge", "--quiet", "--no-edit", "@{u}"]));
        assert_eq!(sync_once(&store), SyncReport::RebaseInProgress);
        let aborted = abort_stalled_integration(&store).unwrap();
        assert_eq!(
            aborted.aborted,
            crate::sync_health::IntegrationInProgress::Merge
        );
        assert!(clean(&store));
    }

    #[test]
    fn hs2_adhfkz_oversized_scan_ignores_published_blobs() {
        let (_dir, store, peer) = remote_with_two_clones();
        // Published by the peer: never reported.
        std::fs::write(peer.join("published.bin"), vec![1u8; 4_096]).unwrap();
        ok(&peer, &["add", "-A"]);
        ok(&peer, &["commit", "--quiet", "-m", "published"]);
        ok(&peer, &["push", "--quiet"]);
        ok(&store, &["pull", "--quiet"]);
        assert!(oversized_unpublished_objects(&store, 1_024).is_empty());
        std::fs::write(store.join("a.bin"), vec![2u8; 2_048]).unwrap();
        std::fs::write(store.join("b.bin"), vec![3u8; 8_192]).unwrap();
        std::fs::write(store.join("tiny.bin"), vec![4u8; 16]).unwrap();
        ok(&store, &["add", "-A"]);
        ok(&store, &["commit", "--quiet", "-m", "local blobs"]);
        let found = oversized_unpublished_objects(&store, 1_024);
        let paths: Vec<_> = found.iter().map(|o| (o.path.as_str(), o.bytes)).collect();
        assert_eq!(paths, [("b.bin", 8_192), ("a.bin", 2_048)]);
    }
}
