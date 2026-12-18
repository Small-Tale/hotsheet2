//! HS2-F27PB6: the Workers read shows a worker's checkout only after validating it against the
//! project's repository, and the scoped Git status reads only a validated checkout. The request
//! names a worker id, never a path. Synthetic repositories and ids only.

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_coordination::checkout_location::discover_root;
use hotsheet_coordination::{Coordinator, ReturnRoute, Role};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn request(method: &str, uri: &str, body: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", "synthetic-secret");
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(body.map_or(Body::empty(), |value| Body::from(value.to_owned())))
        .unwrap()
}

async fn text(response: axum::response::Response) -> String {
    String::from_utf8(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap()
}

fn git(cwd: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::launch("git")
        .arg("-C")
        .arg(cwd)
        .args([
            "-c",
            "user.name=Synthetic",
            "-c",
            "user.email=synthetic@example.invalid",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn repository(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(
        path,
        &["commit", "-q", "--allow-empty", "-m", "Synthetic base"],
    );
}

fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_f27pb6_workers_show_only_validated_checkouts_and_scope_git_status_to_them() {
    let temp = tempfile::tempdir().unwrap();
    let root: PathBuf = hotsheet_sync::paths::canonicalize(temp.path()).unwrap();
    let project = root.join("project");
    let tickets = root.join("tickets");
    repository(&project);
    let worktree = root.join("project-feature");
    git(
        &project,
        &["worktree", "add", "-q", "-b", "feature", &path(&worktree)],
    );
    git(
        &worktree,
        &["commit", "-q", "--allow-empty", "-m", "Synthetic feature"],
    );
    std::fs::write(worktree.join("synthetic-new.txt"), "synthetic\n").unwrap();
    let foreign = root.join("foreign");
    repository(&foreign);
    let store = FsStore::init_git(&tickets, &StoreMetadata::new("SYN")).unwrap();
    let server = app(AppState::new(store, "synthetic-secret".to_owned())
        .unwrap()
        .with_default_codex_home(root.join("no-codex-home"))
        .with_checkout_registry(root.join("checkouts.json")));
    let opened = server
        .clone()
        .oneshot(request(
            "POST",
            "/projects/open",
            Some(&serde_json::json!({"root": project, "stores": [tickets]}).to_string()),
        ))
        .await
        .unwrap();
    assert_eq!(opened.status(), StatusCode::CREATED);
    let opened: serde_json::Value = serde_json::from_str(&text(opened).await).unwrap();
    let id = opened["checkout"]["id"].as_str().unwrap().to_owned();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let register = |worker: &str, cwd: Option<&Path>| {
        Coordinator::open_with_registry_home(&project, &tickets, root.clone())
            .unwrap()
            .with_session_checkout(cwd.and_then(discover_root).as_deref())
            .register(
                Role::Worker,
                worker,
                &format!("{worker}-g"),
                now,
                3600,
                ReturnRoute::HumanRelay,
            )
            .unwrap();
    };
    register("synthetic-linked", Some(&worktree.join(".")));
    register("synthetic-foreign", Some(&foreign));
    register("synthetic-silent", None);

    let body = text(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/checkouts/{id}/workers?wait_ms=0"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(
        !body.contains(&path(&foreign)),
        "a foreign path never leaves"
    );
    assert!(!body.contains(&path(&root)), "no absolute path is shown");
    let view: serde_json::Value = serde_json::from_str(&body).unwrap();
    let row = |worker: &str| {
        view["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == worker)
            .unwrap()
            .clone()
    };
    assert_eq!(
        row("synthetic-linked")["location"],
        serde_json::json!({"state": "checkout", "folder": "project-feature",
            "path": "../project-feature", "linked": true, "branch": "feature", "detached_at": null})
    );
    assert_eq!(
        row("synthetic-foreign")["location"],
        serde_json::json!({"state": "unknown"})
    );
    assert!(row("synthetic-silent").get("location").is_none());

    let status = |worker: &str| {
        let server = server.clone();
        let route = format!("/checkouts/{id}/workers/{worker}/git-status");
        async move {
            let response = server.oneshot(request("GET", &route, None)).await.unwrap();
            (response.status(), text(response).await)
        }
    };
    let (code, body) = status("synthetic-linked").await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let linked: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(linked["location"]["state"], "checkout");
    assert_eq!(linked["status"]["branch"], "feature");
    assert_eq!(linked["status"]["untracked"], 1);
    assert_eq!(linked["status"]["files"][0]["path"], "synthetic-new.txt");
    assert_eq!(linked["default_branch"], "main");
    assert_eq!(linked["default_ahead"], 1);
    assert_eq!(linked["default_behind"], 0);
    assert!(!body.contains(&path(&root)), "no absolute path is shown");

    let (code, body) = status("synthetic-foreign").await;
    assert_eq!(code, StatusCode::OK);
    let refused: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(refused["location"]["state"], "unknown");
    assert!(
        refused["status"].is_null(),
        "a foreign repository is never read"
    );
    assert!(!body.contains(&path(&foreign)));

    let (code, body) = status("synthetic-silent").await;
    assert_eq!(code, StatusCode::OK);
    let silent: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(silent["location"].is_null() && silent["status"].is_null());

    assert_eq!(status("synthetic-nobody").await.0, StatusCode::NOT_FOUND);

    // The worktree is deleted: the read reports it missing and reads nothing.
    std::fs::remove_dir_all(&worktree).unwrap();
    let (code, body) = status("synthetic-linked").await;
    assert_eq!(code, StatusCode::OK);
    let missing: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        missing["location"],
        serde_json::json!({"state": "missing", "folder": "project-feature"})
    );
    assert!(missing["status"].is_null());
}
