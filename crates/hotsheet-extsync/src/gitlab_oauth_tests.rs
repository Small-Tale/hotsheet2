//! HS2-TQJBTF: GitLab OAuth 2.0 sign-in against a fake GitLab instance (Doorkeeper token
//! endpoint, `/api/v4/user` and the issues API) answering real response shapes. Synthetic
//! values only.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use hotsheet_sync::LockExt;
use hotsheet_ticketing::credential_resolution::fixtures::MemorySecrets;
use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection, TicketProvider};
use serde_json::{Value, json};

use super::*;
use crate::github::HttpResponse;

const INSTANCE: &str = "https://git.synthetic.example";
const API: &str = "https://git.synthetic.example/api/v4";
const OTHER_API: &str = "https://gitlab.com/api/v4";
const CLIENT_ID: &str = "synthetic-application-id";
const REDIRECT: &str = "https://hotsheet.example/oauth/gitlab/callback";
const USERNAME: &str = "synthetic-user";

#[derive(Clone)]
struct Recorded {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<Value>,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A fake GitLab: `/oauth/token` (authorization_code with PKCE + rotating refresh_token
/// grants), `/api/v4/user` and the project issues API, all behind Bearer access tokens.
#[derive(Default)]
struct FakeGitLab {
    code_challenges: Mutex<HashMap<String, String>>,
    refresh_tokens: Mutex<HashSet<String>>,
    access_tokens: Mutex<HashSet<String>>,
    minted: Mutex<usize>,
    requests: Mutex<Vec<Recorded>>,
    fail_refresh_with: Mutex<Option<u16>>,
}

impl FakeGitLab {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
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
        // GitLab's token response shape (Doorkeeper): two-hour access tokens.
        json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": 7200,
            "refresh_token": refresh,
            "scope": "api",
            "created_at": 1_607_635_748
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
            return refused(401, "invalid_client");
        }
        if field("redirect_uri") != REDIRECT {
            return refused(400, "invalid_grant");
        }
        match field("grant_type") {
            "authorization_code" => {
                let challenge = self.code_challenges.lock_or_recover().remove(field("code"));
                match challenge {
                    Some(challenge)
                        if challenge == jira_oauth::pkce_challenge(field("code_verifier")) =>
                    {
                        ok(self.mint())
                    }
                    _ => refused(400, "invalid_grant"),
                }
            }
            "refresh_token" => {
                if let Some(status) = *self.fail_refresh_with.lock_or_recover() {
                    return refused(status, "server_error");
                }
                // Each refresh token is spent by its first use; GitLab rotates it.
                if self
                    .refresh_tokens
                    .lock_or_recover()
                    .remove(field("refresh_token"))
                {
                    ok(self.mint())
                } else {
                    refused(400, "invalid_grant")
                }
            }
            _ => refused(400, "unsupported_grant_type"),
        }
    }

    fn bearer_ok(&self, headers: &[(String, String)]) -> bool {
        headers
            .iter()
            .find(|(name, _)| name == "Authorization")
            .and_then(|(_, value)| value.strip_prefix("Bearer "))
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
        body: json!({"message": format!("{status} synthetic")}).to_string(),
    }
}

impl crate::github::GitHubTransport for FakeGitLab {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        self.requests.lock_or_recover().push(Recorded {
            method: method.into(),
            url: url.into(),
            headers: headers.clone(),
            body: body.cloned(),
        });
        if url == format!("{INSTANCE}/oauth/token") && method == "POST" {
            return Ok(self.token(body.unwrap_or(&Value::Null)));
        }
        if !self.bearer_ok(&headers) {
            return Ok(status(401));
        }
        if url == format!("{API}/user") {
            return Ok(ok(json!({
                "id": 4242,
                "username": USERNAME,
                "name": "Synthetic User",
                "state": "active",
                "web_url": format!("{INSTANCE}/{USERNAME}")
            })));
        }
        Ok(status(404))
    }
}

