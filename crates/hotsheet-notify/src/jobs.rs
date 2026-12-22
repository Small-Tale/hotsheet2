//! `job.finished` and `job.failed` notifications (HS2-FCBYC8, HS2-N60FGT,
//! `docs/32-notifier-plugins.md` §32.8), shared by the server's notification router and the
//! producers that run without one: one-shot `hotsheet-cli job` commands and the machine's
//! Job monitor.
//!
//! A Job store change names no before state, so each observer keeps the last status it saw
//! per Job and compares. The first look at a checkout records a baseline and sends nothing,
//! so startup and a newly added rule never replay old outcomes. Several observers can see
//! the same move (a server and a monitor, or a monitor and a `job finish`), so whoever sends
//! first claims the outcome with an exclusive marker file; every Job outcome is sent at most
//! once on this machine. A message carries the Job's title, outcome and duration only: never
//! feed content, steps or the producer's outcome text, which may hold local output.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotsheet_jobs::{
    Job, JobStore, PROJECT_COMMAND_KIND, ProducerFamily, Status, bound_checkout_storage_dir,
    prepare_checkout_storage_dir,
};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{KeyRegistry, OsKeychain};

use crate::{Dispatcher, EventKind, Message, NotificationConfig, Outcome, Registry, Severity};

/// Where claimed outcomes are recorded: `<home>/notification-job-outcomes/<checkout-component>/<job>.<status>`.
const CLAIMS: &str = "notification-job-outcomes";

/// The last status an observer saw for each Job, by `(checkout id, job id)`.
#[derive(Debug, Default)]
pub struct JobSnapshots {
    seeded: HashSet<String>,
    statuses: HashMap<(String, String), Status>,
    /// Every checkout with Jobs was observed once, so one not seen yet had none.
    complete: bool,
}

impl JobSnapshots {
    /// Compare `checkout`'s Jobs with the snapshot and update it. A checkout seen for the
    /// first time only records its baseline, unless [`Self::mark_complete`] says every
    /// checkout was already seen: then a new one had no Jobs before, and its first Job
    /// is compared from nothing. Jobs that left the store are forgotten.
    pub fn observe(&mut self, checkout: &str, jobs: Vec<Job>) -> Vec<(EventKind, Job)> {
        let baseline = self.seeded.insert(checkout.to_owned()) && !self.complete;
        let present: HashSet<String> = jobs.iter().map(|job| job.id.clone()).collect();
        self.statuses
            .retain(|(owner, id), _| owner != checkout || present.contains(id));
        let mut outcomes = Vec::new();
        for job in jobs {
            let previous = self
                .statuses
                .insert((checkout.to_owned(), job.id.clone()), job.status);
            if baseline {
                continue;
            }
            if let Some(kind) = outcome_event(previous, job.status)
                && !(kind == EventKind::JobFinished
                    && job.kind.family == ProducerFamily::Owned
                    && job.kind.name == PROJECT_COMMAND_KIND)
            {
                // HS2-YT619Z: configured program commands notify only on failure
                // (including loss); ordinary owned/reported/watch Jobs keep success.
                outcomes.push((kind, job));
            }
        }
        outcomes
    }

    /// Record that every checkout with Jobs has been observed.
    pub fn mark_complete(&mut self) {
        self.complete = true;
    }

    /// How many Jobs the snapshot tracks.
    pub fn len(&self) -> usize {
        self.statuses.len()
    }

    /// Whether the snapshot tracks no Job.
    pub fn is_empty(&self) -> bool {
        self.statuses.is_empty()
    }
}

/// The event a Job's move from `previous` to `current` raises: success is `job.finished`,
/// failure or loss is `job.failed`. A cancellation was asked for by a person, so it
/// raises nothing, and a Job already finished raises nothing again.
pub fn outcome_event(previous: Option<Status>, current: Status) -> Option<EventKind> {
    if previous.is_some_and(Status::is_finished) {
        return None;
    }
    match current {
        Status::Succeeded => Some(EventKind::JobFinished),
        Status::Failed | Status::Lost => Some(EventKind::JobFailed),
        Status::Queued | Status::Running | Status::Waiting | Status::Cancelled => None,
    }
}

