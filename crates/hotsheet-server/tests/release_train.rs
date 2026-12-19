//! HS2-15VJSS: the REST release-train departure over a real checkout and its Workers view.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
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

async fn json(response: axum::response::Response) -> serde_json::Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

/// A command-only release train: 409 before the strategy declares one, then a departure that
/// the Workers view reports as open, a repeat that returns the same departure, a strategy
/// change event for each departure, and 400 for an unusable reason.
#[tokio::test]
async fn hs2_15vjss_rest_departure_opens_the_train_once() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let tickets = root.path().join("tickets");
    std::fs::create_dir_all(project.join(".github/workflows")).unwrap();
    std::fs::write(
        project.join(".github/workflows/ci.yml"),
        "name: CI\non: push\n",
    )
    .unwrap();
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q"])
            .arg(&project)
            .status()
            .unwrap()
            .success()
    );
    // A custom strategy names the connected CI, which needs an origin remote.
    let remote = root.path().join("remote.git");
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q", "--bare"])
            .arg(&remote)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        hotsheet_ticketing::git::launch("git")
            .current_dir(&project)
            .args(["remote", "add", "origin"])
            .arg(&remote)
            .status()
            .unwrap()
            .success()
    );
    let store = FsStore::init_git(&tickets, &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, "synthetic-secret".to_owned())
        .unwrap()
        .with_default_codex_home(root.path().join("no-codex-home"))
        .with_checkout_registry(root.path().join("checkouts.json"));
    let mut events = state.subscribe();
    let server = app(state);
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
    let id = json(opened).await["checkout"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let depart = format!("/checkouts/{id}/release-train/depart");
    let workers = format!("/checkouts/{id}/workers?wait_ms=0");

    let refused = server
        .clone()
        .oneshot(request("POST", &depart, Some("{}")))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert!(
        json(refused).await["error"]
            .as_str()
            .unwrap_or_default()
            .contains("no release train")
    );

    let settings = hotsheet_ticketing::Settings::for_project(&project);
    let mut integration = hotsheet_coordination::StrategyPolicy::read(&settings).unwrap();
    integration
        .allow_with_options(
            hotsheet_coordination::IntegrationStrategy::CiStaged,
            "synthetic release train",
            None,
            Some("integration".into()),
        )
        .unwrap();
    integration.write(&settings).unwrap();
    let policy = serde_json::json!({
        "version": 3,
        "default": "steady-main",
        "green_main_goal_minutes": 360,
        "default_custom": "nightly",
        "custom": {"nightly": {
            "integration": "ci-staged",
            "local_gate": "targeted",
            "minimum_tier": "T1",
            "test_plan_timing": "before-work",
            "ci_gate": "CI",
            "staging_branch": "integration",
            "red_ci_recovery": "fallback-to-serial",
            "release_train": {}
        }}
    });
    let saved = server
        .clone()
        .oneshot(request(
            "PUT",
            &format!("/checkouts/{id}/development-strategy"),
            Some(&policy.to_string()),
        ))
        .await
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK, "{:?}", json(saved).await);
    let before = json(
        server
            .clone()
            .oneshot(request("GET", &workers, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(before["train"]["scheduled"], false);
    assert!(before["train"].get("open_departure").is_none());

    let invalid = server
        .clone()
        .oneshot(request(
            "POST",
            &depart,
            Some(&serde_json::json!({"reason": "two\nlines"}).to_string()),
        ))
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

    while events.try_recv().is_ok() {}
    let first = server
        .clone()
        .oneshot(request(
            "POST",
            &depart,
            Some(&serde_json::json!({"reason": "ship it"}).to_string()),
        ))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first = json(first).await;
    assert_eq!(first["source"], "command");
    assert!(first["id"].as_str().unwrap().starts_with("command-"));
    let mut strategy_events = 0;
    while let Ok(event) = events.try_recv() {
        if event.kind == "development_strategy_changed" && event.id == id {
            strategy_events += 1;
        }
    }
    assert_eq!(strategy_events, 1);

    let after = json(
        server
            .clone()
            .oneshot(request("GET", &workers, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(after["train"]["open_departure"]["id"], first["id"]);
    assert_eq!(after["train"]["open_departure"]["source"], "command");
    assert_eq!(after["train"]["blocked"], "no_staged_work");
    assert_ne!(before["cursor"], after["cursor"]);

    let repeat = server
        .clone()
        .oneshot(request("POST", &depart, Some("{}")))
        .await
        .unwrap();
    assert_eq!(repeat.status(), StatusCode::OK);
    assert_eq!(json(repeat).await, first);
}
