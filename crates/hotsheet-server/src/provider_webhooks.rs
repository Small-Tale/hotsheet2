//! Authenticated Jira and GitLab issue invalidations (HS2-J3N1TR).
//!
//! The same contract as GitHub (HS2-SGQ183): a delivery is authenticated against
//! the bound source's own key, names only an issue identity, and prompts an
//! authoritative re-read before a `changed`/`deleted` event enters the replayable
//! cursor ring. No timer reads the provider; a delivery is the only trigger.

use crate::github_webhooks::{
    DeliveryReservation, WebhookReceipt, WebhookSetup, hook_secret, linked_checkouts,
};
use crate::routes::providers::{connection_credential_error, provider_detail_from_read};
use crate::{ApiError, AppState, ChangeEvent};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use hotsheet_extsync::{ProviderWebhook, ProviderWebhookError};
use hotsheet_ticketing::{
    ProviderConfigRegistry, ProviderConnection, ProviderError, ProviderIdentity, ProviderKind,
};
use time::OffsetDateTime;

/// Jira's admin-webhook events, as named in its webhook configuration.
const JIRA_EVENTS: &[&str] = &[
    "jira:issue_created",
    "jira:issue_updated",
    "jira:issue_deleted",
    "comment_created",
    "comment_updated",
    "comment_deleted",
];
/// GitLab's project hook triggers, as named by its Project webhooks API.
const GITLAB_EVENTS: &[&str] = &[
    "issues_events",
    "confidential_issues_events",
    "note_events",
    "confidential_note_events",
];

fn route_name(kind: ProviderKind) -> &'static str {
    if kind == ProviderKind::Jira {
        "jira"
    } else {
        "gitlab"
    }
}

fn label(kind: ProviderKind) -> &'static str {
    if kind == ProviderKind::Jira {
        "Jira"
    } else {
        "GitLab"
    }
}

fn signed_kind(connection: &ProviderConnection) -> Option<ProviderKind> {
    [ProviderKind::Jira, ProviderKind::GitLab]
        .into_iter()
        .find(|kind| connection.is_provider(*kind))
}

fn secret_ref(connection: &ProviderConnection) -> Option<&str> {
    connection
        .settings
        .pointer("/webhook/secret")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
}

fn verification_key(connection: &ProviderConnection, secret_ref: &str) -> String {
    format!("{}:{}:{secret_ref}", connection.id, connection.locator)
}

fn registry_unavailable(error: ProviderError) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// Whether the setup routes should use this module for `connection_id`.
pub(crate) fn is_signed_source(
    registry: &ProviderConfigRegistry,
    connection_id: &str,
) -> Result<bool, ApiError> {
    Ok(registry
        .load()
        .map_err(registry_unavailable)?
        .iter()
        .any(|item| item.id == connection_id && signed_kind(item).is_some()))
}

fn load(
    registry: &ProviderConfigRegistry,
    connection_id: &str,
    kind: Option<ProviderKind>,
) -> Result<ProviderConnection, ApiError> {
    registry
        .load()
        .map_err(registry_unavailable)?
        .into_iter()
        .find(|item| {
            item.id == connection_id
                && signed_kind(item).is_some_and(|found| kind.is_none_or(|kind| kind == found))
        })
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "provider source unavailable"))
}

pub(crate) fn setup(
    state: &AppState,
    registry: &ProviderConfigRegistry,
    connection_id: &str,
) -> Result<WebhookSetup, ApiError> {
    let connection = load(registry, connection_id, None)?;
    setup_from_connection(state, registry, &state.key_registry(), &connection)
}

fn setup_from_connection(
    state: &AppState,
    registry: &ProviderConfigRegistry,
    keys: &hotsheet_ticketing::KeyRegistry<impl hotsheet_ticketing::SecretStore>,
    connection: &ProviderConnection,
) -> Result<WebhookSetup, ApiError> {
    let kind = signed_kind(connection)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "provider source unavailable"))?;
    let reference = secret_ref(connection).map(str::to_owned);
    let mut resolved = None;
    if !connection.disabled
        && let Some(name) = reference.as_deref()
    {
        let read = hotsheet_extsync::ConnectionRead::capture(registry, connection, keys)
            .map_err(connection_credential_error)?;
        read.check().map_err(connection_credential_error)?;
        if !linked_checkouts(state, connection)?.is_empty() {
            resolved = hook_secret(&read, keys, name)?;
        }
    }
    let active = resolved.as_deref().is_some_and(|secret| {
        state.webhook_deliveries.verified(
            &verification_key(connection, reference.as_deref().unwrap_or_default()),
            secret.as_bytes(),
        )
    });
    Ok(WebhookSetup {
        path: format!("/webhooks/{}/{}", route_name(kind), connection.id),
        secret_ref: reference,
        events: if kind == ProviderKind::Jira {
            JIRA_EVENTS
        } else {
            GITLAB_EVENTS
        },
        content_type: "application/json",
        configured: resolved.is_some(),
        active,
    })
}

