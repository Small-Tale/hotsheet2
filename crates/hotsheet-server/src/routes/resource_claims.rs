//! HS2-FMHH9Y: resource-claim routes over the one shared `ClaimService` workflow
//! (`docs/36-resource-claims.md` §36.10).
//!
//! Two authorities reach these handlers. The `/resource-claims/...` routes sit behind the
//! server's ordinary authentication, and so does their project-scoped form,
//! `/checkouts/{reference}/resource-claims/...` (HS2-DJY6D4), which also consults the checkout's
//! project registry. The `/resource-claim-token/...` routes sit outside
//! it and accept a renewal token as the only credential; they can renew or release that
//! token's own claim and do nothing else.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::{
    Extension, Json,
    body::Bytes,
    extract::{ConnectInfo, OriginalUri, Path, State},
    http::{
        HeaderMap, StatusCode,
        header::{AUTHORIZATION, RETRY_AFTER},
    },
    response::{IntoResponse, Response},
};
use hotsheet_resource_claims::{
    ClaimError, ClaimService, MAX_RENEWAL_TOKEN_LEN, TOKEN_ROUTE_PREFIX, checkout_path, http_status,
};
use serde_json::Value;
use tokio::sync::{Semaphore, oneshot};

use crate::routes::checkouts::checkout_lookup_error;
use crate::{AppState, api_error::ApiError};

/// The longest one request parks. A client with a later deadline asks again at once, so
/// this is a long poll and never a fixed-interval one.
pub(crate) const MAX_REQUEST_WAIT: Duration = Duration::from_secs(55);
/// Most requests parked on a claim at the same time; each holds one blocking-pool thread.
pub(crate) const MAX_PARKED: usize = 64;

static PARKED: Semaphore = Semaphore::const_new(MAX_PARKED);

fn service(state: &AppState) -> ClaimService {
    ClaimService::new(state.machine_home()).with_max_wait(MAX_REQUEST_WAIT)
}

/// The workflow and the `/resource-claims/...` path one request runs. A
/// `/checkouts/{reference}/resource-claims/...` request (HS2-DJY6D4) also consults that checkout's
/// project registry, whose bindings win over the machine's: the checkout root is the project, as
/// `hotsheet-cli resource --project <checkout root>` resolves it, so every surface reaches the same
/// backend for a project-bound namespace.
fn scoped(
    state: &AppState,
    params: &HashMap<String, String>,
    path: &str,
) -> Result<(ClaimService, String), ApiError> {
    let machine = service(state);
    let Some(reference) = params.get("reference") else {
        return Ok((machine, path.to_owned()));
    };
    let (_, claim_path) = checkout_path(path).ok_or_else(|| {
        error(ClaimError::Unsupported(
            "no such resource-claim route".into(),
        ))
    })?;
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(checkout_lookup_error)?;
    Ok((
        machine.with_project(PathBuf::from(&checkout.root)),
        claim_path.to_owned(),
    ))
}

fn error(error: ClaimError) -> ApiError {
    ApiError::new(
        StatusCode::from_u16(http_status(&error)).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        format!("{}: {error}", error.code()),
    )
    .with_code(error.code())
}

/// `GET /resource-claims/{namespace}` and `GET /resource-claims/{namespace}/{resource}`, and
/// their `/checkouts/{reference}` forms.
pub(crate) async fn read(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    OriginalUri(uri): OriginalUri,
) -> Result<Json<Value>, ApiError> {
    let (service, path) = scoped(&state, &params, uri.path())?;
    service
        .request("GET", &path, &Value::Null)
        .map(Json)
        .map_err(error)
}

/// `POST /resource-claims/{namespace}/{resource}/renew|release`: the renewal token in
/// the body must be for the resource in the path.
pub(crate) async fn write(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    OriginalUri(uri): OriginalUri,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let (service, path) = scoped(&state, &params, uri.path())?;
    service
        .request("POST", &path, &body)
        .map(Json)
        .map_err(error)
}

