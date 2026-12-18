//! GitLab OAuth 2.0 sign-in for GitLab sources on gitlab.com and self-managed instances
//! (HS2-TQJBTF).
//!
//! The sign-in is an authorization-code grant with PKCE (S256) against the instance's own
//! OAuth provider, so the server keeps a refresh token and mints short-lived access tokens
//! from it (GitLab access tokens expire after two hours and every refresh rotates the refresh
//! token). Both the headless CLI (`hotsheet-cli gitlab-sign-in`) and the server keep one
//! `gitlab_oauth` bundle per sign-in in the OS keychain behind an opaque credential
//! reference: the application's client id (and secret, when the application is
//! confidential), its redirect URI, the instance, its REST API root, the signed-in username
//! and the persisted [`Grant`]. Every token read resolves the bundle as an `oauth_refresh`
//! grant through the credential contract (HS2-BTPA9Q, `docs/04` §4.7.1), like the Jira
//! sign-in (HS2-HP35HT).
//!
//! A GitLab source signed in this way records `settings.auth = "oauth"` and its instance's
//! `settings.api_base`, and sends `Authorization: Bearer`. Pasted personal, project and group
//! access tokens remain the fallback, unchanged (`PRIVATE-TOKEN`).

use std::sync::Arc;

use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::credential_resolution::{
    CredentialError, CredentialRef, EndpointError, Grant, GrantStore, MintedToken, TokenEndpoint,
    provider_capabilities, resolve_grant,
};
use hotsheet_ticketing::{KeyRegistry, SecretError, SecretStore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::github::{GitHubTransport as HttpTransport, UreqGitHubTransport};
use crate::jira_oauth::{self, JiraOAuthError};

/// The public GitLab instance.
pub const GITLAB_COM: &str = "https://gitlab.com";
/// The scope the GitLab provider needs. It creates and edits issues, notes, labels and
/// uploads; `read_api` cannot write and GitLab offers no narrower write scope.
pub const SCOPES: &[&str] = &["api"];
/// The bundle's `kind`, which tells a sign-in apart from a pasted access token.
pub const BUNDLE_KIND: &str = "gitlab_oauth";
/// The source setting that marks a GitLab source as signed in with OAuth.
pub const AUTH_SETTING: &str = "auth";
/// The [`AUTH_SETTING`] value of a signed-in source.
pub const OAUTH_AUTH: &str = "oauth";
/// The audit consumer of every GitLab OAuth token read.
const CONSUMER: &str = "gitlab";
/// An access token is refreshed this many seconds before it expires.
const REFRESH_MARGIN: i64 = 60;

#[derive(Debug, thiserror::Error)]
pub enum GitLabOAuthError {
    #[error("GitLab sign-in was denied: {0}")]
    Denied(String),
    #[error("the authorization response does not match this sign-in (state mismatch)")]
    StateMismatch,
    #[error("the authorization response has no code")]
    MissingCode,
    #[error("the GitLab {0} must be https (or http on a loopback host for tests)")]
    InsecureBase(&'static str),
    #[error("GitLab token request failed: {0}")]
    GitLab(String),
    #[error("stored GitLab sign-in is invalid: {0}")]
    Invalid(String),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
}

impl From<JiraOAuthError> for GitLabOAuthError {
    /// The shared authorization-code helpers report in Jira's terms; keep their meaning.
    fn from(error: JiraOAuthError) -> Self {
        match error {
            JiraOAuthError::Denied(reason) => Self::Denied(reason),
            JiraOAuthError::StateMismatch => Self::StateMismatch,
            JiraOAuthError::MissingCode => Self::MissingCode,
            JiraOAuthError::InsecureBase(what) => Self::InsecureBase(what),
            other => Self::GitLab(other.to_string()),
        }
    }
}

/// The instance URL without a trailing slash; self-managed instances may live under a path.
pub fn normalize_instance(instance: &str) -> String {
    instance.trim().trim_end_matches('/').to_owned()
}

/// The REST API root of `instance`.
pub fn api_base_for(instance: &str) -> String {
    format!("{}/api/v4", normalize_instance(instance))
}

fn secure(base: &str, what: &'static str) -> Result<(), GitLabOAuthError> {
    jira_oauth::secure_base(base, what).map_err(|_| GitLabOAuthError::InsecureBase(what))
}

/// The registered GitLab OAuth application and the instance it belongs to.
#[derive(Clone)]
pub struct GitLabOAuthApp {
    pub client_id: String,
    /// The application's secret, when it is registered as confidential.
    pub client_secret: Option<SecretString>,
    /// The redirect URI registered for the application; GitLab shows the code on it.
    pub redirect_uri: String,
    /// The instance's web root, such as `https://gitlab.com` or `https://git.example.com`.
    pub instance: String,
}

impl std::fmt::Debug for GitLabOAuthApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitLabOAuthApp")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("redirect_uri", &self.redirect_uri)
            .field("instance", &self.instance)
            .finish()
    }
}

