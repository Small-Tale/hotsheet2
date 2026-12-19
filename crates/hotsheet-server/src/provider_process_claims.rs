//! Checkout-qualified process claims for provider tickets (HS2-JZ7RG9, `docs/36` §36.18).
//!
//! The routes resolve the checkout to its project root and answer through the shared
//! `hotsheet_resource_claims::ticket_claim_routes` adapter over
//! `hotsheet_resource_claims::ticket_claims`, the same workflow as `hotsheet-cli claim
//! --connection` and the serverless MCP backend, keyed by the qualified
//! `(connection_id, native_id)` and served by the connection's bound claim backend. A
//! connection bound to no backend answers `501 unsupported`, naming the bind command.
//!
//! After each answer, this machine's claims on the ticket are reconciled with its live
//! holder. A claim another holder now has is pushed to the live terminal whose claim worker
//! lost it, the same way lost Git claims are pushed (HS2-1639Q0). One whose session is not
//! reachable stays pending for MCP workers' `/claim-conflicts` reads and the next route call.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use hotsheet_resource_claims::ticket_claim_routes::{self, TicketClaimAction, TicketClaimRequest};
use hotsheet_resource_claims::ticket_claims::{
    ProcessClaimLoss, TicketClaimDisplay, TicketClaimError, TicketClaims, loss_message,
};
use hotsheet_ticketing::claim_gate::ClaimStanding;
use hotsheet_ticketing::wire::ApiTicket;
use serde_json::Value;

use crate::AppState;
use crate::api_error::ApiError;
use crate::claim_conflict_push::{ServerReach, SessionReach};
use crate::events::ChangeEvent;
use crate::routes::checkouts::checkout_lookup_error;
use crate::routes::terminals;

/// The change-event kind a provider process claim write emits.
pub const CHANGED_KIND: &str = "process_claim_changed";

#[cfg(test)]
#[path = "provider_process_claims_tests.rs"]
mod tests;

fn error(error: &TicketClaimError) -> ApiError {
    ApiError::new(
        StatusCode::from_u16(ticket_claim_routes::http_status(error))
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        format!("{}: {error}", error.code()),
    )
    .with_code(error.code())
}

/// The checkout's id and root, and the workflow over its project registry.
fn scoped(state: &AppState, checkout: &str) -> Result<(String, PathBuf, TicketClaims), ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(checkout)
        .map_err(checkout_lookup_error)?;
    let root = PathBuf::from(&checkout.root);
    let claims = TicketClaims::open(state.machine_home(), Some(&root));
    Ok((checkout.id, root, claims))
}

/// The event names the checkout, the connection and the native id only: no worker id,
/// holder label or provider text.
fn emit_changed(state: &AppState, checkout: &str, connection_id: &str, native_id: &str) {
    state.emit(ChangeEvent {
        cursor: None,
        store: checkout.to_owned(),
        kind: CHANGED_KIND.into(),
        id: connection_id.to_owned(),
        slug: native_id.to_owned(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    });
}

/// Push each pending loss to the live terminal of the worker that lost it and acknowledge
/// the ones delivered. Returns how many sessions were told.
pub fn deliver(claims: &TicketClaims, reach: &dyn SessionReach) -> usize {
    let Ok(pending) = claims.pending_losses() else {
        return 0;
    };
    if pending.is_empty() {
        return 0;
    }
    let sessions = reach.sessions();
    let mut told: Vec<ProcessClaimLoss> = Vec::new();
    for loss in &pending {
        let Some((terminal, _)) = sessions.iter().find(|(_, worker)| *worker == loss.worker) else {
            continue;
        };
        if reach.push(terminal, &loss_message(loss)).is_ok() {
            told.push(loss.clone());
        }
    }
    let _ = claims.acknowledge(&told); // reason: an unacknowledged loss is told again, never lost
    told.len()
}

/// Reconcile this machine's claims on the ticket, then tell the losing sessions of the
/// checkout's project. Reconciling is best effort: an unreachable backend tells no one now.
async fn tell_losers(
    state: &AppState,
    root: &FsPath,
    claims: &TicketClaims,
    connection_id: &str,
    native_id: &str,
) {
    let _ = claims.reconcile(connection_id, native_id); // reason: best effort; the next call retries
    if claims
        .pending_losses()
        .map_or(true, |pending| pending.is_empty())
    {
        return;
    }
    let Some(workers) = terminals::terminal_workers(state).await else {
        return;
    };
    let reach = ServerReach {
        state,
        project: root,
        workers,
    };
    deliver(claims, &reach);
}

/// `GET /checkouts/{checkout}/providers/{connection_id}/tickets/{id}/process-claim`:
/// the ticket's holder, marking `?worker=`'s own claim.
pub(crate) async fn get_process_claim(
    State(state): State<AppState>,
    Path((checkout, connection_id, native_id)): Path<(String, String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let (_, root, claims) = scoped(&state, &checkout)?;
    let answer = ticket_claim_routes::status(
        &claims,
        &connection_id,
        &native_id,
        query.get("worker").map(String::as_str),
    )
    .map_err(|e| error(&e))?;
    tell_losers(&state, &root, &claims, &connection_id, &native_id).await;
    Ok(Json(answer))
}

/// `POST /checkouts/{checkout}/providers/{connection_id}/tickets/{id}/process-claim/{action}`
/// with `{ worker, label?, lease_minutes? }`, where `action` is `claim`, `renew` or `release`.
pub(crate) async fn post_process_claim(
    State(state): State<AppState>,
    Path((checkout, connection_id, native_id, action)): Path<(String, String, String, String)>,
    Json(request): Json<TicketClaimRequest>,
) -> Result<Json<Value>, ApiError> {
    let action = TicketClaimAction::parse(&action).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "unknown process-claim action (claim, renew, or release)",
        )
    })?;
    let (checkout_id, root, claims) = scoped(&state, &checkout)?;
    let result = ticket_claim_routes::answer(&claims, &connection_id, &native_id, action, &request);
    // A refused renew may have recorded a loss or conflict, which changes what readers see.
    let changed = match &result {
        Ok(_) => true,
        Err(e) => matches!(
            e,
            TicketClaimError::Lost { .. } | TicketClaimError::Conflict { .. }
        ),
    };
    if changed {
        emit_changed(&state, &checkout_id, &connection_id, &native_id);
    }
    tell_losers(&state, &root, &claims, &connection_id, &native_id).await;
    result.map(Json).map_err(|e| error(&e))
}

