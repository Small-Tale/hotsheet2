//! GitHub App device authorization protocol. This module owns OAuth wire details but never
//! persists tokens; the server stores returned bundles in the OS credential store.

use std::sync::Arc;

use hotsheet_sync::secret::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::github_rate_limit::{GitHubRateLimitState, delay_seconds};
use crate::{GitHubTransport, UreqGitHubTransport};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceAuthorization {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// A device-flow token bundle. It is serialized only into the OS credential store
/// (`store_device_authorization` and the refresh write-back in `github_credential`), never to a
/// response or log; its secrets redact under `Debug` (HS2-A8T481).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitHubTokenBundle {
    pub access_token: SecretString,
    #[serde(default)]
    pub refresh_token: Option<SecretString>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub refresh_token_expires_in: Option<u64>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePoll {
    Pending,
    SlowDown,
    Authorized(GitHubTokenBundle),
    Expired,
    Denied,
}

#[derive(Debug, thiserror::Error)]
pub enum GitHubDeviceError {
    #[error("GitHub App sign-in is not configured (missing client id)")]
    MissingClientId,
    #[error("GitHub web base is invalid: {0}")]
    InvalidWebBase(String),
    #[error("GitHub authorization request failed: {0}")]
    Transport(String),
    #[error("GitHub authorization returned HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("GitHub authorization response was invalid: {0}")]
    Invalid(String),
    #[error("GitHub authorization failed: {0}")]
    Rejected(String),
}

/// What the signed-in user can reach through the Hot Sheet GitHub App (HS2-27T5WT).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RepositoryAccess {
    /// `owner/name`, case-insensitively sorted, across every installation.
    pub repositories: Vec<String>,
    pub installations: Vec<AppInstallation>,
    /// Where to install the app on another account or organization, when known.
    pub install_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppInstallation {
    pub account: String,
    /// `all` or `selected`: whether the installation grants every repository or a chosen few.
    pub selection: String,
    /// The installation's GitHub settings page, where its repository access is changed.
    pub settings_url: Option<String>,
}

pub struct GitHubDeviceClient {
    client_id: String,
    web_base: Result<String, String>,
    transport: Arc<dyn GitHubTransport>,
    rate_limit_home: Option<std::path::PathBuf>,
}

impl GitHubDeviceClient {
    pub fn live(client_id: impl Into<String>, web_base: impl Into<String>) -> Self {
        let mut client = Self::new(client_id, web_base, Arc::new(UreqGitHubTransport));
        client.rate_limit_home = Some(hotsheet_ticketing::machine_home::hotsheet_home());
        client
    }

    pub fn new(
        client_id: impl Into<String>,
        web_base: impl Into<String>,
        transport: Arc<dyn GitHubTransport>,
    ) -> Self {
        let web_base = web_base.into();
        Self {
            client_id: client_id.into(),
            web_base: crate::github_app_config::normalize_web_base(&web_base),
            transport,
            rate_limit_home: None,
        }
    }

    pub fn start(&self) -> Result<DeviceAuthorization, GitHubDeviceError> {
        self.require_client_id()?;
        let value = self.post("/login/device/code", json!({"client_id":self.client_id}))?;
        serde_json::from_value(value).map_err(|error| GitHubDeviceError::Invalid(error.to_string()))
    }

    pub fn poll(&self, device_code: &str) -> Result<DevicePoll, GitHubDeviceError> {
        self.require_client_id()?;
        let value = self.post(
            "/login/oauth/access_token",
            json!({"client_id":self.client_id,"device_code":device_code,"grant_type":"urn:ietf:params:oauth:grant-type:device_code"}),
        )?;
        match value.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => Ok(DevicePoll::Pending),
            Some("slow_down") => Ok(DevicePoll::SlowDown),
            Some("expired_token") => Ok(DevicePoll::Expired),
            Some("access_denied") => Ok(DevicePoll::Denied),
            Some(error) => Err(GitHubDeviceError::Rejected(
                value
                    .get("error_description")
                    .and_then(Value::as_str)
                    .unwrap_or(error)
                    .to_owned(),
            )),
            None => serde_json::from_value(value)
                .map(DevicePoll::Authorized)
                .map_err(|error| GitHubDeviceError::Invalid(error.to_string())),
        }
    }

    pub fn refresh(&self, refresh_token: &str) -> Result<GitHubTokenBundle, GitHubDeviceError> {
        self.require_client_id()?;
        serde_json::from_value(self.post(
            "/login/oauth/access_token",
            json!({"client_id":self.client_id,"refresh_token":refresh_token,"grant_type":"refresh_token"}),
        )?)
        .map_err(|error| GitHubDeviceError::Invalid(error.to_string()))
    }

    /// Resolve the signed-in user's login for account labels. Failure must not block sign-in.
    pub fn current_login(&self, access_token: &str) -> Result<String, GitHubDeviceError> {
        let headers = [
            ("Accept", "application/vnd.github+json".into()),
            ("Authorization", format!("Bearer {access_token}")),
            ("X-GitHub-Api-Version", "2022-11-28".into()),
            ("User-Agent", "hotsheet2".into()),
        ];
        let (user, _) = self.get_json_page(&format!("{}/user", self.api_base()?), &headers)?;
        user.get("login")
            .and_then(Value::as_str)
            .filter(|login| !login.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| GitHubDeviceError::Invalid("user login missing".into()))
    }

    /// Lists repositories the signed-in user can access through this GitHub App installation.
    /// The access token remains on the server; callers receive repository names only.
    pub fn installed_repositories(
        &self,
        access_token: &str,
    ) -> Result<Vec<String>, GitHubDeviceError> {
        Ok(self.repository_access(access_token)?.repositories)
    }

    /// Every repository the signed-in user can reach through the app's installations, following
    /// `Link: rel="next"` pagination, plus what each installation grants and where to change it.
    /// GitHub only exposes repositories the app is installed on, so the installation details let
    /// clients explain a missing repository and link to fix it (HS2-27T5WT).
    pub fn repository_access(
        &self,
        access_token: &str,
    ) -> Result<RepositoryAccess, GitHubDeviceError> {
        let api_base = self.api_base()?;
        let headers = [
            ("Accept", "application/vnd.github+json".into()),
            ("Authorization", format!("Bearer {access_token}")),
            ("X-GitHub-Api-Version", "2022-11-28".into()),
            ("User-Agent", "hotsheet2".into()),
        ];
        let mut access = RepositoryAccess::default();
        let mut app_slug = None;
        for installation in self.get_pages(
            &format!("{api_base}/user/installations?per_page=100"),
            &headers,
            "installations",
        )? {
            let Some(id) = installation.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let text = |key: &str| {
                installation
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            };
            app_slug = app_slug.or_else(|| text("app_slug"));
            access.installations.push(AppInstallation {
                account: installation
                    .pointer("/account/login")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                selection: text("repository_selection").unwrap_or_else(|| "selected".into()),
                settings_url: text("html_url"),
            });
            access.repositories.extend(
                self.get_pages(
                    &format!("{api_base}/user/installations/{id}/repositories?per_page=100"),
                    &headers,
                    "repositories",
                )?
                .iter()
                .filter_map(|repository| repository.get("full_name").and_then(Value::as_str))
                .map(str::to_owned),
            );
        }
        access.repositories.sort_by_key(|name| name.to_lowercase());
        access.repositories.dedup();
        let web_base = self.web_base()?;
        access.install_url =
            app_slug.map(|slug| format!("{web_base}/apps/{slug}/installations/new"));
        Ok(access)
    }

    /// Collect `key`'s array across every page of a paginated GitHub list.
    fn get_pages(
        &self,
        url: &str,
        headers: &[(&str, String)],
        key: &str,
    ) -> Result<Vec<Value>, GitHubDeviceError> {
        let mut items = Vec::new();
        let mut next = Some(url.to_owned());
        let api_base = self.api_base()?;
        let mut walk = crate::github_pagination::Walk::new(100);
        while let Some(url) = next.take() {
            let url = crate::github_pagination::target(&api_base, &url)
                .map_err(|error| GitHubDeviceError::Invalid(error.into()))?;
            walk.enter(&url)
                .map_err(|error| GitHubDeviceError::Invalid(error.into()))?;
            let (value, link) = self.get_json_page(&url, headers)?;
            items.extend(
                value
                    .get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            next = link;
        }
        Ok(items)
    }

    fn require_client_id(&self) -> Result<(), GitHubDeviceError> {
        if self.client_id.trim().is_empty() {
            Err(GitHubDeviceError::MissingClientId)
        } else {
            Ok(())
        }
    }

    fn web_base(&self) -> Result<&str, GitHubDeviceError> {
        self.web_base
            .as_deref()
            .map_err(|error| GitHubDeviceError::InvalidWebBase(error.clone()))
    }

    fn api_base(&self) -> Result<String, GitHubDeviceError> {
        let web_base = self.web_base()?;
        Ok(if web_base == "https://github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("{web_base}/api/v3")
        })
    }

    fn post(&self, path: &str, body: Value) -> Result<Value, GitHubDeviceError> {
        let web_base = self.web_base()?;
        let response = self
            .transport
            .request(
                "POST",
                &format!("{web_base}{path}"),
                &[("Accept", "application/json".into())],
                Some(&body),
            )
            .map_err(GitHubDeviceError::Transport)?;
        let value: Value = serde_json::from_str(&response.body)
            .map_err(|error| GitHubDeviceError::Invalid(error.to_string()))?;
        if !(200..300).contains(&response.status) {
            return Err(GitHubDeviceError::Http {
                status: response.status,
                message: value
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(&response.body)
                    .to_owned(),
            });
        }
        Ok(value)
    }

    fn get_json_page(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<(Value, Option<String>), GitHubDeviceError> {
        let cooldown = self.authenticated_cooldown(headers);
        if let Some(seconds) = cooldown.as_ref().and_then(GitHubRateLimitState::remaining) {
            return Err(GitHubDeviceError::Http {
                status: 429,
                message: format!("GitHub rate limit cooldown is active; retry in {seconds}s"),
            });
        }
        let response = self
            .transport
            .request("GET", url, headers, None)
            .map_err(GitHubDeviceError::Transport)?;
        if let Some(seconds) = delay_seconds(
            response.status,
            &response.headers,
            &response.body,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        ) && let Some(cooldown) = &cooldown
        {
            let _ = cooldown.record(seconds);
        }
        let value: Value = serde_json::from_str(&response.body)
            .map_err(|error| GitHubDeviceError::Invalid(error.to_string()))?;
        if !(200..300).contains(&response.status) {
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or(&response.body);
            let saml = response.headers.contains_key("x-github-sso");
            return Err(GitHubDeviceError::Http {
                status: response.status,
                message: if saml {
                    format!(
                        "{message}; authorize the GitHub App for your SAML organization and try again"
                    )
                } else if response.status == 401 {
                    format!("{message}; sign in with GitHub again")
                } else {
                    message.to_owned()
                },
            });
        }
        let next = response
            .headers
            .get("link")
            .and_then(|link| crate::github::next_link(link));
        Ok((value, next))
    }

    fn authenticated_cooldown(&self, headers: &[(&str, String)]) -> Option<GitHubRateLimitState> {
        let home = self.rate_limit_home.as_deref()?;
        let token = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))?
            .1
            .strip_prefix("Bearer ")?;
        Some(GitHubRateLimitState::at(
            home,
            &self.api_base().ok()?,
            token,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HttpResponse;
    use hotsheet_sync::LockExt;
    use std::{
        collections::{HashMap, VecDeque},
        sync::Mutex,
    };

    struct Fake {
        responses: Mutex<VecDeque<HttpResponse>>,
        requests: Mutex<Vec<Value>>,
    }
    impl GitHubTransport for Fake {
        fn request(
            &self,
            _: &str,
            _: &str,
            _: &[(&str, String)],
            body: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            self.requests
                .lock_or_recover()
                .push(body.cloned().unwrap_or(Value::Null));
            self.responses
                .lock_or_recover()
                .pop_front()
                .ok_or("missing response".into())
        }
    }
    fn response(body: Value) -> HttpResponse {
        HttpResponse {
            status: 200,
            headers: HashMap::new(),
            body: body.to_string(),
        }
    }

    #[test]
    fn reads_current_login_from_enterprise_user_endpoint() {
        struct UserResponse;
        impl GitHubTransport for UserResponse {
            fn request(
                &self,
                method: &str,
                url: &str,
                headers: &[(&str, String)],
                _: Option<&Value>,
            ) -> Result<HttpResponse, String> {
                assert_eq!(method, "GET");
                assert_eq!(url, "https://ghe.test/api/v3/user");
                assert!(headers.iter().any(|(name, value)| {
                    *name == "Authorization" && value == "Bearer secret-token"
                }));
                Ok(response(json!({"login":"alice"})))
            }
        }
        let client = GitHubDeviceClient::new("client", "https://ghe.test", Arc::new(UserResponse));
        assert_eq!(client.current_login("secret-token").unwrap(), "alice");
    }

    #[test]
    fn hs2_4ehxxd_an_account_read_cools_later_authenticated_reads() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(VecDeque::from([HttpResponse {
                status: 429,
                headers: HashMap::from([("retry-after".into(), "30".into())]),
                body: json!({"message":"rate limited"}).to_string(),
            }])),
            requests: Mutex::new(vec![]),
        });
        let home = tempfile::tempdir().unwrap();
        let mut client = GitHubDeviceClient::new("client", "https://github.test", fake.clone());
        client.rate_limit_home = Some(home.path().to_owned());
        assert!(matches!(
            client.current_login("synthetic-token"),
            Err(GitHubDeviceError::Http { status: 429, .. })
        ));
        assert!(matches!(
            client.installed_repositories("synthetic-token"),
            Err(GitHubDeviceError::Http { status: 429, .. })
        ));
        assert_eq!(fake.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn handles_device_protocol_states_and_refresh_tokens() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(VecDeque::from([
                response(
                    json!({"device_code":"device","user_code":"ABCD-EFGH","verification_uri":"https://github.test/login/device","expires_in":900,"interval":5}),
                ),
                response(json!({"error":"authorization_pending"})),
                response(json!({"error":"slow_down"})),
                response(
                    json!({"access_token":"access","refresh_token":"refresh","expires_in":28800,"refresh_token_expires_in":15897600,"token_type":"bearer","scope":"repo"}),
                ),
                response(
                    json!({"access_token":"next","refresh_token":"next-refresh","expires_in":28800}),
                ),
                response(json!({"installations":[{"id":42}]})),
                response(
                    json!({"repositories":[{"full_name":"small-tale/hotsheet2"},{"full_name":"small-tale/docs"}]}),
                ),
            ])),
            requests: Mutex::new(vec![]),
        });
        let client = GitHubDeviceClient::new("client", "https://github.test", fake.clone());
        assert_eq!(client.start().unwrap().user_code, "ABCD-EFGH");
        assert_eq!(client.poll("device").unwrap(), DevicePoll::Pending);
        assert_eq!(client.poll("device").unwrap(), DevicePoll::SlowDown);
        let DevicePoll::Authorized(bundle) = client.poll("device").unwrap() else {
            panic!()
        };
        assert_eq!(
            bundle.refresh_token.as_ref().map(SecretString::expose),
            Some("refresh")
        );
        assert_eq!(
            client.refresh("refresh").unwrap().access_token.expose(),
            "next"
        );
        assert_eq!(
            client.installed_repositories("access").unwrap(),
            vec!["small-tale/docs", "small-tale/hotsheet2"]
        );
        assert!(fake.requests.lock_or_recover()[0].get("scope").is_none());
    }

    #[test]
    fn repository_access_follows_pagination_and_reports_installation_grants() {
        // HS2-27T5WT: users with many repositories saw one page (or one installation's picks).
        let page = |body: Value, next: Option<&str>| HttpResponse {
            status: 200,
            headers: next
                .map(|url| HashMap::from([("link".to_string(), format!("<{url}>; rel=\"next\""))]))
                .unwrap_or_default(),
            body: body.to_string(),
        };
        let fake = Arc::new(Fake {
            responses: Mutex::new(VecDeque::from([
                page(
                    json!({"installations":[{"id":1,"app_slug":"hot-sheet","repository_selection":"selected","html_url":"https://github.test/settings/installations/1","account":{"login":"synthetic-user"}}]}),
                    Some("https://github.test/api/v3/user/installations?page=2"),
                ),
                page(
                    json!({"installations":[{"id":2,"repository_selection":"all","account":{"login":"Small-Tale"}}]}),
                    None,
                ),
                page(
                    json!({"repositories":[{"full_name":"synthetic-user/Zeta"}]}),
                    Some("https://github.test/api/v3/user/installations/1/repositories?page=2"),
                ),
                page(
                    json!({"repositories":[{"full_name":"synthetic-user/alpha"}]}),
                    None,
                ),
                page(
                    json!({"repositories":[{"full_name":"Small-Tale/hotsheet2"},{"full_name":"synthetic-user/alpha"}]}),
                    None,
                ),
            ])),
            requests: Mutex::new(vec![]),
        });
        let client = GitHubDeviceClient::new("client", "https://github.test", fake.clone());
        let access = client.repository_access("token").unwrap();
        assert_eq!(
            access.repositories,
            [
                "Small-Tale/hotsheet2",
                "synthetic-user/alpha",
                "synthetic-user/Zeta"
            ]
        );
        assert_eq!(
            access.installations,
            [
                AppInstallation {
                    account: "synthetic-user".into(),
                    selection: "selected".into(),
                    settings_url: Some("https://github.test/settings/installations/1".into()),
                },
                AppInstallation {
                    account: "Small-Tale".into(),
                    selection: "all".into(),
                    settings_url: None,
                },
            ]
        );
        assert_eq!(
            access.install_url.as_deref(),
            Some("https://github.test/apps/hot-sheet/installations/new")
        );
        assert!(
            fake.responses.lock_or_recover().is_empty(),
            "every page was read"
        );
    }

    #[test]
    fn hs2_fdtj98_zero_installations_do_not_guess_an_app_slug() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(VecDeque::from([HttpResponse {
                status: 200,
                headers: HashMap::new(),
                body: json!({"installations": []}).to_string(),
            }])),
            requests: Mutex::new(vec![]),
        });
        let access = GitHubDeviceClient::new("client", "https://github.test", fake.clone())
            .repository_access("token")
            .unwrap();
        assert_eq!(access, RepositoryAccess::default());
        assert_eq!(fake.requests.lock_or_recover().len(), 1);
    }

    #[test]
    fn reports_expiry_denial_and_missing_configuration() {
        let fake = Arc::new(Fake {
            responses: Mutex::new(VecDeque::from([
                response(json!({"error":"expired_token"})),
                response(json!({"error":"access_denied"})),
            ])),
            requests: Mutex::new(vec![]),
        });
        let client = GitHubDeviceClient::new("client", "https://github.test", fake);
        assert_eq!(client.poll("one").unwrap(), DevicePoll::Expired);
        assert_eq!(client.poll("two").unwrap(), DevicePoll::Denied);
        assert!(matches!(
            GitHubDeviceClient::live("", "https://github.com").start(),
            Err(GitHubDeviceError::MissingClientId)
        ));
    }

    #[test]
    fn hs2_a8t481_token_bundle_redacts_debug_and_keeps_its_keychain_json() {
        let stored = json!({"access_token":"ghu_synthetic","refresh_token":"ghr_synthetic",
            "expires_in":28800,"refresh_token_expires_in":null,"token_type":"bearer","scope":"repo"});
        let bundle: GitHubTokenBundle = serde_json::from_value(stored.clone()).unwrap();
        let printed = format!("{bundle:?} {:?}", DevicePoll::Authorized(bundle.clone()));
        assert!(!printed.contains("synthetic"), "{printed}");
        assert!(printed.contains("<redacted>"), "{printed}");
        // The keychain record keeps its exact pre-HS2-A8T481 shape.
        assert_eq!(serde_json::to_value(&bundle).unwrap(), stored);
        let minimal: GitHubTokenBundle =
            serde_json::from_value(json!({"access_token":"ghu_synthetic"})).unwrap();
        assert_eq!(minimal.access_token.expose(), "ghu_synthetic");
        assert_eq!(minimal.refresh_token, None);
    }

    #[test]
    fn hs2_a8t481_provider_configs_redact_their_tokens() {
        let github = crate::GitHubConfig::new("gh", "acme/repo", "ghp_synthetic");
        let jira = crate::JiraConfig {
            connection_id: "jira".into(),
            project_key: "HS".into(),
            base_url: "https://jira.example.test".into(),
            email: "hs@example.test".into(),
            api_root: None,
            token: "jira_synthetic".into(),
            default: false,
            up_next_label: "up-next".into(),
            group_labels: false,
        };
        let gitlab = crate::GitLabConfig {
            connection_id: "gl".into(),
            project: "acme/repo".into(),
            api_base: "https://gitlab.example.test/api/v4".into(),
            token: "glpat_synthetic".into(),
            oauth: false,
            default: false,
            group_labels: false,
        };
        let printed = format!("{github:?} {jira:?} {gitlab:?}");
        assert!(!printed.contains("synthetic"), "{printed}");
        assert_eq!(printed.matches("token: <redacted>").count(), 3, "{printed}");
        assert_eq!(github.token.expose(), "ghp_synthetic");
    }
}

#[cfg(test)]
#[path = "github_device_origin_tests.rs"]
mod origin_tests;
