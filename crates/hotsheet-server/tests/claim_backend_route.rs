//! HS2-EPAEFN: the server's external claim backends and its packaged `claim-backends`
//! bridge. The server registers the package on its lifetime supervisor and lists it with
//! the packaged first-party plugins, unapproved. A claim on a namespace bound to a v1
//! plugin runs in process until the package is trusted over `POST /plugins/{id}/trust`,
//! then through `hs-claim-backend` on that one supervisor; the answers are the same either
//! way, and stopping the code plugins stops the bridge. The v1 plugin is a shell fixture;
//! synthetic data only.
#![cfg(unix)]

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_plugin_host::{PLUGIN_DATA_DIR, PluginStatus};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind, Scope};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "synthetic-claim-backend-route";
const PACKAGE: &str = "claim-backends";

/// Answers every operation, and logs which process started it.
const SHELL_PLUGIN: &str = r#"#!/bin/sh
input=$(cat)
parent=$(ps -o comm= -p "$PPID")
printf '%s\n' "${parent##*/}" >> "$(dirname "$0")/../../v1-parents.log"
op=$(printf '%s' "$input" | sed -n 's/.*"op":"\([a-z_]*\)".*/\1/p')
id=$(printf '%s' "$input" | sed -n 's/.*"claim_id":"\([^"]*\)".*/\1/p')
claim="{\"claim_id\":\"$id\",\"fencing_token\":7,\"acquired_at_ms\":1000,\"expires_at_ms\":99999999999999,\"metadata\":{}}"
case "$op" in
  get) echo '{"ok":true,"result":{"claim":null}}' ;;
  acquire|renew|release) echo "{\"ok\":true,\"result\":{\"claim\":$claim}}" ;;
  *) echo '{"ok":false,"error":{"code":"unsupported","message":"not in this fixture"}}' ;;
esac
"#;

/// The packaged tree as `scripts/stage-headless.mjs` lays it out; returns its root.
fn stage_package(dir: &Path) -> PathBuf {
    let root = dir.join("claim-backends");
    let package = root.join(PACKAGE);
    std::fs::create_dir_all(package.join("bin")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hotsheet-claim-backends/bundled/claim-backends/manifest.toml"),
        package.join("manifest.toml"),
    )
    .unwrap();
    let exe = workspace_bin::path("hs-claim-backend");
    std::fs::copy(&exe, package.join("bin").join(exe.file_name().unwrap())).unwrap();
    root
}

/// The v1 shell plugin, approved, and `vms` bound to it on the machine.
fn install_v1(home: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let dir = home.join("claim-backends/shellplug");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        "id = \"shellplug\"\ndisplay_name = \"Shell fixture\"\ncommand = [\"run.sh\"]\ntimeout_seconds = 10\n\n[capabilities]\nguarantee = \"exclusive_with_fencing\"\n",
    )
    .unwrap();
    let script = dir.join("run.sh");
    std::fs::write(&script, SHELL_PLUGIN).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    hotsheet_resource_claims::external::approve(home, "shellplug", &dir).unwrap();
    let mut configuration = BackendConfiguration::new("plug", BackendKind::External).unwrap();
    configuration
        .settings
        .insert("plugin".into(), "shellplug".into());
    Scope::Machine {
        home: home.to_path_buf(),
    }
    .update(|registry| {
        registry.upsert_configuration(configuration.clone())?;
        registry.bind_namespace("vms", "plug");
        Ok(())
    })
    .unwrap();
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
        .expect("the packaged claim backends are listed")
}

