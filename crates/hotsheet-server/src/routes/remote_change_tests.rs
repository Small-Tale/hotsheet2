//! HS2-9DHKTF: the remote-change settings routes. Every home, project and store is a
//! temporary directory; a synthetic adapter and an in-memory credential store replace the
//! built-in plugins and the OS credential store, so nothing reaches a network or a keychain.

use super::*;
use axum::body::Body;
use axum::http::Request;
use hotsheet_notify::remote_change::{
    AdapterDescriptor, AdapterError, CONTRACT_VERSION, ChangeAdapter, ConnectionContext, Event,
    SettingSpec,
};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::secrets::{SecretError, SecretStore};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const SECRET: &str = "synthetic-remote-change-route-secret";
const ORIGIN: &str = "http://localhost:4175";
const CREDENTIAL: &str = "synthetic-remote-change-credential-value";
const REPLACEMENT: &str = "synthetic-remote-change-credential-replacement";

/// Accepts exactly [`CREDENTIAL`] or [`REPLACEMENT`] in a test; never runs.
struct Synthetic;

impl ChangeAdapter for Synthetic {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            id: "synthetic",
            display_name: "Synthetic",
            contract: CONTRACT_VERSION,
            settings: vec![SettingSpec {
                key: "endpoint",
                label: "Endpoint",
                required: false,
                help: "Synthetic endpoint",
            }],
            credential: true,
            credential_help: "Synthetic credential",
        }
    }

    fn run(
        &self,
        _context: &ConnectionContext,
        _channels: &[String],
        _emit: &mut dyn FnMut(Event),
        _stop: &AtomicBool,
    ) -> Result<(), AdapterError> {
        Err(AdapterError::Config(
            "the synthetic adapter never runs".into(),
        ))
    }

    fn test(&self, context: &ConnectionContext) -> Result<(), AdapterError> {
        match context.credential.as_ref().map(|value| value.expose()) {
            Some(CREDENTIAL | REPLACEMENT) => Ok(()),
            _ => Err(AdapterError::Auth("synthetic refusal".into())),
        }
    }
}

#[derive(Default)]
struct Secrets(Mutex<BTreeMap<String, String>>);

