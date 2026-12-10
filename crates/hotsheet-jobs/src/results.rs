//! Job result summaries for the spawning ticket (HS2-BDH12X, `docs/33-jobs.md` §33.17).
//!
//! A Job keeps little history, so the durable record of its result is one short note on
//! the ticket that spawned it. When a linked Job reaches its final state the store
//! captures a [`ResultSummary`] in a small pending queue under
//! `${HOTSHEET_HOME}/job-results/<checkout-id>/<job-id>.json`. The queue outlives the
//! Job's own directory, so dismissal, retention and the per-checkout cap never lose an
//! undelivered result. A summary holds identifiers, a fixed outcome, counts and timings
//! only: never the title, feed, step labels, outcome text, arguments or URLs.
//!
//! Delivery runs outside the Job mutation lock behind its own per-checkout delivery lock
//! (one deliverer at a time across processes). The callback must use the Job id as the
//! note id, so a repeat after a crash between the provider write and the acknowledgement
//! finds the existing note instead of adding a second one. A delivered Job writes an
//! acknowledgement into its own directory before its queue record is removed, so a later
//! retention pass never queues it again. A result that can never be delivered (its ticket
//! is gone, or its record is damaged) is settled the same way and dropped.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{JobStore, read_bounded, write_atomic};
use crate::error::JobError;
use crate::lock::{DirLock, open_lock_file};
use crate::model::{self, Job, ProducerFamily, Status, TicketLink};
use crate::steps::{Step, StepStatus};

/// The pending record version. A record of any other version is left for its writer.
pub const RESULT_RECORD_VERSION: u32 = 1;
/// Undelivered results kept per checkout. At the cap a new result is not queued, so a
/// source that stays unreachable can never block Job retention or creation.
pub const MAX_PENDING_RESULTS: usize = 256;
const MAX_RESULT_BYTES: u64 = 4096;
/// More steps than any valid tree holds: a larger count marks a damaged record.
const MAX_COUNTED_STEPS: u64 = 4096;
const ACK_FILE: &str = "result-delivered";
const DELIVERY_LOCK: &str = ".delivery-lock";

/// Step counts by status across the whole tree.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StepCounts {
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub skipped: u64,
    /// Steps still pending or active when the Job ended. Since HS2-SHB5Q0 the store closes open
    /// steps as a Job ends, so only records captured before that count here.
    pub unfinished: u64,
}

impl StepCounts {
    pub fn of(steps: &[Step]) -> Self {
        let mut counts = Self::default();
        counts.add(steps);
        counts
    }

    fn add(&mut self, steps: &[Step]) {
        for step in steps {
            self.total += 1;
            *match step.status {
                StepStatus::Succeeded => &mut self.succeeded,
                StepStatus::Failed => &mut self.failed,
                StepStatus::Cancelled => &mut self.cancelled,
                StepStatus::Skipped => &mut self.skipped,
                StepStatus::Pending | StepStatus::Active => &mut self.unfinished,
            } += 1;
            self.add(&step.children);
        }
    }

    fn consistent(&self) -> bool {
        self.total <= MAX_COUNTED_STEPS
            && [
                self.succeeded,
                self.failed,
                self.cancelled,
                self.skipped,
                self.unfinished,
            ]
            .into_iter()
            .try_fold(0u64, u64::checked_add)
                == Some(self.total)
    }
}

/// The content-free result of one finished Job that names a ticket.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResultSummary {
    pub version: u32,
    pub checkout_id: String,
    /// ULID. Also the id of the note it becomes, which makes delivery idempotent.
    pub job_id: String,
    pub ticket: TicketLink,
    pub family: ProducerFamily,
    /// The producer kind, a validated token such as `github-actions`.
    pub kind: String,
    pub status: Status,
    pub finished_ms: u64,
    /// Absent when the Job ended before a producer started it.
    pub duration_ms: Option<u64>,
    pub steps: StepCounts,
    /// The numeric CI run id a watch reported, when it is one.
    pub ci_run_id: Option<u64>,
    /// The finished Job this one retried.
    pub retry_of: Option<String>,
}

