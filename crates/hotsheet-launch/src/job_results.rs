//! Job result notes on the spawning ticket (HS2-BDH12X, `docs/33-jobs.md` §33.17), shared by
//! the headless CLI, the Job monitor and the server.
//!
//! [`hotsheet_jobs::JobStore`] queues one content-free [`ResultSummary`] per finished
//! linked Job. This module routes each one by its exact `(connection_id, native_id)`
//! through the source that the Job's checkout links under that connection id, and writes
//! one regular note whose id is the Job id. A repeat finds that note and writes nothing.
//! A source that is not linked, disabled, unreachable or not yet supported keeps the result
//! pending with a fixed code; a ticket that no longer exists drops it.
//!
//! Markdown/Git sources are written directly. External providers and installed ticket
//! sources report `unsupported` and stay pending until HS2-GM3FJJ adds their delivery.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hotsheet_jobs::{JobError, JobStore, ResultDelivery, ResultFailure, ResultSummary};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::checkouts::{CheckoutError, CheckoutRegistry};
use hotsheet_ticketing::ops::{self, NoteMetadataInput};
use hotsheet_ticketing::store::StoreError;

/// The first retry after a pass that left results pending, doubled up to [`MAX_RETRY_MS`].
pub const FIRST_RETRY_MS: u64 = 30_000;
pub const MAX_RETRY_MS: u64 = 30 * 60_000;

