//! Direct external ticket providers. Remote systems remain authoritative: adapters
//! translate their native records at the [`hotsheet_ticketing::TicketProvider`]
//! boundary and never mirror them into the default git store.

mod attachment_crop;
mod common;
pub mod github;
pub mod github_app_config;
pub mod github_attachments;
pub mod github_credential;
pub mod github_device;
mod github_pagination;
/// HS2-SHA5NM: pull requests for PR-review integration.
pub mod github_pulls;
pub mod github_rate_limit;
pub mod github_webhook_setup;
pub mod gitlab;
pub mod gitlab_oauth;
pub mod group_label;
mod http_failure;
pub mod jira;
pub mod jira_oauth;
/// Live test tiers' token reads (HS2-77WFZ4); not a runtime API.
#[doc(hidden)]
pub mod live_credentials;
mod native_id;
mod native_time;
pub mod plugin_dispatch;
pub mod provider_webhook;
mod runtime_provider;
mod source_resolution;
pub use source_resolution::source_resolution;
pub mod note_trailer;
pub mod source_connect;

pub use native_id::unqualified_native_id;
mod installed_source;
pub use installed_source::{InstalledSourceSettings, InstalledTicketSources, is_installed_source};
pub use runtime_provider::{open_runtime_provider, open_shared_runtime_provider};

pub use github::{
    GitHubConfig, GitHubProvider, GitHubTransport, GitHubWebhook, HttpResponse,
    UreqGitHubTransport, parse_webhook, verify_webhook_signature,
};
pub use github_attachments::GitHubAttachmentRepository;
pub use github_credential::{
    ConnectionRead, GitHubCredentialError, access_token_from_raw, connection_access_token,
    credentials_with_sites, public_connection_access_token, store_device_authorization,
};
pub use github_device::{
    AppInstallation, DeviceAuthorization, DevicePoll, GitHubDeviceClient, GitHubDeviceError,
    GitHubTokenBundle, RepositoryAccess,
};
pub use github_webhook_setup::{WebhookConfiguration, WebhookSetupError, configure_webhook};
pub use gitlab::{GitLabConfig, GitLabProvider};
pub use jira::{JiraConfig, JiraProvider};
pub use provider_webhook::{
    ProviderWebhook, ProviderWebhookError, configure_provider_webhook, parse_gitlab_webhook,
    parse_jira_webhook, provider_instant, verify_gitlab_token, verify_jira_signature,
    webhook_provider,
};
pub use source_connect::{
    CheckoutLink, ConnectMode, ConnectSourceError, GithubLinkRecovery, RecoverGithubLink,
    connect_github_source, connect_source, recover_github_link,
};

use std::sync::Arc;

use hotsheet_ticketing::{ProviderConnection, ProviderDescriptor, ProviderError, TicketProvider};
use hotsheet_ticketing::{ProviderIdentity, ProviderKind};