/// The HTTP half of the shared setup workflow; `provider-webhook-setup` is the CLI half.
pub(crate) fn configure_sync(
    state: &AppState,
    registry: &ProviderConfigRegistry,
    keys: &hotsheet_ticketing::KeyRegistry<impl hotsheet_ticketing::SecretStore>,
    connection_id: &str,
    secret_ref: &str,
) -> Result<WebhookSetup, ApiError> {
    let configured =
        hotsheet_extsync::configure_provider_webhook(registry, keys, connection_id, secret_ref)
            .map_err(|error| match error {
                hotsheet_extsync::WebhookSetupError::Provider(
                    ProviderError::UnknownConnection(_),
                ) => ApiError::new(StatusCode::NOT_FOUND, "provider source unavailable"),
                hotsheet_extsync::WebhookSetupError::Provider(ProviderError::Conflict {
                    message,
                    ..
                }) => ApiError::new(StatusCode::BAD_REQUEST, message),
                hotsheet_extsync::WebhookSetupError::KeyUnavailable => {
                    ApiError::new(StatusCode::BAD_REQUEST, "webhook key reference unavailable")
                }
                other => ApiError::new(StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
            })?;
    if configured.previous_ref.as_deref() != Some(secret_ref) {
        crate::github_webhooks::forget_connection(state, connection_id);
    }
    setup_from_connection(state, registry, keys, &configured.connection)
}

/// Truthful only after a signed delivery from this exact source and key value
/// was verified and re-read during the current server process.
pub(crate) fn watch_ready_with(
    state: &AppState,
    connection: &ProviderConnection,
    registry: &ProviderConfigRegistry,
    keys: &hotsheet_ticketing::KeyRegistry<impl hotsheet_ticketing::SecretStore>,
) -> bool {
    setup_from_connection(state, registry, keys, connection).is_ok_and(|setup| setup.active)
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
}

fn required<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, ApiError> {
    header(headers, name)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, format!("missing {name}")))
}

/// `POST /webhooks/jira/{connection_id}`: public, authenticated by the source's
/// own HMAC key, never by the local Hot Sheet bearer.
pub(crate) async fn receive_jira(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookReceipt>, ApiError> {
    receive(state, ProviderKind::Jira, connection_id, headers, body).await
}

/// `POST /webhooks/gitlab/{connection_id}`: public, authenticated by the source's
/// own secret token, never by the local Hot Sheet bearer.
pub(crate) async fn receive_gitlab(
    State(state): State<AppState>,
    Path(connection_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookReceipt>, ApiError> {
    receive(state, ProviderKind::GitLab, connection_id, headers, body).await
}

async fn receive(
    state: AppState,
    kind: ProviderKind,
    connection_id: String,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<WebhookReceipt>, ApiError> {
    tokio::task::spawn_blocking(move || {
        receive_sync(&state, kind, &connection_id, &headers, &body).map(Json)
    })
    .await
    .map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{} re-read task unavailable", label(kind)),
        )
    })?
}

fn receipt(state: &AppState, accepted: bool, duplicate: bool) -> WebhookReceipt {
    WebhookReceipt {
        accepted,
        duplicate,
        cursor: state.event_cursor(),
    }
}

fn authenticate(
    kind: ProviderKind,
    headers: &HeaderMap,
    secret: &[u8],
    body: &[u8],
) -> Result<(), ApiError> {
    let valid = if kind == ProviderKind::Jira {
        hotsheet_extsync::verify_jira_signature(secret, body, required(headers, "x-hub-signature")?)
    } else {
        hotsheet_extsync::verify_gitlab_token(secret, required(headers, "x-gitlab-token")?)
    };
    if valid {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid webhook signature",
        ))
    }
}

/// Jira's identifier and GitLab's `webhook-id` (legacy `Idempotency-Key`) stay the
/// same across retries, so a retried delivery is recognized as a duplicate.
fn delivery_id(kind: ProviderKind, headers: &HeaderMap) -> Result<String, ApiError> {
    let id = if kind == ProviderKind::Jira {
        required(headers, "x-atlassian-webhook-identifier")?
    } else {
        header(headers, "webhook-id")
            .or_else(|| header(headers, "idempotency-key"))
            .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "missing webhook-id"))?
    };
    if id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid delivery id",
        ));
    }
    Ok(id.to_owned())
}

fn parse(
    kind: ProviderKind,
    headers: &HeaderMap,
    body: &[u8],
    locator: &str,
) -> Result<Option<ProviderWebhook>, ApiError> {
    let parsed = if kind == ProviderKind::Jira {
        hotsheet_extsync::parse_jira_webhook(body, locator)
    } else {
        hotsheet_extsync::parse_gitlab_webhook(required(headers, "x-gitlab-event")?, body, locator)
    };
    parsed.map_err(|error| match error {
        ProviderWebhookError::OtherSource => ApiError::new(
            StatusCode::FORBIDDEN,
            "webhook project does not match source",
        ),
        ProviderWebhookError::Invalid(_) => {
            ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
        }
    })
}

