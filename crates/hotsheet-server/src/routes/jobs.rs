//! Hosting-machine Job REST surface (HS2-WPFWS8).
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use hotsheet_jobs::{
    FeedPage, JobError, JobStore, JobView, JournalProbe, NoProbe, ProducerFamily, Status,
    Unreadable,
};
use hotsheet_orchestration::{DetachedJobMonitor, JobMonitor};
use serde::{Deserialize, Serialize};

use crate::{ApiError, AppState};

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;

#[derive(Serialize)]
pub(crate) struct JobsPage {
    checkout_id: String,
    cursor: u64,
    epoch: hotsheet_model::Ulid,
    jobs: Vec<JobView>,
    unreadable: Vec<Unreadable>,
}

#[derive(Deserialize)]
pub(crate) struct FeedQuery {
    #[serde(default)]
    after: u64,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    200
}

pub(super) fn job_error(error: JobError) -> ApiError {
    let (status, code, message) = match error {
        JobError::NotFound => (StatusCode::NOT_FOUND, "job_not_found", "Job not found"),
        JobError::Invalid(_) => (
            StatusCode::BAD_REQUEST,
            "job_invalid",
            "Invalid Job request",
        ),
        JobError::Unsupported(_) => (
            StatusCode::CONFLICT,
            "job_unsupported",
            "Job kind does not support this action",
        ),
        JobError::Io(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "job_storage_unavailable",
            "Job storage is unavailable",
        ),
        JobError::Corrupt | JobError::UnsupportedVersion(_) => (
            StatusCode::CONFLICT,
            "job_unreadable",
            "Job record cannot be read",
        ),
        _ => (
            StatusCode::CONFLICT,
            "job_conflict",
            "Job state does not allow this action",
        ),
    };
    ApiError::new(status, message).with_code(code)
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<Json<T>, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Job operation interrupted",
            )
            .with_code("job_interrupted")
        })?
        .map(Json)
}

fn context(state: &AppState, reference: &str) -> Result<(String, JobStore), ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "Checkout not found"))?;
    state.start_job_watcher().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Job change stream unavailable",
        )
        .with_code("job_watch_unavailable")
    })?;
    Ok((checkout.id, JobStore::at(state.machine_home())))
}

/// HS2-EYWD98: publish a Job write this server just made at once. The watcher otherwise sees
/// it only when the platform file-event service delivers it, which a loaded `fseventsd` holds
/// back for seconds. This is the same change scan a snapshot request already runs; an unchanged
/// store publishes nothing, and a scan failure leaves the write to the file event.
pub(super) fn announce(state: &AppState) {
    let _ = state.start_job_watcher();
}

pub(super) fn reconcile(
    state: &AppState,
    store: &JobStore,
    checkout: &str,
) -> Result<(), ApiError> {
    match JournalProbe::load(&hotsheet_process_journal::ProcessJournal::at(
        state.machine_home(),
    )) {
        Ok(probe) => store.reconcile(checkout, &probe),
        Err(_) => store.reconcile(checkout, &NoProbe),
    }
    .map_err(job_error)?;
    Ok(())
}

pub(crate) async fn list_jobs(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<JobsPage>, ApiError> {
    blocking(move || {
        let (checkout, store) = context(&state, &reference)?;
        // Cursor precedes the read: replay can overlap the snapshot but cannot skip a write.
        let cursor = state.event_cursor();
        reconcile(&state, &store, &checkout)?;
        let listing = store.list(&checkout).map_err(job_error)?;
        Ok(JobsPage {
            checkout_id: checkout,
            cursor,
            epoch: state.change_epoch,
            jobs: listing
                .jobs
                .iter()
                .map(|job| job.view(store.now_ms()))
                .collect(),
            unreadable: listing.unreadable,
        })
    })
    .await
}

pub(crate) async fn get_job(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<JobView>, ApiError> {
    blocking(move || {
        let (checkout, store) = context(&state, &reference)?;
        reconcile(&state, &store, &checkout)?;
        Ok(store
            .get(&checkout, &id)
            .map_err(job_error)?
            .view(store.now_ms()))
    })
    .await
}

pub(crate) async fn get_job_feed(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Query(query): Query<FeedQuery>,
) -> Result<Json<FeedPage>, ApiError> {
    if !(1..=1000).contains(&query.limit) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Feed limit must be between 1 and 1000",
        )
        .with_code("job_invalid"));
    }
    blocking(move || {
        let (checkout, store) = context(&state, &reference)?;
        store
            .read_feed(&checkout, &id, query.after, query.limit)
            .map_err(job_error)
    })
    .await
}