impl GitLabOAuthApp {
    pub fn new(
        client_id: impl Into<String>,
        client_secret: Option<SecretString>,
        redirect_uri: impl Into<String>,
        instance: &str,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret,
            redirect_uri: redirect_uri.into(),
            instance: normalize_instance(instance),
        }
    }

    /// Refuse an instance that would carry tokens or secrets in clear text.
    pub fn validate(&self) -> Result<(), GitLabOAuthError> {
        secure(&self.instance, "instance URL")
    }

    pub fn api_base(&self) -> String {
        api_base_for(&self.instance)
    }
}

/// One sign-in attempt: its anti-forgery `state` and PKCE verifier stay with the caller
/// until the authorization response comes back.
pub struct PendingSignIn {
    pub state: String,
    verifier: SecretString,
    pub authorization_url: String,
}

impl PendingSignIn {
    /// Start a sign-in: a fresh state and PKCE verifier, and the URL the user opens in any
    /// browser on any device.
    pub fn start(app: &GitLabOAuthApp) -> Result<Self, GitLabOAuthError> {
        app.validate()?;
        let state = jira_oauth::random_token(16)?;
        let verifier = jira_oauth::random_token(32)?;
        let authorization_url =
            authorization_url(app, &state, &jira_oauth::pkce_challenge(&verifier));
        Ok(Self {
            state,
            verifier: SecretString::new(verifier),
            authorization_url,
        })
    }

    /// The PKCE verifier sent with the code exchange.
    pub fn verifier(&self) -> &str {
        self.verifier.expose()
    }
}

/// The instance's authorization URL for `app`.
pub fn authorization_url(app: &GitLabOAuthApp, state: &str, challenge: &str) -> String {
    let mut url = url::Url::parse(&format!("{}/oauth/authorize", app.instance))
        .expect("validated instance URL");
    url.query_pairs_mut()
        .append_pair("client_id", &app.client_id)
        .append_pair("redirect_uri", &app.redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("state", state)
        .append_pair("scope", &SCOPES.join(" "))
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// Read the code from what the user pasted: the whole redirect URL (whose `state` must match)
/// or the bare code.
pub fn parse_authorization_response(
    pasted: &str,
    expected_state: &str,
) -> Result<String, GitLabOAuthError> {
    Ok(jira_oauth::parse_authorization_response(
        pasted,
        expected_state,
    )?)
}

/// What GitLab's token endpoint returns.
#[derive(Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: SecretString,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub refresh_token: Option<SecretString>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
}

impl std::fmt::Debug for TokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("access_token", &"<redacted>")
            .field("expires_in", &self.expires_in)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("scope", &self.scope)
            .finish()
    }
}

impl TokenResponse {
    fn details(&self) -> serde_json::Map<String, Value> {
        let mut details = serde_json::Map::new();
        if let Some(scope) = &self.scope {
            details.insert("scope".into(), Value::String(scope.clone()));
        }
        if let Some(kind) = &self.token_type {
            details.insert("token_type".into(), Value::String(kind.clone()));
        }
        details
    }
}

enum TokenFailure {
    Revoked,
    Transport(String),
    Other(String),
}

/// Talks to the instance's token endpoint and the signed-in user lookup.
pub struct GitLabOAuthClient {
    app: GitLabOAuthApp,
    transport: Arc<dyn HttpTransport>,
}

impl GitLabOAuthClient {
    pub fn new(app: GitLabOAuthApp, transport: Arc<dyn HttpTransport>) -> Self {
        Self { app, transport }
    }

