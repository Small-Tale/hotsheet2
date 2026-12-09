//! HS2-1D2JED: which provider a new default AI session starts on. The pure order lives in
//! `hotsheet_plugins::launch_order`, shared with the CLI (HS2-XYX602); this module adds the
//! server's settings lookup and the walk over its async launch preparation.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
pub(crate) use hotsheet_plugins::launch_order::{LaunchOrder, LaunchOutcome, SkippedProvider};
use hotsheet_plugins::launch_order::{
    ProviderAvailability, launch_availability, ordered_launch_providers,
};
use hotsheet_ticketing::Settings;
use hotsheet_ticketing::orchestration::ToolCapacityRegistry;

use super::command_provider_order::CommandProvider;
use super::permissions;
use crate::{ApiError, AppState};

/// The request value that asks the server to choose (HS2-1D2JED).
pub(crate) const DEFAULT_LAUNCH_TOOL: &str = "default";

/// The launch order for `settings`' saved providers on this machine: installed tools, the saved
/// order and each provider's capacity record. `None` when no AI tool is installed.
pub(crate) async fn launch_plan(
    state: &AppState,
    settings: &Settings,
) -> Result<Option<LaunchOrder>, ApiError> {
    let installed = permissions::discovered_ai_tools_off_runtime(state, false).await;
    let Some(saved) = permissions::configured_ai_defaults(state, settings)?
        .or_else(|| hotsheet_plugins::default_ai_settings(&installed))
    else {
        return Ok(None);
    };
    let entries = ToolCapacityRegistry::new(state.machine_home())
        .entries()
        .unwrap_or_default();
    Ok(Some(ordered_launch_providers(
        &saved,
        &installed,
        &entries,
        permissions::now_ms(),
    )))
}

/// `GET /checkouts/{reference}/ai/launch-availability` (HS2-NAR3Y0): the checkout's saved
/// provider order with each provider's machine capacity reading, so the client can offer
/// "Continue with <next available>" on a blocked chat or a limit halt and hide it again once
/// the provider reads Available. A `tool_capacity` change event says when to read it again.
pub(crate) async fn read_launch_availability(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<LaunchAvailability>, ApiError> {
    let (_, settings) = super::project_tools::checkout_settings(&state, &reference)?;
    let installed = permissions::discovered_ai_tools_off_runtime(&state, false).await;
    let Some(saved) = permissions::configured_ai_defaults(&state, &settings)?
        .or_else(|| hotsheet_plugins::default_ai_settings(&installed))
    else {
        return Ok(Json(LaunchAvailability {
            providers: Vec::new(),
        }));
    };
    let entries = ToolCapacityRegistry::new(state.machine_home())
        .entries()
        .unwrap_or_default();
    Ok(Json(LaunchAvailability {
        providers: launch_availability(&saved, &installed, &entries, permissions::now_ms()),
    }))
}

/// The reply of [`read_launch_availability`].
#[derive(Debug, serde::Serialize)]
pub(crate) struct LaunchAvailability {
    pub providers: Vec<ProviderAvailability>,
}

/// Start the first candidate `start` accepts, recording each one it could not prepare as
/// `failed`. A conflict (409: the caller's launch window passed, or the session already exists)
/// is the request's answer, not the provider's, so it ends the walk.
pub(crate) async fn launch_first<T, F, Fut>(
    order: LaunchOrder,
    mut start: F,
) -> Result<(T, LaunchOutcome), ApiError>
where
    F: FnMut(CommandProvider) -> Fut,
    Fut: std::future::Future<Output = Result<T, ApiError>>,
{
    let LaunchOrder {
        candidates,
        mut outcome,
    } = order;
    let mut last_error = None;
    for candidate in candidates {
        let tool = candidate.tool.clone();
        match start(candidate).await {
            Ok(started) => return Ok((started, outcome)),
            Err(error) if error.status == StatusCode::CONFLICT => return Err(error),
            Err(error) => {
                outcome.skipped.push(SkippedProvider {
                    tool,
                    reason: "failed",
                    until_ms: None,
                    message: Some(error.message.clone()),
                });
                last_error = Some(error);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| {
        ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "no AI tool is installed")
    }))
}
