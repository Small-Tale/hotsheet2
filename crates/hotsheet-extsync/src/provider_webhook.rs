//! Signed Jira and GitLab change deliveries (HS2-J3N1TR).
//!
//! Like GitHub (HS2-SGQ183), a delivery supplies only an identity: the host
//! authenticates it, binds it to one configured source and re-reads the
//! authoritative issue. Shapes follow the public provider documentation:
//!
//! - Jira Cloud admin webhooks ("Jira Cloud platform: Webhooks"): a configured
//!   secret signs the raw body as `X-Hub-Signature: sha256=<hex HMAC-SHA256>`,
//!   `X-Atlassian-Webhook-Identifier` is unique per tenant and the same across
//!   retries, and the body names `webhookEvent` (`jira:issue_created`,
//!   `jira:issue_updated`, `jira:issue_deleted`, `comment_created`,
//!   `comment_updated`, `comment_deleted`) with the issue as in "Get issue".
//! - GitLab project webhooks ("Webhooks"): the secret token arrives in plain text
//!   as `X-Gitlab-Token`, `X-Gitlab-Event` names the hook (`Issue Hook`,
//!   `Note Hook`, and their `Confidential` forms), and `webhook-id` (legacy
//!   `Idempotency-Key`) stays the same across retries.

use hotsheet_ticketing::{
    KeyRegistry, ProviderConfigRegistry, ProviderConnection, ProviderError, ProviderIdentity,
    ProviderKind, SecretStore,
};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::github_webhook_setup::{WebhookConfiguration, WebhookSetupError};

/// The provider-neutral identity a verified delivery names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderWebhook {
    /// Jira issue key or GitLab issue iid, as the adapter's `get` takes it.
    pub native_id: String,
    /// The delivery reports a deleted issue; only an authoritative 404 confirms it.
    pub deleted: bool,
    /// The signed issue revision, when the payload carries one.
    pub signed_updated_at: Option<OffsetDateTime>,
}

/// Why a verified delivery was refused before any provider read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderWebhookError {
    #[error("invalid {0} webhook body")]
    Invalid(&'static str),
    #[error("webhook project does not match source")]
    OtherSource,
}

/// Jira signs with GitHub's `sha256=<hex>` HMAC format over the raw body.
pub fn verify_jira_signature(secret: &[u8], payload: &[u8], signature: &str) -> bool {
    crate::github::verify_webhook_signature(secret, payload, signature)
}

/// Compare GitLab's plain-text token in time independent of where bytes differ.
pub fn verify_gitlab_token(secret: &[u8], supplied: &str) -> bool {
    let supplied = supplied.as_bytes();
    if secret.is_empty() || supplied.len() != secret.len() {
        return false;
    }
    secret
        .iter()
        .zip(supplied)
        .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

/// Read a provider timestamp: RFC 3339, Jira's `+0000` offset, or GitLab's older
/// `YYYY-MM-DD HH:MM:SS UTC` spelling.
pub fn provider_instant(value: &str) -> Option<OffsetDateTime> {
    let value = value.trim();
    if let Some(utc) = value.strip_suffix(" UTC") {
        return OffsetDateTime::parse(&format!("{}Z", utc.replacen(' ', "T", 1)), &Rfc3339).ok();
    }
    OffsetDateTime::parse(&crate::native_time::rfc3339_offset(value), &Rfc3339).ok()
}

fn signed_time(
    value: Option<&Value>,
    provider: &'static str,
) -> Result<Option<OffsetDateTime>, ProviderWebhookError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => provider_instant(text)
            .map(Some)
            .ok_or(ProviderWebhookError::Invalid(provider)),
        Some(_) => Err(ProviderWebhookError::Invalid(provider)),
    }
}