impl ResultSummary {
    /// The summary of `job`, or `None` when it has none: it is unfinished, names no
    /// ticket, or is a lost watch that a monitor may still reattach (`discarding` says
    /// the Job is about to be removed, so a lost watch's loss is final).
    pub fn of(job: &Job, discarding: bool) -> Option<Self> {
        if !job.status.is_finished() {
            return None;
        }
        if job.status == Status::Lost && job.kind.family == ProducerFamily::Watch && !discarding {
            return None;
        }
        let ticket = job.ticket.clone()?;
        let finished_ms = job.finished_ms.unwrap_or(job.updated_ms);
        Some(Self {
            version: RESULT_RECORD_VERSION,
            checkout_id: job.checkout_id.clone(),
            job_id: job.id.clone(),
            ticket,
            family: job.kind.family,
            kind: job.kind.name.clone(),
            status: job.status,
            finished_ms,
            duration_ms: job
                .started_ms
                .map(|started| finished_ms.saturating_sub(started)),
            steps: StepCounts::of(&job.steps),
            ci_run_id: (job.kind.family == ProducerFamily::Watch)
                .then(|| job.outcome.as_ref()?.refs.get("run_id")?.parse().ok())
                .flatten(),
            retry_of: job.retry_of.clone(),
        })
    }

    fn validate(&self, checkout: &str, id: &str) -> Result<(), JobError> {
        model::checkout_token(&self.checkout_id)?;
        model::job_id(&self.job_id)?;
        model::validate_ticket(Some(&self.ticket))?;
        model::token("kind.name", &self.kind)?;
        if let Some(previous) = &self.retry_of {
            model::job_id(previous)?;
        }
        if self.checkout_id != checkout
            || self.job_id != id
            || !self.status.is_finished()
            || !self.steps.consistent()
        {
            return Err(JobError::Corrupt);
        }
        Ok(())
    }

    /// The note's one-line headline.
    pub fn headline(&self) -> String {
        match self.duration_ms {
            Some(ms) => format!("Job {} after {}", self.status, duration_text(ms)),
            None => format!("Job {}", self.status),
        }
    }

    /// The note body: identifiers, the outcome, counts and timings only.
    pub fn note(&self) -> String {
        let mut lines = vec![
            format!("## Job result: {}", self.status),
            String::new(),
            format!("- Job: `{}` ({} {})", self.job_id, self.kind, self.family),
            format!(
                "- Duration: {}",
                self.duration_ms
                    .map_or_else(|| "not started".to_owned(), duration_text)
            ),
        ];
        if self.steps.total > 0 {
            let mut parts = vec![format!("{} total", self.steps.total)];
            for (count, label) in [
                (self.steps.succeeded, "succeeded"),
                (self.steps.failed, "failed"),
                (self.steps.cancelled, "cancelled"),
                (self.steps.skipped, "skipped"),
                (self.steps.unfinished, "unfinished"),
            ] {
                if count > 0 {
                    parts.push(format!("{count} {label}"));
                }
            }
            lines.push(format!("- Steps: {}", parts.join(", ")));
        }
        if let Some(run) = self.ci_run_id {
            lines.push(format!("- CI run: {run}"));
        }
        if let Some(previous) = &self.retry_of {
            lines.push(format!("- Retry of Job `{previous}`"));
        }
        lines.join("\n")
    }
}

/// `1h 2m 3s`, `4m 5s` or `6s`; under a second reads `0s`.
pub fn duration_text(ms: u64) -> String {
    let seconds = ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

/// Why one result was not delivered. Fixed codes only: provider responses, paths and
/// ticket content never enter a delivery report.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultFailure {
    /// The source could not be reached or written. Retried later.
    Unavailable,
    /// The checkout or its link to the ticket's source is gone. Retried later, so a
    /// relinked source still receives it.
    Unlinked,
    /// The ticket's source is disabled. Retried later.
    Disabled,
    /// The ticket's source cannot take a result note yet. Retried later.
    Unsupported,
    /// The ticket no longer exists in its source. Dropped.
    TicketMissing,
    /// The pending record is damaged. Dropped.
    Corrupt,
}