    pub fn live(app: GitLabOAuthApp) -> Self {
        Self::new(app, Arc::new(UreqGitHubTransport))
    }

    fn token_request(&self, mut body: Value) -> Result<TokenResponse, TokenFailure> {
        body["client_id"] = Value::String(self.app.client_id.clone());
        body["redirect_uri"] = Value::String(self.app.redirect_uri.clone());
        if let Some(secret) = &self.app.client_secret {
            body["client_secret"] = Value::String(secret.expose().to_owned());
        }
        let url = format!("{}/oauth/token", self.app.instance);
        let headers = [
            ("Content-Type", "application/json".to_owned()),
            ("Accept", "application/json".to_owned()),
            ("User-Agent", "hotsheet2".to_owned()),
        ];
        let response = self
            .transport
            .request("POST", &url, &headers, Some(&body))
            .map_err(TokenFailure::Transport)?;
        if (200..300).contains(&response.status) {
            return serde_json::from_str(&response.body)
                .map_err(|_| TokenFailure::Other("unexpected token response".into()));
        }
        let error = serde_json::from_str::<Value>(&response.body)
            .ok()
            .and_then(|body| body.get("error").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default();
        // GitLab (Doorkeeper) answers an expired, revoked or already-rotated refresh token
        // (or a reused code) with 400/401 and `invalid_grant`; a removed application or a
        // revoked authorization can also surface as `unauthorized_client`/`access_denied`.
        if matches!(response.status, 400 | 401 | 403)
            && matches!(
                error.as_str(),
                "invalid_grant" | "unauthorized_client" | "access_denied"
            )
        {
            return Err(TokenFailure::Revoked);
        }
        Err(TokenFailure::Other(format!(
            "HTTP {}{}",
            response.status,
            if error.is_empty() {
                String::new()
            } else {
                format!(" ({error})")
            }
        )))
    }

    /// Exchange the authorization code for the first token pair.
    pub fn exchange(&self, code: &str, verifier: &str) -> Result<TokenResponse, GitLabOAuthError> {
        let tokens = self
            .token_request(json!({
                "grant_type": "authorization_code",
                "code": code,
                "code_verifier": verifier,
            }))
            .map_err(|failure| match failure {
                TokenFailure::Revoked => {
                    GitLabOAuthError::GitLab("the authorization code was refused".into())
                }
                TokenFailure::Transport(message) | TokenFailure::Other(message) => {
                    GitLabOAuthError::GitLab(message)
                }
            })?;
        if tokens.refresh_token.is_none() {
            return Err(GitLabOAuthError::GitLab(
                "GitLab returned no refresh token".into(),
            ));
        }
        Ok(tokens)
    }

    /// Mint a new access token (and a rotated refresh token) from `refresh_token`.
    pub fn refresh(&self, refresh_token: &str) -> Result<TokenResponse, EndpointError> {
        self.token_request(json!({
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
        }))
        .map_err(|failure| match failure {
            TokenFailure::Revoked => EndpointError::Revoked,
            TokenFailure::Transport(message) | TokenFailure::Other(message) => {
                EndpointError::Failed(message)
            }
        })
    }

    /// The signed-in user's username (`GET /api/v4/user`), which also proves the token works
    /// against the instance's REST API.
    pub fn username(&self, access_token: &str) -> Result<String, GitLabOAuthError> {
        let url = format!("{}/user", self.app.api_base());
        let headers = [
            ("Authorization", format!("Bearer {access_token}")),
            ("Accept", "application/json".to_owned()),
            ("User-Agent", "hotsheet2".to_owned()),
        ];
        let response = self
            .transport
            .request("GET", &url, &headers, None)
            .map_err(GitLabOAuthError::GitLab)?;
        if !(200..300).contains(&response.status) {
            return Err(GitLabOAuthError::GitLab(format!(
                "the signed-in user lookup returned HTTP {}",
                response.status
            )));
        }
        serde_json::from_str::<Value>(&response.body)
            .ok()
            .and_then(|user| {
                user.get("username")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .filter(|username| !username.is_empty())
            .ok_or_else(|| GitLabOAuthError::GitLab("unexpected user response".into()))
    }
}

/// The keychain bundle of one GitLab sign-in.
#[derive(Clone, Serialize, Deserialize)]
pub struct GitLabOAuthBundle {
    pub kind: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<SecretString>,
    pub redirect_uri: String,
    /// The instance's web root, such as `https://gitlab.com`.
    pub instance: String,
    /// The instance's REST API root (`{instance}/api/v4`), which the source must match.
    pub api_base: String,
    pub username: String,
    #[serde(flatten)]
    pub grant: Grant,
}

impl std::fmt::Debug for GitLabOAuthBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitLabOAuthBundle")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("instance", &self.instance)
            .field("api_base", &self.api_base)
            .field("username", &self.username)
            .field("grant", &self.grant)
            .finish()
    }
}

impl GitLabOAuthBundle {
    /// Parse a stored value; `None` when it is not a GitLab sign-in (a pasted access token).
    pub fn parse(raw: &str) -> Option<Result<Self, GitLabOAuthError>> {
        let value = serde_json::from_str::<Value>(raw).ok()?;
        if value.get("kind").and_then(Value::as_str) != Some(BUNDLE_KIND) {
            return None;
        }
        Some(
            serde_json::from_value::<Self>(value)
                .map_err(|error| GitLabOAuthError::Invalid(error.to_string()))
                .and_then(|bundle| {
                    secure(&bundle.instance, "instance URL")?;
                    secure(&bundle.api_base, "API base")?;
                    Ok(bundle)
                }),
        )
    }

