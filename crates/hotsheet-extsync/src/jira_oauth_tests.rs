//! HS2-HP35HT: Atlassian OAuth 2.0 (3LO) sign-in against a fake Atlassian auth server, API
//! gateway and Jira API answering real response shapes. Synthetic values only.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use hotsheet_sync::LockExt;
use hotsheet_ticketing::credential_resolution::fixtures::MemorySecrets;
use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection, TicketProvider};
use serde_json::{Value, json};

use super::*;
use crate::github::HttpResponse;

const AUTH: &str = "https://auth.atlassian.example";
const API: &str = "https://api.atlassian.example";
const SITE: &str = "https://synthetic.atlassian.example";
const OTHER_SITE: &str = "https://other.atlassian.example";
const CLOUD: &str = "11111111-2222-3333-4444-555555555555";
const OTHER_CLOUD: &str = "99999999-8888-7777-6666-555555555555";
const CLIENT_ID: &str = "synthetic-client-id";
const REDIRECT: &str = "https://hotsheet.example/oauth/jira/callback";

#[derive(Clone)]
struct Recorded {
    method: String,
    url: String,
    authorization: Option<String>,
    body: Option<Value>,
}

/// A fake Atlassian: `/oauth/token` (authorization_code + rotating refresh_token grants),
/// `/oauth/token/accessible-resources` and the gateway's Jira REST API.
#[derive(Default)]
struct FakeAtlassian {
    code_challenges: Mutex<HashMap<String, String>>,
    refresh_tokens: Mutex<HashSet<String>>,
    access_tokens: Mutex<HashSet<String>>,
    minted: Mutex<usize>,
    resources: Mutex<Value>,
    requests: Mutex<Vec<Recorded>>,
    fail_refresh_with: Mutex<Option<u16>>,
}

impl FakeAtlassian {
    fn new(resources: Value) -> Arc<Self> {
        let fake = Self::default();
        *fake.resources.lock_or_recover() = resources;
        Arc::new(fake)
    }

    fn issue_code(&self, code: &str, challenge: &str) {
        self.code_challenges
            .lock_or_recover()
            .insert(code.into(), challenge.into());
    }

    fn mint(&self) -> Value {
        let mut minted = self.minted.lock_or_recover();
        *minted += 1;
        let access = format!("synthetic-access-{minted}");
        let refresh = format!("synthetic-refresh-{minted}");
        self.access_tokens.lock_or_recover().insert(access.clone());
        self.refresh_tokens
            .lock_or_recover()
            .insert(refresh.clone());
        json!({
            "access_token": access,
            "expires_in": 3600,
            "token_type": "Bearer",
            "refresh_token": refresh,
            "scope": "read:jira-work write:jira-work read:jira-user offline_access"
        })
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock_or_recover().clone()
    }

    fn token(&self, body: &Value) -> HttpResponse {
        let field = |name: &str| body.get(name).and_then(Value::as_str).unwrap_or_default();
        let refused = |status: u16, error: &str| HttpResponse {
            status,
            headers: HashMap::new(),
            body: json!({"error": error, "error_description": "synthetic refusal"}).to_string(),
        };
        if field("client_id") != CLIENT_ID {
            return refused(401, "access_denied");
        }
        match field("grant_type") {
            "authorization_code" => {
                let challenge = self.code_challenges.lock_or_recover().remove(field("code"));
                match challenge {
                    Some(challenge)
                        if challenge == pkce_challenge(field("code_verifier"))
                            && field("redirect_uri") == REDIRECT =>
                    {
                        ok(self.mint())
                    }
                    _ => refused(403, "invalid_grant"),
                }
            }
            "refresh_token" => {
                if let Some(status) = *self.fail_refresh_with.lock_or_recover() {
                    return refused(status, "server_error");
                }
                // Rotating refresh tokens: each one is spent by its first use.
                if self
                    .refresh_tokens
                    .lock_or_recover()
                    .remove(field("refresh_token"))
                {
                    ok(self.mint())
                } else {
                    refused(403, "unauthorized_client")
                }
            }
            _ => refused(400, "unsupported_grant_type"),
        }
    }

