//! The CI gate of a commit as other crates use it (HS2-3R9V0R): start or find the watch
//! Job, read its state as one enum, and wait for it to change. A caller never polls: the
//! monitor observes the provider, and [`wait_for_gate_change`] blocks on the Job store's
//! file changes.
//!
//! The watch only makes progress while the machine's monitor runs. A caller that creates
//! a watch makes sure of that with [`crate::ensure_monitor_running`].

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::error::JobError;
use crate::github::{CiProvider, CiTarget, RunFloor};
use crate::model::{Capabilities, Job, JobKind, ProducerFamily, Status, TicketLink};
use crate::signal::KeptWaiter;
use crate::store::{JobStore, NewJob};

/// The run a verdict rests on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CiRun {
    pub id: u64,
    pub attempt: u32,
    /// The commit the run built. It is the watched commit or a descendant of it.
    pub head_sha: String,
    pub url: Option<String>,
    /// HS2-3YC577: what a green run built, when it built exactly one artifact with a
    /// digest. Always `None` for a red run.
    pub artifact: Option<CiArtifact>,
}

/// One artifact a CI run uploaded, by name and content digest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CiArtifact {
    pub name: String,
    /// Lowercase hex SHA-256 of the artifact as the provider stores it.
    pub digest: String,
}

/// The CI gate of one commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GateState {
    /// Watched, no verdict yet: no covering run, or the newest one is queued or running.
    Pending,
    /// A successful push run on the shipping branch covers the commit.
    Green { run: CiRun },
    /// The newest covering run finished unsuccessfully.
    Red { run: CiRun },
    /// The branch moved to a line that does not contain the commit; no run can cover it.
    Superseded,
    /// The newest covering run was cancelled, or watching was stopped.
    Cancelled,
    /// Not watched, the watch record is gone, or its observer was lost.
    Unknown,
}

impl GateState {
    /// A verdict that will not change for this watch Job.
    pub fn is_final(&self) -> bool {
        !matches!(self, GateState::Pending | GateState::Unknown)
    }
}

/// A gate state with the Job it was read from and the store revision it was read at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GateReading {
    pub state: GateState,
    pub job_id: Option<String>,
    /// HS2-507DGZ: the Job finished without a verdict (the provider ended the watch, for
    /// example a 404 for a repository the credentials cannot read). Nothing watches it
    /// any more; a lost Job is not ended, because the monitor reattaches it.
    pub ended: bool,
    /// Pass to [`JobStore::wait_for_change`] to wait for the next change of any kind.
    pub revision: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CiWatchOptions {
    /// The qualified ticket waiting on this gate, usually one in `final_testing`.
    pub ticket: Option<TicketLink>,
    /// Declare the `cancel` capability. Only the commit's own run is ever cancelled.
    pub can_cancel: bool,
}

/// The outcome record of a finished CI watch, for the ticket result summary
/// (HS2-BDH12X), the notifier (HS2-FCBYC8) and orchestration. Identifiers only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CiOutcome {
    pub job_id: String,
    pub target: CiTarget,
    pub gate: GateState,
    pub ticket: Option<TicketLink>,
    pub summary: Option<String>,
    pub finished_ms: u64,
}

fn watches(job: &Job, target: &CiTarget) -> bool {
    job.kind.name == target.provider.kind()
        && job
            .external
            .as_ref()
            .and_then(CiTarget::parse)
            .is_some_and(|(found, _)| &found == target)
}

fn new_job(
    checkout_id: &str,
    target: &CiTarget,
    options: &CiWatchOptions,
    floor: Option<RunFloor>,
    retry_of: Option<String>,
) -> NewJob {
    NewJob {
        checkout_id: checkout_id.to_owned(),
        kind: JobKind {
            family: ProducerFamily::Watch,
            name: target.provider.kind().to_owned(),
        },
        job_key: target.job_key(),
        title: format!(
            "{} on {} for {}",
            target.workflow,
            target.branch,
            target.short_sha()
        ),
        capabilities: Capabilities {
            cancel: options.can_cancel,
            retry: true,
            open_url: true,
        },
        ticket: options.ticket.clone(),
        external: Some(target.external(floor)),
        retry_of,
        url: None,
    }
}