    fn app(&self) -> GitLabOAuthApp {
        GitLabOAuthApp {
            client_id: self.client_id.clone(),
            client_secret: self.client_secret.clone(),
            redirect_uri: self.redirect_uri.clone(),
            instance: self.instance.clone(),
        }
    }
}

/// What a completed sign-in stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub credential_reference: String,
    pub instance: String,
    pub api_base: String,
    pub username: String,
}

/// Finish a sign-in: exchange the code, look up the signed-in user and store the bundle
/// under `reference` in one write. The instance is recorded as the key's metadata.
pub fn complete_sign_in<S: SecretStore>(
    client: &GitLabOAuthClient,
    pending: &PendingSignIn,
    pasted: &str,
    keys: &KeyRegistry<S>,
    reference: &str,
    now: i64,
) -> Result<SignedIn, GitLabOAuthError> {
    client.app.validate()?;
    let code = parse_authorization_response(pasted, &pending.state)?;
    let tokens = client.exchange(&code, pending.verifier())?;
    let username = client.username(tokens.access_token.expose())?;
    let app = &client.app;
    let bundle = GitLabOAuthBundle {
        kind: BUNDLE_KIND.into(),
        client_id: app.client_id.clone(),
        client_secret: app.client_secret.clone(),
        redirect_uri: app.redirect_uri.clone(),
        instance: app.instance.clone(),
        api_base: app.api_base(),
        username: username.clone(),
        grant: Grant {
            details: tokens.details(),
            expires_at: tokens
                .expires_in
                .map(|seconds| now.saturating_add(seconds.max(0))),
            refresh_token: tokens.refresh_token,
            access_token: Some(tokens.access_token),
        },
    };
    let raw = serde_json::to_string(&bundle)
        .map_err(|error| GitLabOAuthError::Invalid(error.to_string()))?;
    keys.set(reference, &raw)?;
    // The credential is stored; the instance is display and account metadata only.
    if let Err(error) = keys.record_site(reference, &app.instance) {
        tracing::warn!(%error, "recording the GitLab instance failed");
    }
    Ok(SignedIn {
        credential_reference: reference.to_owned(),
        instance: app.instance.clone(),
        api_base: bundle.api_base,
        username,
    })
}

/// The non-secret facts a GitLab source signed in with one bundle records in its settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthSource {
    pub instance: String,
    pub api_base: String,
    pub username: String,
}

/// The connection settings a GitLab source signed in with `raw` needs, or `None` when `raw`
/// is a pasted access token.
pub fn connection_settings(raw: &str) -> Option<Result<OAuthSource, GitLabOAuthError>> {
    GitLabOAuthBundle::parse(raw).map(|bundle| {
        bundle.map(|bundle| OAuthSource {
            instance: bundle.instance,
            api_base: bundle.api_base,
            username: bundle.username,
        })
    })
}

/// Whether a GitLab source's settings mark it as signed in with OAuth.
pub fn uses_oauth(settings: &Value) -> bool {
    settings.get(AUTH_SETTING).and_then(Value::as_str) == Some(OAUTH_AUTH)
}

