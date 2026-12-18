//! Atlassian OAuth 2.0 (3LO) sign-in for Jira Cloud sources (HS2-HP35HT).
//!
//! The sign-in is an authorization-code grant with PKCE and `offline_access`, so the server
//! keeps a refresh token and mints short-lived access tokens from it. Both the headless CLI
//! (`hotsheet-cli jira-sign-in`) and the server keep one `jira_oauth` bundle per sign-in in
//! the OS keychain behind an opaque credential reference: the app's client id (and secret,
//! when the registered app has one), the Jira site, its Atlassian cloud id and the persisted
//! [`Grant`]. Every token read resolves the bundle as an `oauth_refresh` grant through the
//! credential contract (HS2-BTPA9Q, `docs/04` §4.7.1): a persisted access token that is still
//! valid is reused, otherwise the token endpoint mints one and the whole bundle, with the
//! rotated refresh token, is rewritten in one write.
//!
//! A Jira source signed in this way records the cloud id in `settings.cloud_id` and reaches
//! the REST API through the Atlassian API gateway (`{api_base}/ex/jira/{cloud_id}`) with a
//! bearer token. Pasted API tokens remain the fallback for instances without 3LO (Jira Data
//! Center), unchanged.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::credential_resolution::{
    CredentialError, CredentialRef, EndpointError, Grant, GrantStore, MintedToken, TokenEndpoint,
    provider_capabilities, resolve_grant,
};
use hotsheet_ticketing::{KeyRegistry, SecretError, SecretStore};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::github::{GitHubTransport as HttpTransport, UreqGitHubTransport};

/// Atlassian's authorization server.
pub const AUTH_BASE: &str = "https://auth.atlassian.com";
/// Atlassian's API gateway, which routes `/ex/jira/{cloud_id}` to one Jira Cloud site.
pub const API_BASE: &str = "https://api.atlassian.com";
/// The minimum scopes the Jira provider uses: issue reads and writes (including properties,
/// comments, attachments and transitions), the signed-in user for claims and assignment, and
/// `offline_access` for a refresh token.
pub const SCOPES: &[&str] = &[
    "read:jira-work",
    "write:jira-work",
    "read:jira-user",
    "offline_access",
];
/// The bundle's `kind`, which tells a sign-in apart from a pasted API token.
pub const BUNDLE_KIND: &str = "jira_oauth";
/// The audit consumer of every Jira OAuth token read.
const CONSUMER: &str = "jira";
/// An access token is refreshed this many seconds before it expires.
const REFRESH_MARGIN: i64 = 60;

#[derive(Debug, thiserror::Error)]
pub enum JiraOAuthError {
    #[error("Jira sign-in was denied: {0}")]
    Denied(String),
    #[error("the authorization response does not match this sign-in (state mismatch)")]
    StateMismatch,
    #[error("the authorization response has no code")]
    MissingCode,
    #[error("Atlassian {0} must be https (or http on a loopback host for tests)")]
    InsecureBase(&'static str),
    #[error("Atlassian token request failed: {0}")]
    Atlassian(String),
    #[error(
        "this sign-in cannot reach the Jira site {0}; grant the app access to it and sign in again"
    )]
    SiteNotGranted(String),
    #[error("this sign-in can reach several Jira sites; pass the site to use: {0}")]
    SiteAmbiguous(String),
    #[error("stored Jira sign-in is invalid: {0}")]
    Invalid(String),
    #[error("the Jira source's cloud id does not match its stored sign-in; sign in again")]
    CloudMismatch,
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Credential(#[from] CredentialError),
}

/// The registered Atlassian OAuth app and the endpoints it talks to.
#[derive(Clone)]
pub struct JiraOAuthApp {
    pub client_id: String,
    /// The app's client secret, when its registration requires one in the token exchange.
    pub client_secret: Option<SecretString>,
    /// The callback URL registered for the app; Atlassian shows the code on it.
    pub redirect_uri: String,
    pub auth_base: String,
    pub api_base: String,
}

impl std::fmt::Debug for JiraOAuthApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JiraOAuthApp")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("redirect_uri", &self.redirect_uri)
            .field("auth_base", &self.auth_base)
            .field("api_base", &self.api_base)
            .finish()
    }
}

impl JiraOAuthApp {
    /// An app against Atlassian's production endpoints.
    pub fn new(
        client_id: impl Into<String>,
        client_secret: Option<SecretString>,
        redirect_uri: impl Into<String>,
    ) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret,
            redirect_uri: redirect_uri.into(),
            auth_base: AUTH_BASE.into(),
            api_base: API_BASE.into(),
        }
    }

    /// Refuse endpoints that would carry tokens or secrets in clear text.
    pub fn validate(&self) -> Result<(), JiraOAuthError> {
        secure_base(&self.auth_base, "auth base")?;
        secure_base(&self.api_base, "API base")?;
        Ok(())
    }
}