/// The newest watch Job for the target, if one is still retained.
pub fn find_ci_watch(
    store: &JobStore,
    checkout_id: &str,
    target: &CiTarget,
) -> Result<Option<Job>, JobError> {
    Ok(store
        .list(checkout_id)?
        .jobs
        .into_iter()
        .rfind(|job| watches(job, target)))
}

/// Start or find the watch Job for the target. Idempotent, also across processes: any
/// retained Job for the target is returned, whatever its state, so a caller that repeats
/// the call never piles up Jobs. Use [`rewatch_ci`] to watch again after a verdict.
pub fn ensure_ci_watch(
    store: &JobStore,
    checkout_id: &str,
    target: &CiTarget,
    options: &CiWatchOptions,
) -> Result<Job, JobError> {
    let new = new_job(checkout_id, target, options, None, None);
    store
        .find_or_create(new, |job| watches(job, target))
        .map(|(job, _)| job)
}

/// Watch again after a red or cancelled verdict, for example once a fix was pushed
/// or the run was re-run. The new Job is linked to the old one and ignores the run that
/// was already judged. A target that is still being watched, or is green, is returned
/// unchanged, so this is idempotent too.
pub fn rewatch_ci(
    store: &JobStore,
    checkout_id: &str,
    target: &CiTarget,
    options: &CiWatchOptions,
) -> Result<Job, JobError> {
    let previous = find_ci_watch(store, checkout_id, target)?;
    // A lost watch is reattached by the monitor, so it counts as still being watched.
    let keep = |job: &Job| !matches!(job.status, Status::Failed | Status::Cancelled);
    let floor = previous.as_ref().and_then(|job| {
        let earlier = job
            .external
            .as_ref()
            .and_then(CiTarget::parse)
            .and_then(|(_, floor)| floor);
        earlier.max(run_of(job))
    });
    let retry_of = previous
        .as_ref()
        .filter(|job| !keep(job))
        .map(|job| job.id.clone());
    let new = new_job(checkout_id, target, options, floor, retry_of);
    store
        .find_or_create(new, |job| watches(job, target) && keep(job))
        .map(|(job, _)| job)
}

/// Retry one specific failed/cancelled verdict (HS2-TF6AZT). The checkout-locked
/// search also accepts newer verdicts, so a concurrent finish cannot cause an old
/// request to replay a newer failure or lose its run floor.
pub fn retry_ci_watch(store: &JobStore, checkout_id: &str, id: &str) -> Result<Job, JobError> {
    let old = store.get(checkout_id, id)?;
    if !old.capabilities.retry || old.kind.family != ProducerFamily::Watch {
        return Err(JobError::Unsupported("CI retry"));
    }
    if !matches!(old.status, Status::Failed | Status::Cancelled) {
        return Err(JobError::Unsupported(
            "retry without a failed or cancelled CI verdict",
        ));
    }
    let (target, earlier) = old
        .external
        .as_ref()
        .and_then(CiTarget::parse)
        .ok_or(JobError::Invalid("external"))?;
    if old.kind.name != target.provider.kind() {
        return Err(JobError::ExternalMismatch);
    }
    let options = CiWatchOptions {
        ticket: old.ticket.clone(),
        can_cancel: old.capabilities.cancel,
    };
    let floor = earlier.max(run_of(&old));
    let ancestors = retry_ancestors(store, &old)?;
    let new = new_job(checkout_id, &target, &options, floor, Some(old.id.clone()));
    let (job, created) = store.find_or_create(new, |job| {
        watches(job, &target)
            && !ancestors.contains(&job.id)
            && (!matches!(job.status, Status::Failed | Status::Cancelled)
                || job.created_ms >= old.created_ms
                || job.retry_of.as_deref() == Some(old.id.as_str())
                || job
                    .external
                    .as_ref()
                    .and_then(CiTarget::parse)
                    .and_then(|(_, earlier)| earlier)
                    .max(run_of(job))
                    > floor)
    })?;
    if !created && matches!(job.status, Status::Failed | Status::Cancelled) {
        return Err(JobError::Unsupported(
            "newer or same-time CI verdict exists; retry that Job",
        ));
    }
    Ok(job)
}