pub(crate) async fn cancel_job(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<JobView>, ApiError> {
    blocking(move || {
        let (checkout, store) = context(&state, &reference)?;
        let job = store.get(&checkout, &id).map_err(job_error)?;
        let mut job = if job.status == Status::Cancelled {
            job
        } else {
            store.request_cancel(&checkout, &id).map_err(job_error)?
        };
        announce(&state);
        if job.kind.family == ProducerFamily::Reported && job.status.is_active() {
            job = hotsheet_launch::job_control::cancel_reported(&store, &checkout, &id).map_err(
                |_| {
                    ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Job cancellation unavailable",
                    )
                    .with_code("job_cancel_unavailable")
                },
            )?;
        } else if job.kind.family == ProducerFamily::Watch
            && job.status.is_active()
            && let Some(monitor) = DetachedJobMonitor::automatic()
        {
            monitor.ensure(state.machine_home()).map_err(|_| {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Job monitor unavailable")
                    .with_code("job_monitor_unavailable")
            })?;
        }
        announce(&state);
        Ok(job.view(store.now_ms()))
    })
    .await
}

/// HS2-R31A38 (docs/33 §33.7): stop watching a watch Job. The external operation is left alone;
/// an active Job's request is confirmed by the shared monitor, which is started if needed.
pub(crate) async fn stop_watching_job(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<JobView>, ApiError> {
    blocking(move || {
        let (checkout, store) = context(&state, &reference)?;
        let job = hotsheet_launch::job_control::request_stop_watching(&store, &checkout, &id)
            .map_err(job_error)?;
        announce(&state);
        if job.status.is_active()
            && let Some(monitor) = DetachedJobMonitor::automatic()
        {
            monitor.ensure(state.machine_home()).map_err(|_| {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Job monitor unavailable")
                    .with_code("job_monitor_unavailable")
            })?;
        }
        Ok(job.view(store.now_ms()))
    })
    .await
}

#[derive(Serialize)]
pub(crate) struct Dismissed {
    id: String,
    dismissed: bool,
}

pub(crate) async fn dismiss_job(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<Dismissed>, ApiError> {
    blocking(move || {
        let (checkout, store) = context(&state, &reference)?;
        store.dismiss(&checkout, &id).map_err(job_error)?;
        announce(&state);
        Ok(Dismissed {
            id,
            dismissed: true,
        })
    })
    .await
}

/// HS2-B2PAVJ: typed reporting on the same authenticated write boundary as cancellation.
pub(crate) async fn report_job(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(mut body): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // ActorBackend adds attribution shared by ticket mutations; Jobs carry no ticket note.
    if let Some(object) = body.as_object_mut() {
        object.remove("actor");
    }
    let report = serde_json::from_value(body).map_err(|_| {
        ApiError::new(StatusCode::BAD_REQUEST, "Invalid Job report").with_code("job_invalid")
    })?;
    blocking(move || {
        let (checkout, _) = context(&state, &reference)?;
        let record = state
            .checkout_registry
            .resolve(&checkout)
            .map_err(|_| ApiError::new(StatusCode::NOT_FOUND, "Checkout not found"))?;
        let reported = hotsheet_launch::job_reporting::report(
            state.machine_home(),
            &checkout,
            std::path::Path::new(&record.root),
            report,
        )
        .map_err(|error| match error.downcast::<JobError>() {
            Ok(error) => job_error(error),
            Err(_) => ApiError::new(StatusCode::BAD_REQUEST, "Job report rejected")
                .with_code("job_invalid"),
        });
        announce(&state);
        reported
    })
    .await
}
