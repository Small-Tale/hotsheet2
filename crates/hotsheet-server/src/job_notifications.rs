//! `job.finished` and `job.failed` notifications from the server's router (HS2-FCBYC8,
//! `docs/32-notifier-plugins.md` §32.8). The Job watcher publishes `jobs_changed` with only
//! a checkout id, so the router compares the checkout's Jobs with the last statuses it saw
//! through the shared [`hotsheet_notify::jobs`] observer, which also builds the messages and
//! claims each outcome so a monitor or CLI command without a server never sends it again
//! (HS2-N60FGT).

use std::collections::HashSet;

use hotsheet_jobs::JobStore;
use hotsheet_notify::Message;
use hotsheet_notify::jobs::{claim_outcome, forget_claims, job_message, project_name};
use hotsheet_sync::LockExt;

use crate::AppState;

pub(crate) use hotsheet_notify::jobs::JobSnapshots;

/// Record a baseline for every checkout with Jobs, so the first change after startup can
/// already be compared.
pub(crate) fn seed_all(state: &AppState) {
    let store = JobStore::at(state.machine_home());
    let Ok(checkouts) = store.checkouts() else {
        return;
    };
    for checkout in checkouts {
        observe(state, &store, &checkout);
    }
    // HS2-N60FGT: a checkout that gets its first Job after startup is compared from nothing.
    state
        .notification_delivery
        .jobs
        .lock_or_recover()
        .mark_complete();
}

/// The outcome messages for one changed checkout, each claimed for this machine first.
pub(crate) fn messages(state: &AppState, checkout: &str) -> Vec<Message> {
    let store = JobStore::at(state.machine_home());
    let outcomes = observe(state, &store, checkout);
    if outcomes.is_empty() {
        return Vec::new();
    }
    let name = project_name(&state.checkout_registry, checkout);
    outcomes
        .into_iter()
        .filter(|(_, job)| {
            claim_outcome(state.machine_home(), job).unwrap_or_else(|error| {
                tracing::warn!(checkout, %error, "could not claim a Job outcome; sending it");
                true
            })
        })
        .map(|(kind, job)| job_message(kind, &job, &name))
        .collect()
}

/// Compare `checkout`'s Jobs with the snapshot and update it.
fn observe(
    state: &AppState,
    store: &JobStore,
    checkout: &str,
) -> Vec<(hotsheet_notify::EventKind, hotsheet_jobs::Job)> {
    let listing = match store.list(checkout) {
        Ok(listing) => listing,
        Err(error) => {
            tracing::warn!(checkout, %error, "could not read Jobs for notifications");
            return Vec::new();
        }
    };
    let present: HashSet<&str> = listing.jobs.iter().map(|job| job.id.as_str()).collect();
    forget_claims(state.machine_home(), checkout, &present);
    state
        .notification_delivery
        .jobs
        .lock_or_recover()
        .observe(checkout, listing.jobs)
}

#[cfg(test)]
#[path = "job_notifications_tests.rs"]
mod tests;