/// Terminal ancestry is immutable. Missing pruned ancestors stop the walk; a
/// malformed cycle refuses instead of guessing an execution order (HS2-TF6AZT).
fn retry_ancestors(store: &JobStore, job: &Job) -> Result<BTreeSet<String>, JobError> {
    let mut seen = BTreeSet::from([job.id.clone()]);
    let mut parent = job.retry_of.clone();
    while let Some(id) = parent {
        if !seen.insert(id.clone()) {
            return Err(JobError::Invalid("retry_of"));
        }
        match store.get(&job.checkout_id, &id) {
            Ok(previous) => parent = previous.retry_of,
            Err(JobError::NotFound) => break,
            Err(error) => return Err(error),
        }
    }
    Ok(seen)
}

fn run_of(job: &Job) -> Option<RunFloor> {
    let refs = &job.outcome.as_ref()?.refs;
    Some(RunFloor {
        run_id: refs.get("run_id")?.parse().ok()?,
        attempt: refs.get("run_attempt")?.parse().ok()?,
    })
}

/// The gate state one watch Job stands for.
pub fn gate_of(job: &Job) -> GateState {
    let refs = job.outcome.as_ref().map(|outcome| &outcome.refs);
    let run = || {
        let refs = refs?;
        Some(CiRun {
            id: refs.get("run_id")?.parse().ok()?,
            attempt: refs.get("run_attempt")?.parse().ok()?,
            head_sha: refs.get("run_head_sha")?.clone(),
            url: refs.get("run_url").cloned(),
            artifact: refs
                .get("artifact_name")
                .zip(refs.get("artifact_digest"))
                .map(|(name, digest)| CiArtifact {
                    name: name.clone(),
                    digest: digest.clone(),
                }),
        })
    };
    let gate = refs.and_then(|refs| refs.get("gate")).map(String::as_str);
    match (job.status, gate) {
        (Status::Queued | Status::Running | Status::Waiting, _) => GateState::Pending,
        (Status::Succeeded, Some("green")) => {
            run().map_or(GateState::Unknown, |run| GateState::Green { run })
        }
        (Status::Failed, Some("red")) => {
            run().map_or(GateState::Unknown, |run| GateState::Red { run })
        }
        (Status::Failed, Some("superseded")) => GateState::Superseded,
        (Status::Cancelled, _) => GateState::Cancelled,
        // Lost, or failed for a reason that says nothing about the commit.
        _ => GateState::Unknown,
    }
}

/// Read the gate of the target from the newest watch Job. Never contacts the provider.
pub fn gate_state(
    store: &JobStore,
    checkout_id: &str,
    target: &CiTarget,
) -> Result<GateReading, JobError> {
    // Read the revision first: a change after it is then seen by the next wait.
    let revision = store.revision(checkout_id)?;
    let job = find_ci_watch(store, checkout_id, target)?;
    let state = job.as_ref().map_or(GateState::Unknown, gate_of);
    let ended = job.as_ref().is_some_and(|job| {
        state == GateState::Unknown && job.status.is_finished() && job.status != Status::Lost
    });
    Ok(GateReading {
        state,
        job_id: job.map(|job| job.id),
        ended,
        revision,
    })
}

/// Block until the gate differs from `last` or `timeout` passes, and return the reading
/// at that moment (equal to `last` on a timeout). Wakes on the store's file changes.
pub fn wait_for_gate_change(
    store: &JobStore,
    checkout_id: &str,
    target: &CiTarget,
    last: &GateState,
    timeout: Duration,
) -> Result<GateReading, JobError> {
    let deadline = Instant::now() + timeout;
    // One waiter for the whole wait, not one per store change (HS2-N1QDZW).
    let kept = KeptWaiter::default();
    loop {
        let reading = gate_state(store, checkout_id, target)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if &reading.state != last || remaining.is_zero() {
            return Ok(reading);
        }
        store.wait_for_change_keeping(&kept, checkout_id, reading.revision, remaining)?;
    }
}

