//! A worker's scoped, read-only Git status (HS2-F27PB6).
//!
//! The request names a registered checkout, an optional linked Git source and a worker id;
//! never a path. The worker's session must have reported a checkout root that
//! [`checkout_location`] validates as the pool's own repository or a linked worktree of it.
//! Only then does the existing repository status read run there, with ahead/behind against the
//! project's default branch. Nothing here mutates the repository.

use std::path::Path;

use axum::Json;
use axum::extract::{Path as RoutePath, Query, State};
use axum::http::StatusCode;
use hotsheet_coordination::checkout_location::{self, WorkerLocation};
use hotsheet_ticketing::repository_status::{self, RepositoryStatus};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::checkout_workers::source_coordinator;

/// The most changed files one read returns; the counts stay exact.
const FILE_LIMIT: usize = 500;

#[derive(Deserialize)]
pub(crate) struct WorkerGitStatusQuery {
    connection_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WorkerGitStatus {
    pub worker: String,
    /// The validated location; a status is read only for `checkout`.
    pub location: Option<WorkerLocation>,
    pub status: Option<RepositoryStatus>,
    /// Whether `status.files` stops at the file limit.
    pub files_truncated: bool,
    /// The default branch compared against: `origin/HEAD`'s target, else the project
    /// checkout's branch.
    pub default_branch: Option<String>,
    /// Commits on the worker's HEAD that the default branch lacks.
    pub default_ahead: Option<u32>,
    /// Commits on the default branch that the worker's HEAD lacks.
    pub default_behind: Option<u32>,
}

pub(crate) async fn worker_git_status(
    State(state): State<AppState>,
    RoutePath((reference, worker)): RoutePath<(String, String)>,
    Query(query): Query<WorkerGitStatusQuery>,
) -> Result<Json<WorkerGitStatus>, ApiError> {
    tokio::task::spawn_blocking(move || read(&state, &reference, &worker, query.connection_id))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
        .map(Json)
}

fn read(
    state: &AppState,
    reference: &str,
    worker: &str,
    connection_id: Option<String>,
) -> Result<WorkerGitStatus, ApiError> {
    let coordinator = source_coordinator(state, reference, connection_id)?;
    let pool = coordinator
        .state()
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let session = pool
        .integrator
        .iter()
        .chain(pool.dispatcher.iter())
        .chain(pool.workers.values())
        .find(|session| session.id == worker)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "worker has no session"))?;
    let mut report = WorkerGitStatus {
        worker: worker.to_owned(),
        location: None,
        status: None,
        files_truncated: false,
        default_branch: None,
        default_ahead: None,
        default_behind: None,
    };
    let Some(reported) = session.checkout.as_deref() else {
        return Ok(report);
    };
    let common = coordinator.git_common_dir();
    let (location, root) = checkout_location::resolve(common, reported);
    report.location = Some(location);
    let Some(root) = root else {
        return Ok(report);
    };
    let mut status = repository_status::snapshot(&root).map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("worker repository status is unavailable: {error}"),
        )
    })?;
    report.files_truncated = status.files.len() > FILE_LIMIT;
    status.files.truncate(FILE_LIMIT);
    report.status = Some(status);
    if let Some(default) = default_branch(common) {
        if let Some((behind, ahead)) = divergence(&root, &default) {
            report.default_ahead = Some(ahead);
            report.default_behind = Some(behind);
        }
        report.default_branch = Some(default);
    }
    Ok(report)
}

/// `origin/HEAD`'s target (`origin/main`), else the branch the project checkout has out.
fn default_branch(common: &Path) -> Option<String> {
    let shipping = common.parent()?;
    hotsheet_ticketing::git::stdout_at(
        shipping,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .map(|name| name.trim().to_owned())
    .filter(|name| !name.is_empty())
    .or_else(|| {
        let head = std::fs::read_to_string(common.join("HEAD")).ok()?;
        head.trim()
            .strip_prefix("ref: refs/heads/")
            .map(str::to_owned)
    })
}

/// (behind, ahead) of the worktree's HEAD against `default`. Counts only; it never infers
/// that a branch was merged from its name.
fn divergence(root: &Path, default: &str) -> Option<(u32, u32)> {
    let output = hotsheet_ticketing::git::stdout_at(
        root,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{default}...HEAD"),
            "--",
        ],
    )?;
    let mut counts = output.split_whitespace().map(str::parse::<u32>);
    match (counts.next(), counts.next()) {
        (Some(Ok(behind)), Some(Ok(ahead))) => Some((behind, ahead)),
        _ => None,
    }
}