/// One acquire and release of `vms/one`, without the per-run token and ids; and which
/// processes started the v1 runs.
async fn claim_cycle(router: &axum::Router, home: &Path) -> (Vec<Value>, Vec<String>) {
    let log = home.join("v1-parents.log");
    let _ = std::fs::remove_file(&log);
    let (status, mut acquired) = call(
        router,
        "POST",
        "/resource-claims/vms/one/acquire",
        Some(json!({"duration_ms": 60_000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{acquired}");
    let token = acquired["renewal_token"].as_str().unwrap().to_owned();
    let (status, mut released) = call(
        router,
        "POST",
        "/resource-claims/vms/one/release",
        Some(json!({"renewal_token": token})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{released}");
    for answer in [&mut acquired, &mut released] {
        scrub(answer);
    }
    let parents = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    (vec![acquired, released], parents)
}

/// Drop the fields minted per run (tokens, ids) wherever they appear.
fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !matches!(key.as_str(), "renewal_token" | "claim_id"));
            map.values_mut().for_each(scrub);
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        _ => {}
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_epaefn_server_claims_through_the_trusted_package_only() {
    let temp = tempfile::tempdir().unwrap();
    let dir = hotsheet_sync::paths::canonicalize(temp.path()).unwrap();
    let home = dir.join("machine-home");
    std::fs::create_dir_all(&home).unwrap();
    install_v1(&home);
    let store = FsStore::init_git(dir.join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.join("no-codex-home"))
        .with_machine_home(&home);
    assert!(
        state.claim_backend_route().is_none(),
        "nothing packaged yet"
    );
    state
        .register_bundled_claim_backends(&stage_package(&dir))
        .unwrap();
    let route = state.claim_backend_route().expect("registered route");
    let router = app(state.clone());
    let ran = || home.join(PLUGIN_DATA_DIR).join(PACKAGE).exists();

    // Discovery grants nothing: listed as packaged first-party, unapproved, not running.
    let listed = listing(&router).await;
    assert_eq!(listed["packaged"], true, "{listed}");
    assert_eq!(listed["capabilities"], json!(["claim_backend"]));
    assert_eq!(listed["trust"], "unapproved", "{listed}");

    let (native, native_parents) = claim_cycle(&router, &home).await;
    assert_eq!(native[0]["acquired"], true, "{native:?}");
    assert_eq!(native[0]["fencing_token"], 7, "{native:?}");
    assert!(!native_parents.is_empty());
    assert!(
        native_parents
            .iter()
            .all(|p| !p.starts_with("hs-claim-backen")),
        "{native_parents:?}"
    );
    assert!(!ran(), "the unapproved package never starts");

    let digest = listed["digest"].as_str().unwrap().to_owned();
    let (status, _) = call(
        &router,
        "POST",
        "/plugins/claim-backends/trust",
        Some(json!({"digest": digest})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(listing(&router).await["trust"], "trusted");

    let (routed, routed_parents) = claim_cycle(&router, &home).await;
    assert_eq!(routed, native, "the routed claims look the same");
    // Linux truncates a command name to 15 bytes: `hs-claim-backen`.
    assert!(
        routed_parents
            .iter()
            .all(|p| p.starts_with("hs-claim-backen")),
        "{routed_parents:?}"
    );
    assert!(ran(), "the trusted package ran the claims");
    let Some(PluginStatus::Running { pid, .. }) = route.host().status(PACKAGE) else {
        panic!("the bridge runs on the lifetime supervisor");
    };
    // One lifetime process serves every request.
    let _ = claim_cycle(&router, &home).await;
    assert!(matches!(
        route.host().status(PACKAGE),
        Some(PluginStatus::Running { pid: again, .. }) if again == pid
    ));

    state.stop_code_plugins();
    assert!(!matches!(
        route.host().status(PACKAGE),
        Some(PluginStatus::Running { .. })
    ));
}

/// HS2-SC7B2V: a namespace bound to a configuration naming a third-party `claim_backend`
/// package claims through that package on the server's lifetime supervisor, only once the
/// package is trusted over `POST /plugins/{id}/trust`, apart from the packaged bridge.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_sc7b2v_server_claims_through_a_trusted_third_party_package() {
    const ID: &str = "example-claim-backend";
    // Synthetic credentials: the package declares a secret, and the native store is denied.
    hotsheet_ticketing::secrets::enable_test_credentials().unwrap();
    let temp = tempfile::tempdir().unwrap();
    let dir = hotsheet_sync::paths::canonicalize(temp.path()).unwrap();
    let home = dir.join("machine-home");
    let package = home.join("plugins").join(ID);
    std::fs::create_dir_all(&package).unwrap();
    let exe = workspace_bin::path("hs-example-claim-backend");
    std::fs::copy(&exe, package.join(exe.file_name().unwrap())).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hotsheet-ticket-source-sdk/example/claim-backend/manifest.toml"),
        package.join("manifest.toml"),
    )
    .unwrap();
    let mut configuration = BackendConfiguration::new("files", BackendKind::External).unwrap();
    configuration.settings.insert("package".into(), ID.into());
    Scope::Machine { home: home.clone() }
        .update(|registry| {
            registry.upsert_configuration(configuration.clone())?;
            registry.bind_namespace("pkgs", "files");
            Ok(())
        })
        .unwrap();
    let store = FsStore::init_git(dir.join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.join("no-codex-home"))
        .with_machine_home(&home);
    state
        .register_bundled_claim_backends(&stage_package(&dir))
        .unwrap();
    let route = state.claim_backend_route().expect("registered route");
    let router = app(state.clone());
    let acquire = || {
        call(
            &router,
            "POST",
            "/resource-claims/pkgs/one/acquire",
            Some(json!({"duration_ms": 60_000})),
        )
    };

    let (status, refused) = acquire().await;
    assert_ne!(status, StatusCode::OK, "{refused}");
    assert!(
        !home.join(PLUGIN_DATA_DIR).join(ID).exists(),
        "never started"
    );

    let (_, plugins) = call(&router, "GET", "/plugins", None).await;
    let listed = plugins["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == ID)
        .cloned()
        .expect("the installed package is listed");
    assert_eq!(listed["packaged"], false, "{listed}");
    let (status, _) = call(
        &router,
        "POST",
        &format!("/plugins/{ID}/trust"),
        Some(json!({"digest": listed["digest"]})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, acquired) = acquire().await;
    assert_eq!(status, StatusCode::OK, "{acquired}");
    assert_eq!(acquired["acquired"], true, "{acquired}");
    assert_eq!(acquired["fencing_token"], 1, "{acquired}");
    let keys = route.host().installed_package_keys("claim_backend");
    assert_eq!(keys.len(), 1, "on the lifetime supervisor: {keys:?}");
    let Some(PluginStatus::Running { pid, .. }) = route.host().status(&keys[0]) else {
        panic!("the package runs on the lifetime supervisor");
    };
    let (status, held) = acquire().await;
    assert_ne!(held["acquired"], true, "{status} {held}");
    assert!(matches!(
        route.host().status(&keys[0]),
        Some(PluginStatus::Running { pid: again, .. }) if again == pid
    ));
    assert!(
        !matches!(
            route.host().status(PACKAGE),
            Some(PluginStatus::Running { .. })
        ),
        "the packaged bridge is not involved"
    );
    let (status, _) = call(
        &router,
        "POST",
        &format!("/plugins/{ID}/reset-circuit"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    state.stop_code_plugins();
}
