//! HS2-XJC62Z: host-authorized bounded merge repair for one linked Git source.
use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::auth::HostAccess;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::sync_health::TicketStoreSyncReport;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SyncRepairRequest {
    source: String,
}

pub(crate) async fn checkout_sync_repair(
    _host: HostAccess,
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(request): Json<SyncRepairRequest>,
) -> Result<Json<TicketStoreSyncReport>, ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(&reference)
        .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
    let source = checkout
        .source(&request.source)
        .filter(|source| source.is_native_store())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "source is not a linked Git ticket store",
            )
        })?;
    let root = PathBuf::from(&source.locator);
    tokio::task::spawn_blocking(move || {
        hotsheet_ticketing::FsStore::open_without_maintenance(&root)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        // Same designated-root/history/transaction/publication guards as automatic sync.
        hotsheet_ticketing::sync::repair_sync(&root);
        crate::routes::sync_kick::announce_current_health(&state, &root);
        Ok(Json(hotsheet_ticketing::sync_health::checkout_report(
            &checkout,
        )))
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "sync repair worker did not finish",
        )
    })?
}
