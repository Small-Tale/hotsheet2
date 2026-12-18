//! Host-authorized review, adoption and recovery for oversized unpublished attachments.

use super::RepositoryAdmission;
use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::auth::HostAccess;
use crate::routes::sync_kick::announce_current_health;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::sync_attachment_repair::{
    AttachmentRepairApplied, AttachmentRepairPreview, apply_attachment_repair,
    preview_attachment_repair, recover_attachment_repair,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum AttachmentRepairRequest {
    Preview {
        source: String,
        backup: PathBuf,
    },
    Apply {
        source: String,
        backup: PathBuf,
        confirmation: String,
        collaborators_can_use_lfs: bool,
    },
    Recover {
        source: String,
    },
}

impl AttachmentRepairRequest {
    fn source(&self) -> &str {
        match self {
            Self::Preview { source, .. }
            | Self::Apply { source, .. }
            | Self::Recover { source } => source,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum AttachmentRepairResponse {
    Preview { plan: Box<AttachmentRepairPreview> },
    Applied { result: AttachmentRepairApplied },
    Recovered,
}

pub(crate) async fn checkout_attachment_repair(
    _host: HostAccess,
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(request): Json<AttachmentRepairRequest>,
) -> Result<Json<AttachmentRepairResponse>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let source = checkout
        .source(request.source())
        .filter(|source| source.is_native_store())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "source is not a linked Git ticket store",
            )
        })?;
    let root = PathBuf::from(&source.locator);
    if hotsheet_sync::paths::canonicalize(&root).ok()
        == hotsheet_sync::paths::canonicalize(PathBuf::from(&checkout.root)).ok()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "ticket store shares the code repository",
        ));
    }
    let admission = if matches!(request, AttachmentRepairRequest::Preview { .. }) {
        None
    } else {
        Some(RepositoryAdmission::close(&state, "attachment repair")?)
    };
    tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
        FsStore::open_without_maintenance(&root)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        let outcome = match request {
            AttachmentRepairRequest::Preview { backup, .. } => {
                preview_attachment_repair(&root, &backup).map(|plan| {
                    AttachmentRepairResponse::Preview {
                        plan: Box::new(plan),
                    }
                })
            }
            AttachmentRepairRequest::Apply {
                backup,
                confirmation,
                collaborators_can_use_lfs,
                ..
            } => apply_attachment_repair(&root, &backup, &confirmation, collaborators_can_use_lfs)
                .map(|result| AttachmentRepairResponse::Applied { result }),
            AttachmentRepairRequest::Recover { .. } => {
                recover_attachment_repair(&root).map(|()| AttachmentRepairResponse::Recovered)
            }
        }
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()));
        let adopted_or_recovered = matches!(
            outcome,
            Ok(AttachmentRepairResponse::Applied { .. } | AttachmentRepairResponse::Recovered)
        );
        if adopted_or_recovered {
            // Return writes to normal admission before waking the ordinary sync path.
            drop(admission);
            let _ = state.request_store_sync(&root); // Local adoption succeeds even without a background sync loop.
            announce_current_health(&state, &root);
        }
        outcome
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "attachment repair worker did not finish",
        )
    })?
    .map(Json)
}
