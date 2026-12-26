//! Job result notes on the spawning ticket while a server runs (HS2-BDH12X,
//! `docs/33-jobs.md` §33.17). Startup recovers and delivers every pending result; each
//! `jobs_changed` event then delivers that checkout's new results, and a checkout whose
//! results stay pending is retried with a bounded backoff only while they remain. The
//! routing and the note are shared with the headless CLI through
//! [`hotsheet_launch::job_results`]. External sources (HS2-GM3FJJ) open through this
//! server's own provider resolution and its supervised ticket-source plugin runtime
//! ([`ServerSources`]), never a plugin host of their own.

use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use hotsheet_jobs::{JobStore, ResultFailure};
use hotsheet_launch::job_results::{ExternalSources, ProviderWrite, ResultDeliverer, failure_of};
use hotsheet_ticketing::checkouts::TicketSource;
use tokio::sync::broadcast::error::RecvError;

use crate::AppState;

/// External result-note sources served by the running server: first-party connections
/// through its provider resolution (the approved plugin on its supervisor, or the native
/// fallback), installed ticket sources through its shared supervisor (HS2-GGZB37).
pub struct ServerSources(pub AppState);

impl ExternalSources for ServerSources {
    fn write(
        &self,
        checkout_id: &str,
        source: &TicketSource,
        write: &mut ProviderWrite<'_>,
    ) -> Result<(), ResultFailure> {
        if hotsheet_extsync::is_installed_source(&source.provider) {
            return self
                .0
                .read_installed_source(checkout_id, &source.connection_id, |provider| {
                    write(provider)
                })
                .map_err(|error| failure_of(&error));
        }
        let provider = crate::routes::providers::provider_for_result_note(&self.0, source)?;
        write(provider.as_ref()).map_err(|error| failure_of(&error))
    }
}

/// Start the subscriber. The worker thread blocks while nothing is pending.
pub fn spawn_job_results(state: AppState) -> tokio::task::JoinHandle<()> {
    let mut events = state.subscribe();
    let (queued, pending) = mpsc::channel::<String>();
    let home = state.machine_home().to_path_buf();
    let sources = Arc::new(ServerSources(state.clone()));
    std::thread::Builder::new()
        .name("hotsheet-job-results".into())
        .spawn(move || {
            let store = JobStore::at(&home);
            work(
                ResultDeliverer::with_sources(&home, store.clone(), sources),
                &store,
                &pending,
            );
        })
        .expect("spawn the Job result worker");
    tokio::spawn(async move {
        loop {
            // HS2-SDDD2A: end with the server; dropping the channel ends the worker too.
            let event = tokio::select! {
                event = events.recv() => event,
                () = state.stopping() => break,
            };
            match event {
                Ok(event) => {
                    if event.kind == crate::job_watch::CHANGE_KIND
                        && queued.send(event.store).is_err()
                    {
                        break;
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "Job result delivery fell behind the change bus");
                    // A lagged checkout may have new results: look at every one.
                    if queued.send(String::new()).is_err() {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
    })
}

/// Deliver on each change, and when a backoff is due. An empty checkout id means "all".
fn work(mut deliverer: ResultDeliverer, store: &JobStore, pending: &mpsc::Receiver<String>) {
    deliverer.start(store.now_ms());
    loop {
        let received = match deliverer.next_retry_ms() {
            None => pending.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(due) => {
                pending.recv_timeout(Duration::from_millis(due.saturating_sub(store.now_ms())))
            }
        };
        let now = store.now_ms();
        match received {
            Ok(checkout) if checkout.is_empty() => deliverer.step(now),
            Ok(checkout) => {
                if let Some(report) = deliverer.changed(&checkout, now)
                    && !report.delivered.is_empty()
                {
                    tracing::debug!(
                        checkout,
                        delivered = report.delivered.len(),
                        pending = report.pending.len(),
                        "Job result notes delivered"
                    );
                }
            }
            Err(RecvTimeoutError::Timeout) => deliverer.retry_due(now),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
#[path = "job_results_tests.rs"]
mod tests;