impl ResultFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Unlinked => "unlinked",
            Self::Disabled => "disabled",
            Self::Unsupported => "unsupported",
            Self::TicketMissing => "ticket_missing",
            Self::Corrupt => "corrupt",
        }
    }

    /// A permanent failure drops the record; every other one keeps it pending.
    pub fn is_permanent(self) -> bool {
        matches!(self, Self::TicketMissing | Self::Corrupt)
    }
}

/// One result that was not delivered in a pass.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ResultSkip {
    pub job_id: String,
    pub code: ResultFailure,
}

/// What one delivery pass over a checkout did.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct ResultDelivery {
    /// Job ids whose note was written or found.
    pub delivered: Vec<String>,
    /// Results kept for a later pass.
    pub pending: Vec<ResultSkip>,
    /// Results removed because they can never be delivered.
    pub dropped: Vec<ResultSkip>,
    /// Another process was delivering this checkout's results; nothing was attempted.
    pub busy: bool,
}

impl JobStore {
    fn results_root(&self) -> Result<PathBuf, JobError> {
        Ok(self
            .root
            .parent()
            .ok_or(JobError::Corrupt)?
            .join("job-results"))
    }

    fn result_dir(&self, checkout_id: &str) -> Result<PathBuf, JobError> {
        model::checkout_token(checkout_id)?;
        Ok(self.results_root()?.join(checkout_id))
    }

