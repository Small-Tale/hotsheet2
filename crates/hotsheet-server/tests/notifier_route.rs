//! HS2-4JVJEV: the server's notification delivery and its packaged `notifiers` plugin. The
//! server registers the package on its lifetime supervisor and lists it with the packaged
//! first-party plugins, unapproved. A channel test send delivers in process until the
//! package is trusted over `POST /plugins/{id}/trust`, then through `hs-notifier`; the
//! provider sees the same request, the delivery record and the notifier listing are the
//! same either way, and stopping the code plugins stops it. The provider is a loopback
//! HTTP server; synthetic data only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_plugin_host::{PLUGIN_DATA_DIR, PluginStatus};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "synthetic-notifier-route";
const PACKAGE: &str = "notifiers";
const OK_ID: &str =
    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 11\r\n\r\n{\"id\":\"n1\"}";

/// The packaged tree as `scripts/stage-headless.mjs` lays it out; returns its root.
fn stage_package(dir: &Path) -> PathBuf {
    let root = dir.join("notifiers");
    let package = root.join(PACKAGE);
    std::fs::create_dir_all(package.join("bin")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hotsheet-notifiers/bundled/notifiers/manifest.toml"),
        package.join("manifest.toml"),
    )
    .unwrap();
    let exe = workspace_bin::path("hs-notifier");
    std::fs::copy(&exe, package.join("bin").join(exe.file_name().unwrap())).unwrap();
    root
}

/// A loopback provider answering one request; hands back the request without `Host`.
fn provider() -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut head = String::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if !line.to_ascii_lowercase().starts_with("host:") {
                head.push_str(&line);
            }
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        let length = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        stream.write_all(OK_ID.as_bytes()).unwrap();
        head + &String::from_utf8_lossy(&body)
    });
    (url, server)
}

