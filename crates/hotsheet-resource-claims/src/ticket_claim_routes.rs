//! HS2-JZ7RG9: the provider process-claim routes the server and the serverless MCP backend
//! share (`docs/36-resource-claims.md` §36.18).
//!
//! - `GET  /checkouts/{checkout}/providers/{connection}/tickets/{native}/process-claim[?worker=]`
//! - `POST /checkouts/{checkout}/providers/{connection}/tickets/{native}/process-claim/{claim|renew|release}`
//!   with `{ "worker": "...", "label": "...", "lease_minutes": 30 }`
//!
//! Both surfaces resolve the checkout to its project root and answer through
//! [`answer`] over [`TicketClaims`], so their JSON is identical. Answers carry the holder
//! label, never a worker id or renewal token.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::http_status as claim_http_status;
use crate::ticket_claims::{TicketClaimError, TicketClaims};

/// The route segment under a provider ticket.
pub const PROCESS_CLAIM_SEGMENT: &str = "process-claim";
/// The lease when a request names none, as for local ticket claims.
pub const DEFAULT_LEASE_MINUTES: u64 = 30;
/// The longest lease a request may ask for, as for local ticket claims.
pub const MAX_LEASE_MINUTES: u64 = 1440;

/// One write a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketClaimAction {
    Claim,
    Renew,
    Release,
}

impl TicketClaimAction {
    pub fn parse(action: &str) -> Option<Self> {
        match action {
            "claim" => Some(Self::Claim),
            "renew" => Some(Self::Renew),
            "release" => Some(Self::Release),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claim => "claim",
            Self::Renew => "renew",
            Self::Release => "release",
        }
    }
}

/// The body of a write.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TicketClaimRequest {
    #[serde(default)]
    pub worker: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub lease_minutes: Option<u64>,
}

/// A provider process-claim route split into its still percent-encoded parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TicketClaimRoute<'a> {
    pub checkout: &'a str,
    pub connection: &'a str,
    pub native_id: &'a str,
    /// `None` for the status read.
    pub action: Option<&'a str>,
}

/// Split `/checkouts/{c}/providers/{conn}/tickets/{native}/process-claim[/{action}]`.
pub fn route(path: &str) -> Option<TicketClaimRoute<'_>> {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let (checkout, connection, native_id, action) = match parts.as_slice() {
        [
            "checkouts",
            checkout,
            "providers",
            connection,
            "tickets",
            native,
            segment,
        ] if *segment == PROCESS_CLAIM_SEGMENT => (*checkout, *connection, *native, None),
        [
            "checkouts",
            checkout,
            "providers",
            connection,
            "tickets",
            native,
            segment,
            action,
        ] if *segment == PROCESS_CLAIM_SEGMENT => (*checkout, *connection, *native, Some(*action)),
        _ => return None,
    };
    [checkout, connection, native_id]
        .iter()
        .all(|part| !part.is_empty())
        .then_some(TicketClaimRoute {
            checkout,
            connection,
            native_id,
            action,
        })
}

/// The HTTP status a surface answers a ticket-claim error with.
pub fn http_status(error: &TicketClaimError) -> u16 {
    match error {
        TicketClaimError::Unsupported { .. } => 501,
        TicketClaimError::MilestoneFocus { .. } => 409,
        TicketClaimError::Held { .. }
        | TicketClaimError::Conflict { .. }
        | TicketClaimError::NotHeld { .. } => 409,
        TicketClaimError::Lost { .. } => 410,
        TicketClaimError::Backend(error) => claim_http_status(error),
    }
}

/// Why a request was malformed.
fn invalid(message: &str) -> TicketClaimError {
    TicketClaimError::Backend(crate::ClaimError::Invalid(message.to_owned()))
}

fn lease(minutes: Option<u64>) -> Result<Duration, TicketClaimError> {
    let minutes = minutes.unwrap_or(DEFAULT_LEASE_MINUTES);
    if !(1..=MAX_LEASE_MINUTES).contains(&minutes) {
        return Err(invalid("lease_minutes must be between 1 and 1440"));
    }
    Ok(Duration::from_secs(minutes * 60))
}

/// The status of `(connection, native_id)`, marking `worker`'s own claim when given.
pub fn status(
    claims: &TicketClaims,
    connection: &str,
    native_id: &str,
    worker: Option<&str>,
) -> Result<Value, TicketClaimError> {
    let worker = worker.map(str::trim).filter(|worker| !worker.is_empty());
    let status = claims.status(connection, native_id, worker)?;
    Ok(serde_json::to_value(status).unwrap_or(Value::Null))
}

/// Serve one write. Claim and renew answer the ticket's status; release answers
/// `{ connection_id, native_id, released }`, where `released` says a live claim ended.
pub fn answer(
    claims: &TicketClaims,
    connection: &str,
    native_id: &str,
    action: TicketClaimAction,
    request: &TicketClaimRequest,
) -> Result<Value, TicketClaimError> {
    let worker = request.worker.trim();
    if worker.is_empty() {
        return Err(invalid("worker is required"));
    }
    let status = match action {
        TicketClaimAction::Claim => claims.claim(
            connection,
            native_id,
            worker,
            request.label.as_deref(),
            lease(request.lease_minutes)?,
        )?,
        TicketClaimAction::Renew => {
            claims.renew(connection, native_id, worker, lease(request.lease_minutes)?)?
        }
        TicketClaimAction::Release => {
            let released = claims.release(connection, native_id, worker)?;
            return Ok(json!({
                "connection_id": connection,
                "native_id": native_id,
                "released": released,
            }));
        }
    };
    Ok(serde_json::to_value(status).unwrap_or(Value::Null))
}

#[cfg(test)]
#[path = "ticket_claim_routes_tests.rs"]
mod tests;