/// Parse a verified Jira delivery for the source whose locator is `project_key`.
/// `Ok(None)` is an event this source does not observe (accepted, never retried).
pub fn parse_jira_webhook(
    payload: &[u8],
    project_key: &str,
) -> Result<Option<ProviderWebhook>, ProviderWebhookError> {
    const JIRA: &str = "Jira";
    let value: Value =
        serde_json::from_slice(payload).map_err(|_| ProviderWebhookError::Invalid(JIRA))?;
    let event = value
        .get("webhookEvent")
        .and_then(Value::as_str)
        .ok_or(ProviderWebhookError::Invalid(JIRA))?;
    let deleted = match event {
        "jira:issue_deleted" => true,
        "jira:issue_created" | "jira:issue_updated" | "comment_created" | "comment_updated"
        | "comment_deleted" => false,
        _ => return Ok(None),
    };
    let issue = value
        .get("issue")
        .ok_or(ProviderWebhookError::Invalid(JIRA))?;
    let key = issue
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| {
            key.split_once('-').is_some_and(|(project, number)| {
                !project.is_empty()
                    && !number.is_empty()
                    && number.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
        .ok_or(ProviderWebhookError::Invalid(JIRA))?;
    // The issue's project names the source; the key prefix is the fallback when a
    // comment event carries only an abbreviated issue.
    let project = issue
        .pointer("/fields/project/key")
        .and_then(Value::as_str)
        .unwrap_or_else(|| key.split_once('-').map_or("", |(project, _)| project));
    if !project.eq_ignore_ascii_case(project_key)
        || !key
            .split_once('-')
            .is_some_and(|(prefix, _)| prefix.eq_ignore_ascii_case(project_key))
    {
        return Err(ProviderWebhookError::OtherSource);
    }
    Ok(Some(ProviderWebhook {
        native_id: key.to_owned(),
        deleted,
        signed_updated_at: signed_time(issue.pointer("/fields/updated"), JIRA)?,
    }))
}

/// Parse a verified GitLab delivery for the source whose locator is `project_path`.
pub fn parse_gitlab_webhook(
    event: &str,
    payload: &[u8],
    project_path: &str,
) -> Result<Option<ProviderWebhook>, ProviderWebhookError> {
    const GITLAB: &str = "GitLab";
    let note = match event {
        "Issue Hook" | "Confidential Issue Hook" => false,
        "Note Hook" | "Confidential Note Hook" => true,
        _ => return Ok(None),
    };
    let value: Value =
        serde_json::from_slice(payload).map_err(|_| ProviderWebhookError::Invalid(GITLAB))?;
    let issue = if note {
        // A Note Hook also fires for merge requests, commits and snippets.
        if value
            .pointer("/object_attributes/noteable_type")
            .and_then(Value::as_str)
            != Some("Issue")
        {
            return Ok(None);
        }
        value.get("issue")
    } else {
        value.get("object_attributes")
    }
    .ok_or(ProviderWebhookError::Invalid(GITLAB))?;
    let iid = issue
        .get("iid")
        .and_then(Value::as_u64)
        .ok_or(ProviderWebhookError::Invalid(GITLAB))?;
    let project = value
        .pointer("/project/path_with_namespace")
        .and_then(Value::as_str)
        .ok_or(ProviderWebhookError::Invalid(GITLAB))?;
    if !project.eq_ignore_ascii_case(project_path) {
        return Err(ProviderWebhookError::OtherSource);
    }
    Ok(Some(ProviderWebhook {
        native_id: iid.to_string(),
        // GitLab issue hooks have no deletion action; an authoritative 404 after a
        // delivery is still reported as removal by the host.
        deleted: false,
        signed_updated_at: signed_time(issue.get("updated_at"), GITLAB)?,
    }))
}

/// Whether this source kind has a signed change route.
pub fn webhook_provider(connection: &ProviderConnection) -> Option<ProviderKind> {
    [
        ProviderKind::GitHub,
        ProviderKind::Jira,
        ProviderKind::GitLab,
    ]
    .into_iter()
    .find(|kind| connection.is_provider(*kind))
}

fn setup_conflict(connection_id: &str, message: &str) -> WebhookSetupError {
    ProviderError::Conflict {
        ticket: connection_id.into(),
        message: message.into(),
    }
    .into()
}

fn credential_ref(connection: &ProviderConnection) -> Option<&str> {
    connection
        .settings
        .pointer("/credential/secret")
        .and_then(Value::as_str)
}

/// Shared idempotent Jira/GitLab webhook configuration for the CLI and HTTP. Only a
/// key reference is stored; the key itself must already exist. The record is
/// written only if it is unchanged since it was read around the key lookup.
pub fn configure_provider_webhook<S: SecretStore>(
    registry: &ProviderConfigRegistry,
    keys: &KeyRegistry<S>,
    connection_id: &str,
    secret_ref: &str,
) -> Result<WebhookConfiguration, WebhookSetupError> {
    if secret_ref.is_empty() || secret_ref.trim() != secret_ref {
        return Err(setup_conflict(
            connection_id,
            "invalid webhook key reference",
        ));
    }
    let find = |connections: &[ProviderConnection]| {
        connections
            .iter()
            .find(|item| {
                item.id == connection_id
                    && (item.is_provider(ProviderKind::Jira)
                        || item.is_provider(ProviderKind::GitLab))
            })
            .cloned()
    };
    let snapshot = find(&registry.load()?)
        .ok_or_else(|| ProviderError::UnknownConnection(connection_id.into()))?;
    if credential_ref(&snapshot) == Some(secret_ref) {
        return Err(setup_conflict(
            connection_id,
            "webhook key must differ from provider credential",
        ));
    }
    let previous_ref = snapshot
        .settings
        .pointer("/webhook/secret")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let key = keys.get(secret_ref);
    key.map_err(|_| WebhookSetupError::KeyUnavailable)?;
    let connection = registry
        .update_connection(connection_id, |connections| {
            let current = connections
                .iter_mut()
                .find(|item| item.id == connection_id)
                .ok_or_else(|| ProviderError::UnknownConnection(connection_id.into()))?;
            if *current != snapshot {
                return Err(ProviderError::Conflict {
                    ticket: connection_id.into(),
                    message: "source changed during webhook setup; run it again".into(),
                });
            }
            if !current.settings.is_object() {
                current.settings = serde_json::json!({});
            }
            current.settings["webhook"] = serde_json::json!({"secret": secret_ref});
            Ok(())
        })?
        .ok_or_else(|| ProviderError::UnknownConnection(connection_id.into()))?;
    Ok(WebhookConfiguration {
        connection,
        previous_ref,
    })
}

#[cfg(test)]
#[path = "provider_webhook_tests.rs"]
mod tests;