    fn bearer_ok(&self, authorization: Option<&String>) -> bool {
        authorization
            .and_then(|value| value.strip_prefix("Bearer "))
            .is_some_and(|token| self.access_tokens.lock_or_recover().contains(token))
    }
}

fn ok(body: Value) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: HashMap::new(),
        body: body.to_string(),
    }
}

fn status(status: u16) -> HttpResponse {
    HttpResponse {
        status,
        headers: HashMap::new(),
        body: json!({"errorMessages": ["synthetic"]}).to_string(),
    }
}

impl crate::github::GitHubTransport for FakeAtlassian {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let authorization = headers
            .iter()
            .find(|(name, _)| *name == "Authorization")
            .map(|(_, value)| value.clone());
        self.requests.lock_or_recover().push(Recorded {
            method: method.into(),
            url: url.into(),
            authorization: authorization.clone(),
            body: body.cloned(),
        });
        if url == format!("{AUTH}/oauth/token") && method == "POST" {
            return Ok(self.token(body.unwrap_or(&Value::Null)));
        }
        if !self.bearer_ok(authorization.as_ref()) {
            return Ok(status(401));
        }
        if url == format!("{API}/oauth/token/accessible-resources") {
            return Ok(ok(self.resources.lock_or_recover().clone()));
        }
        if url.starts_with(&format!("{API}/ex/jira/{CLOUD}/rest/api/3/issue/")) {
            return Ok(status(404));
        }
        Ok(status(404))
    }
}

fn resources() -> Value {
    json!([
        {"id": CLOUD, "url": SITE, "name": "synthetic", "scopes": ["read:jira-work", "write:jira-work", "read:jira-user"], "avatarUrl": "https://avatar.example/a.png"},
        {"id": OTHER_CLOUD, "url": OTHER_SITE, "name": "other", "scopes": ["read:jira-work"], "avatarUrl": "https://avatar.example/b.png"}
    ])
}

fn app() -> JiraOAuthApp {
    JiraOAuthApp {
        client_id: CLIENT_ID.into(),
        client_secret: Some(SecretString::new("synthetic-client-secret")),
        redirect_uri: REDIRECT.into(),
        auth_base: AUTH.into(),
        api_base: API.into(),
    }
}

fn registry() -> (tempfile::TempDir, KeyRegistry<MemorySecrets>) {
    let home = tempfile::tempdir().unwrap();
    let keys = KeyRegistry::new(home.path(), MemorySecrets::default());
    (home, keys)
}

/// Run the browser half: the fake Atlassian issues a code bound to the URL's PKCE challenge
/// and redirects with the same state.
fn approve(fake: &FakeAtlassian, pending: &PendingSignIn, code: &str) -> String {
    let url = url::Url::parse(&pending.authorization_url).unwrap();
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    fake.issue_code(code, &query["code_challenge"]);
    format!("{REDIRECT}?code={code}&state={}", query["state"])
}

fn signed_in(fake: &Arc<FakeAtlassian>, keys: &KeyRegistry<MemorySecrets>) -> SignedIn {
    let client = JiraOAuthClient::new(app(), fake.clone());
    let pending = PendingSignIn::start(&app()).unwrap();
    let redirect = approve(fake, &pending, "synthetic-code");
    complete_sign_in(
        &client,
        &pending,
        &redirect,
        Some(SITE),
        keys,
        "jira-oauth-synthetic",
        1_000,
    )
    .unwrap()
}