fn authed(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    request
        .body(body.map_or(Body::empty(), |v| Body::from(v.to_string())))
        .unwrap()
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(authed(method, uri, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn listing(router: &axum::Router) -> Value {
    let (status, listing) = call(router, "GET", "/plugins", None).await;
    assert_eq!(status, StatusCode::OK);
    listing["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == PACKAGE)
        .cloned()
        .expect("the packaged notifiers are listed")
}

/// One test send to the `phone` channel; the record without its timing and the request
/// the provider saw.
async fn test_send(router: &axum::Router) -> (Value, String) {
    let (url, server) = provider();
    let (status, body) = call(
        router,
        "PUT",
        "/notification-channels/phone",
        Some(json!({"notifier":"ntfy","label":"Phone","settings":{"server": url, "topic":"synthetic-topic"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, mut record) =
        call(router, "POST", "/notification-channels/phone/test", None).await;
    assert_eq!(status, StatusCode::OK, "{record}");
    for volatile in ["at", "id"] {
        record.as_object_mut().unwrap().remove(volatile);
    }
    let request = tokio::task::spawn_blocking(move || server.join().unwrap())
        .await
        .unwrap();
    (record, request)
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_4jvjev_server_delivers_through_the_trusted_package_only() {
    let temp = tempfile::tempdir().unwrap();
    let dir = hotsheet_sync::paths::canonicalize(temp.path()).unwrap();
    let home = dir.join("machine-home");
    std::fs::create_dir_all(&home).unwrap();
    let store = FsStore::init_git(dir.join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.join("no-codex-home"))
        .with_machine_home(&home);
    assert!(state.notifier_route().is_none(), "nothing packaged yet");
    state
        .register_bundled_notifiers(&stage_package(&dir))
        .unwrap();
    let route = state.notifier_route().expect("registered route");
    let router = app(state.clone());
    let ran = || home.join(PLUGIN_DATA_DIR).join(PACKAGE).exists();

    // Discovery grants nothing: listed as packaged first-party, unapproved, not running.
    let listed = listing(&router).await;
    assert_eq!(listed["packaged"], true, "{listed}");
    assert_eq!(listed["capabilities"], json!(["notifier"]));
    assert_eq!(listed["trust"], "unapproved", "{listed}");
    let (_, notifiers) = call(&router, "GET", "/notifiers", None).await;
    assert!(
        notifiers["notifiers"]
            .as_array()
            .unwrap()
            .iter()
            .take(7)
            .all(|n| n["source"] == json!({"kind": "built_in"})),
        "{notifiers}"
    );

    let native = test_send(&router).await;
    assert_eq!(native.0["outcome"], "delivered", "{native:?}");
    assert_eq!(native.0["provider_id"], "n1", "{native:?}");
    assert!(!ran(), "the unapproved package never starts");

    let digest = listed["digest"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &router,
        "POST",
        "/plugins/notifiers/trust",
        Some(json!({"digest": digest})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(listing(&router).await["trust"], "trusted");

    let routed = test_send(&router).await;
    assert_eq!(routed, native, "the routed delivery looks the same");
    assert!(ran(), "the trusted package delivered");
    assert!(matches!(
        route.host().status(PACKAGE),
        Some(PluginStatus::Running { .. })
    ));
    let (_, after) = call(&router, "GET", "/notifiers", None).await;
    assert_eq!(after, notifiers, "the listing is unchanged");

    state.stop_code_plugins();
    assert!(!matches!(
        route.host().status(PACKAGE),
        Some(PluginStatus::Running { .. })
    ));
}

/// HS2-V9TA0W: a third-party `notifier` package in the machine plugin directory reaches the
/// server's notifier registry only after `POST /plugins/{id}/trust`, then delivers on the
/// lifetime supervisor. A changed package is refused without running until trusted again.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_v9ta0w_server_loads_a_third_party_package_only_once_trusted() {
    const ID: &str = "example-notifier";
    let temp = tempfile::tempdir().unwrap();
    let dir = hotsheet_sync::paths::canonicalize(temp.path()).unwrap();
    let home = dir.join("machine-home");
    let package = home.join("plugins").join(ID);
    std::fs::create_dir_all(&package).unwrap();
    let exe = workspace_bin::path("hs-example-notifier");
    std::fs::copy(&exe, package.join(exe.file_name().unwrap())).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hotsheet-ticket-source-sdk/example/notifier/manifest.toml"),
        package.join("manifest.toml"),
    )
    .unwrap();
    let store = FsStore::init_git(dir.join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.join("no-codex-home"))
        .with_machine_home(&home);
    let router = app(state.clone());
    let deliveries = home.join(PLUGIN_DATA_DIR).join(ID).join("deliveries.jsonl");
    let served = |notifiers: &Value| {
        notifiers["notifiers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == "example-log")
    };

    let (status, plugins) = call(&router, "GET", "/plugins", None).await;
    assert_eq!(status, StatusCode::OK);
    let listed = plugins["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == ID)
        .cloned()
        .expect("the installed package is listed");
    assert_eq!(listed["packaged"], false, "{listed}");
    assert_eq!(listed["trust"], "unapproved", "{listed}");
    let (_, notifiers) = call(&router, "GET", "/notifiers", None).await;
    assert!(!served(&notifiers), "{notifiers}");
    assert!(
        notifiers["load_errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e.as_str().unwrap().contains("not approved")),
        "{notifiers}"
    );
    assert!(
        !home.join(PLUGIN_DATA_DIR).join(ID).exists(),
        "never started"
    );

    let digest = listed["digest"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &router,
        "POST",
        &format!("/plugins/{ID}/trust"),
        Some(json!({"digest": digest})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, notifiers) = call(&router, "GET", "/notifiers", None).await;
    assert!(served(&notifiers), "{notifiers}");

    let (status, body) = call(
        &router,
        "PUT",
        "/notification-channels/log",
        Some(json!({"notifier":"example-log","label":"Log","settings":{}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, record) = call(&router, "POST", "/notification-channels/log/test", None).await;
    assert_eq!(status, StatusCode::OK, "{record}");
    assert_eq!(record["outcome"], "delivered", "{record}");
    assert_eq!(record["provider_id"], "example-1", "{record}");
    assert_eq!(
        std::fs::read_to_string(&deliveries)
            .unwrap()
            .lines()
            .count(),
        1
    );
    let (status, _) = call(
        &router,
        "POST",
        &format!("/plugins/{ID}/reset-circuit"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    std::fs::write(package.join("extra.txt"), "changed after approval").unwrap();
    let (_, record) = call(&router, "POST", "/notification-channels/log/test", None).await;
    assert_ne!(record["outcome"], "delivered", "{record}");
    assert_eq!(
        std::fs::read_to_string(&deliveries)
            .unwrap()
            .lines()
            .count(),
        1
    );
    state.stop_code_plugins();
}