/// HS2-JZ7RG9: the named workers' lost provider claims on this machine, each told once
/// (the `/claim-conflicts` answer's `process_claim_conflicts`).
/// Claim records are per machine, so the answer does not depend on the checkout.
pub(crate) fn take_notices(
    state: &AppState,
    workers: &[&str],
) -> Vec<hotsheet_resource_claims::ticket_claims::ProcessClaimNotice> {
    if workers.is_empty() {
        return Vec::new();
    }
    TicketClaims::open(state.machine_home(), None)
        .take_notices(workers)
        .unwrap_or_default()
}

/// HS2-T0ENZG: the process claims the web ticket views show for `native_ids` of a
/// provider connection, read through the same `ticket_claims` workflow as the routes (one
/// backend read per call). Empty for an unbound connection, and for a backend that cannot
/// be read: the claim display never fails a ticket read.
pub(crate) fn ticket_view_claims(
    state: &AppState,
    checkout_root: &FsPath,
    connection_id: &str,
    native_ids: &[&str],
) -> BTreeMap<String, TicketClaimDisplay> {
    if native_ids.is_empty() {
        return BTreeMap::new();
    }
    match TicketClaims::open(state.machine_home(), Some(checkout_root))
        .display(connection_id, native_ids)
    {
        Ok(found) => found.unwrap_or_default(),
        Err(error) => {
            tracing::warn!(
                connection = connection_id,
                %error,
                "provider process claims could not be read for the ticket views"
            );
            BTreeMap::new()
        }
    }
}

/// HS2-T0ENZG: show a provider ticket's process claim in the claim fields a Markdown
/// ticket's claim fills, so every view keeps one claim indicator: the readable holder,
/// the backend's expiry, and `claim_standing` for a provisional claim or a claim this
/// machine lost.
pub(crate) fn apply_ticket_view_claim(ticket: &mut ApiTicket, display: &TicketClaimDisplay) {
    if let (Some(holder), Some(expires_at)) = (&display.holder, &display.expires_at) {
        ticket.claimed_by = Some(holder.clone());
        ticket.worker_label = Some(holder.clone());
        ticket.claim_lease_expires_at = Some(expires_at.clone());
    }
    if let Some(lost) = &display.lost {
        ticket.claim_standing = Some(ClaimStanding::Lost {
            worker: lost.worker.clone(),
            holder: lost.holder.clone(),
            holder_confirmed: None,
            detected_at: lost.detected_at.clone(),
        });
    } else if display.provisional && display.holder.is_some() {
        ticket.claim_standing = Some(ClaimStanding::Provisional);
    }
}
