//! HS2-0M383C: `POST /claim-conflicts` and `POST /checkouts/{reference}/claim-conflicts` return
//! the named workers' pending lost claims with the words they are told, once, and leave every
//! other worker's pending. The MCP shim's HTTP backend reads these routes after a call that
//! names a worker. Synthetic conflict records in a temporary git store only.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_model::Ulid;
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "synthetic-secret";

async fn send(router: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn conflict(slug: &str, worker: &str) -> Value {
    json!({
        "ticket": Ulid::new().to_string(),
        "slug": slug,
        "worker": worker,
        "holder": "synthetic-holder",
        "detected_at": "2026-12-18T16:26:58Z",
    })
}

fn told(answer: &Value) -> Vec<(String, String)> {
    answer["claim_conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| {
            (
                notice["worker"].as_str().unwrap().to_owned(),
                notice["message"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn hs2_0m383c_claim_conflict_routes_tell_each_named_worker_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let checkout = dir.path().join("checkout");
    std::fs::create_dir_all(&checkout).unwrap();
    let fs_store = FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    let router = app(AppState::new(fs_store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(dir.path().join("checkouts.json")));
    let (status, value) = send(
        &router,
        "/checkouts",
        json!({ "root": checkout, "alias": "lost", "stores": [store] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let records = store.join(".git/hotsheet-claim-conflicts.json");
    let seed = |conflicts: Value| std::fs::write(&records, conflicts.to_string()).unwrap();
    seed(json!([
        conflict("HS-AAAAAA", "w1"),
        conflict("HS-BBBBBB", "w2")
    ]));

    // No worker, a blank one, or another worker: nothing told, nothing consumed.
    for workers in [
        json!({}),
        json!({"workers": [" "]}),
        json!({"workers": ["wz"]}),
    ] {
        let (status, answer) = send(&router, "/checkouts/lost/claim-conflicts", workers).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(told(&answer).is_empty(), "{answer}");
    }
    let (status, answer) = send(
        &router,
        "/checkouts/lost/claim-conflicts",
        json!({"workers": ["w1"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let w1 = told(&answer);
    assert_eq!(w1.len(), 1, "{answer}");
    assert!(
        w1[0].1.contains("your claim on HS-AAAAAA was lost")
            && w1[0].1.contains("synthetic-holder"),
        "{}",
        w1[0].1
    );
    // Told once.
    let (_, again) = send(
        &router,
        "/checkouts/lost/claim-conflicts",
        json!({"workers": ["w1"]}),
    )
    .await;
    assert!(told(&again).is_empty(), "{again}");
    // The default-store route reads the same records; w2's is still pending.
    let (status, answer) = send(
        &router,
        "/claim-conflicts",
        json!({"workers": ["w2", "w1"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        told(&answer)
            .into_iter()
            .map(|(w, _)| w)
            .collect::<Vec<_>>(),
        ["w2"]
    );
    // Empty, then refill.
    seed(json!([conflict("HS-CCCCCC", "w1")]));
    let (_, refilled) = send(&router, "/claim-conflicts", json!({"workers": ["w1"]})).await;
    assert_eq!(told(&refilled).len(), 1, "{refilled}");

    let (status, _) = send(
        &router,
        "/checkouts/no-such-checkout/claim-conflicts",
        json!({"workers": ["w1"]}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn hs2_nmzx5d_lost_ai_progress_returns_a_typed_http_conflict() {
    use hotsheet_model::{ClaimEventReason, Timestamp};
    use hotsheet_ticketing::ops::{self, NewTicket};

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::from_datetime(time::OffsetDateTime::now_utc());
    let id = Ulid::new();
    ops::create(
        &store,
        id,
        "HS",
        now.clone(),
        NewTicket {
            title: "Synthetic claim loss".into(),
            ..Default::default()
        },
    )
    .unwrap();
    ops::claim(&store, &id, &now, now.plus_minutes(30), "worker-a", None).unwrap();
    let mut released = ops::release(&store, &id, now.clone(), "worker-a", false).unwrap();
    let event = released.claim_history.last_mut().unwrap();
    event.reason = Some(ClaimEventReason::LostAfterSync);
    event.holder = Some("worker-b".into());
    store.write_ticket_committing(&released).unwrap();
    let current = ops::claim(&store, &id, &now, now.plus_minutes(30), "worker-b", None).unwrap();
    let router = app(AppState::new(store.clone(), SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(dir.path().join("checkouts.json")));
    let request = Request::builder()
        .method("PATCH")
        .uri(format!("/tickets/{id}"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .body(Body::from(
            json!({
                "started_phase": "working", "actor": {"role": "ai", "id": "worker-a"}
            })
            .to_string(),
        ))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["code"], "claim_lost_after_sync");
    assert_eq!(store.read_ticket(&id).unwrap(), current);
}
