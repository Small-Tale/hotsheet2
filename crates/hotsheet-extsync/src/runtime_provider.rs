//! Adapts the persisted first-party connection into the plugin configuration (HS2-5P32MR).

use std::sync::Arc;

use hotsheet_plugin_host::{PluginHost, RuntimeTicketProvider};
use hotsheet_plugin_protocol::v1;
use hotsheet_ticketing::{ProviderConnection, ProviderError, ProviderIdentity, ProviderKind};

use crate::github_attachments::{
    ATTACHMENT_BRANCH_SETTING, ATTACHMENT_FOLDER_SETTING, ATTACHMENT_REPO_SETTING,
};
use crate::group_label::GROUP_LABELS_SETTING;

/// Open the registered first-party plugin for an existing provider connection. The caller
/// supplies the credential resolved under the host's connection and key-registry policy.
pub fn open_runtime_provider(
    host: Arc<PluginHost>,
    connection: &ProviderConnection,
    token: String,
) -> Result<Arc<RuntimeTicketProvider>, ProviderError> {
    open(host, connection, token, RuntimeTicketProvider::open)
}

/// Open an approved first-party package against the server's shared supervisor.
pub fn open_shared_runtime_provider(
    host: Arc<PluginHost>,
    connection: &ProviderConnection,
    token: String,
) -> Result<Arc<RuntimeTicketProvider>, ProviderError> {
    open(host, connection, token, RuntimeTicketProvider::open_shared)
}

fn open(
    host: Arc<PluginHost>,
    connection: &ProviderConnection,
    token: String,
    configure: impl FnOnce(
        Arc<PluginHost>,
        String,
        Arc<v1::TicketSourceConfigureRequest>,
        hotsheet_ticketing::ProviderDescriptor,
    ) -> Result<RuntimeTicketProvider, ProviderError>,
) -> Result<Arc<RuntimeTicketProvider>, ProviderError> {
    if connection.disabled {
        return Err(ProviderError::Disabled {
            connection_id: connection.id.clone(),
        });
    }
    let descriptor = crate::descriptor(connection)?;
    let configuration = Arc::new(configuration(connection, token));
    configure(host, connection.provider.clone(), configuration, descriptor).map(Arc::new)
}

