//! `job.finished` and `job.failed` notifications (HS2-FCBYC8, `docs/32-notifier-plugins.md`
//! §32.8). The Job watcher publishes `jobs_changed` with only a checkout id, so the router
//! compares each Job's status with the last one it saw for that checkout. The first look at
//! a checkout records a baseline and sends nothing, like ticket transitions. A message
//! carries the Job's title, outcome and duration only: never feed content, steps or the
//! producer's outcome text, which may hold local output.

use std::collections::{HashMap, HashSet};

use hotsheet_jobs::{Job, JobStore, Status};
use hotsheet_notify::{EventKind, Message, Severity};
use hotsheet_sync::LockExt;

use crate::AppState;

/// The last status the router saw for each Job, by `(checkout id, job id)`.
#[derive(Default)]
pub(crate) struct JobSnapshots {
    seeded: HashSet<String>,
    statuses: HashMap<(String, String), Status>,
}

/// The event a Job's move from `previous` to `current` raises: success is `job.finished`,
/// failure or loss is `job.failed`. A cancellation was asked for by a person, so it
/// raises nothing, and a Job already finished raises nothing again.
pub(crate) fn outcome_event(previous: Option<Status>, current: Status) -> Option<EventKind> {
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
pub(crate) fn duration_text(job: &Job) -> Option<String> {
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
pub(crate) fn job_message(kind: EventKind, job: &Job, name: &str) -> Message {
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

/// Record a baseline for every checkout with Jobs, so the first change after startup can
/// already be compared.
pub(crate) fn seed_all(state: &AppState) {
    let store = JobStore::at(state.machine_home());
    for checkout in store.checkouts().unwrap_or_default() {
        observe(state, &store, &checkout);
    }
}

/// The outcome messages for one changed checkout.
pub(crate) fn messages(state: &AppState, checkout: &str) -> Vec<Message> {
    let store = JobStore::at(state.machine_home());
    let outcomes = observe(state, &store, checkout);
    if outcomes.is_empty() {
        return Vec::new();
    }
    let name = project_name(state, checkout);
    outcomes
        .into_iter()
        .map(|(kind, job)| job_message(kind, &job, &name))
        .collect()
}

/// Compare `checkout`'s Jobs with the snapshot and update it. A checkout seen for the
/// first time only records its baseline; Jobs that left the store are forgotten.
fn observe(state: &AppState, store: &JobStore, checkout: &str) -> Vec<(EventKind, Job)> {
    let listing = match store.list(checkout) {
        Ok(listing) => listing,
        Err(error) => {
            tracing::warn!(checkout, %error, "could not read Jobs for notifications");
            return Vec::new();
        }
    };
    let mut snapshots = state.notification_delivery.jobs.lock_or_recover();
    let baseline = snapshots.seeded.insert(checkout.to_owned());
    let present: HashSet<&str> = listing.jobs.iter().map(|job| job.id.as_str()).collect();
    snapshots
        .statuses
        .retain(|(owner, id), _| owner != checkout || present.contains(id.as_str()));
    let mut outcomes = Vec::new();
    for job in listing.jobs {
        let previous = snapshots
            .statuses
            .insert((checkout.to_owned(), job.id.clone()), job.status);
        if baseline {
            continue;
        }
        if let Some(kind) = outcome_event(previous, job.status) {
            outcomes.push((kind, job));
        }
    }
    outcomes
}

/// The checkout's alias, else its root folder name, else the id.
fn project_name(state: &AppState, checkout: &str) -> String {
    state
        .checkout_registry
        .describe(checkout)
        .ok()
        .map(|found| {
            let alias = found.alias.trim();
            if alias.is_empty() {
                std::path::Path::new(&found.root)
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

#[cfg(test)]
#[path = "job_notifications_tests.rs"]
mod tests;