/// An order-preserving revision: the authoritative update instant, then a note
/// fingerprint so a comment edit that leaves the issue time alone still counts.
fn revision(updated: OffsetDateTime, ticket: &hotsheet_ticketing::ApiTicket) -> (String, String) {
    use sha2::{Digest, Sha256};
    let mut notes = Sha256::new();
    for note in &ticket.notes {
        notes.update(note.id.as_bytes());
        notes.update([0]);
        notes.update(note.edited_at.as_bytes());
        notes.update([0]);
    }
    (
        format!("{:040}", updated.unix_timestamp_nanos().max(0)),
        format!("{:x}", notes.finalize()),
    )
}

fn emit(state: &AppState, connection_id: &str, kind: &str, id: String, slug: String) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: connection_id.to_owned(),
        kind: kind.into(),
        id,
        slug,
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

fn receive_sync(
    state: &AppState,
    kind: ProviderKind,
    connection_id: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<WebhookReceipt, ApiError> {
    let registry = state.provider_config();
    let keys = state.key_registry();
    let connection = load(&registry, connection_id, Some(kind))?;
    if connection.disabled {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "provider source unavailable",
        ));
    }
    let read = hotsheet_extsync::ConnectionRead::capture(&registry, &connection, &keys)
        .map_err(connection_credential_error)?;
    read.check().map_err(connection_credential_error)?;
    let reference = secret_ref(&connection)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "webhook not configured"))?;
    if linked_checkouts(state, &connection)?.is_empty() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "provider source is not linked to a checkout",
        ));
    }
    let secret = hook_secret(&read, &keys, reference)?
        .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "webhook key unavailable"))?;
    authenticate(kind, headers, secret.as_bytes(), body)?;
    let Some(delivered) = parse(kind, headers, body, &connection.locator)? else {
        read.check().map_err(connection_credential_error)?;
        return Ok(receipt(state, false, false));
    };
    let delivery_key = format!("{connection_id}:{}", delivery_id(kind, headers)?);
    if delivered
        .signed_updated_at
        .is_some_and(|at| at > OffsetDateTime::now_utc() + time::Duration::minutes(5))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "future issue update time",
        ));
    }
    read.check().map_err(connection_credential_error)?;
    let deliveries = &state.webhook_deliveries;
    if !deliveries.reserve(&delivery_key) {
        return Ok(receipt(state, false, true));
    }
    // Any early return below leaves the delivery retryable through this owner.
    let mut reservation = DeliveryReservation::new(deliveries, delivery_key);
    let provider = provider_detail_from_read(state, &read)?;
    read.check().map_err(connection_credential_error)?;
    let authoritative = provider.get(&delivered.native_id);
    read.check().map_err(connection_credential_error)?;
    let issue_key = format!("{connection_id}:{}", delivered.native_id);
    let ticket = match authoritative {
        Ok(ticket) => ticket,
        // Jira reports deletion; GitLab has no deletion hook, so its authoritative
        // 404 after any issue delivery is the removal signal.
        Err(ProviderError::NotFound { .. })
            if delivered.deleted || kind == ProviderKind::GitLab =>
        {
            crate::github_webhooks::mark_watch_verified(
                state,
                &connection,
                reference,
                secret.as_bytes(),
            );
            emit(
                state,
                connection_id,
                "deleted",
                delivered.native_id,
                issue_key,
            );
            reservation.commit();
            return Ok(receipt(state, true, false));
        }
        Err(ProviderError::NotFound { .. }) => {
            // A Jira edit raced a deletion; the deletion delivery reports it.
            crate::github_webhooks::mark_watch_verified(
                state,
                &connection,
                reference,
                secret.as_bytes(),
            );
            reservation.commit();
            return Ok(receipt(state, false, false));
        }
        Err(error) => {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                format!("{} re-read failed: {error}", label(kind)),
            ));
        }
    };
    let authoritative_at =
        hotsheet_extsync::provider_instant(&ticket.updated_at).ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                format!("{} returned an invalid revision", label(kind)),
            )
        })?;
    if delivered
        .signed_updated_at
        .is_some_and(|signed| signed > authoritative_at)
    {
        // The provider's read lags its signed delivery; let it redeliver.
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            format!("{} returned an older revision", label(kind)),
        ));
    }
    let (at, notes) = revision(authoritative_at, &ticket);
    read.check().map_err(connection_credential_error)?;
    // A delayed or stale delivery re-reads a revision already emitted: no event.
    let fresh = deliveries.advance_revision(&issue_key, &at, &notes);
    crate::github_webhooks::mark_watch_verified(state, &connection, reference, secret.as_bytes());
    if fresh {
        emit(
            state,
            connection_id,
            "changed",
            ticket.native_id,
            ticket.slug,
        );
    }
    reservation.commit();
    Ok(receipt(state, fresh, false))
}

#[cfg(test)]
#[path = "provider_webhooks_tests.rs"]
mod tests;