/// `1h 5m`, `4m 12s`, `45s`: the run from its start (or creation) to its finish.
pub fn duration_text(job: &Job) -> Option<String> {
    let end = job.finished_ms?;
    let start = job.started_ms.unwrap_or(job.created_ms);
    let seconds = end.checked_sub(start)? / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    Some(if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    })
}

/// The message for one Job outcome in the project named `name`.
pub fn job_message(kind: EventKind, job: &Job, name: &str) -> Message {
    let title = job.title.trim();
    let title = if title.is_empty() { "A Job" } else { title };
    let outcome = match job.status {
        Status::Succeeded => "succeeded",
        Status::Lost => "stopped reporting",
        _ => "failed",
    };
    let mut message = Message::new(kind, format!("{title} {outcome}"));
    message.body = match duration_text(job) {
        Some(duration) => {
            format!("Job **{title}** {outcome} in Hot Sheet project **{name}** after {duration}.")
        }
        None => format!("Job **{title}** {outcome} in Hot Sheet project **{name}**."),
    };
    message.severity = if kind == EventKind::JobFinished {
        Severity::Success
    } else {
        Severity::Error
    };
    message.project = Some(job.checkout_id.clone());
    message.project_name = Some(name.to_owned());
    message.checkouts = vec![job.checkout_id.clone()];
    message.dedupe_key = Some(format!("job:{}:{}", job.id, job.status));
    message
}

/// The checkout's alias, else its root folder name, else the id.
pub fn project_name(registry: &CheckoutRegistry, checkout: &str) -> String {
    registry
        .describe(checkout)
        .ok()
        .map(|found| {
            let alias = found.alias.trim();
            if alias.is_empty() {
                Path::new(&found.root)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(checkout)
                    .to_owned()
            } else {
                alias.to_owned()
            }
        })
        .unwrap_or_else(|| checkout.to_owned())
}

/// Whether an enabled rule wants a Job outcome event.
pub fn wants_job_events(config: &NotificationConfig) -> bool {
    config.rules.iter().any(|rule| {
        rule.enabled
            && rule
                .events
                .iter()
                .any(|event| matches!(event, EventKind::JobFinished | EventKind::JobFailed))
    })
}

/// Claim the right to announce `job`'s current outcome. `Ok(true)` for the first caller on
/// this machine; `Ok(false)` when another observer already announced it or the checkout
/// identity cannot safely be bound to its storage directory.
pub fn claim_outcome(home: &Path, job: &Job) -> io::Result<bool> {
    let dir = match prepare_checkout_storage_dir(&home.join(CLAIMS), &job.checkout_id) {
        Ok(dir) => dir,
        Err(error) => {
            // HS2-V9JF3Z: never send an outcome under an ambiguous long-ID binding.
            // Ordinary claim-file I/O retains the existing best-effort caller policy.
            tracing::warn!(code = "job_outcome_checkout_binding", %error, "could not bind Job outcome checkout");
            return Ok(false);
        }
    };
    std::fs::create_dir_all(&dir)?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(format!("{}.{}", job.id, job.status)))
    {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

/// Drop the claims of Jobs that left `checkout`'s store, so claims never outgrow it.
pub fn forget_claims(home: &Path, checkout: &str, present: &HashSet<&str>) {
    let Ok(Some(dir)) = bound_checkout_storage_dir(&home.join(CLAIMS), checkout) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let job = name.to_str().and_then(|name| name.split('.').next());
        if job.is_some_and(|job| !present.contains(job)) {
            let _ = std::fs::remove_file(entry.path()); // best-effort cleanup
        }
    }
}