fn configuration(
    connection: &ProviderConnection,
    token: String,
) -> v1::TicketSourceConfigureRequest {
    // Select only the settings the native constructors use. Credential references,
    // webhook configuration, and unknown connection metadata stay with the host.
    let keys: &[&str] = match connection.provider_kind() {
        ProviderKind::GitHub => &[
            "api_base",
            ATTACHMENT_REPO_SETTING,
            ATTACHMENT_FOLDER_SETTING,
            ATTACHMENT_BRANCH_SETTING,
            GROUP_LABELS_SETTING,
        ],
        ProviderKind::GitLab => &[
            "api_base",
            crate::gitlab_oauth::AUTH_SETTING,
            GROUP_LABELS_SETTING,
        ],
        ProviderKind::Jira => &[
            "base_url",
            "email",
            crate::jira::up_next::UP_NEXT_LABEL_SETTING,
            crate::jira::CLOUD_ID_SETTING,
            crate::jira::API_BASE_SETTING,
            GROUP_LABELS_SETTING,
        ],
        ProviderKind::Git | ProviderKind::Other => &[],
    };
    let settings = keys
        .iter()
        .filter_map(|&key| {
            let value = connection.settings.get(key)?;
            // HS2-PQ4A2C: the group label switch is the one boolean setting.
            (value.is_string() || (key == GROUP_LABELS_SETTING && value.is_boolean()))
                .then(|| (key.into(), value.to_string()))
        })
        .collect();
    v1::TicketSourceConfigureRequest {
        connection_id: connection.id.clone(),
        locator: connection.locator.clone(),
        settings,
        credentials: [("credential".into(), token)].into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn hs2_5p32mr_configuration_keeps_host_only_settings_out_of_the_wire() {
        let connection: ProviderConnection = serde_json::from_value(json!({
            "id": "legacy-source",
            "provider": "github",
            "locator": "synthetic/project",
            "settings": {
                "api_base": "http://localhost.example.invalid",
                "attachment_repo": "synthetic/assets",
                "attachment_folder": "legacy/attachments",
                "attachment_branch": "main",
                "credential": {"secret": "host-token-reference"},
                "webhook": {"secret": "host-webhook-reference"},
                "unexpected": "host-extension-value"
            }
        }))
        .expect("legacy connection");
        let request = configuration(&connection, "resolved-test-token".into());
        assert_eq!(request.connection_id, "legacy-source");
        assert_eq!(request.locator, "synthetic/project");
        assert_eq!(request.settings.len(), 4);
        for key in [
            "api_base",
            "attachment_repo",
            "attachment_folder",
            "attachment_branch",
        ] {
            assert_eq!(request.settings[key], connection.settings[key].to_string());
        }
        assert_eq!(request.credentials.len(), 1);
        assert_eq!(request.credentials["credential"], "resolved-test-token");
    }

    #[test]
    fn hs2_w95f5z_configuration_forwards_the_jira_up_next_label() {
        let connection: ProviderConnection = serde_json::from_value(json!({
            "id": "jira-eng",
            "provider": "jira",
            "locator": "ENG",
            "settings": {
                "base_url": "https://jira.example.test",
                "email": "synthetic@example.test",
                "up_next_label": "ready-for-ai",
                "credential": {"secret": "host-token-reference"}
            }
        }))
        .expect("jira connection");
        let request = configuration(&connection, "resolved-test-token".into());
        assert_eq!(request.settings.len(), 3);
        assert_eq!(request.settings["up_next_label"], "\"ready-for-ai\"");
        // The plugin process rebuilds the same label from the forwarded settings.
        let rebuilt = ProviderConnection {
            settings: serde_json::Value::Object(
                request
                    .settings
                    .iter()
                    .map(|(key, raw)| (key.clone(), serde_json::from_str(raw).unwrap()))
                    .collect(),
            ),
            ..connection
        };
        let config = crate::JiraConfig::from_connection(&rebuilt, "token").unwrap();
        assert_eq!(config.up_next_label, "ready-for-ai");
    }

    #[test]
    fn hs2_pq4a2c_configuration_forwards_the_group_label_switch_for_every_provider() {
        for (provider, locator, extra) in [
            ("github", "synthetic/project", json!({})),
            ("gitlab", "synthetic/project", json!({})),
            (
                "jira",
                "ENG",
                json!({"base_url": "https://jira.example.test", "email": "synthetic@example.test"}),
            ),
        ] {
            let mut settings = extra;
            settings["group_labels"] = json!(true);
            settings["credential"] = json!({"secret": "host-token-reference"});
            let connection = ProviderConnection {
                id: format!("{provider}-source"),
                provider: provider.into(),
                locator: locator.into(),
                name: None,
                default: false,
                settings,
                disabled: false,
            };
            let request = configuration(&connection, "resolved-test-token".into());
            assert_eq!(request.settings["group_labels"], "true", "{provider}");
            // The plugin process rebuilds the same capability from the forwarded settings.
            let rebuilt = ProviderConnection {
                settings: serde_json::Value::Object(
                    request
                        .settings
                        .iter()
                        .map(|(key, raw)| (key.clone(), serde_json::from_str(raw).unwrap()))
                        .collect(),
                ),
                ..connection
            };
            assert!(
                crate::descriptor(&rebuilt).unwrap().capabilities.groups,
                "{provider}"
            );
        }
    }

    /// HS2-HP35HT: a source signed in with Atlassian OAuth forwards its cloud id and gateway,
    /// so the plugin process routes bearer requests through the same API root.
    #[test]
    fn hs2_hp35ht_configuration_forwards_the_jira_oauth_route() {
        let connection: ProviderConnection = serde_json::from_value(json!({
            "id": "jira-eng",
            "provider": "jira",
            "locator": "ENG",
            "settings": {
                "base_url": "https://synthetic.atlassian.example",
                "cloud_id": "11111111-2222-3333-4444-555555555555",
                "api_base": "https://api.atlassian.com",
                "credential": {"secret": "host-token-reference"}
            }
        }))
        .expect("jira connection");
        let request = configuration(&connection, "resolved-access-token".into());
        assert_eq!(request.settings.len(), 3);
        let rebuilt = ProviderConnection {
            settings: serde_json::Value::Object(
                request
                    .settings
                    .iter()
                    .map(|(key, raw)| (key.clone(), serde_json::from_str(raw).unwrap()))
                    .collect(),
            ),
            ..connection
        };
        let config = crate::JiraConfig::from_connection(&rebuilt, "token").unwrap();
        assert_eq!(
            config.api_root.as_deref(),
            Some("https://api.atlassian.com/ex/jira/11111111-2222-3333-4444-555555555555")
        );
        assert!(config.email.is_empty());
    }

    /// HS2-TQJBTF: a GitLab source signed in with OAuth forwards its auth mode with its API
    /// root, so the plugin process sends the resolved token as a bearer token.
    #[test]
    fn hs2_tqjbtf_configuration_forwards_the_gitlab_oauth_mode() {
        let connection: ProviderConnection = serde_json::from_value(json!({
            "id": "gitlab-app",
            "provider": "gitlab",
            "locator": "acme/app",
            "settings": {
                "api_base": "https://git.synthetic.example/api/v4",
                "auth": "oauth",
                "credential": {"secret": "host-token-reference"}
            }
        }))
        .expect("gitlab connection");
        let request = configuration(&connection, "resolved-access-token".into());
        assert_eq!(request.settings.len(), 2);
        let rebuilt = ProviderConnection {
            settings: serde_json::Value::Object(
                request
                    .settings
                    .iter()
                    .map(|(key, raw)| (key.clone(), serde_json::from_str(raw).unwrap()))
                    .collect(),
            ),
            ..connection
        };
        let config = crate::GitLabConfig::from_connection(&rebuilt, "token").unwrap();
        assert!(config.oauth);
        assert_eq!(config.auth_header().0, "Authorization");
        assert_eq!(config.api_base, "https://git.synthetic.example/api/v4");
    }
}
