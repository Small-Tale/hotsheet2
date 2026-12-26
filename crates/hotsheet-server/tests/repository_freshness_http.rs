//! Code repository remote freshness over the real router (HS2-QFCZFM): a checkout tracking a
//! bare remote, a second clone that pushes (the two-machine sequence), the first status read
//! that checks the remote once in the background, the explicit check route, and
//! `repository_changed` only when the observed tip changes. Synthetic repositories only.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::Value;
use std::path::{Path, PathBuf};
use tower::ServiceExt;

#[path = "support/change_feed.rs"]
mod change_feed;

const SECRET: &str = "synthetic-secret";

async fn send(router: &axum::Router, method: &str, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn ok(router: &axum::Router, method: &str, uri: &str) -> Value {
    let (status, value) = send(router, method, uri).await;
    assert!(status.is_success(), "{method} {uri}: {status} {value}");
    value
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Hot Sheet Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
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

struct Project {
    _dir: tempfile::TempDir,
    router: axum::Router,
    id: String,
    checkout: PathBuf,
    other: PathBuf,
}

impl Project {
    async fn mark(&self) -> change_feed::Mark {
        change_feed::mark(|uri: String| async move { ok(&self.router, "GET", &uri).await }).await
    }

    /// The `repository_changed` events for this checkout since `mark`, waiting up to
    /// `wait_ms` on the tickets channel for the first one.
    async fn announcements(&self, mark: &change_feed::Mark, wait_ms: u64) -> usize {
        let (events, _) = change_feed::since_waiting(
            |uri: String| async move { ok(&self.router, "GET", &uri).await },
            mark,
            Some("tickets"),
            wait_ms,
        )
        .await;
        events
            .iter()
            .filter(|event| event["kind"] == "repository_changed" && event["id"] == self.id)
            .count()
    }

    async fn status(&self) -> Value {
        ok(
            &self.router,
            "GET",
            &format!("/checkouts/{}/repository/status", self.id),
        )
        .await["remote_freshness"]
            .clone()
    }

    async fn check(&self) -> Value {
        ok(
            &self.router,
            "POST",
            &format!("/checkouts/{}/repository/freshness", self.id),
        )
        .await
    }

    fn push_from_other(&self, message: &str) -> String {
        git(
            &self.other,
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
        git(&self.other, &["push", "--quiet", "origin", "main"]);
        git(&self.other, &["rev-parse", "HEAD"])
    }
}

/// A checkout outside any repository's tree, tracking `origin/main` on a bare remote that a
/// second clone also pushes to.
fn project() -> Project {
    let dir = tempfile::Builder::new()
        .prefix(&format!("hs2-qfczfm-{}-", std::process::id()))
        .tempdir()
        .unwrap();
    let remote = dir.path().join("remote.git");
    let checkout = dir.path().join("checkout");
    let other = dir.path().join("other");
    git(
        dir.path(),
        &[
            "init",
            "--quiet",
            "--template=",
            "--bare",
            remote.to_str().unwrap(),
        ],
    );
    git(
        dir.path(),
        &["init", "--quiet", "--template=", checkout.to_str().unwrap()],
    );
    git(
        &checkout,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    git(
        &checkout,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&checkout, &["push", "--quiet", "-u", "origin", "main"]);
    git(
        dir.path(),
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    let store = dir.path().join("SYN.hs2");
    FsStore::init_git(&store, &StoreMetadata::new("SYN")).unwrap();
    let registry = dir.path().join("checkouts.json");
    let registered = CheckoutRegistry::new(&registry)
        .register(&checkout, Some("project"), None, vec![store.clone()])
        .unwrap();
    let state = AppState::new(FsStore::open(&store).unwrap(), SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(&registry);
    Project {
        _dir: dir,
        router: app(state),
        id: registered.id,
        checkout,
        other,
    }
}

#[tokio::test]
async fn hs2_qfczfm_open_checks_once_then_explicit_checks_report_remote_changes() {
    let project = project();
    let start = project.mark().await;

    // The first status read (the project opening) answers from local refs at once and
    // checks the remote in the background; the result arrives as one announcement.
    assert_eq!(project.status().await["state"], "unchecked");
    assert_eq!(project.announcements(&start, 20_000).await, 1);
    let opened = project.status().await;
    assert_eq!(opened["state"], "current", "{opened}");
    assert_eq!(opened["remote"], "origin");
    assert_eq!(opened["remote_ref"], "refs/heads/main");
    assert!(opened["checked_at_ms"].as_i64().is_some(), "{opened}");

    // Later reads never contact the remote again on their own.
    let after_open = project.mark().await;
    let pushed = project.push_from_other("from another machine");
    assert_eq!(project.status().await["state"], "current");
    assert_eq!(project.announcements(&after_open, 0).await, 0);

    // An explicit check sees the push without fetching, and announces it once.
    let refs = git(&project.checkout, &["for-each-ref"]);
    let changed = project.check().await;
    assert_eq!(changed["state"], "changed", "{changed}");
    assert_eq!(changed["remote_tip"], pushed.as_str());
    assert_eq!(
        git(&project.checkout, &["for-each-ref"]),
        refs,
        "no ref moved"
    );
    assert_eq!(project.announcements(&after_open, 0).await, 1);
    assert_eq!(project.status().await["state"], "changed");

    // A repeated check of the unchanged tip is silent.
    let repeated = project.mark().await;
    assert_eq!(project.check().await["state"], "changed");
    assert_eq!(project.announcements(&repeated, 0).await, 0);

    // An explicit fetch moves the tracking ref; the status reads current without a check.
    git(&project.checkout, &["fetch", "--quiet", "origin"]);
    assert_eq!(project.status().await["state"], "current");
}

#[tokio::test]
async fn hs2_qfczfm_offline_checks_keep_the_last_result_and_recover() {
    let project = project();
    let first = project.check().await;
    assert_eq!(first["state"], "current", "{first}");
    let url = git(&project.checkout, &["remote", "get-url", "origin"]);
    git(
        &project.checkout,
        &["remote", "set-url", "origin", "/nonexistent/hs2-qfczfm.git"],
    );

    let offline_mark = project.mark().await;
    let offline = project.check().await;
    assert_eq!(offline["state"], "unknown", "{offline}");
    assert_eq!(offline["remote_tip"], first["remote_tip"]);
    assert_eq!(offline["last_success_ms"], first["last_success_ms"]);
    assert!(offline["error"].as_str().is_some_and(|e| !e.is_empty()));
    assert_eq!(project.announcements(&offline_mark, 0).await, 1);

    // Still offline: the same result, no announcement.
    let still = project.mark().await;
    assert_eq!(project.check().await["state"], "unknown");
    assert_eq!(project.announcements(&still, 0).await, 0);

    git(&project.checkout, &["remote", "set-url", "origin", &url]);
    let recovered = project.check().await;
    assert_eq!(recovered["state"], "current", "{recovered}");
    assert_eq!(recovered["error"], Value::Null);
    assert_eq!(project.announcements(&still, 0).await, 1);
}

#[tokio::test]
async fn hs2_qfczfm_concurrent_checks_coalesce_and_no_upstream_contacts_nothing() {
    let project = project();
    let (a, b) = tokio::join!(project.check(), project.check());
    assert_eq!(a["state"], "current");
    assert_eq!(b["state"], "current");
    assert_eq!(a["remote_tip"], b["remote_tip"]);

    git(
        &project.checkout,
        &["switch", "--quiet", "-c", "local-only"],
    );
    let start = project.mark().await;
    let none = project.status().await;
    assert_eq!(none["state"], "unavailable", "{none}");
    assert_eq!(none["reason"], "no_upstream");
    let checked = project.check().await;
    assert_eq!(checked["state"], "unavailable");
    assert_eq!(
        checked["checked_at_ms"],
        Value::Null,
        "no remote was contacted"
    );
    assert_eq!(project.announcements(&start, 0).await, 0);

    let (status, _) = send(
        &project.router,
        "POST",
        "/checkouts/missing/repository/freshness",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