    fn result_acknowledged(&self, job: &Job) -> Result<bool, JobError> {
        let path = self
            .root
            .join(&job.checkout_id)
            .join(&job.id)
            .join(ACK_FILE);
        match fs::metadata(path) {
            Ok(meta) => Ok(meta.is_file()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Queue `job`'s result once. The caller holds the checkout lock and has made the
    /// snapshot durable. Returns `false` only when the queue is at its cap and the result
    /// was therefore not kept.
    pub(super) fn capture_result(&self, job: &Job, discarding: bool) -> Result<bool, JobError> {
        let Some(summary) = ResultSummary::of(job, discarding) else {
            return Ok(true);
        };
        if self.result_acknowledged(job)? {
            return Ok(true);
        }
        let dir = self.result_dir(&job.checkout_id)?;
        let name = format!("{}.json", job.id);
        if dir.join(&name).is_file() {
            return Ok(true);
        }
        create_private_dir(&dir)?;
        if pending_ids(&dir)?.len() >= MAX_PENDING_RESULTS {
            return Ok(false);
        }
        let bytes = serde_json::to_vec(&summary).map_err(io::Error::from)?;
        if bytes.len() as u64 > MAX_RESULT_BYTES {
            return Err(JobError::Invalid("result_summary"));
        }
        write_atomic(&dir, &name, &bytes, true)?;
        Ok(true)
    }

    /// Queue the result of every finished Job of a checkout that has none yet, for a
    /// result whose capture a crash interrupted or that predates this version.
    pub fn prepare_results(&self, checkout_id: &str) -> Result<(), JobError> {
        model::checkout_token(checkout_id)?;
        if !self.root.join(checkout_id).is_dir() {
            return Ok(());
        }
        let _lock = self.lock(checkout_id)?;
        for id in self.job_ids(checkout_id)? {
            match self.load(checkout_id, &id) {
                Ok(job) => {
                    self.capture_result(&job, false)?;
                }
                Err(JobError::NotFound | JobError::Corrupt | JobError::UnsupportedVersion(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Checkouts with a pending result queue, including ones whose Jobs are all gone.
    pub fn result_checkouts(&self) -> Result<Vec<String>, JobError> {
        let entries = match fs::read_dir(self.results_root()?) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut checkouts = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type()?.is_dir() && model::checkout_token(&name).is_ok() {
                checkouts.push(name);
            }
        }
        checkouts.sort();
        Ok(checkouts)
    }

    /// The Job ids with a pending result, in id order. Reads only a directory listing.
    pub fn pending_results(&self, checkout_id: &str) -> Result<Vec<String>, JobError> {
        let dir = self.result_dir(checkout_id)?;
        match pending_ids(&dir) {
            Err(JobError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            other => other,
        }
    }

    /// Deliver a checkout's pending results through `deliver`, in Job id order. The
    /// callback writes one note whose id is the summary's Job id and must find an
    /// existing note with that id instead of adding another.
    pub fn deliver_results(
        &self,
        checkout_id: &str,
        mut deliver: impl FnMut(&ResultSummary) -> Result<(), ResultFailure>,
    ) -> Result<ResultDelivery, JobError> {
        let dir = self.result_dir(checkout_id)?;
        if !dir.is_dir() {
            return Ok(ResultDelivery::default());
        }
        let Some(_delivery) = DirLock::try_acquire(open_lock_file(&dir.join(DELIVERY_LOCK))?)?
        else {
            return Ok(ResultDelivery {
                busy: true,
                ..ResultDelivery::default()
            });
        };
        let mut report = ResultDelivery::default();
        for id in pending_ids(&dir)? {
            let path = dir.join(format!("{id}.json"));
            let summary = match read_summary(&path, checkout_id, &id) {
                Ok(summary) => summary,
                // Written by a newer Hot Sheet: leave it for that version.
                Err(JobError::UnsupportedVersion(_)) => continue,
                Err(JobError::Io(error)) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(JobError::Corrupt) => {
                    self.acknowledge(checkout_id, &id)?;
                    remove_if_present(&path)?;
                    report.dropped.push(ResultSkip {
                        job_id: id,
                        code: ResultFailure::Corrupt,
                    });
                    continue;
                }
                Err(error) => return Err(error),
            };
            // An acknowledgement interrupted before its record was removed.
            let acknowledged = match self.load(checkout_id, &id) {
                Ok(job) => self.result_acknowledged(&job)?,
                Err(JobError::NotFound | JobError::Corrupt | JobError::UnsupportedVersion(_)) => {
                    false
                }
                Err(error) => return Err(error),
            };
            if !acknowledged && let Err(code) = deliver(&summary) {
                if code.is_permanent() {
                    // Settled: a restart's preparation must not queue it again.
                    self.acknowledge(checkout_id, &id)?;
                    remove_if_present(&path)?;
                    report.dropped.push(ResultSkip { job_id: id, code });
                } else {
                    report.pending.push(ResultSkip { job_id: id, code });
                }
                continue;
            }
            self.acknowledge(checkout_id, &id)?;
            remove_if_present(&path)?;
            report.delivered.push(id);
        }
        Ok(report)
    }

    fn acknowledge(&self, checkout_id: &str, job_id: &str) -> Result<(), JobError> {
        let job_dir = self.root.join(checkout_id).join(job_id);
        if !job_dir.is_dir() {
            return Ok(());
        }
        let _lock = self.lock(checkout_id)?;
        if job_dir.is_dir() {
            write_atomic(&job_dir, ACK_FILE, b"1\n", true)?;
        }
        Ok(())
    }
}

fn read_summary(path: &Path, checkout_id: &str, id: &str) -> Result<ResultSummary, JobError> {
    let Some(bytes) = read_bounded(path, MAX_RESULT_BYTES)? else {
        return Err(JobError::Corrupt);
    };
    #[derive(Deserialize)]
    struct Versioned {
        version: u64,
    }
    let versioned: Versioned = serde_json::from_slice(&bytes).map_err(|_| JobError::Corrupt)?;
    if versioned.version != u64::from(RESULT_RECORD_VERSION) {
        return Err(JobError::UnsupportedVersion(versioned.version));
    }
    let summary: ResultSummary = serde_json::from_slice(&bytes).map_err(|_| JobError::Corrupt)?;
    summary.validate(checkout_id, id)?;
    Ok(summary)
}

fn remove_if_present(path: &Path) -> Result<(), JobError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn create_private_dir(dir: &Path) -> Result<(), JobError> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [dir, dir.parent().ok_or(JobError::Corrupt)?] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn pending_ids(dir: &Path) -> Result<Vec<String>, JobError> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".json")
            && model::job_id(id).is_ok()
            && entry.file_type()?.is_file()
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    Ok(ids)
}