fn app() -> GitLabOAuthApp {
    GitLabOAuthApp::new(
        CLIENT_ID,
        Some(SecretString::new("synthetic-client-secret")),
        REDIRECT,
        &format!("{INSTANCE}/"),
    )
}

fn registry() -> (tempfile::TempDir, KeyRegistry<MemorySecrets>) {
    let home = tempfile::tempdir().unwrap();
    let keys = KeyRegistry::new(home.path(), MemorySecrets::default());
    (home, keys)
}

/// Run the browser half: the fake GitLab issues a code bound to the URL's PKCE challenge
/// and redirects with the same state.
fn approve(fake: &FakeGitLab, pending: &PendingSignIn, code: &str) -> String {
    let url = url::Url::parse(&pending.authorization_url).unwrap();
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    fake.issue_code(code, &query["code_challenge"]);
    format!("{REDIRECT}?code={code}&state={}", query["state"])
}

fn signed_in(fake: &Arc<FakeGitLab>, keys: &KeyRegistry<MemorySecrets>) -> SignedIn {
    let client = GitLabOAuthClient::new(app(), fake.clone());
    let pending = PendingSignIn::start(&app()).unwrap();
    let redirect = approve(fake, &pending, "synthetic-code");
    complete_sign_in(
        &client,
        &pending,
        &redirect,
        keys,
        "gitlab-oauth-synthetic",
        1_000,
    )
    .unwrap()
}

#[test]
fn hs2_tqjbtf_authorization_url_requests_the_api_scope_with_pkce_and_state() {
    let pending = PendingSignIn::start(&app()).unwrap();
    let url = url::Url::parse(&pending.authorization_url).unwrap();
    assert_eq!(url.origin().ascii_serialization(), INSTANCE);
    assert_eq!(url.path(), "/oauth/authorize");
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(query["client_id"], CLIENT_ID);
    assert_eq!(query["redirect_uri"], REDIRECT);
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["scope"], "api");
    assert_eq!(query["state"], pending.state);
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        query["code_challenge"],
        jira_oauth::pkce_challenge(pending.verifier())
    );
    assert!(!pending.authorization_url.contains(pending.verifier()));
    assert!(
        !pending
            .authorization_url
            .contains("synthetic-client-secret")
    );
    let again = PendingSignIn::start(&app()).unwrap();
    assert_ne!(again.state, pending.state);
    assert_ne!(again.verifier(), pending.verifier());
    // A self-managed instance under a relative URL keeps its path.
    let nested = GitLabOAuthApp::new(
        CLIENT_ID,
        None,
        REDIRECT,
        "https://synthetic.example/gitlab/",
    );
    assert_eq!(nested.api_base(), "https://synthetic.example/gitlab/api/v4");
    let pending = PendingSignIn::start(&nested).unwrap();
    assert!(
        pending
            .authorization_url
            .starts_with("https://synthetic.example/gitlab/oauth/authorize?")
    );
    // gitlab.com is the default public instance.
    assert_eq!(api_base_for(GITLAB_COM), OTHER_API);
}

#[test]
fn hs2_tqjbtf_authorization_response_and_insecure_instances() {
    assert_eq!(
        parse_authorization_response(&format!("{REDIRECT}?code=abc&state=s1"), "s1").unwrap(),
        "abc"
    );
    assert_eq!(parse_authorization_response(" abc\n", "s1").unwrap(), "abc");
    assert!(matches!(
        parse_authorization_response(&format!("{REDIRECT}?code=abc&state=forged"), "s1"),
        Err(GitLabOAuthError::StateMismatch)
    ));
    assert!(matches!(
        parse_authorization_response(&format!("{REDIRECT}?error=access_denied&state=s1"), "s1"),
        Err(GitLabOAuthError::Denied(error)) if error == "access_denied"
    ));
    assert!(matches!(
        parse_authorization_response("", "s1"),
        Err(GitLabOAuthError::MissingCode)
    ));
    for instance in ["http://git.synthetic.example", "not a url"] {
        let app = GitLabOAuthApp::new(CLIENT_ID, None, REDIRECT, instance);
        assert!(matches!(
            PendingSignIn::start(&app),
            Err(GitLabOAuthError::InsecureBase(_))
        ));
    }
    let loopback = GitLabOAuthApp::new(CLIENT_ID, None, REDIRECT, "http://127.0.0.1:9");
    assert!(PendingSignIn::start(&loopback).is_ok());
}

