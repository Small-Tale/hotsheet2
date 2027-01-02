//! HS2-A14SKY: `GET /plugins` reports a third-party package's author signature and how it
//! compares with this machine's pin, and `POST /plugins/{id}/trust` applies the same
//! consent rules as `hotsheet-cli plugin trust`: a new signer is pinned, a different signer
//! needs `accept_new_signer`, an invalid signature and a revoked key are refused with their
//! own codes. Keys are made in the test's temporary home; synthetic data only.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_plugin_host::TrustStore;
use hotsheet_plugin_host::signature::{self, SIGNATURE_FILE};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "synthetic-plugin-signing-route";
const ID: &str = "signed-diag";

fn package(home: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = home.join("plugins").join(ID);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{ID}\"\ndisplay_name = \"Signed\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"diagnostics\"]\n\n[executable]\nprogram = \"bin/run\"\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("bin/run"), "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(dir.join("bin/run"), std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn key(root: &Path, name: &str) -> signature::SigningKey {
    let path = root.join(format!("{name}.key"));
    signature::generate_key(&path, None).unwrap();
    signature::load_key(&path).unwrap()
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let request = request
        .body(body.map_or(Body::empty(), |v| Body::from(v.to_string())))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn listed(router: &axum::Router) -> Value {
    let (status, listing) = call(router, "GET", "/plugins", None).await;
    assert_eq!(status, StatusCode::OK);
    listing["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == ID)
        .cloned()
        .unwrap_or_else(|| panic!("{ID} is listed: {listing}"))
}

async fn trust(router: &axum::Router, digest: Value, accept: Option<bool>) -> (StatusCode, Value) {
    let mut body = json!({ "digest": digest });
    if let Some(accept) = accept {
        body["accept_new_signer"] = accept.into();
    }
    call(router, "POST", &format!("/plugins/{ID}/trust"), Some(body)).await
}

#[tokio::test]
async fn hs2_a14sky_rest_consent_shows_pins_and_refuses_signers_like_the_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(tmp.path()).unwrap();
    let home = root.join("home");
    let dir = package(&home);
    let first = key(&root, "first");
    let other = key(&root, "other");
    signature::sign(&dir, &first, time::OffsetDateTime::now_utc()).unwrap();

    let store = FsStore::init_git(root.join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(root.join("no-codex-home"))
        .with_machine_home(&home);
    let router = app(state.clone());
    let trust = |digest: Value, accept: Option<bool>| trust(&router, digest, accept);

    // A new signer: shown, then pinned by consent.
    let plugin = listed(&router).await;
    assert_eq!(plugin["trust"], "unapproved", "{plugin}");
    assert_eq!(plugin["signature"]["state"], "new_signer", "{plugin}");
    assert_eq!(
        plugin["signature"]["fingerprint"],
        first.fingerprint().as_str()
    );
    let disclosure = plugin["disclosure"].as_str().unwrap();
    assert!(
        disclosure.contains(&format!("third-party, signed by {}", first.fingerprint())),
        "{disclosure}"
    );
    let (status, body) = trust(plugin["digest"].clone(), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let plugin = listed(&router).await;
    assert_eq!(plugin["trust"], "trusted", "{plugin}");
    assert_eq!(plugin["signature"]["state"], "pinned", "{plugin}");

    // Another key: refused until explicit re-consent.
    std::fs::write(dir.join("README"), "v2").unwrap();
    signature::sign(&dir, &other, time::OffsetDateTime::now_utc()).unwrap();
    let plugin = listed(&router).await;
    assert_eq!(plugin["trust"], "changed", "{plugin}");
    assert_eq!(plugin["signature"]["state"], "signer_changed", "{plugin}");
    assert_eq!(plugin["signature"]["pinned"], first.fingerprint().as_str());
    let (status, body) = trust(plugin["digest"].clone(), Some(false)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "plugin_signer_changed", "{body}");
    let (status, body) = trust(plugin["digest"].clone(), Some(true)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let plugin = listed(&router).await;
    assert_eq!(plugin["signature"]["state"], "pinned", "{plugin}");
    assert_eq!(plugin["signature"]["pinned"], other.fingerprint().as_str());

    // A revoked key: the approved bytes stop being trusted and verification is refused.
    TrustStore::new(&home)
        .revoke_key(&other.fingerprint())
        .unwrap();
    let plugin = listed(&router).await;
    assert_eq!(plugin["trust"], "signer_refused", "{plugin}");
    assert_eq!(plugin["signature"]["state"], "revoked", "{plugin}");
    let (status, body) = call(&router, "POST", &format!("/plugins/{ID}/verify"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "plugin_signer_refused", "{body}");
    let (status, body) = trust(plugin["digest"].clone(), Some(true)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "plugin_signer_refused", "{body}");

    // A malformed signature file is refused as invalid.
    std::fs::write(dir.join(SIGNATURE_FILE), "{").unwrap();
    let plugin = listed(&router).await;
    assert_eq!(plugin["signature"]["state"], "invalid", "{plugin}");
    let (status, body) = trust(plugin["digest"].clone(), Some(true)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "plugin_signature_invalid", "{body}");

    // Unsigned again: labelled, and accepted only as a re-consent.
    std::fs::remove_file(dir.join(SIGNATURE_FILE)).unwrap();
    let plugin = listed(&router).await;
    assert!(
        plugin["disclosure"]
            .as_str()
            .unwrap()
            .contains("third-party (unsigned)"),
        "{plugin}"
    );
    let (status, body) = trust(plugin["digest"].clone(), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = trust(plugin["digest"].clone(), Some(true)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(listed(&router).await["signature"]["state"], "unsigned");
    state.stop_code_plugins();
}