/// Write one summary as a note on its ticket. The note id is the Job id.
pub fn deliver_summary(
    registry: &CheckoutRegistry,
    summary: &ResultSummary,
) -> Result<(), ResultFailure> {
    let checkout = match registry.describe(&summary.checkout_id) {
        Ok(checkout) => checkout,
        Err(CheckoutError::NotFound(_)) => return Err(ResultFailure::Unlinked),
        Err(_) => return Err(ResultFailure::Unavailable),
    };
    let source = checkout
        .source(&summary.ticket.connection_id)
        .ok_or(ResultFailure::Unlinked)?;
    if source.is_external_provider() {
        return Err(ResultFailure::Unsupported);
    }
    let store = checkout
        .verified_git_source(&summary.ticket.connection_id)
        .map_err(|_| ResultFailure::Unavailable)?;
    let ticket_id = hotsheet_model::Ulid::from_string(&summary.ticket.native_id)
        .map_err(|_| ResultFailure::TicketMissing)?;
    let note_id =
        hotsheet_model::Ulid::from_string(&summary.job_id).map_err(|_| ResultFailure::Corrupt)?;
    let ticket = match store.read_ticket(&ticket_id) {
        Ok(ticket) => ticket,
        Err(StoreError::IoAt { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Err(ResultFailure::TicketMissing);
        }
        Err(_) => return Err(ResultFailure::Unavailable),
    };
    if ticket.notes.iter().any(|note| note.id == note_id) {
        return Ok(());
    }
    ops::add_note_with_metadata(
        &store,
        &ticket.id,
        note_id,
        hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
        hotsheet_model::NoteKind::Regular,
        NoteMetadataInput {
            summary: Some(summary.headline()),
            ..NoteMetadataInput::default()
        },
        summary.note(),
    )
    .map(|_| ())
    .map_err(|_| ResultFailure::Unavailable)
}

/// One delivery pass over a checkout's pending results.
pub fn deliver_checkout(
    home: &Path,
    store: &JobStore,
    checkout_id: &str,
) -> Result<ResultDelivery, JobError> {
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    store.deliver_results(checkout_id, |summary| deliver_summary(&registry, summary))
}

/// Recover interrupted captures, then deliver every checkout's pending results. For a
/// one-shot command or a startup catch-up.
pub fn recover_all(
    home: &Path,
    store: &JobStore,
) -> Vec<(String, Result<ResultDelivery, JobError>)> {
    let mut checkouts = store.checkouts().unwrap_or_default();
    for checkout in &checkouts {
        let _ = store.prepare_results(checkout); // recovery retries on the next pass
    }
    checkouts.extend(store.result_checkouts().unwrap_or_default());
    checkouts.sort();
    checkouts.dedup();
    checkouts
        .into_iter()
        .map(|checkout| {
            let result = deliver_checkout(home, store, &checkout);
            (checkout, result)
        })
        .collect()
}

/// Deliver every checkout's pending results without recovery: for a one-shot command
/// that may have finished a Job. Cheap when nothing is pending.
pub fn deliver_all(
    home: &Path,
    store: &JobStore,
) -> Vec<(String, Result<ResultDelivery, JobError>)> {
    store
        .result_checkouts()
        .unwrap_or_default()
        .into_iter()
        .map(|checkout| {
            let result = deliver_checkout(home, store, &checkout);
            (checkout, result)
        })
        .collect()
}

#[derive(Debug)]
struct Backoff {
    /// The Job ids the last pass attempted and could not deliver. A result captured
    /// after that pass is not among them and is attempted on its own change event.
    failed: Vec<String>,
    delay_ms: u64,
    next_ms: u64,
}

/// Delivery for a long-running process (the server or the Job monitor): a pass runs when
/// a checkout's pending set changed, or when its bounded backoff is due while results
/// remain. Nothing is retried while nothing is pending, so an idle host does no work.
#[derive(Debug)]
pub struct ResultDeliverer {
    home: PathBuf,
    store: JobStore,
    backoff: BTreeMap<String, Backoff>,
}

impl ResultDeliverer {
    pub fn new(home: &Path, store: JobStore) -> Self {
        Self {
            home: home.to_path_buf(),
            store,
            backoff: BTreeMap::new(),
        }
    }

    /// Startup catch-up: recover interrupted captures and try every pending result.
    pub fn start(&mut self, now_ms: u64) {
        for checkout in self.checkouts() {
            let _ = self.store.prepare_results(&checkout); // recovery retries on the next pass
            self.pass(&checkout, now_ms);
        }
    }

    /// A checkout's Jobs changed: deliver unless every pending result already failed in
    /// the last pass and its retry is not due.
    pub fn changed(&mut self, checkout_id: &str, now_ms: u64) -> Option<ResultDelivery> {
        let pending = self.store.pending_results(checkout_id).ok()?;
        if pending.is_empty() {
            self.backoff.remove(checkout_id);
            return None;
        }
        if let Some(backoff) = self.backoff.get(checkout_id)
            && pending.iter().all(|id| backoff.failed.contains(id))
            && now_ms < backoff.next_ms
        {
            return None;
        }
        self.pass(checkout_id, now_ms)
    }

    /// Run every retry that is due.
    pub fn retry_due(&mut self, now_ms: u64) {
        let due: Vec<String> = self
            .backoff
            .iter()
            .filter(|(_, backoff)| backoff.next_ms <= now_ms)
            .map(|(checkout, _)| checkout.clone())
            .collect();
        for checkout in due {
            self.pass(&checkout, now_ms);
        }
    }

    /// Check every checkout with pending results, honoring backoff.
    pub fn step(&mut self, now_ms: u64) {
        for checkout in self.store.result_checkouts().unwrap_or_default() {
            self.changed(&checkout, now_ms);
        }
    }

    /// When the next retry is due, if any result is waiting for one.
    pub fn next_retry_ms(&self) -> Option<u64> {
        self.backoff.values().map(|backoff| backoff.next_ms).min()
    }

    fn checkouts(&self) -> Vec<String> {
        let mut checkouts = self.store.checkouts().unwrap_or_default();
        checkouts.extend(self.store.result_checkouts().unwrap_or_default());
        checkouts.sort();
        checkouts.dedup();
        checkouts
    }

    fn pass(&mut self, checkout_id: &str, now_ms: u64) -> Option<ResultDelivery> {
        let report = deliver_checkout(&self.home, &self.store, checkout_id);
        // Another deliverer or a store error: everything still queued waits for a retry.
        let (failed, busy) = match &report {
            Ok(report) if !report.busy => (
                report
                    .pending
                    .iter()
                    .map(|skip| skip.job_id.clone())
                    .collect(),
                false,
            ),
            _ => (
                self.store.pending_results(checkout_id).unwrap_or_default(),
                true,
            ),
        };
        if failed.is_empty() {
            self.backoff.remove(checkout_id);
        } else {
            let delay_ms = match self.backoff.get(checkout_id) {
                Some(previous) if !busy && previous.failed == failed => {
                    previous.delay_ms.saturating_mul(2).min(MAX_RETRY_MS)
                }
                _ => FIRST_RETRY_MS,
            };
            self.backoff.insert(
                checkout_id.to_owned(),
                Backoff {
                    failed,
                    delay_ms,
                    next_ms: now_ms.saturating_add(delay_ms),
                },
            );
        }
        report.ok()
    }
}

#[cfg(test)]
#[path = "job_results_tests.rs"]
mod tests;