pub fn credential_reference(connection: &ProviderConnection) -> Result<&str, ProviderError> {
    connection
        .settings
        .get("credential")
        .and_then(|value| value.get("secret"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ProviderError::Authentication {
            connection_id: connection.id.clone(),
            message: "settings.credential.secret is required".into(),
        })
}

pub fn live_provider(
    connection: &ProviderConnection,
    token: String,
) -> Result<Arc<dyn TicketProvider>, ProviderError> {
    match connection.provider_kind() {
        ProviderKind::GitHub => Ok(Arc::new(GitHubProvider::live(
            GitHubConfig::from_connection(connection, token)?,
        ))),
        ProviderKind::GitLab => Ok(Arc::new(GitLabProvider::live(
            GitLabConfig::from_connection(connection, token)?,
        ))),
        ProviderKind::Jira => Ok(Arc::new(JiraProvider::live(JiraConfig::from_connection(
            connection, token,
        )?))),
        ProviderKind::Git | ProviderKind::Other => Err(ProviderError::Conflict {
            ticket: connection.id.clone(),
            message: format!(
                "external provider '{}' is not implemented",
                connection.provider
            ),
        }),
    }
}

/// Validate connection metadata and describe implemented operations without constructing
/// a transport, resolving credentials, or reading provider tickets (HS2-FG7ZMF).
pub fn descriptor(connection: &ProviderConnection) -> Result<ProviderDescriptor, ProviderError> {
    if is_installed_source(&connection.provider) {
        return installed_source::descriptor(connection);
    }
    match connection.provider_kind() {
        ProviderKind::GitHub => {
            Ok(GitHubConfig::from_connection(connection, String::new())?.descriptor())
        }
        ProviderKind::Jira => {
            Ok(JiraConfig::from_connection(connection, String::new())?.descriptor())
        }
        ProviderKind::GitLab => {
            Ok(GitLabConfig::from_connection(connection, String::new())?.descriptor())
        }
        ProviderKind::Git | ProviderKind::Other => Err(ProviderError::Conflict {
            ticket: connection.id.clone(),
            message: format!(
                "external provider '{}' is not implemented",
                connection.provider
            ),
        }),
    }
}

/// The label that marks a ticket as Up Next in this source, read from metadata alone: the
/// provider-owned `up-next` on GitHub and the configured (or default `up-next`) label on Jira
/// (HS2-W95F5Z). None for sources without an Up Next label or with invalid metadata.
pub fn up_next_label(connection: &ProviderConnection) -> Option<String> {
    match connection.provider_kind() {
        ProviderKind::GitHub => Some("up-next".into()),
        ProviderKind::Jira => jira::up_next::configured_label(connection).ok(),
        ProviderKind::Git | ProviderKind::GitLab | ProviderKind::Other => None,
    }
}

/// Prepare a non-secret connection registry update for either the HTTP server or a headless
/// host. The caller persists the returned list and owns any checkout link changes.
pub fn updated_connections(
    mut connections: Vec<ProviderConnection>,
    mut connection: ProviderConnection,
    replacing: Option<&str>,
) -> Result<Vec<ProviderConnection>, ProviderError> {
    if is_installed_source(&connection.provider) {
        return Err(ProviderError::Unsupported {
            connection_id: connection.id,
            capability: "generic configuration of an installed ticket source",
        });
    }
    if connection.is_native_store() {
        return Err(ProviderError::Conflict {
            ticket: connection.id,
            message: "git connections are managed through the store registry".into(),
        });
    }
    descriptor(&connection)?;
    if connection.default {
        for existing in &mut connections {
            existing.default = false;
        }
    }
    match replacing {
        Some(id) => {
            let slot = connections
                .iter_mut()
                .find(|candidate| candidate.id == id)
                .ok_or_else(|| ProviderError::UnknownConnection(id.into()))?;
            // The dedicated key-reference workflow owns webhook setup. A stale
            // ordinary connection edit or headless reconnect must retain it.
            if connection.is_provider(ProviderKind::GitHub)
                && let Some(settings) = connection.settings.as_object_mut()
            {
                settings.remove("webhook");
                if let Some(webhook) = slot.settings.get("webhook") {
                    settings.insert("webhook".into(), webhook.clone());
                }
            }
            *slot = connection;
        }
        None => {
            if connection.is_provider(ProviderKind::GitHub)
                && let Some(settings) = connection.settings.as_object_mut()
            {
                settings.remove("webhook");
            }
            if connections
                .iter()
                .any(|candidate| candidate.id == connection.id)
            {
                return Err(ProviderError::Conflict {
                    ticket: connection.id,
                    message: "provider connection id already exists".into(),
                });
            }
            connections.push(connection);
        }
    }
    connections.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(connections)
}

#[cfg(test)]
mod connection_tests {
    use super::*;

    fn connection(id: &str, locator: &str, default: bool) -> ProviderConnection {
        ProviderConnection {
            id: id.into(),
            provider: "github".into(),
            locator: locator.into(),
            name: Some("GitHub Issues".into()),
            default,
            settings: serde_json::json!({"credential":{"secret":"fixture"}}),
            disabled: false,
        }
    }

    #[test]
    fn connection_updates_preserve_one_default_and_reject_duplicate_ids() {
        let first = connection("github-one", "acme/one", true);
        let second = connection("github-two", "acme/two", true);
        let updated = updated_connections(vec![first], second.clone(), None).unwrap();
        assert!(!updated[0].default);
        assert!(updated[1].default);
        assert!(updated_connections(updated.clone(), second.clone(), None).is_err());
        assert_eq!(
            updated_connections(updated.clone(), second, Some("github-two")).unwrap(),
            updated
        );
        assert!(matches!(
            updated_connections(
                updated,
                connection("github-three", "acme/three", false),
                Some("missing")
            ),
            Err(ProviderError::UnknownConnection(_))
        ));
    }

    #[test]
    fn hs2_sgq183_ordinary_edits_cannot_replace_webhook_key_reference() {
        let mut existing = connection("github-one", "acme/one", false);
        existing.settings["webhook"] = serde_json::json!({"secret":"verified-hook"});
        let mut incoming = connection("github-one", "acme/one", false);
        incoming.name = Some("Renamed".into());
        incoming.settings["webhook"] = serde_json::json!({"secret":"stale-hook"});
        let updated =
            updated_connections(vec![existing], incoming.clone(), Some("github-one")).unwrap();
        assert_eq!(updated[0].name.as_deref(), Some("Renamed"));
        assert_eq!(updated[0].settings["webhook"]["secret"], "verified-hook");
        let created = updated_connections(vec![], incoming, None).unwrap();
        assert!(created[0].settings.get("webhook").is_none());
    }

    #[test]
    fn hs2_w95f5z_up_next_label_is_read_from_metadata_and_validated_on_save() {
        let mut jira = connection("jira-eng", "ENG", false);
        jira.provider = "jira".into();
        jira.settings = serde_json::json!({
            "credential":{"secret":"must-not-resolve"},
            "base_url":"https://jira.example.test",
            "email":"fixture@example.test"
        });
        assert_eq!(up_next_label(&jira).as_deref(), Some("up-next"));
        assert!(descriptor(&jira).unwrap().capabilities.up_next);
        jira.settings["up_next_label"] = "ready-for-ai".into();
        assert_eq!(up_next_label(&jira).as_deref(), Some("ready-for-ai"));
        assert_eq!(
            up_next_label(&connection("github-one", "acme/one", false)).as_deref(),
            Some("up-next")
        );
        let mut gitlab = connection("gitlab-one", "acme/one", false);
        gitlab.provider = "gitlab".into();
        assert_eq!(up_next_label(&gitlab), None);
        // An invalid label is refused before the registry changes.
        jira.settings["up_next_label"] = "up next".into();
        assert_eq!(up_next_label(&jira), None);
        assert!(matches!(
            updated_connections(vec![], jira, None),
            Err(ProviderError::Conflict { .. })
        ));
    }

    #[test]
    fn hs2_fg7zmf_metadata_descriptors_share_live_capabilities_without_resolving_credentials() {
        for provider in ["github", "jira", "gitlab"] {
            let mut connection = connection("synthetic-source", "synthetic/app", false);
            connection.provider = provider.into();
            connection.settings = serde_json::json!({
                "credential":{"secret":"must-not-resolve"},
                "base_url":"http://127.0.0.1:9",
                "api_base":"http://127.0.0.1:9",
                "email":"fixture@example.test"
            });
            let metadata = descriptor(&connection).unwrap();
            let live = live_provider(&connection, "unused-synthetic-token".into()).unwrap();
            assert_eq!(metadata, live.descriptor());
            assert!(!metadata.capabilities.watch);
            assert!(!metadata.capabilities.claims);
            assert!(metadata.capabilities.notes);
            // HS2-ADTBCY: no connection-backed provider claims to be the native store.
            assert!(!metadata.capabilities.native_store, "{provider}");
        }
        assert!(hotsheet_ticketing::ProviderCapabilities::git().watch);
        assert!(hotsheet_ticketing::ProviderCapabilities::git().native_store);
        // Convention correction: the metadata entry point must not start constructing
        // adapters or resolving tokens again, even if a transport currently stays lazy.
        let source = include_str!("lib.rs");
        let metadata = source
            .split("pub fn descriptor(")
            .nth(1)
            .unwrap()
            .split("/// Prepare a non-secret")
            .next()
            .unwrap();
        for forbidden in [
            "Provider::live",
            "live_provider(",
            "connection_access_token(",
            "KeyRegistry",
        ] {
            assert!(
                !metadata.contains(forbidden),
                "metadata resolves {forbidden}"
            );
        }
    }
}
