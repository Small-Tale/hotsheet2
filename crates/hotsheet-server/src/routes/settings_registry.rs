//! The generic settings routes over the key registry (HS2-Y3D3SW, part of HS2-BDW1BN):
//!
//! - `GET /checkouts/{reference}/settings?keys=a,b`: each requested registered key's
//!   effective value, the layer that supplies it, and every layer's own value. Without
//!   `keys`, every registered key.
//! - `PUT /checkouts/{reference}/settings/{key}` `{scope, value}`: write one key to one
//!   allowed scope.
//! - `DELETE /checkouts/{reference}/settings/{key}?scope=…`: remove it from that scope
//!   (Reset), so a wider layer or the built-in default applies again.
//!
//! Unregistered keys are refused (`unknown_setting`, 404) and disallowed scopes are refused
//! (`scope_not_allowed`, 400). After a write, the same side effects as the key's feature
//! route run, judged from the new effective value, so a scope move behaves like an edit.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use hotsheet_ticketing::milestone_rollup::{RollupThresholds, THRESHOLDS_SETTING};
use hotsheet_ticketing::settings_registry::{
    self, SettingProvenance, SettingSpec, UNKNOWN_SETTING,
};
use hotsheet_ticketing::{Scope, Settings, SettingsError, project_time_zone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::AppState;
use crate::api_error::ApiError;
use crate::routes::project_tools::checkout_settings;

/// The checkout's settings with the Global layer in this server's machine home, never the
/// process environment's.
fn scoped_settings(
    state: &AppState,
    reference: &str,
) -> Result<(hotsheet_ticketing::checkouts::Checkout, Settings), ApiError> {
    let (checkout, settings) = checkout_settings(state, reference)?;
    Ok((checkout, settings.global_home_at(state.machine_home())))
}

#[derive(Debug, Deserialize)]
pub(crate) struct SettingsQuery {
    /// Comma-separated registered keys; absent means every registered key.
    keys: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SettingsView {
    settings: Vec<SettingProvenance>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingWrite {
    scope: Scope,
    value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SettingReset {
    scope: Scope,
}

fn settings_error(error: SettingsError) -> ApiError {
    let code = error.code();
    let status = if code == Some(UNKNOWN_SETTING) {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::BAD_REQUEST
    };
    let api = ApiError::new(status, error.to_string());
    match code {
        Some(code) => api.with_code(code),
        None => api,
    }
}

fn requested_specs(keys: Option<&str>) -> Result<Vec<&'static SettingSpec>, ApiError> {
    let Some(keys) = keys else {
        return Ok(settings_registry::REGISTRY.iter().collect());
    };
    keys.split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(|key| settings_registry::require(key).map_err(settings_error))
        .collect()
}

fn one(settings: &Settings, spec: &'static SettingSpec) -> Result<SettingProvenance, ApiError> {
    settings
        .provenance(&[spec])
        .map_err(settings_error)?
        .pop()
        .ok_or_else(|| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "missing provenance"))
}

pub(crate) async fn get_checkout_settings(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<SettingsQuery>,
) -> Result<Json<SettingsView>, ApiError> {
    let specs = requested_specs(query.keys.as_deref())?;
    let (_, settings) = scoped_settings(&state, &reference)?;
    let settings = settings.provenance(&specs).map_err(settings_error)?;
    Ok(Json(SettingsView { settings }))
}

/// What a feature route observes before its write, to judge its side effects afterwards.
enum Before {
    None,
    TimeZone(Option<String>),
    WorkFocus(Option<Vec<String>>),
    MilestoneThresholds(RollupThresholds),
    Automation,
}

fn before_write(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    settings: &Settings,
    key: &str,
) -> Before {
    if key == hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING {
        state.watch_checkout_repository(checkout);
        return Before::WorkFocus(
            settings
                .milestone_focus()
                .ok()
                .map(|focus| focus.ids().to_vec()),
        );
    }
    if key == project_time_zone::TIME_ZONE_SETTING {
        // As the time-zone route: a baseline before the change, even when no UI opened it.
        state.watch_checkout_repository(checkout);
        return Before::TimeZone(
            project_time_zone::project_time_zone(settings)
                .ok()
                .map(|zone| zone.name),
        );
    }
    if key == hotsheet_ticketing::automation::SETTING
        || key == hotsheet_ticketing::automation_built_ins::SETTING
        || key == hotsheet_ticketing::AUTO_GROUP_NEW_TICKETS_SETTING
    {
        // A baseline before the write, so the settings watch sees the change (HS2-PV2F9H).
        state.watch_checkout_repository(checkout);
        return Before::Automation;
    }
    if key == THRESHOLDS_SETTING {
        state.watch_checkout_repository(checkout);
        return Before::MilestoneThresholds(
            settings.milestone_rollup_thresholds().unwrap_or_default(),
        );
    }
    Before::None
}

/// The feature routes' side effects after a write, from the new effective value.
fn after_write(
    state: &AppState,
    reference: &str,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    settings: &Settings,
    key: &str,
    before: Before,
) -> Result<(), ApiError> {
    if key == hotsheet_ticketing::TRASH_CLEANUP_DAYS_SETTING {
        // "Apply now" (HS2-KPD942): a shorter effective retention purges what it now covers.
        let days = settings.trash_cleanup_days().map_err(settings_error)?;
        crate::routes::checkout_tickets::purge_checkout_trash_past(state, reference, days)?;
    }
    let changed = match before {
        Before::TimeZone(before) => {
            let after = project_time_zone::project_time_zone(settings)
                .map_err(settings_error)?
                .name;
            before.as_deref() != Some(after.as_str())
        }
        Before::WorkFocus(before) => {
            before
                != settings
                    .milestone_focus()
                    .ok()
                    .map(|focus| focus.ids().to_vec())
        }
        Before::MilestoneThresholds(before) => {
            before != settings.milestone_rollup_thresholds().unwrap_or_default()
        }
        Before::Automation => {
            state.announce_automation_settings_changed(checkout);
            false
        }
        Before::None => false,
    };
    if changed {
        state.announce_milestone_settings_changed(checkout);
    }
    if key == hotsheet_ticketing::setup_refresh::SETTING {
        // HS2-K99RB5: forget a denial, and withdraw a waiting card once Ask no longer applies.
        let mode = settings.refresh_on_open().map_err(settings_error)?;
        crate::routes::setup_refresh_permissions::setting_changed(state, &checkout.id, mode);
    }
    Ok(())
}

pub(crate) async fn put_checkout_setting(
    State(state): State<AppState>,
    Path((reference, key)): Path<(String, String)>,
    Json(write): Json<SettingWrite>,
) -> Result<Json<SettingProvenance>, ApiError> {
    let spec = settings_registry::require(&key).map_err(settings_error)?;
    let (checkout, settings) = scoped_settings(&state, &reference)?;
    let before = before_write(&state, &checkout, &settings, spec.key);
    settings
        .set_registered(spec.key, write.value, write.scope)
        .map_err(settings_error)?;
    after_write(&state, &reference, &checkout, &settings, spec.key, before)?;
    Ok(Json(one(&settings, spec)?))
}

pub(crate) async fn delete_checkout_setting(
    State(state): State<AppState>,
    Path((reference, key)): Path<(String, String)>,
    Query(reset): Query<SettingReset>,
) -> Result<Json<SettingProvenance>, ApiError> {
    let spec = settings_registry::require(&key).map_err(settings_error)?;
    let (checkout, settings) = scoped_settings(&state, &reference)?;
    let before = before_write(&state, &checkout, &settings, spec.key);
    settings
        .unset_registered(spec.key, reset.scope)
        .map_err(settings_error)?;
    after_write(&state, &reference, &checkout, &settings, spec.key, before)?;
    Ok(Json(one(&settings, spec)?))
}
