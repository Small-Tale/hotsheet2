//! `GET`/`PUT /checkouts/{reference}/automation-built-ins` (HS2-FK6PBA,
//! `docs/39-automation-rules.md` §39.5): Hot Sheet's built-in automation rules, each with its
//! maintained search and instructions and whether the project turned it on. Project Settings ›
//! Automation lists them after Group new tickets. A write replaces the shared
//! `automation_built_in_rules` setting with the enabled ids; the headless twin is
//! `hotsheet-cli settings set automation_built_in_rules '<json>'`, validated the same way.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_ticketing::automation_built_ins::{self, BUILT_IN_RULES};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::project_tools::checkout_settings;

/// One built-in rule as Settings › Automation shows it and Customize… copies it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct BuiltInRuleView {
    id: &'static str,
    name: &'static str,
    /// The "Then …" half of the row's hint.
    then: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    caution: Option<&'static str>,
    when: &'static str,
    instructions: &'static str,
    enabled: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct AutomationBuiltIns {
    rules: Vec<BuiltInRuleView>,
}

/// The enabled built-ins' ids; every other built-in is off.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AutomationBuiltInsWrite {
    enabled: Vec<String>,
}

fn view(enabled: &[String]) -> AutomationBuiltIns {
    AutomationBuiltIns {
        rules: BUILT_IN_RULES
            .iter()
            .map(|rule| BuiltInRuleView {
                id: rule.id,
                name: rule.name,
                then: rule.then,
                caution: rule.caution,
                when: rule.when,
                instructions: rule.instructions,
                enabled: enabled.iter().any(|id| id == rule.id),
            })
            .collect(),
    }
}

fn bad_request(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
}

pub(crate) async fn get_checkout_automation_built_ins(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<AutomationBuiltIns>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let enabled = settings.automation_built_in_rules().map_err(bad_request)?;
    Ok(Json(view(&enabled)))
}

pub(crate) async fn put_checkout_automation_built_ins(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(value): Json<AutomationBuiltInsWrite>,
) -> Result<Json<AutomationBuiltIns>, ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    automation_built_ins::validate_enabled(&value.enabled).map_err(bad_request)?;
    // A baseline before the write, so the settings watch sees the change (HS2-PV2F9H).
    state.watch_checkout_repository(&checkout);
    settings
        .set(
            automation_built_ins::SETTING,
            serde_json::to_value(&value.enabled).map_err(bad_request)?,
            hotsheet_ticketing::Scope::Shared,
        )
        .map_err(bad_request)?;
    state.announce_automation_settings_changed(&checkout);
    let enabled = settings.automation_built_in_rules().map_err(bad_request)?;
    Ok(Json(view(&enabled)))
}
