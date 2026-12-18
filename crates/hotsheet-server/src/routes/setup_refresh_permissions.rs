//! HS2-K99RB5: the "ask first" project-open setup refresh, through this server's
//! permission bridge (`docs/05` §5.7).
//!
//! When the effective `ai_setup.refresh_on_open` setting is `ask`, opening a project plans
//! the refresh of its generated AI-tool files without writing. A plan that would change
//! files is shown as the ordinary permission card with the `setup_refresh` requester kind
//! and no waiter, listing the files. `POST /permissions/{id}` routes the answer here:
//!
//! - **Allow** plans again and applies only when the plan still matches the one shown, so a
//!   person never allows bytes they were not shown; a changed plan asks again.
//! - **Deny** writes nothing and keeps that exact update quiet until it changes, the setting
//!   changes, or this server restarts.
//!
//! One card per checkout: a repeated open with the same update adds nothing, and a changed
//! update replaces the waiting card. Changing the setting away from Ask withdraws it.

use crate::api_error::ApiError;
use crate::routes::checkouts::{SetupRefreshInputs, publish_setup_refusal, report_setup_removals};
use crate::{AppState, ChangeEvent};
use axum::http::StatusCode;
use hotsheet_sync::LockExt;

/// The connection id a setup refresh request is raised on: one per checkout.
fn connection(checkout_id: &str) -> String {
    format!("setup-refresh:{checkout_id}")
}

/// The card's one-line action.
fn summary(files: usize) -> String {
    if files == 1 {
        "Update 1 generated AI tool file".into()
    } else {
        format!("Update {files} generated AI tool files")
    }
}

fn project_label(checkout: &hotsheet_ticketing::checkouts::Checkout) -> String {
    if !checkout.alias.trim().is_empty() {
        return checkout.alias.clone();
    }
    std::path::Path::new(&checkout.root)
        .file_name()
        .map_or_else(
            || checkout.root.clone(),
            |name| name.to_string_lossy().into(),
        )
}

/// Plan the refresh, holding a tool whose config setup refuses (reported in the inbox as
/// the automatic refresh does). `None` when a refusal stopped the plan.
fn plan(
    state: &AppState,
    checkout_id: &str,
    inputs: &SetupRefreshInputs,
) -> Option<hotsheet_plugins::SetupPlan> {
    let mut held = std::collections::HashSet::new();
    loop {
        match hotsheet_plugins::plan_refresh_setup_holding(
            &inputs.store,
            &inputs.project,
            inputs.enabled.as_ref(),
            &inputs.plugin_dirs,
            &held,
        ) {
            Ok(plan) => return Some(plan),
            Err(error) => {
                if !publish_setup_refusal(state, checkout_id, &error, &mut held) {
                    return None;
                }
            }
        }
    }
}

/// The project-open refresh in Ask mode: show a card when the plan would change files.
pub(crate) fn ask(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    inputs: &SetupRefreshInputs,
) {
    let Some(plan) = plan(state, &checkout.id, inputs) else {
        return;
    };
    show(state, checkout, &plan);
}

/// Show `plan` as the checkout's card, unless it changes nothing or that exact update was
/// denied. A current project settles a card left from an earlier update.
fn show(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    plan: &hotsheet_plugins::SetupPlan,
) {
    if plan.is_noop() {
        withdraw(state, &checkout.id, "current");
        return;
    }
    let fingerprint = plan.fingerprint();
    if state
        .setup_refresh_denied
        .lock_or_recover()
        .get(&checkout.id)
        .is_some_and(|denied| *denied == fingerprint)
    {
        return;
    }
    let files: Vec<String> = plan
        .changes
        .iter()
        .map(|change| change.path.clone())
        .collect();
    let ask = hotsheet_aitools::SetupRefreshAsk {
        checkout_id: checkout.id.clone(),
        project_label: project_label(checkout),
        files,
        fingerprint,
    };
    if let Some((_, Some(replaced))) = state.permissions.enqueue_setup_refresh(
        format!("checkout:{}", checkout.id),
        connection(&checkout.id),
        summary(ask.files.len()),
        ask,
    ) {
        resolved_event(state, &replaced, "replaced");
    }
}

