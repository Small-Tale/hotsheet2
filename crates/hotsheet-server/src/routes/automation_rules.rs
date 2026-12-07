//! `GET`/`PUT /checkouts/{reference}/automation-rules` (HS2-RTPZFT,
//! `docs/39-automation-rules.md`): the project's shared, ordered automation rules, which
//! Project Settings › Automation edits. The built-in "Group new tickets" rule keeps its own
//! setting and route (`ticket-creation-settings`). The headless twin is
//! `hotsheet-cli settings set automation_rules '<json>'`, validated the same way.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_ticketing::automation::AutomationRule;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::project_tools::checkout_settings;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AutomationRules {
    rules: Vec<AutomationRule>,
}

pub(crate) async fn get_checkout_automation_rules(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<AutomationRules>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let rules = settings
        .automation_rules()
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(Json(AutomationRules { rules }))
}

pub(crate) async fn put_checkout_automation_rules(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(value): Json<AutomationRules>,
) -> Result<Json<AutomationRules>, ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    // A baseline before the write, so the settings watch sees the change (HS2-PV2F9H).
    state.watch_checkout_repository(&checkout);
    let stored = serde_json::to_value(&value.rules)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    settings
        .set(
            hotsheet_ticketing::automation::SETTING,
            stored,
            hotsheet_ticketing::Scope::Shared,
        )
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    state.announce_automation_settings_changed(&checkout);
    Ok(Json(value))
}