/// An `https` origin, or `http` on a loopback host (fake servers in tests).
pub fn secure_base(base: &str, what: &'static str) -> Result<(), JiraOAuthError> {
    let url = url::Url::parse(base).map_err(|_| JiraOAuthError::InsecureBase(what))?;
    let loopback = matches!(
        url.host_str(),
        Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
    );
    match url.scheme() {
        "https" => Ok(()),
        "http" if loopback => Ok(()),
        _ => Err(JiraOAuthError::InsecureBase(what)),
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
    pub fn start(app: &JiraOAuthApp) -> Result<Self, JiraOAuthError> {
        app.validate()?;
        let state = random_token(16)?;
        let verifier = random_token(32)?;
        let authorization_url = authorization_url(app, &state, &pkce_challenge(&verifier));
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

pub(crate) fn random_token(bytes: usize) -> Result<String, JiraOAuthError> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer)
        .map_err(|error| JiraOAuthError::Atlassian(format!("no system randomness: {error}")))?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

/// The S256 PKCE challenge for `verifier` (RFC 7636).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Atlassian's 3LO authorization URL for `app`.
pub fn authorization_url(app: &JiraOAuthApp, state: &str, challenge: &str) -> String {
    let mut url = url::Url::parse(&format!(
        "{}/authorize",
        app.auth_base.trim_end_matches('/')
    ))
    .expect("validated auth base");
    url.query_pairs_mut()
        .append_pair("audience", "api.atlassian.com")
        .append_pair("client_id", &app.client_id)
        .append_pair("scope", &SCOPES.join(" "))
        .append_pair("redirect_uri", &app.redirect_uri)
        .append_pair("state", state)
        .append_pair("response_type", "code")
        .append_pair("prompt", "consent")
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// Read the code from what the user pasted: the whole redirect URL (whose `state` must match)
/// or the bare code.
pub fn parse_authorization_response(
    pasted: &str,
    expected_state: &str,
) -> Result<String, JiraOAuthError> {
    let pasted = pasted.trim();
    if pasted.is_empty() {
        return Err(JiraOAuthError::MissingCode);
    }
    let Ok(url) = url::Url::parse(pasted) else {
        return Ok(pasted.to_owned());
    };
    let field = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if let Some(error) = field("error") {
        return Err(JiraOAuthError::Denied(error));
    }
    if field("state").as_deref() != Some(expected_state) {
        return Err(JiraOAuthError::StateMismatch);
    }
    field("code")
        .filter(|code| !code.is_empty())
        .ok_or(JiraOAuthError::MissingCode)
}

/// What Atlassian's token endpoint returns.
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

/// One Jira Cloud site the signed-in user granted the app.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AccessibleResource {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub scopes: Vec<String>,
}

/// Talks to Atlassian's token endpoint and resource lookup.
pub struct JiraOAuthClient {
    app: JiraOAuthApp,
    transport: Arc<dyn HttpTransport>,
}

impl JiraOAuthClient {
    pub fn new(app: JiraOAuthApp, transport: Arc<dyn HttpTransport>) -> Self {
        Self { app, transport }
    }

    pub fn live(app: JiraOAuthApp) -> Self {
        Self::new(app, Arc::new(UreqGitHubTransport))
    }

    fn token_request(&self, mut body: Value) -> Result<TokenResponse, TokenFailure> {
        body["client_id"] = Value::String(self.app.client_id.clone());
        if let Some(secret) = &self.app.client_secret {
            body["client_secret"] = Value::String(secret.expose().to_owned());
        }
        let url = format!("{}/oauth/token", self.app.auth_base.trim_end_matches('/'));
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
        // Atlassian answers an expired, revoked or already-rotated refresh token (or a
        // reused code) with 400/401/403 and one of these errors.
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
    pub fn exchange(&self, code: &str, verifier: &str) -> Result<TokenResponse, JiraOAuthError> {
        let tokens = self
            .token_request(json!({
                "grant_type": "authorization_code",
                "code": code,
                "redirect_uri": self.app.redirect_uri,
                "code_verifier": verifier,
            }))
            .map_err(|failure| match failure {
                TokenFailure::Revoked => {
                    JiraOAuthError::Atlassian("the authorization code was refused".into())
                }
                TokenFailure::Transport(message) | TokenFailure::Other(message) => {
                    JiraOAuthError::Atlassian(message)
                }
            })?;
        if tokens.refresh_token.is_none() {
            return Err(JiraOAuthError::Atlassian(
                "Atlassian returned no refresh token; the app must request offline_access".into(),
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

    /// The Jira Cloud sites the access token can reach.
    pub fn accessible_resources(
        &self,
        access_token: &str,
    ) -> Result<Vec<AccessibleResource>, JiraOAuthError> {
        let url = format!(
            "{}/oauth/token/accessible-resources",
            self.app.api_base.trim_end_matches('/')
        );
        let headers = [
            ("Authorization", format!("Bearer {access_token}")),
            ("Accept", "application/json".to_owned()),
            ("User-Agent", "hotsheet2".to_owned()),
        ];
        let response = self
            .transport
            .request("GET", &url, &headers, None)
            .map_err(JiraOAuthError::Atlassian)?;
        if !(200..300).contains(&response.status) {
            return Err(JiraOAuthError::Atlassian(format!(
                "accessible-resources returned HTTP {}",
                response.status
            )));
        }
        serde_json::from_str(&response.body).map_err(|_| {
            JiraOAuthError::Atlassian("unexpected accessible-resources response".into())
        })
    }
}

enum TokenFailure {
    Revoked,
    Transport(String),
    Other(String),
}

fn normalize_site(site: &str) -> String {
    site.trim().trim_end_matches('/').to_ascii_lowercase()
}

/// Pick the granted site matching `site`, or the only granted Jira site when none is named.
pub fn select_resource(
    resources: &[AccessibleResource],
    site: Option<&str>,
) -> Result<AccessibleResource, JiraOAuthError> {
    let jira: Vec<_> = resources
        .iter()
        .filter(|resource| {
            resource.scopes.is_empty() || resource.scopes.iter().any(|scope| scope.contains("jira"))
        })
        .collect();
    if let Some(site) = site {
        let wanted = normalize_site(site);
        return jira
            .into_iter()
            .find(|resource| normalize_site(&resource.url) == wanted)
            .cloned()
            .ok_or_else(|| JiraOAuthError::SiteNotGranted(site.to_owned()));
    }
    match jira.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(JiraOAuthError::SiteNotGranted("(none granted)".into())),
        several => Err(JiraOAuthError::SiteAmbiguous(
            several
                .iter()
                .map(|resource| resource.url.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        )),
    }
}

/// The keychain bundle of one Jira sign-in.
#[derive(Clone, Serialize, Deserialize)]
pub struct JiraOAuthBundle {
    pub kind: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<SecretString>,
    pub redirect_uri: String,
    pub auth_base: String,
    pub api_base: String,
    /// The Jira site URL, such as `https://acme.atlassian.net`.
    pub site: String,
    pub cloud_id: String,
    #[serde(flatten)]
    pub grant: Grant,
}

impl std::fmt::Debug for JiraOAuthBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JiraOAuthBundle")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("site", &self.site)
            .field("cloud_id", &self.cloud_id)
            .field("grant", &self.grant)
            .finish()
    }
}

impl JiraOAuthBundle {
    /// Parse a stored value; `None` when it is not a Jira sign-in (a pasted API token).
    pub fn parse(raw: &str) -> Option<Result<Self, JiraOAuthError>> {
        let value = serde_json::from_str::<Value>(raw).ok()?;
        if value.get("kind").and_then(Value::as_str) != Some(BUNDLE_KIND) {
            return None;
        }
        Some(
            serde_json::from_value::<Self>(value)
                .map_err(|error| JiraOAuthError::Invalid(error.to_string()))
                .and_then(|bundle| {
                    secure_base(&bundle.auth_base, "auth base")?;
                    secure_base(&bundle.api_base, "API base")?;
                    Ok(bundle)
                }),
        )
    }

    fn app(&self) -> JiraOAuthApp {
        JiraOAuthApp {
            client_id: self.client_id.clone(),
            client_secret: self.client_secret.clone(),
            redirect_uri: self.redirect_uri.clone(),
            auth_base: self.auth_base.clone(),
            api_base: self.api_base.clone(),
        }
    }
}

/// What a completed sign-in stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub credential_reference: String,
    pub site: String,
    pub cloud_id: String,
}

/// Finish a sign-in: exchange the code, look up the granted site's cloud id and store the
/// bundle under `reference` in one write. The site is recorded as the key's metadata.
pub fn complete_sign_in<S: SecretStore>(
    client: &JiraOAuthClient,
    pending: &PendingSignIn,
    pasted: &str,
    site: Option<&str>,
    keys: &KeyRegistry<S>,
    reference: &str,
    now: i64,
) -> Result<SignedIn, JiraOAuthError> {
    let code = parse_authorization_response(pasted, &pending.state)?;
    let tokens = client.exchange(&code, pending.verifier())?;
    let resources = client.accessible_resources(tokens.access_token.expose())?;
    let resource = select_resource(&resources, site)?;
    let site = resource.url.trim_end_matches('/').to_owned();
    let bundle = JiraOAuthBundle {
        kind: BUNDLE_KIND.into(),
        client_id: client.app.client_id.clone(),
        client_secret: client.app.client_secret.clone(),
        redirect_uri: client.app.redirect_uri.clone(),
        auth_base: client.app.auth_base.clone(),
        api_base: client.app.api_base.clone(),
        site: site.clone(),
        cloud_id: resource.id.clone(),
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
        .map_err(|error| JiraOAuthError::Invalid(error.to_string()))?;
    keys.set(reference, &raw)?;
    // The credential is stored; the site is display and account metadata only.
    if let Err(error) = keys.record_site(reference, &site) {
        tracing::warn!(%error, "recording the Jira site failed");
    }
    Ok(SignedIn {
        credential_reference: reference.to_owned(),
        site,
        cloud_id: resource.id,
    })
}

/// The non-secret facts a Jira source signed in with one bundle records in its settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthSource {
    pub site: String,
    pub cloud_id: String,
    pub api_base: String,
}

/// The connection settings a Jira source signed in with `raw` needs, or `None` when `raw`
/// is a pasted API token.
pub fn connection_settings(raw: &str) -> Option<Result<OAuthSource, JiraOAuthError>> {
    JiraOAuthBundle::parse(raw).map(|bundle| {
        bundle.map(|bundle| OAuthSource {
            site: bundle.site,
            cloud_id: bundle.cloud_id,
            api_base: bundle.api_base,
        })
    })
}

/// A [`GrantStore`] over one keychain bundle: every save rewrites the whole bundle.
struct BundleGrant<'a, S: SecretStore> {
    keys: &'a KeyRegistry<S>,
    reference: &'a str,
    cloud_id: &'a str,
}

impl<S: SecretStore> BundleGrant<'_, S> {
    fn read(&self) -> Result<JiraOAuthBundle, CredentialError> {
        // Like every connection credential read, an explicit `HOTSHEET_API_KEY_*` value wins.
        let raw = match self.keys.get(self.reference) {
            Ok(raw) => raw,
            Err(SecretError::NotFound(_)) => {
                return Err(CredentialError::Missing(self.reference.to_owned()));
            }
            Err(error) => return Err(error.into()),
        };
        let bundle = JiraOAuthBundle::parse(&raw)
            .ok_or_else(|| {
                CredentialError::Source(
                    "the Jira source expects an Atlassian sign-in, not a pasted token".into(),
                )
            })?
            .map_err(|error| CredentialError::Source(error.to_string()))?;
        if bundle.cloud_id != self.cloud_id {
            return Err(CredentialError::Source(
                JiraOAuthError::CloudMismatch.to_string(),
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
        format!("jira-oauth:{}", self.reference)
    }
}

struct ClientEndpoint<'a>(&'a JiraOAuthClient);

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
/// `settings.cloud_id` is `cloud_id`, refreshing it through Atlassian when it is due.
pub fn access_token<S: SecretStore>(
    keys: &KeyRegistry<S>,
    reference: &str,
    cloud_id: &str,
    now: i64,
) -> Result<String, CredentialError> {
    access_token_with(keys, reference, cloud_id, now, |app| {
        JiraOAuthClient::live(app)
    })
}

/// [`access_token`] with the client built by `client` (fake Atlassian servers in tests).
pub fn access_token_with<S: SecretStore>(
    keys: &KeyRegistry<S>,
    reference: &str,
    cloud_id: &str,
    now: i64,
    client: impl FnOnce(JiraOAuthApp) -> JiraOAuthClient,
) -> Result<String, CredentialError> {
    let store = BundleGrant {
        keys,
        reference,
        cloud_id,
    };
    // The app (client id, endpoints) comes from the stored bundle, never from the source.
    let client = client(store.read()?.app());
    let resolved = resolve_grant(
        &CredentialRef(reference.to_owned()),
        &store,
        &ClientEndpoint(&client),
        &provider_capabilities("jira"),
        now,
        CONSUMER,
    )?;
    Ok(resolved.value)
}

#[cfg(test)]
#[path = "jira_oauth_tests.rs"]
mod tests;