/// Whether a live server registered itself on this machine home. Its router announces Job
/// outcomes for every checkout, so producers without a server stay quiet while it runs.
pub fn server_running(home: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(home.join("instances")) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        std::fs::read_to_string(entry.path())
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|record| record.get("pid").and_then(serde_json::Value::as_u64))
            .and_then(|pid| u32::try_from(pid).ok())
            .is_some_and(hotsheet_process_journal::process_liveness::pid_alive)
    })
}

/// Job outcome delivery for a process that is not the server: a one-shot `hotsheet-cli job`
/// command ([`JobOutcomes::before`] then [`JobOutcomes::after`]) or the long-running Job
/// monitor ([`JobOutcomes::new`] then [`JobOutcomes::step`] each tick).
#[derive(Debug)]
pub struct JobOutcomes {
    home: PathBuf,
    snapshots: JobSnapshots,
}

impl JobOutcomes {
    /// An observer with no baseline yet: its first [`Self::step`] records one.
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            snapshots: JobSnapshots::default(),
        }
    }

    /// Record a baseline before a one-shot command, when a rule wants Job events and no
    /// live server would announce them. `None` otherwise.
    pub fn before(home: &Path) -> Option<Self> {
        let config = NotificationConfig::load(home).ok()?;
        if !wants_job_events(&config) || server_running(home) {
            return None;
        }
        let mut outcomes = Self::new(home);
        let _ = outcomes.observe_all();
        Some(outcomes)
    }

    /// Announce what changed since [`Self::before`]. A delivery problem is reported on
    /// stderr and never fails the command.
    pub fn after(mut self) {
        if let Err(error) = self.step_with(true) {
            tracing::warn!(error = %error, "Job notifications were not sent");
        }
    }

    /// One monitor step: compare every checkout's Jobs and announce new outcomes. While a
    /// server runs, or no rule wants Job events, the baseline is kept current silently.
    pub fn step(&mut self) {
        if let Err(error) = self.step_with(false) {
            tracing::warn!(error = %error, "Job notifications were not sent");
        }
    }

    /// `server_checked`: a one-shot command already found no live server in [`Self::before`].
    fn step_with(&mut self, server_checked: bool) -> Result<(), String> {
        let config = NotificationConfig::load(&self.home).map_err(|e| e.to_string())?;
        if !wants_job_events(&config) {
            // A rule added later starts from a fresh baseline instead of replaying.
            self.snapshots = JobSnapshots::default();
            return Ok(());
        }
        let quiet = !server_checked && server_running(&self.home);
        let outcomes = self.observe_all()?;
        if quiet || outcomes.is_empty() {
            return Ok(());
        }
        let registry = CheckoutRegistry::new(self.home.join("checkouts.json"));
        let dispatcher = Dispatcher::new(
            Arc::new(Registry::live(&self.home)),
            Arc::new(KeyRegistry::new(&self.home, OsKeychain)),
            Some(&self.home),
        );
        let mut failed = Vec::new();
        for (kind, job) in outcomes {
            if !claim_outcome(&self.home, &job).unwrap_or(true) {
                continue;
            }
            let message = job_message(kind, &job, &project_name(&registry, &job.checkout_id));
            for record in dispatcher.dispatch(&config, &message) {
                if record.outcome == Outcome::Failed {
                    failed.push(format!(
                        "{}: {}",
                        record.channel,
                        record.error.unwrap_or_default()
                    ));
                }
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(failed.join("; "))
        }
    }

    /// Compare every checkout's Jobs with the snapshot.
    fn observe_all(&mut self) -> Result<Vec<(EventKind, Job)>, String> {
        let store = JobStore::at(&self.home);
        let mut outcomes = Vec::new();
        for checkout in store.checkouts().map_err(|e| e.to_string())? {
            let Ok(listing) = store.list(&checkout) else {
                continue;
            };
            let present: HashSet<&str> = listing.jobs.iter().map(|job| job.id.as_str()).collect();
            forget_claims(&self.home, &checkout, &present);
            outcomes.extend(self.snapshots.observe(&checkout, listing.jobs));
        }
        self.snapshots.mark_complete();
        Ok(outcomes)
    }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