/// Settle the checkout's waiting card, if any, as `reason` (the setting left Ask, or the
/// project became current without it).
pub(crate) fn withdraw(state: &AppState, checkout_id: &str, reason: &str) {
    if let Some(request) = state
        .permissions
        .settle_setup_refresh(None, Some(checkout_id))
    {
        resolved_event(state, &request, reason);
    }
}

/// HS2-K99RB5: the setting for this checkout changed. A denial is forgotten, so asking
/// again asks; a card is withdrawn when the effective mode is no longer Ask.
pub(crate) fn setting_changed(
    state: &AppState,
    checkout_id: &str,
    mode: hotsheet_ticketing::setup_refresh::RefreshOnOpen,
) {
    state
        .setup_refresh_denied
        .lock_or_recover()
        .remove(checkout_id);
    if mode != hotsheet_ticketing::setup_refresh::RefreshOnOpen::Ask {
        withdraw(state, checkout_id, "withdrawn");
    }
}

/// The ordinary nudge that moves a card into Notifications history.
fn resolved_event(state: &AppState, request: &hotsheet_aitools::PermissionRequest, decision: &str) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: request.project.clone(),
        kind: "permission_resolved".to_string(),
        id: request.id.to_string(),
        slug: String::new(),
        message: Some(decision.into()),
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

/// Whether the bridge request with this id is a setup refresh request.
pub(crate) fn pending_setup_refresh(
    state: &AppState,
    id: u64,
) -> Option<hotsheet_aitools::PermissionRequest> {
    state
        .permissions
        .pending()
        .into_iter()
        .find(|request| request.id == id && request.setup_refresh.is_some())
}

/// `POST /permissions/{id}` for a setup refresh request: Allow (`allow`/`once`) or Deny
/// (`deny`/`once`). AI-session and remembered answers do not apply to it.
pub(crate) async fn resolve(
    state: &AppState,
    request: hotsheet_aitools::PermissionRequest,
    decision: hotsheet_aitools::PermissionDecision,
    scope: hotsheet_aitools::PermissionScope,
    reviewed: bool,
) -> Result<String, ApiError> {
    use hotsheet_aitools::{PermissionDecision as D, PermissionScope as S};
    if scope != S::Once || reviewed {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "an AI tool setup refresh is allowed or denied once",
        ));
    }
    let Some(ask) = request.setup_refresh.clone() else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "no pending setup refresh request",
        ));
    };
    // Only the first answer settles the card; a repeated answer finds nothing to do.
    if state
        .permissions
        .settle_setup_refresh(Some(request.id), None)
        .is_none()
    {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "the setup refresh request was already answered",
        ));
    }
    match decision {
        D::Deny => {
            state
                .setup_refresh_denied
                .lock_or_recover()
                .insert(ask.checkout_id.clone(), ask.fingerprint.clone());
            resolved_event(state, &request, "deny:once");
        }
        D::Allow => {
            state
                .setup_refresh_denied
                .lock_or_recover()
                .remove(&ask.checkout_id);
            resolved_event(state, &request, "allow:once");
            let checkout = state
                .checkout_registry
                .resolve(&ask.checkout_id)
                .map_err(|error| ApiError::new(StatusCode::NOT_FOUND, error.to_string()))?;
            let state = state.clone();
            tokio::task::spawn_blocking(move || apply_allowed(&state, &checkout, &ask.fingerprint))
                .await
                .map_err(|error| {
                    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                })?;
        }
    }
    Ok(request.connection)
}

/// Apply the allowed update when the project still plans exactly it; otherwise show the
/// new plan (or nothing, when the project became current meanwhile).
fn apply_allowed(
    state: &AppState,
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    allowed: &str,
) {
    let inputs = SetupRefreshInputs::of(state, checkout);
    let Some(plan) = plan(state, &checkout.id, &inputs) else {
        return;
    };
    if plan.is_noop() {
        return;
    }
    if plan.fingerprint() != allowed {
        show(state, checkout, &plan);
        return;
    }
    match hotsheet_plugins::apply_setup_plan(plan) {
        Ok(report) => report_setup_removals(state, &checkout.id, &report.removed),
        Err(error) => {
            publish_setup_refusal(
                state,
                &checkout.id,
                &error,
                &mut std::collections::HashSet::new(),
            );
        }
    }
}