#[test]
fn hs2_hp35ht_authorization_url_requests_minimum_scopes_with_pkce_and_state() {
    let pending = PendingSignIn::start(&app()).unwrap();
    let url = url::Url::parse(&pending.authorization_url).unwrap();
    assert_eq!(url.origin().ascii_serialization(), AUTH);
    assert_eq!(url.path(), "/authorize");
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(query["audience"], "api.atlassian.com");
    assert_eq!(query["client_id"], CLIENT_ID);
    assert_eq!(
        query["scope"],
        "read:jira-work write:jira-work read:jira-user offline_access"
    );
    assert_eq!(query["redirect_uri"], REDIRECT);
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["prompt"], "consent");
    assert_eq!(query["state"], pending.state);
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["code_challenge"], pkce_challenge(pending.verifier()));
    assert!(!pending.authorization_url.contains(pending.verifier()));
    assert!(
        !pending
            .authorization_url
            .contains("synthetic-client-secret")
    );
    // Each attempt gets its own state and verifier.
    let again = PendingSignIn::start(&app()).unwrap();
    assert_ne!(again.state, pending.state);
    assert_ne!(again.verifier(), pending.verifier());
    // RFC 7636 appendix B vector.
    assert_eq!(
        pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn hs2_hp35ht_authorization_response_accepts_the_redirect_or_the_bare_code() {
    assert_eq!(
        parse_authorization_response(&format!("{REDIRECT}?code=abc&state=s1"), "s1").unwrap(),
        "abc"
    );
    assert_eq!(
        parse_authorization_response("  abc\n", "s1").unwrap(),
        "abc"
    );
    assert!(matches!(
        parse_authorization_response(&format!("{REDIRECT}?code=abc&state=forged"), "s1"),
        Err(JiraOAuthError::StateMismatch)
    ));
    assert!(matches!(
        parse_authorization_response(&format!("{REDIRECT}?code=abc"), "s1"),
        Err(JiraOAuthError::StateMismatch)
    ));
    assert!(matches!(
        parse_authorization_response(&format!("{REDIRECT}?error=access_denied&state=s1"), "s1"),
        Err(JiraOAuthError::Denied(error)) if error == "access_denied"
    ));
    assert!(matches!(
        parse_authorization_response(&format!("{REDIRECT}?state=s1"), "s1"),
        Err(JiraOAuthError::MissingCode)
    ));
    assert!(matches!(
        parse_authorization_response("   ", "s1"),
        Err(JiraOAuthError::MissingCode)
    ));
}

#[test]
fn hs2_hp35ht_insecure_endpoints_are_refused() {
    for (auth, api) in [
        ("http://auth.atlassian.example", API),
        (AUTH, "http://api.atlassian.example"),
        ("not a url", API),
    ] {
        let app = JiraOAuthApp {
            auth_base: auth.into(),
            api_base: api.into(),
            ..app()
        };
        assert!(matches!(
            PendingSignIn::start(&app),
            Err(JiraOAuthError::InsecureBase(_))
        ));
    }
    assert!(secure_base("http://127.0.0.1:9", "API base").is_ok());
    assert!(secure_base("http://localhost:9", "API base").is_ok());
}

#[test]
fn hs2_hp35ht_sign_in_exchanges_the_code_and_stores_one_bundle_for_the_granted_site() {
    let fake = FakeAtlassian::new(resources());
    let (_home, keys) = registry();
    let signed = signed_in(&fake, &keys);
    assert_eq!(
        signed,
        SignedIn {
            credential_reference: "jira-oauth-synthetic".into(),
            site: SITE.into(),
            cloud_id: CLOUD.into(),
        }
    );
    let requests = fake.requests();
    let exchange = &requests[0];
    assert_eq!(exchange.method, "POST");
    let body = exchange.body.as_ref().unwrap();
    assert_eq!(body["grant_type"], "authorization_code");
    assert_eq!(body["client_secret"], "synthetic-client-secret");
    assert_eq!(body["redirect_uri"], REDIRECT);
    assert_eq!(
        requests[1].authorization.as_deref(),
        Some("Bearer synthetic-access-1")
    );
    let stored: Value = serde_json::from_str(&keys.get("jira-oauth-synthetic").unwrap()).unwrap();
    assert_eq!(
        stored,
        json!({
            "kind": "jira_oauth",
            "client_id": CLIENT_ID,
            "client_secret": "synthetic-client-secret",
            "redirect_uri": REDIRECT,
            "auth_base": AUTH,
            "api_base": API,
            "site": SITE,
            "cloud_id": CLOUD,
            "refresh_token": "synthetic-refresh-1",
            "access_token": "synthetic-access-1",
            "expires_at": 4_600,
            "details": {"scope": "read:jira-work write:jira-work read:jira-user offline_access", "token_type": "Bearer"}
        })
    );
    let listed = keys.list().unwrap();
    let entry = listed
        .iter()
        .find(|entry| entry.provider == "jira-oauth-synthetic")
        .unwrap();
    assert_eq!(entry.site.as_deref(), Some(SITE));
    assert_eq!(
        connection_settings(&keys.get("jira-oauth-synthetic").unwrap())
            .unwrap()
            .unwrap(),
        OAuthSource {
            site: SITE.into(),
            cloud_id: CLOUD.into(),
            api_base: API.into(),
        }
    );
    assert!(connection_settings("pasted-api-token").is_none());
    // Nothing secret reaches Debug output.
    let bundle = JiraOAuthBundle::parse(&keys.get("jira-oauth-synthetic").unwrap())
        .unwrap()
        .unwrap();
    let shown = format!("{bundle:?} {:?}", app());
    for secret in [
        "synthetic-client-secret",
        "synthetic-access-1",
        "synthetic-refresh-1",
    ] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn hs2_hp35ht_sign_in_refuses_a_replayed_code_a_forged_state_and_an_ungranted_site() {
    let fake = FakeAtlassian::new(resources());
    let (_home, keys) = registry();
    let client = JiraOAuthClient::new(app(), fake.clone());
    let pending = PendingSignIn::start(&app()).unwrap();
    let redirect = approve(&fake, &pending, "code-a");
    let forged = redirect.replace(&pending.state, "forged");
    assert!(matches!(
        complete_sign_in(&client, &pending, &forged, None, &keys, "r", 0),
        Err(JiraOAuthError::StateMismatch)
    ));
    // A code exchanged with another attempt's verifier is refused by PKCE.
    let other = PendingSignIn::start(&app()).unwrap();
    assert!(matches!(
        complete_sign_in(&client, &other, "code-a", None, &keys, "r", 0),
        Err(JiraOAuthError::Atlassian(_))
    ));
    assert!(keys.get("r").is_err(), "nothing is stored");
    // Several sites without a choice is ambiguous; an ungranted site is refused.
    let redirect = approve(&fake, &pending, "code-b");
    assert!(matches!(
        complete_sign_in(&client, &pending, &redirect, None, &keys, "r", 0),
        Err(JiraOAuthError::SiteAmbiguous(_))
    ));
    let redirect = approve(&fake, &pending, "code-c");
    assert!(matches!(
        complete_sign_in(
            &client,
            &pending,
            &redirect,
            Some("https://elsewhere.example"),
            &keys,
            "r",
            0
        ),
        Err(JiraOAuthError::SiteNotGranted(_))
    ));
    assert!(keys.get("r").is_err(), "nothing is stored");
    // A trailing slash and case differences still match the granted site.
    let redirect = approve(&fake, &pending, "code-d");
    let signed = complete_sign_in(
        &client,
        &pending,
        &redirect,
        Some(&format!("{}/", OTHER_SITE.to_uppercase())),
        &keys,
        "r",
        0,
    )
    .unwrap();
    assert_eq!(signed.cloud_id, OTHER_CLOUD);
}

/// fresh → persisted (no request) → due → refreshed with the rotated refresh token in one
/// write → persisted again → revoked (spent token) → nothing written.
#[test]
fn hs2_hp35ht_access_tokens_are_reused_refreshed_with_rotation_and_revoked() {
    let fake = FakeAtlassian::new(resources());
    let (_home, keys) = registry();
    signed_in(&fake, &keys);
    let client = |fake: &Arc<FakeAtlassian>| {
        let fake = fake.clone();
        move |app: JiraOAuthApp| {
            assert_eq!(app.client_id, CLIENT_ID);
            assert_eq!(app.auth_base, AUTH);
            JiraOAuthClient::new(app, fake)
        }
    };
    let before = fake.requests().len();
    let token = access_token_with(&keys, "jira-oauth-synthetic", CLOUD, 2_000, client(&fake));
    assert_eq!(token.unwrap(), "synthetic-access-1");
    assert_eq!(fake.requests().len(), before, "a valid token is reused");
    // Within the 60 s margin of expiry (4600) the token is refreshed.
    let token = access_token_with(&keys, "jira-oauth-synthetic", CLOUD, 4_550, client(&fake));
    assert_eq!(token.unwrap(), "synthetic-access-2");
    let refresh = fake.requests().last().unwrap().body.clone().unwrap();
    assert_eq!(refresh["grant_type"], "refresh_token");
    assert_eq!(refresh["refresh_token"], "synthetic-refresh-1");
    assert_eq!(refresh["client_secret"], "synthetic-client-secret");
    let stored = JiraOAuthBundle::parse(&keys.get("jira-oauth-synthetic").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.grant.refresh_token.as_ref().unwrap().expose(),
        "synthetic-refresh-2"
    );
    assert_eq!(stored.grant.expires_at, Some(8_150));
    assert_eq!(
        (stored.site.as_str(), stored.cloud_id.as_str()),
        (SITE, CLOUD)
    );
    let before = fake.requests().len();
    let token = access_token_with(&keys, "jira-oauth-synthetic", CLOUD, 5_000, client(&fake));
    assert_eq!(token.unwrap(), "synthetic-access-2");
    assert_eq!(fake.requests().len(), before);
    // A transient failure keeps the stored grant.
    *fake.fail_refresh_with.lock_or_recover() = Some(503);
    let raw = keys.get("jira-oauth-synthetic").unwrap();
    assert!(matches!(
        access_token_with(&keys, "jira-oauth-synthetic", CLOUD, 9_000, client(&fake)),
        Err(CredentialError::Source(_))
    ));
    assert_eq!(keys.get("jira-oauth-synthetic").unwrap(), raw);
    *fake.fail_refresh_with.lock_or_recover() = None;
    // The refresh token is revoked (another device spent it): sign in again.
    fake.refresh_tokens.lock_or_recover().clear();
    assert!(matches!(
        access_token_with(&keys, "jira-oauth-synthetic", CLOUD, 9_000, client(&fake)),
        Err(CredentialError::Revoked(_))
    ));
    assert_eq!(keys.get("jira-oauth-synthetic").unwrap(), raw);
}

#[test]
fn hs2_hp35ht_a_source_reads_only_its_own_sign_in() {
    let fake = FakeAtlassian::new(resources());
    let (_home, keys) = registry();
    signed_in(&fake, &keys);
    let never = |_: JiraOAuthApp| -> JiraOAuthClient { unreachable!("no refresh") };
    assert!(matches!(
        access_token_with(&keys, "jira-oauth-synthetic", OTHER_CLOUD, 2_000, never),
        Err(CredentialError::Source(message)) if message.contains("cloud id")
    ));
    keys.set("pasted", "pasted-api-token").unwrap();
    assert!(matches!(
        access_token_with(&keys, "pasted", CLOUD, 2_000, never),
        Err(CredentialError::Source(message)) if message.contains("pasted token")
    ));
    assert!(matches!(
        access_token_with(&keys, "absent", CLOUD, 2_000, never),
        Err(CredentialError::Missing(_))
    ));
    // A stored bundle whose endpoints were tampered to clear text is refused.
    let raw = keys
        .get("jira-oauth-synthetic")
        .unwrap()
        .replace(API, "http://api.atlassian.example");
    keys.set("tampered", &raw).unwrap();
    assert!(matches!(
        access_token_with(&keys, "tampered", CLOUD, 2_000, never),
        Err(CredentialError::Source(_))
    ));
}

fn connection(settings: Value) -> ProviderConnection {
    ProviderConnection {
        id: "jira-synthetic".into(),
        provider: "jira".into(),
        locator: "ENG".into(),
        name: None,
        default: false,
        settings,
        disabled: false,
    }
}

/// The real connection read routes a signed-in source through its persisted grant, and the
/// provider then sends a bearer token through the gateway while browse links keep the site.
#[test]
fn hs2_hp35ht_signed_in_sources_resolve_their_grant_and_call_the_gateway_with_bearer() {
    let fake = FakeAtlassian::new(resources());
    let (home, keys) = registry();
    signed_in(&fake, &keys);
    keys.set("pasted", "pasted-api-token").unwrap();
    let signed = connection(json!({
        "base_url": SITE,
        "cloud_id": CLOUD,
        "api_base": API,
        "credential": {"secret": "jira-oauth-synthetic"}
    }));
    let pasted = connection(json!({
        "base_url": SITE,
        "email": "synthetic@example.test",
        "credential": {"secret": "pasted"}
    }));
    let registry = ProviderConfigRegistry::new(home.path().join("providers.json"));
    registry.save(std::slice::from_ref(&signed)).unwrap();
    let read = crate::ConnectionRead::capture(&registry, &signed, &keys).unwrap();
    let token = crate::connection_access_token(&read, 2_000).unwrap();
    assert_eq!(token, "synthetic-access-1");
    let read = crate::ConnectionRead::capture(&registry, &pasted, &keys).unwrap();
    assert_eq!(
        crate::connection_access_token(&read, 2_000).unwrap(),
        "pasted-api-token"
    );

    let config = crate::JiraConfig::from_connection(&signed, token).unwrap();
    assert_eq!(
        config.api_root.as_deref(),
        Some(format!("{API}/ex/jira/{CLOUD}").as_str())
    );
    let provider = crate::JiraProvider::new(config, fake.clone());
    let before = fake.requests().len();
    let _ = provider.get("ENG-1");
    let request = &fake.requests()[before];
    assert_eq!(
        request.url,
        format!("{API}/ex/jira/{CLOUD}/rest/api/3/issue/ENG-1")
    );
    assert_eq!(
        request.authorization.as_deref(),
        Some("Bearer synthetic-access-1")
    );
    // A pasted token keeps Basic auth against the site.
    let config = crate::JiraConfig::from_connection(&pasted, "pasted-api-token").unwrap();
    assert!(config.api_root.is_none());
    let provider = crate::JiraProvider::new(config, fake.clone());
    let before = fake.requests().len();
    let _ = provider.get("ENG-1");
    let request = &fake.requests()[before];
    assert_eq!(request.url, format!("{SITE}/rest/api/3/issue/ENG-1"));
    assert!(
        request
            .authorization
            .as_deref()
            .is_some_and(|value| value.starts_with("Basic "))
    );
}

#[test]
fn hs2_hp35ht_source_settings_are_validated() {
    // Without cloud_id the email stays required.
    assert!(
        crate::JiraConfig::from_connection(&connection(json!({"base_url": SITE})), "t").is_err()
    );
    for settings in [
        json!({"base_url": SITE, "cloud_id": "not/a/cloud"}),
        json!({"base_url": SITE, "cloud_id": ""}),
        json!({"base_url": SITE, "cloud_id": CLOUD, "api_base": "http://api.atlassian.example"}),
    ] {
        assert!(
            crate::JiraConfig::from_connection(&connection(settings.clone()), "t").is_err(),
            "{settings}"
        );
    }
    let config = crate::JiraConfig::from_connection(
        &connection(json!({"base_url": SITE, "cloud_id": CLOUD})),
        "t",
    )
    .unwrap();
    assert_eq!(
        config.api_root.as_deref(),
        Some(format!("https://api.atlassian.com/ex/jira/{CLOUD}").as_str())
    );
}