impl SecretStore for Secrets {
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock_or_recover().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.0
            .lock_or_recover()
            .insert(account.into(), secret.into());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        Ok(self.0.lock_or_recover().remove(account).is_some())
    }
}

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    checkout: String,
    instance: String,
    secrets: Arc<Secrets>,
    state: AppState,
    router: axum::Router,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state.begin_stopping();
    }
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let code = root.path().join("code");
        std::fs::create_dir(&code).unwrap();
        let git = |dir: &std::path::Path, args: &[&str]| {
            let status = hotsheet_ticketing::git::command_in(dir)
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&code, &["init", "-q"]);
        git(
            &code,
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:synthetic-owner/synthetic-code.git",
            ],
        );
        let tickets =
            FsStore::init_git(root.path().join("tickets"), &StoreMetadata::new("SYN")).unwrap();
        let instance = tickets.metadata().unwrap().instance_id.unwrap();
        git(
            tickets.root(),
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/synthetic-owner/synthetic-tickets.git",
            ],
        );
        let registry =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
        let checkout = registry
            .register(
                &code,
                Some("synthetic"),
                None,
                vec![tickets.root().to_path_buf()],
            )
            .unwrap()
            .id;
        let state = AppState::new(tickets, SECRET.into())
            .unwrap()
            .with_machine_home(&home)
            .with_checkout_registry(home.join("checkouts.json"))
            .with_default_codex_home(home.join("no-codex"));
        let secrets = Arc::new(Secrets::default());
        state.remote_changes.use_parts(WorkflowParts {
            adapters: vec![Arc::new(Synthetic)],
            secrets: secrets.clone(),
        });
        let router = crate::app(state.clone());
        Self {
            _root: root,
            home,
            checkout,
            instance,
            secrets,
            state,
            router,
        }
    }

    fn route(&self, suffix: &str) -> String {
        format!("/checkouts/{}/remote-change{suffix}", self.checkout)
    }

    fn code_source(&self) -> String {
        format!("checkout:{}", self.checkout)
    }

    fn store_source(&self) -> String {
        format!("store:{}", self.instance)
    }

    async fn send(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, body, text) = self.send_with(method, path, body, true).await;
        for value in [CREDENTIAL, REPLACEMENT] {
            assert!(
                !text.contains(value),
                "{method} {path} returned the credential"
            );
        }
        (status, body)
    }

    async fn send_with(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        authenticated: bool,
    ) -> (StatusCode, Value, String) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("origin", ORIGIN);
        if authenticated {
            request = request.header("x-hotsheet-secret", SECRET);
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            text,
        )
    }

    async fn add(&self, id: &str) {
        let (status, body) = self
            .send(
                "PUT",
                &self.route(&format!("/connections/{id}")),
                Some(json!({ "plugin": "synthetic" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn bind(&self, source: &str, connection: &str, channel: &str) -> (StatusCode, Value) {
        self.send(
            "PUT",
            &self.route("/bindings"),
            Some(json!({
                "source": source,
                "connection": connection,
                "channel": channel,
                "repository": "synthetic-owner/synthetic-code",
            })),
        )
        .await
    }
}

#[tokio::test]
async fn hs2_9dhktf_reads_need_authentication_and_an_unconfigured_project_lists_its_sources() {
    let fx = Fixture::new();
    let (status, _, _) = fx.send_with("GET", &fx.route(""), None, false).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = fx
        .send_with(
            "PUT",
            &fx.route("/connections/hints"),
            Some(json!({ "plugin": "synthetic" })),
            false,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = fx.send("GET", &fx.route(""), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["connections"], json!([]));
    assert_eq!(body["bindings"], json!([]));
    assert_eq!(body["plugins"][0]["id"], "synthetic");
    assert_eq!(body["plugins"][0]["settings"][0]["key"], "endpoint");
    assert_eq!(body["health"], json!({ "connections": {}, "sources": {} }));
    let sources = body["sources_available"].as_array().unwrap();
    assert_eq!(sources.len(), 2, "{body}");
    assert_eq!(sources[0]["source"], fx.code_source());
    assert_eq!(sources[0]["kind"], "code");
    assert_eq!(sources[0]["repository"], "synthetic-owner/synthetic-code");
    assert_eq!(sources[1]["source"], fx.store_source());
    assert_eq!(sources[1]["kind"], "store");
    assert_eq!(sources[1]["label"], "tickets");
    assert_eq!(
        sources[1]["repository"],
        "synthetic-owner/synthetic-tickets"
    );
    assert_eq!(sources[1]["last_sync_at"], Value::Null);
    // Reading never creates the machine registry.
    assert!(
        !fx.home
            .join("remote-change")
            .join("connections.json")
            .exists()
    );

    let (status, body) = fx
        .send("GET", "/checkouts/no-such-checkout/remote-change", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn hs2_9dhktf_a_connection_credential_is_written_tested_and_replaced_but_never_returned() {
    let fx = Fixture::new();
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/connections/hints"),
            Some(json!({ "plugin": "synthetic", "settings": { "endpoint": "wss://synthetic.invalid" } })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["change"], "created");
    assert!(
        body["next_steps"][0]
            .as_str()
            .unwrap()
            .contains("connection secret hints"),
        "{body}"
    );
    let (_, body) = fx.send("GET", &fx.route(""), None).await;
    assert_eq!(body["connections"][0]["credential"], "missing");
    assert_eq!(
        body["connections"][0]["settings"]["endpoint"],
        "wss://synthetic.invalid"
    );

    // A missing credential is a failed test that names the fix, not an outage.
    let (status, report) = fx
        .send("POST", &fx.route("/connections/hints/test"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["ok"], false);
    assert_eq!(report["code"], "missing_credential");

    let credential = fx.route("/connections/hints/credential");
    let (status, body) = fx
        .send("PUT", &credential, Some(json!({ "value": CREDENTIAL })))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "change": "created", "connection": "hints" }));
    assert_eq!(
        fx.secrets.get("remote-change.hints").unwrap().as_deref(),
        Some(CREDENTIAL)
    );
    let (_, body) = fx.send("GET", &fx.route(""), None).await;
    assert_eq!(body["connections"][0]["credential"], "stored");
    let (_, report) = fx
        .send("POST", &fx.route("/connections/hints/test"), None)
        .await;
    assert_eq!(report["ok"], true, "{report}");

    // The same value again is unchanged; another replaces it.
    let (_, body) = fx
        .send("PUT", &credential, Some(json!({ "value": CREDENTIAL })))
        .await;
    assert_eq!(body["change"], "unchanged");
    let (_, body) = fx
        .send("PUT", &credential, Some(json!({ "value": REPLACEMENT })))
        .await;
    assert_eq!(body["change"], "updated");
    assert_eq!(
        fx.secrets.get("remote-change.hints").unwrap().as_deref(),
        Some(REPLACEMENT)
    );

    // A refused credential reads as a failed test with the adapter's code.
    fx.secrets
        .set("remote-change.hints", "synthetic-refused-value")
        .unwrap();
    let (_, report) = fx
        .send("POST", &fx.route("/connections/hints/test"), None)
        .await;
    assert_eq!(report["ok"], false);
    assert_eq!(report["code"], "auth_failed");

    let (status, body) = fx
        .send("PUT", &credential, Some(json!({ "value": "two\nlines" })))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid");

    let (_, body) = fx.send("DELETE", &credential, None).await;
    assert_eq!(body["change"], "removed");
    let (_, body) = fx.send("DELETE", &credential, None).await;
    assert_eq!(body["change"], "absent");
    let (_, body) = fx.send("GET", &fx.route(""), None).await;
    assert_eq!(body["connections"][0]["credential"], "missing");

    // The request body never prints its value.
    let write: CredentialWrite = serde_json::from_value(json!({ "value": CREDENTIAL })).unwrap();
    assert!(!format!("{write:?}").contains(CREDENTIAL));
}

#[tokio::test]
async fn hs2_9dhktf_bindings_reuse_one_connection_and_refuse_foreign_or_malformed_sources() {
    let fx = Fixture::new();
    fx.add("hints").await;
    fx.secrets.set("remote-change.hints", CREDENTIAL).unwrap();

    let (status, body) = fx
        .bind("checkout:someone-else-0123456789ab", "hints", "code")
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid");
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/bindings"),
            Some(json!({ "source": fx.code_source(), "connection": "hints", "channel": "code" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("repository"),
        "{body}"
    );
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/bindings"),
            Some(json!({
                "source": fx.code_source(),
                "connection": "hints",
                "channel": "code",
                "repository": "not a repository",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/bindings"),
            Some(json!({
                "source": fx.code_source(),
                "connection": "hints",
                "channel": "code",
                "repository_id": 123,
                "refs": ["heads/main"],
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("refs/"), "{body}");
    let (status, body) = fx.bind(&fx.code_source(), "absent", "code").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // One connection serves the code checkout and the ticket store, each on its channel.
    let (status, body) = fx.bind(&fx.code_source(), "hints", "code").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["change"], "created");
    let (_, body) = fx
        .send(
            "PUT",
            &fx.route("/bindings"),
            Some(json!({
                "source": fx.store_source(),
                "connection": "hints",
                "channel": "tickets",
                "repository": "synthetic-owner/synthetic-tickets",
                "repository_id": 42,
                "refs": ["refs/heads/main"],
            })),
        )
        .await;
    assert_eq!(body["change"], "created", "{body}");
    let (_, body) = fx.bind(&fx.code_source(), "hints", "code").await;
    assert_eq!(body["change"], "unchanged");
    let (_, body) = fx.send("GET", &fx.route(""), None).await;
    let bindings = body["bindings"].as_array().unwrap();
    assert_eq!(bindings.len(), 2, "{body}");
    assert_eq!(bindings[0]["refs"], json!(["refs/heads/*"]));
    assert_eq!(bindings[1]["repository"]["id"], 42);
    assert_eq!(bindings[1]["refs"], json!(["refs/heads/main"]));
    assert_eq!(
        body["connections"][0]["bindings"].as_array().unwrap().len(),
        2
    );

    // A bound connection cannot be removed; unbinding is idempotent.
    let (status, body) = fx
        .send("DELETE", &fx.route("/connections/hints"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "conflict");
    for source in [fx.code_source(), fx.store_source()] {
        let channel = if source.starts_with("checkout:") {
            "code"
        } else {
            "tickets"
        };
        let key = json!({ "source": source, "connection": "hints", "channel": channel });
        let (_, body) = fx
            .send("DELETE", &fx.route("/bindings"), Some(key.clone()))
            .await;
        assert_eq!(body["change"], "removed", "{body}");
        let (_, body) = fx.send("DELETE", &fx.route("/bindings"), Some(key)).await;
        assert_eq!(body["change"], "absent");
    }

    // Removing the connection takes its credential with it.
    let (_, body) = fx
        .send("DELETE", &fx.route("/connections/hints"), None)
        .await;
    assert_eq!(body["change"], "removed", "{body}");
    assert_eq!(fx.secrets.get("remote-change.hints").unwrap(), None);
    let (_, body) = fx
        .send("DELETE", &fx.route("/connections/hints"), None)
        .await;
    assert_eq!(body["change"], "absent");
}

#[tokio::test]
async fn hs2_9dhktf_unknown_plugins_settings_and_connections_are_refused() {
    let fx = Fixture::new();
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/connections/hints"),
            Some(json!({ "plugin": "absent" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "unsupported_plugin");
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/connections/hints"),
            Some(json!({ "plugin": "synthetic", "settings": { "token": "pasted" } })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("never a setting"));
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/connections/Not%20Valid"),
            Some(json!({ "plugin": "synthetic" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    for (method, suffix) in [
        ("POST", "/connections/absent/test"),
        ("DELETE", "/connections/absent/credential"),
    ] {
        let (status, body) = fx.send(method, &fx.route(suffix), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {suffix}: {body}");
    }
    let (status, body) = fx
        .send(
            "PUT",
            &fx.route("/connections/absent/credential"),
            Some(json!({ "value": CREDENTIAL })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(fx.secrets.0.lock_or_recover().is_empty());
}

#[test]
fn hs2_9dhktf_github_full_name_reads_each_remote_spelling() {
    for url in [
        "git@github.com:owner/name.git",
        "git@github.com:owner/name",
        "ssh://git@github.com/owner/name.git",
        "ssh://git@github.com:22/owner/name",
        "https://github.com/owner/name.git",
        "https://github.com/owner/name/",
        "https://user@GitHub.com/owner/name",
    ] {
        assert_eq!(
            github_full_name(url).as_deref(),
            Some("owner/name"),
            "{url}"
        );
    }
    for url in [
        "",
        "/local/path",
        "https://gitlab.com/owner/name.git",
        "git@example.com:owner/name.git",
        "https://github.com/owner",
        "https://github.com/owner/name/extra",
    ] {
        assert_eq!(github_full_name(url), None, "{url}");
    }
}