#[test]
fn hs2_tqjbtf_sign_in_exchanges_the_code_and_stores_one_bundle() {
    let fake = FakeGitLab::new();
    let (_home, keys) = registry();
    let signed = signed_in(&fake, &keys);
    assert_eq!(
        signed,
        SignedIn {
            credential_reference: "gitlab-oauth-synthetic".into(),
            instance: INSTANCE.into(),
            api_base: API.into(),
            username: USERNAME.into(),
        }
    );
    let requests = fake.requests();
    let exchange = &requests[0];
    assert_eq!(exchange.method, "POST");
    assert_eq!(exchange.url, format!("{INSTANCE}/oauth/token"));
    let body = exchange.body.as_ref().unwrap();
    assert_eq!(body["grant_type"], "authorization_code");
    assert_eq!(body["code"], "synthetic-code");
    assert_eq!(body["client_secret"], "synthetic-client-secret");
    assert_eq!(body["redirect_uri"], REDIRECT);
    assert_eq!(requests[1].url, format!("{API}/user"));
    assert_eq!(
        requests[1].header("Authorization"),
        Some("Bearer synthetic-access-1")
    );
    let stored: Value = serde_json::from_str(&keys.get("gitlab-oauth-synthetic").unwrap()).unwrap();
    assert_eq!(
        stored,
        json!({
            "kind": "gitlab_oauth",
            "client_id": CLIENT_ID,
            "client_secret": "synthetic-client-secret",
            "redirect_uri": REDIRECT,
            "instance": INSTANCE,
            "api_base": API,
            "username": USERNAME,
            "refresh_token": "synthetic-refresh-1",
            "access_token": "synthetic-access-1",
            "expires_at": 8_200,
            "details": {"scope": "api", "token_type": "Bearer"}
        })
    );
    let listed = keys.list().unwrap();
    let entry = listed
        .iter()
        .find(|entry| entry.provider == "gitlab-oauth-synthetic")
        .unwrap();
    assert_eq!(entry.site.as_deref(), Some(INSTANCE));
    assert_eq!(
        connection_settings(&keys.get("gitlab-oauth-synthetic").unwrap())
            .unwrap()
            .unwrap(),
        OAuthSource {
            instance: INSTANCE.into(),
            api_base: API.into(),
            username: USERNAME.into(),
        }
    );
    assert!(connection_settings("glpat-pasted-token").is_none());
    let bundle = GitLabOAuthBundle::parse(&keys.get("gitlab-oauth-synthetic").unwrap())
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
fn hs2_tqjbtf_sign_in_refuses_a_forged_state_and_a_foreign_verifier_without_storing() {
    let fake = FakeGitLab::new();
    let (_home, keys) = registry();
    let client = GitLabOAuthClient::new(app(), fake.clone());
    let pending = PendingSignIn::start(&app()).unwrap();
    let redirect = approve(&fake, &pending, "code-a");
    let forged = redirect.replace(&pending.state, "forged");
    assert!(matches!(
        complete_sign_in(&client, &pending, &forged, &keys, "r", 0),
        Err(GitLabOAuthError::StateMismatch)
    ));
    let other = PendingSignIn::start(&app()).unwrap();
    assert!(matches!(
        complete_sign_in(&client, &other, "code-a", &keys, "r", 0),
        Err(GitLabOAuthError::GitLab(_))
    ));
    // A code is single use.
    assert!(matches!(
        complete_sign_in(&client, &pending, &redirect, &keys, "r", 0),
        Err(GitLabOAuthError::GitLab(_))
    ));
    assert!(keys.get("r").is_err(), "nothing is stored");
    // A token response without a refresh token cannot back a persisted grant.
    struct NoRefresh;
    impl crate::github::GitHubTransport for NoRefresh {
        fn request(
            &self,
            _: &str,
            _: &str,
            _: &[(&str, String)],
            _: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            Ok(ok(
                json!({"access_token": "a", "token_type": "Bearer", "expires_in": 7200}),
            ))
        }
    }
    let client = GitLabOAuthClient::new(app(), Arc::new(NoRefresh));
    assert!(matches!(
        complete_sign_in(&client, &pending, "bare-code", &keys, "r", 0),
        Err(GitLabOAuthError::GitLab(message)) if message.contains("refresh token")
    ));
    assert!(keys.get("r").is_err(), "nothing is stored");
}

/// fresh → persisted (no request) → due → refreshed with the rotated refresh token in one
/// write → persisted again → transient failure keeps the grant → revoked (spent token).
#[test]
fn hs2_tqjbtf_access_tokens_are_reused_refreshed_with_rotation_and_revoked() {
    let fake = FakeGitLab::new();
    let (_home, keys) = registry();
    signed_in(&fake, &keys);
    let client = |fake: &Arc<FakeGitLab>| {
        let fake = fake.clone();
        move |app: GitLabOAuthApp| {
            assert_eq!(app.client_id, CLIENT_ID);
            assert_eq!(app.instance, INSTANCE);
            GitLabOAuthClient::new(app, fake)
        }
    };
    let reference = "gitlab-oauth-synthetic";
    let before = fake.requests().len();
    let token = access_token_with(&keys, reference, API, 2_000, client(&fake));
    assert_eq!(token.unwrap(), "synthetic-access-1");
    assert_eq!(fake.requests().len(), before, "a valid token is reused");
    // Within the 60 s margin of expiry (8200) the token is refreshed.
    let token = access_token_with(&keys, reference, &format!("{API}/"), 8_150, client(&fake));
    assert_eq!(token.unwrap(), "synthetic-access-2");
    let refresh = fake.requests().last().unwrap().body.clone().unwrap();
    assert_eq!(refresh["grant_type"], "refresh_token");
    assert_eq!(refresh["refresh_token"], "synthetic-refresh-1");
    assert_eq!(refresh["redirect_uri"], REDIRECT);
    assert_eq!(refresh["client_secret"], "synthetic-client-secret");
    let stored = GitLabOAuthBundle::parse(&keys.get(reference).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.grant.refresh_token.as_ref().unwrap().expose(),
        "synthetic-refresh-2"
    );
    assert_eq!(stored.grant.expires_at, Some(15_350));
    assert_eq!(stored.username, USERNAME);
    let before = fake.requests().len();
    let token = access_token_with(&keys, reference, API, 9_000, client(&fake));
    assert_eq!(token.unwrap(), "synthetic-access-2");
    assert_eq!(fake.requests().len(), before);
    // A transient failure keeps the stored grant.
    *fake.fail_refresh_with.lock_or_recover() = Some(503);
    let raw = keys.get(reference).unwrap();
    assert!(matches!(
        access_token_with(&keys, reference, API, 20_000, client(&fake)),
        Err(CredentialError::Source(_))
    ));
    assert_eq!(keys.get(reference).unwrap(), raw);
    *fake.fail_refresh_with.lock_or_recover() = None;
    // The refresh token was spent elsewhere or the authorization revoked: sign in again.
    fake.refresh_tokens.lock_or_recover().clear();
    assert!(matches!(
        access_token_with(&keys, reference, API, 20_000, client(&fake)),
        Err(CredentialError::Revoked(_))
    ));
    assert_eq!(keys.get(reference).unwrap(), raw);
}

#[test]
fn hs2_tqjbtf_a_source_reads_only_its_own_instance_sign_in() {
    let fake = FakeGitLab::new();
    let (_home, keys) = registry();
    signed_in(&fake, &keys);
    let never = |_: GitLabOAuthApp| -> GitLabOAuthClient { unreachable!("no refresh") };
    assert!(matches!(
        access_token_with(&keys, "gitlab-oauth-synthetic", OTHER_API, 2_000, never),
        Err(CredentialError::Source(message)) if message.contains("API base")
    ));
    keys.set("pasted", "glpat-pasted-token").unwrap();
    assert!(matches!(
        access_token_with(&keys, "pasted", API, 2_000, never),
        Err(CredentialError::Source(message)) if message.contains("pasted token")
    ));
    assert!(matches!(
        access_token_with(&keys, "absent", API, 2_000, never),
        Err(CredentialError::Missing(_))
    ));
    // A stored bundle whose instance was tampered to clear text is refused.
    let raw = keys
        .get("gitlab-oauth-synthetic")
        .unwrap()
        .replace(INSTANCE, "http://git.synthetic.example");
    keys.set("tampered", &raw).unwrap();
    assert!(matches!(
        access_token_with(
            &keys,
            "tampered",
            "http://git.synthetic.example/api/v4",
            2_000,
            never
        ),
        Err(CredentialError::Source(_))
    ));
}

fn connection(settings: Value) -> ProviderConnection {
    ProviderConnection {
        id: "gitlab-synthetic".into(),
        provider: "gitlab".into(),
        locator: "acme/app".into(),
        name: None,
        default: false,
        settings,
        disabled: false,
    }
}

/// The real connection read routes a signed-in source through its persisted grant, and the
/// provider then sends a bearer token, while a pasted token keeps `PRIVATE-TOKEN`.
#[test]
fn hs2_tqjbtf_signed_in_sources_resolve_their_grant_and_send_bearer() {
    let fake = FakeGitLab::new();
    let (home, keys) = registry();
    signed_in(&fake, &keys);
    keys.set("pasted", "glpat-pasted-token").unwrap();
    let signed = connection(json!({
        "api_base": API,
        "auth": "oauth",
        "credential": {"secret": "gitlab-oauth-synthetic"}
    }));
    let pasted = connection(json!({
        "api_base": API,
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
        "glpat-pasted-token"
    );
    // An OAuth source without api_base targets gitlab.com, which this sign-in is not for.
    let elsewhere = connection(json!({
        "auth": "oauth",
        "credential": {"secret": "gitlab-oauth-synthetic"}
    }));
    let read = crate::ConnectionRead::capture(&registry, &elsewhere, &keys).unwrap();
    assert!(crate::connection_access_token(&read, 2_000).is_err());

    let config = crate::GitLabConfig::from_connection(&signed, token).unwrap();
    assert!(config.oauth);
    let provider = crate::GitLabProvider::new(config, fake.clone());
    let before = fake.requests().len();
    let _ = provider.get("1");
    let request = &fake.requests()[before];
    assert!(
        request
            .url
            .starts_with(&format!("{API}/projects/acme%2Fapp/")),
        "{}",
        request.url
    );
    assert_eq!(
        request.header("Authorization"),
        Some("Bearer synthetic-access-1")
    );
    assert_eq!(request.header("PRIVATE-TOKEN"), None);

    let config = crate::GitLabConfig::from_connection(&pasted, "glpat-pasted-token").unwrap();
    assert!(!config.oauth);
    let provider = crate::GitLabProvider::new(config, fake.clone());
    let before = fake.requests().len();
    let _ = provider.get("1");
    let request = &fake.requests()[before];
    assert_eq!(request.header("PRIVATE-TOKEN"), Some("glpat-pasted-token"));
    assert_eq!(request.header("Authorization"), None);
    // Only the exact `oauth` value switches the header.
    let config = crate::GitLabConfig::from_connection(
        &connection(json!({"auth": "OAuth"})),
        "glpat-pasted-token",
    )
    .unwrap();
    assert_eq!(config.auth_header().0, "PRIVATE-TOKEN");
}
