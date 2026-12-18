//! HS2-VXGJTD: the claim backend configuration routes. Every home, project and store is
//! a temporary directory; unit tests cannot reach the OS credential store, so key writes
//! answer its refusal and never a key.

use super::*;
use axum::body::Body;
use axum::http::Request;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use std::path::PathBuf;
use tower::ServiceExt;

const SECRET: &str = "synthetic-claim-backend-secret";
const ORIGIN: &str = "http://localhost:4175";

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    code: PathBuf,
    checkout: String,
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
        let tickets =
            FsStore::init_git(root.path().join("tickets"), &StoreMetadata::new("SYN")).unwrap();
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
        let router = crate::app(state.clone());
        Self {
            _root: root,
            home,
            code,
            checkout,
            state,
            router,
        }
    }

    fn checkout_route(&self, suffix: &str) -> String {
        format!(
            "/checkouts/{}/resource-claim-backends{suffix}",
            self.checkout
        )
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value, String) {
        self.send_with(method, path, body, true).await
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
}

#[tokio::test]
async fn hs2_vxgjtd_reads_need_authentication_and_start_empty() {
    let fx = Fixture::new();
    let (status, _, _) = fx
        .send_with("GET", "/resource-claim-backends", None, false)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = fx
        .send_with(
            "PUT",
            &fx.checkout_route("/configurations/box"),
            Some(json!({ "kind": "local" })),
            false,
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(!fx.code.join(".hotsheet2/resource-claims.json").exists());

    let (status, body, _) = fx.send("GET", "/resource-claim-backends", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["scopes"].as_array().unwrap().len(), 1);
    assert_eq!(body["scopes"][0]["scope"], "machine");
    assert!(body.get("sources_available").is_none());

    let (status, body, _) = fx.send("GET", &fx.checkout_route(""), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let scopes = body["scopes"].as_array().unwrap();
    assert_eq!(scopes.len(), 2);
    assert_eq!(scopes[1]["scope"], "project");
    assert_eq!(scopes[1]["configurations"], json!([]));
    // The checkout's Git store is offered by its shared identity first.
    let offered = body["sources_available"].as_array().unwrap();
    assert!(!offered.is_empty(), "{body}");
    assert_eq!(offered[0]["provider"], "git");

    let (status, body, _) = fx
        .send(
            "GET",
            "/checkouts/no-such-checkout/resource-claim-backends",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn hs2_vxgjtd_configurations_and_bindings_round_trip_in_both_scopes() {
    let fx = Fixture::new();
    // The project scope by default on a checkout route; the machine when asked.
    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/configurations/team"),
            Some(json!({ "kind": "git-ref", "settings": { "remote": "origin" }, "offline": "provisional" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["change"], "created");
    assert_eq!(body["configuration"]["scope"], "project");
    assert_eq!(body["configuration"]["offline"], "provisional");
    assert!(fx.code.join(".hotsheet2/resource-claims.json").is_file());
    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/configurations/box?scope=machine"),
            Some(json!({ "kind": "local" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["configuration"]["scope"], "machine");
    assert!(
        fx.home
            .join("resource-claims/configurations.json")
            .is_file()
    );
    // The same request again changes nothing.
    let (_, body, _) = fx
        .send(
            "PUT",
            "/resource-claim-backends/configurations/box",
            Some(json!({ "kind": "local" })),
        )
        .await;
    assert_eq!(body["change"], "unchanged");

    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/namespaces/builds"),
            Some(json!({ "configuration": "team" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A machine binding cannot name the project's configuration.
    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/namespaces/builds?scope=machine"),
            Some(json!({ "configuration": "team" })),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "not_found");
    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/sources/store:synthetic"),
            Some(json!({ "configuration": "team" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/sources/conn-2"),
            Some(json!({ "like": "store:synthetic" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["configuration"], "team");
    let (status, body, _) = fx
        .send(
            "PUT",
            &fx.checkout_route("/sources/conn-3"),
            Some(json!({ "configuration": "team", "like": "conn-2" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (_, listed, _) = fx.send("GET", &fx.checkout_route(""), None).await;
    let project = &listed["scopes"][1];
    assert_eq!(project["namespaces"][0]["namespace"], "builds");
    assert_eq!(project["sources"].as_array().unwrap().len(), 2);
    assert_eq!(
        project["configurations"][0]["bindings"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // A bound configuration refuses removal until everything is unbound.
    let (status, body, _) = fx
        .send("DELETE", &fx.checkout_route("/configurations/team"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "in_use");
    for path in [
        "/namespaces/builds",
        "/sources/store:synthetic",
        "/sources/conn-2",
    ] {
        let (status, body, _) = fx.send("DELETE", &fx.checkout_route(path), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["change"], "removed");
    }
    let (_, body, _) = fx
        .send("DELETE", &fx.checkout_route("/configurations/team"), None)
        .await;
    assert_eq!(body["change"], "removed");
    let (_, body, _) = fx
        .send(
            "DELETE",
            "/resource-claim-backends/configurations/box",
            None,
        )
        .await;
    assert_eq!(body["change"], "removed");
    let (_, body, _) = fx
        .send(
            "DELETE",
            "/resource-claim-backends/configurations/box",
            None,
        )
        .await;
    assert_eq!(body["change"], "absent");
}

#[tokio::test]
async fn hs2_vxgjtd_invalid_requests_answer_their_code() {
    let fx = Fixture::new();
    let cases = [
        (
            "PUT",
            "/resource-claim-backends/configurations/Bad%20Id".to_owned(),
            json!({ "kind": "local" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "PUT",
            "/resource-claim-backends/configurations/box".to_owned(),
            json!({ "kind": "mystery" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "PUT",
            "/resource-claim-backends/configurations/box".to_owned(),
            json!({ "kind": "git-ref", "settings": { "token": "synthetic-token-value" } }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "PUT",
            "/resource-claim-backends/configurations/box?scope=project".to_owned(),
            json!({ "kind": "local" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "PUT",
            fx.checkout_route("/configurations/box?scope=site"),
            json!({ "kind": "local" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "PUT",
            "/resource-claim-backends/namespaces/builds".to_owned(),
            json!({ "configuration": "nobody" }),
            StatusCode::NOT_FOUND,
        ),
        (
            "PUT",
            "/resource-claim-backends/sources/bad%20source".to_owned(),
            json!({ "configuration": "nobody" }),
            StatusCode::BAD_REQUEST,
        ),
    ];
    for (method, path, body, expected) in cases {
        let (status, answer, text) = fx.send(method, &path, Some(body)).await;
        assert_eq!(status, expected, "{method} {path}: {answer}");
        assert!(answer["code"].is_string(), "{method} {path}: {answer}");
        assert!(!text.contains("synthetic-token-value"), "{text}");
    }
    // A request never approves an external plugin's code.
    let (status, body, _) = fx
        .send(
            "PUT",
            "/resource-claim-backends/configurations/ext",
            Some(json!({ "kind": "external", "settings": { "plugin": "absent" } })),
        )
        .await;
    assert!(
        status.is_client_error() || status.is_server_error(),
        "{body}"
    );
    assert!(
        !fx.home.join("resource-claims/configurations.json").exists(),
        "nothing was written"
    );
}

#[tokio::test]
async fn hs2_vxgjtd_keys_never_leave_the_server() {
    let fx = Fixture::new();
    let (status, body, _) = fx
        .send(
            "PUT",
            "/resource-claim-backends/configurations/keyed",
            Some(json!({ "kind": "local", "credential": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["configuration"]["credential"], "resource-claims.keyed");
    // A unit test has no credential store: the add still succeeds and names the steps.
    assert!(body["key"]["status"].is_string(), "{body}");

    let (status, body, _) = fx
        .send(
            "POST",
            "/resource-claim-backends/configurations/keyed/key",
            Some(json!({ "action": "export" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "unsupported");
    assert!(body["error"].as_str().unwrap().contains("--export"));

    let imported = "A".repeat(43);
    let (status, body, text) = fx
        .send(
            "POST",
            "/resource-claim-backends/configurations/keyed/key",
            Some(json!({ "action": "import", "key": imported })),
        )
        .await;
    assert!(!status.is_success() || body["change"].is_string(), "{body}");
    assert!(!text.contains(&imported), "the key is never echoed: {text}");

    let (status, body, _) = fx
        .send(
            "POST",
            "/resource-claim-backends/configurations/keyed/key",
            Some(json!({ "action": "import" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body, _) = fx
        .send(
            "POST",
            "/resource-claim-backends/configurations/keyed/key",
            Some(json!({ "action": "generate" })),
        )
        .await;
    assert!(
        status.is_success() || body["code"] == "backend_unreachable",
        "{body}"
    );

    // The test reports reachability and key presence, never the key.
    let (status, body, _) = fx
        .send(
            "POST",
            "/resource-claim-backends/configurations/keyed/test",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["configuration"], "keyed");
    assert_eq!(body["reachable"], true);
    assert!(body["key_present"].is_boolean());
    let (status, body, _) = fx
        .send(
            "POST",
            "/resource-claim-backends/configurations/missing/test",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(
        format!(
            "{:?}",
            KeyWrite {
                action: "import".into(),
                key: Some("synthetic".into())
            }
        )
        .contains("<redacted>")
    );
}
