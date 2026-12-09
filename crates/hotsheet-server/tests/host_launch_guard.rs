//! HS2-69PZNK: a test-run server refuses every host launcher at the route layer, with the
//! dev bridge's `native_ui_refused_under_test` code, while routes that only report a host
//! path keep working. The switch is process-wide, so this file is its own test binary and
//! sets it once; no other test shares the process.
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_server::{AppState, app, host_launch_guard};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::path::Path;
use tower::ServiceExt;

const SECRET: &str = "synthetic-local-secret";

fn request(path: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header(header::ORIGIN, "http://localhost:4175")
        .header("x-hotsheet-secret", SECRET)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn send(router: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = hotsheet_ticketing::git::command_in(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[tokio::test]
async fn hs2_69pznk_test_run_server_refuses_host_launchers_and_keeps_path_routes() {
    let dir = tempfile::tempdir().unwrap();
    let store_path = dir.path().join("store");
    let store = FsStore::init_git(&store_path, &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_checkout_registry(dir.path().join("home/checkouts.json"));
    let router = app(state);

    // A checkout with history, a working-tree change and a diff tool that leaves a marker,
    // so a launch that slipped through would be observable.
    let checkout = dir.path().join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    let marker = dir.path().join("difftool-ran");
    git(&checkout, &["init", "-b", "main"]);
    git(&checkout, &["config", "user.name", "Synthetic Test"]);
    git(&checkout, &["config", "user.email", "test@invalid.example"]);
    git(&checkout, &["config", "diff.tool", "hs2-test"]);
    git(
        &checkout,
        &[
            "config",
            "difftool.hs2-test.cmd",
            &format!("touch '{}'", marker.display()),
        ],
    );
    std::fs::write(checkout.join("file.txt"), "one\n").unwrap();
    git(&checkout, &["add", "file.txt"]);
    git(&checkout, &["commit", "-m", "One"]);
    let first = git(&checkout, &["rev-parse", "HEAD"]);
    std::fs::write(checkout.join("file.txt"), "two\n").unwrap();
    git(&checkout, &["commit", "-am", "Two"]);
    let second = git(&checkout, &["rev-parse", "HEAD"]);
    std::fs::write(checkout.join("file.txt"), "three\n").unwrap();

    let (registered, body) = send(
        &router,
        request(
            "/checkouts",
            json!({ "root": checkout, "alias": "demo", "stores": [store_path] }),
        ),
    )
    .await;
    assert_eq!(registered, StatusCode::CREATED, "{body}");
    let (_, created) = send(
        &router,
        request(
            "/checkouts/demo/tickets",
            json!({ "title": "Synthetic attachment holder" }),
        ),
    )
    .await;
    let slug = created["slug"].as_str().unwrap().to_owned();
    let (attached, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri(format!("/checkouts/demo/tickets/{slug}/attachments"))
            .header("x-hotsheet-secret", SECRET)
            .header("x-hotsheet-filename", "proof.txt")
            .body(Body::from("synthetic evidence"))
            .unwrap(),
    )
    .await;
    assert!(attached.is_success());

    // The process environment of a fixture server sets this at startup (`main.rs`).
    host_launch_guard::refuse_host_launchers();

    let attachment = format!("/checkouts/demo/tickets/{slug}/attachments/by-name/proof.txt/action");
    let launchers = [
        (attachment.clone(), json!({ "action": "open" })),
        (attachment.clone(), json!({ "action": "reveal" })),
        (
            "/checkouts/demo/repository/files/action".to_owned(),
            json!({ "path": "file.txt", "action": "open" }),
        ),
        (
            "/checkouts/demo/repository/files/action".to_owned(),
            json!({ "path": "file.txt", "action": "reveal" }),
        ),
        (
            "/checkouts/demo/repository/review".to_owned(),
            json!({ "mode": "compare", "from": first, "to": second }),
        ),
        (
            "/checkouts/demo/repository/review".to_owned(),
            json!({ "mode": "worktree_file", "paths": ["file.txt"], "area": "unstaged" }),
        ),
    ];
    for (path, body) in launchers {
        let (status, response) = send(&router, request(&path, body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {body}: {response}");
        assert_eq!(
            response["code"],
            host_launch_guard::HOST_LAUNCH_REFUSED_CODE,
            "{path} {body}: {response}"
        );
    }
    assert!(!marker.exists(), "a refused review must not start the tool");

    // Routes that only report a host path are unaffected.
    let (status, response) = send(&router, request(&attachment, json!({ "action": "path" }))).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert!(
        response["path"].as_str().unwrap().ends_with("proof.txt"),
        "{response}"
    );
}