fn same_api_base(left: &str, right: &str) -> bool {
    left.trim_end_matches('/')
        .eq_ignore_ascii_case(right.trim_end_matches('/'))
}

/// A [`GrantStore`] over one keychain bundle: every save rewrites the whole bundle.
struct BundleGrant<'a, S: SecretStore> {
    keys: &'a KeyRegistry<S>,
    reference: &'a str,
    api_base: &'a str,
}

impl<S: SecretStore> BundleGrant<'_, S> {
    fn read(&self) -> Result<GitLabOAuthBundle, CredentialError> {
        // Like every connection credential read, an explicit `HOTSHEET_API_KEY_*` value wins.
        let raw = match self.keys.get(self.reference) {
            Ok(raw) => raw,
            Err(SecretError::NotFound(_)) => {
                return Err(CredentialError::Missing(self.reference.to_owned()));
            }
            Err(error) => return Err(error.into()),
        };
        let bundle = GitLabOAuthBundle::parse(&raw)
            .ok_or_else(|| {
                CredentialError::Source(
                    "the GitLab source expects a GitLab sign-in, not a pasted token".into(),
                )
            })?
            .map_err(|error| CredentialError::Source(error.to_string()))?;
        // A sign-in for one instance never sends its token to another.
        if !same_api_base(&bundle.api_base, self.api_base) {
            return Err(CredentialError::Source(
                "the GitLab source's API base does not match its stored sign-in; sign in again"
                    .into(),
            ));
        }
        Ok(bundle)
    }
}

impl<S: SecretStore> GrantStore for BundleGrant<'_, S> {
    fn load(&self) -> Result<Option<Grant>, CredentialError> {
        self.read().map(|bundle| Some(bundle.grant))
    }

    fn save(&self, grant: &Grant) -> Result<(), CredentialError> {
        // Re-read under the refresh lock so the rest of the bundle is kept as stored.
        let mut bundle = self.read()?;
        bundle.grant = grant.clone();
        let raw = serde_json::to_string(&bundle)
            .map_err(|error| CredentialError::Source(error.to_string()))?;
        Ok(self.keys.set(self.reference, &raw)?)
    }

    fn refresh_margin(&self) -> i64 {
        REFRESH_MARGIN
    }

    fn lock_key(&self) -> String {
        format!("gitlab-oauth:{}", self.reference)
    }
}

struct ClientEndpoint<'a>(&'a GitLabOAuthClient);

impl TokenEndpoint for ClientEndpoint<'_> {
    fn refresh(&self, refresh_token: &str) -> Result<MintedToken, EndpointError> {
        let tokens = self.0.refresh(refresh_token)?;
        let details = tokens.details();
        Ok(MintedToken {
            access_token: tokens.access_token,
            expires_in: tokens.expires_in,
            refresh_token: tokens.refresh_token,
            details,
        })
    }
}

/// Resolve the access token of the sign-in stored under `reference` for a source whose
/// `settings.api_base` is `api_base`, refreshing it through the instance when it is due.
pub fn access_token<S: SecretStore>(
    keys: &KeyRegistry<S>,
    reference: &str,
    api_base: &str,
    now: i64,
) -> Result<String, CredentialError> {
    access_token_with(keys, reference, api_base, now, GitLabOAuthClient::live)
}

/// [`access_token`] with the client built by `client` (fake GitLab servers in tests).
pub fn access_token_with<S: SecretStore>(
    keys: &KeyRegistry<S>,
    reference: &str,
    api_base: &str,
    now: i64,
    client: impl FnOnce(GitLabOAuthApp) -> GitLabOAuthClient,
) -> Result<String, CredentialError> {
    let store = BundleGrant {
        keys,
        reference,
        api_base,
    };
    // The application and instance come from the stored bundle, never from the source.
    let client = client(store.read()?.app());
    let resolved = resolve_grant(
        &CredentialRef(reference.to_owned()),
        &store,
        &ClientEndpoint(&client),
        &provider_capabilities("gitlab"),
        now,
        CONSUMER,
    )?;
    Ok(resolved.value)
}

#[cfg(test)]
#[path = "gitlab_oauth_tests.rs"]
mod tests;