/// `POST /resource-claims/{namespace}/{resource}/acquire|wait`: may park until the
/// backend signals a release or the holder's lease lapses.
pub(crate) async fn park(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    OriginalUri(uri): OriginalUri,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    // The grant's backend is chosen before parking; a disconnect releases through the same one.
    let (service, path) = scoped(&state, &params, uri.path())?;
    let waits = body.get("wait_ms").is_some_and(|wait| !wait.is_null());
    let permit = if waits {
        Some(PARKED.try_acquire().map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("capacity: {MAX_PARKED} requests are already waiting on resource claims"),
            )
            .with_code("capacity")
        })?)
    } else {
        None
    };
    let (answer, received) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let result = service.request("POST", &path, &body);
        if let Err(Ok(unclaimed)) = answer.send(result) {
            // The client went away while this request was parked. A grant nobody
            // received would hold the resource for its whole lease; end it now.
            if let Some(token) = unclaimed.get("renewal_token").and_then(Value::as_str) {
                let _ = service.release(token, None);
            }
        }
    });
    let result = received.await;
    drop(permit);
    result
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "claim task failed"))?
        .map(Json)
        .map_err(error)
}

/// `POST /resource-claim-token/renew|release`, authorized by
/// `Authorization: Bearer <renewal token>` alone. Nothing but the token's own claim is
/// readable or writable here.
///
/// The route is unauthenticated by design, so each peer has a failure budget
/// ([`crate::token_throttle`], HS2-JFEMAR): a peer that has failed too often in the window is
/// answered `429 rate_limited` with `Retry-After` before its token is even read, and the work
/// of checking a token runs on the blocking pool so a flood cannot hold up the async runtime.
pub(crate) async fn token(
    State(state): State<AppState>,
    Path(action): Path<String>,
    peer: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let peer_ip = peer.map_or(
        IpAddr::from([0, 0, 0, 0]),
        |Extension(ConnectInfo(addr))| addr.ip(),
    );
    if let Err(retry_after) = state.token_failures.check(peer_ip, Instant::now()) {
        let seconds = retry_after.as_secs().max(1);
        let body = serde_json::json!({
            "error": format!("rate_limited: too many failed attempts from this address; retry in {seconds} s"),
            "code": "rate_limited",
            "retry_after_seconds": seconds,
        });
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            [(RETRY_AFTER, seconds.to_string())],
            Json(body),
        )
            .into_response());
    }
    let unauthorized = || {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "token_invalid: present the renewal token as an Authorization bearer",
        )
        .with_code("token_invalid")
    };
    let presented = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty() && token.len() <= MAX_RENEWAL_TOKEN_LEN);
    let Some(presented) = presented else {
        state.token_failures.failed(peer_ip, Instant::now());
        return Err(unauthorized());
    };
    // Only the documented field crosses from the body; a body can never name a token.
    let mut request = serde_json::Map::new();
    if !body.is_empty() {
        let parsed: Value = serde_json::from_slice(&body)
            .map_err(|_| error(ClaimError::Invalid("body must be JSON".into())))?;
        if let Some(duration) = parsed.get("duration_ms") {
            request.insert("duration_ms".into(), duration.clone());
        }
    }
    request.insert("renewal_token".into(), presented.into());
    let claims = service(&state);
    let path = format!("{TOKEN_ROUTE_PREFIX}/{action}");
    let answer =
        tokio::task::spawn_blocking(move || claims.request("POST", &path, &Value::Object(request)))
            .await
            .map_err(|_| {
                error(ClaimError::Storage(std::io::Error::other(
                    "the claim worker stopped",
                )))
            })?;
    match answer {
        Ok(value) => Ok(Json(value).into_response()),
        Err(failure) => {
            // A token that does not match is a failed guess; an expired one proved the token.
            if matches!(failure, ClaimError::TokenInvalid | ClaimError::NotHolder) {
                state.token_failures.failed(peer_ip, Instant::now());
            }
            Err(error(failure))
        }
    }
}