/// The outcome record of a finished CI watch Job; `None` for any other Job or one that
/// has not finished.
pub fn ci_outcome(job: &Job) -> Option<CiOutcome> {
    if CiProvider::from_kind(&job.kind.name).is_none() || !job.status.is_finished() {
        return None;
    }
    let (target, _) = job.external.as_ref().and_then(CiTarget::parse)?;
    Some(CiOutcome {
        job_id: job.id.clone(),
        target,
        gate: gate_of(job),
        ticket: job.ticket.clone(),
        summary: job
            .outcome
            .as_ref()
            .and_then(|outcome| outcome.summary.clone()),
        finished_ms: job.finished_ms?,
    })
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use crate::{Acquire, ActiveStatus, FinalStatus, Outcome};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct DescendingIds(AtomicU64);

    impl crate::IdSource for DescendingIds {
        fn next_id(&self, now_ms: u64) -> String {
            ulid::Ulid::from_parts(now_ms, u128::from(self.0.fetch_sub(1, Ordering::SeqCst)))
                .to_string()
        }
    }

    fn fail(store: &JobStore, job: &Job, run: &str) -> Job {
        let (_, token) = store
            .acquire(
                &job.checkout_id,
                &job.id,
                Acquire {
                    owner: "synthetic-monitor".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: job.external.clone(),
                },
            )
            .unwrap();
        store
            .finish(
                &job.checkout_id,
                &job.id,
                &token,
                FinalStatus::Failed,
                Outcome {
                    summary: None,
                    refs: [
                        ("run_id".into(), run.into()),
                        ("run_attempt".into(), "1".into()),
                    ]
                    .into(),
                },
            )
            .unwrap()
    }

    #[test]
    fn hs2_tf6azt_specific_ci_retry_never_replays_a_newer_verdict() {
        let home = tempfile::tempdir().unwrap();
        // ULID randomness is not a creation-order tie breaker (HS2-TF6AZT).
        let store = JobStore::with(
            home.path(),
            Arc::new(crate::ManualClock::at(1_000)),
            Arc::new(DescendingIds(AtomicU64::new(100))),
            crate::StoreConfig::default(),
        );
        let target = CiTarget::new("acme/widgets", &"1".repeat(40), "CI", "main").unwrap();
        let old = ensure_ci_watch(
            &store,
            "synthetic-checkout",
            &target,
            &CiWatchOptions::default(),
        )
        .unwrap();
        let old = fail(&store, &old, "9");
        let next = retry_ci_watch(&store, &old.checkout_id, &old.id).unwrap();
        assert_eq!(
            retry_ci_watch(&store, &old.checkout_id, &old.id)
                .unwrap()
                .id,
            next.id
        );
        let next = fail(&store, &next, "10");
        assert!(retry_ci_watch(&store, &old.checkout_id, &old.id).is_err());
        assert_eq!(store.list(&old.checkout_id).unwrap().jobs.len(), 2);
        let last = retry_ci_watch(&store, &next.checkout_id, &next.id).unwrap();
        assert_eq!(last.retry_of.as_deref(), Some(next.id.as_str()));
        assert_eq!(
            CiTarget::parse(last.external.as_ref().unwrap())
                .unwrap()
                .1
                .unwrap()
                .run_id,
            10
        );
        assert_eq!(store.get(&old.checkout_id, &old.id).unwrap(), old);
        let last = fail(&store, &last, "11");
        let newest = retry_ci_watch(&store, &last.checkout_id, &last.id).unwrap();
        assert_eq!(newest.retry_of.as_deref(), Some(last.id.as_str()));

        let mut malformed = old.clone();
        malformed.retry_of = Some(old.id.clone());
        assert!(retry_ancestors(&store, &malformed).is_err());
        let missing = ulid::Ulid::from_parts(1_000, 1).to_string();
        malformed.retry_of = Some(missing.clone());
        assert!(
            retry_ancestors(&store, &malformed)
                .unwrap()
                .contains(&missing)
        );
    }
}
