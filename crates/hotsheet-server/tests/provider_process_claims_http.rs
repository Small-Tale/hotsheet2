//! HS2-JZ7RG9: the real authenticated provider process-claim routes over a project-bound
//! `local` claim backend. Two workers on this machine contend; a claim one of them loses is
//! returned once through `/claim-conflicts`. No provider is contacted; synthetic names only.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind, Scope};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "support/change_feed.rs"]
mod change_feed;

const CONNECTION: &str = "github-demo-claims";

fn request(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("x-hotsheet-secret", "synthetic-secret")
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap()
}

async fn call(
    server: &axum::Router,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = server
        .clone()
        .oneshot(request(method, path, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn hs2_jz7rg9_provider_process_claims_route_through_the_bound_backend() {
    let dir = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_checkout_registry(dir.path().join("checkouts.json"));
    let server = app(state);
    let (status, registration) = call(
        &server,
        "POST",
        "/checkouts",
        Some(json!({ "root": project.path(), "alias": "synthetic-claims" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{registration}");
    let checkout = registration["id"].as_str().unwrap().to_owned();
    let base = format!("/checkouts/{checkout}/providers/{CONNECTION}/tickets/42/process-claim");
    let body = |worker: &str, label: &str| Some(json!({ "worker": worker, "label": label }));

    // Unbound: explicitly unsupported, naming the bind command.
    let (status, refused) = call(
        &server,
        "POST",
        &format!("{base}/claim"),
        body("worker-a", "Session A"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{refused}");
    assert_eq!(refused["code"], "unsupported");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("resource source bind"),
        "{refused}"
    );

    // Bind the connection in the checkout's project registry only: the route must read it.
    Scope::Project {
        root: project.path().to_path_buf(),
    }
    .update(|registry| {
        registry.upsert_configuration(BackendConfiguration::new(
            "project-local",
            BackendKind::Local,
        )?)?;
        registry.bind_source(CONNECTION, "project-local");
        Ok(())
    })
    .unwrap();

    // HS2-WFNQKA: follow the change events the real-time channels mirror.
    let get = |uri: String| {
        let server = &server;
        async move { call(server, "GET", &uri, None).await.1 }
    };
    let cursor = change_feed::mark(get).await;
    let (status, claimed) = call(
        &server,
        "POST",
        &format!("{base}/claim"),
        Some(json!({ "worker": "worker-a", "label": "Session A", "lease_minutes": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["configuration"], "project-local");
    assert_eq!(claimed["holder"]["holder"], "Session A");
    assert_eq!(claimed["holder"]["mine"], true);
    assert_eq!(claimed["automatic_handoff_safe"], true);
    assert!(!claimed.to_string().contains("worker-a"), "{claimed}");

    // The write is announced by checkout, connection and native id only.
    let (events, _) = change_feed::since(get, &cursor).await;
    let event = events
        .iter()
        .find(|event| event["kind"] == "process_claim_changed")
        .unwrap_or_else(|| panic!("{events:?}"));
    assert_eq!(event["store"], checkout.as_str());
    assert_eq!(event["id"], CONNECTION);
    assert_eq!(event["slug"], "42");
    assert!(!event.to_string().contains("worker-a"));

    // A second worker is refused and sees the holder's label.
    let (status, held) = call(
        &server,
        "POST",
        &format!("{base}/claim"),
        body("worker-b", "Session B"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{held}");
    assert_eq!(held["code"], "held_by");
    assert!(
        held["error"].as_str().unwrap().contains("Session A"),
        "{held}"
    );
    let (status, seen) = call(&server, "GET", &format!("{base}?worker=worker-b"), None).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(seen["holder"]["holder"], "Session A");
    assert_eq!(seen["holder"]["mine"], false);
    let (status, not_held) = call(
        &server,
        "POST",
        &format!("{base}/renew"),
        body("worker-b", ""),
    )
    .await;
    assert_eq!(
        (status, not_held["code"].clone()),
        (StatusCode::CONFLICT, json!("not_held"))
    );

    let (status, renewed) = call(
        &server,
        "POST",
        &format!("{base}/renew"),
        body("worker-a", ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    assert_eq!(renewed["holder"]["mine"], true);
    let (status, unknown) = call(
        &server,
        "POST",
        &format!("{base}/acquire"),
        body("worker-a", ""),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");

    let (status, released) = call(
        &server,
        "POST",
        &format!("{base}/release"),
        body("worker-a", ""),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{released}");
    assert_eq!(released["released"], true);
    let (_, free) = call(&server, "GET", &base, None).await;
    assert!(free["holder"].is_null(), "{free}");
    let (status, taken) = call(
        &server,
        "POST",
        &format!("{base}/claim"),
        body("worker-b", "Session B"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{taken}");
    assert_eq!(taken["holder"]["mine"], true);

    // Nothing was lost by anyone, so no worker has a notice.
    let (status, conflicts) = call(
        &server,
        "POST",
        &format!("/checkouts/{checkout}/claim-conflicts"),
        Some(json!({ "workers": ["worker-a", "worker-b"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{conflicts}");
    assert!(
        conflicts.get("process_claim_conflicts").is_none(),
        "{conflicts}"
    );
}

/// A loss recorded on this machine (the backend's clock moved past the loser's lease and
/// another worker took the ticket) reaches the losing MCP worker once through the
/// `/claim-conflicts` answer, and never another worker.
#[tokio::test]
async fn hs2_jz7rg9_a_lost_provider_claim_is_returned_once_to_its_worker() {
    use std::sync::Arc;
    use std::time::Duration;

    use hotsheet_resource_claims::ticket_claims::{BoundSource, HolderKeying, TicketClaims};
    use hotsheet_resource_claims::{
        ClaimKey, LocalBackend, ManualClock, OfflinePolicy, StaticKeyProvider,
    };

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("machine-home");
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let server = app(AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(home.clone()));
    let clock = Arc::new(ManualClock::new(1_000_000_000_000));
    let source = BoundSource {
        configuration: "shared".into(),
        binding_scope: "machine",
        offline: OfflinePolicy::FailClosed,
        keying: HolderKeying::Required,
        backend: Arc::new(LocalBackend::new(
            dir.path().join("backend"),
            clock.clone(),
            Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([4; 32]))),
        )),
    };
    // The same machine home as the server: its claim records are the ones it reads.
    let claims =
        TicketClaims::with_resolver(&home, Arc::new(move |_: &str| Ok(Some(source.clone()))));
    let lease = Duration::from_secs(60);
    claims
        .claim(CONNECTION, "42", "worker-a", Some("Session A"), lease)
        .unwrap();
    clock.advance_ms(61_000);
    claims
        .claim(CONNECTION, "42", "worker-b", Some("Session B"), lease)
        .unwrap();
    assert_eq!(claims.reconcile(CONNECTION, "42").unwrap().len(), 1);

    let take = |workers: Value| {
        call(
            &server,
            "POST",
            "/claim-conflicts",
            Some(json!({ "workers": workers })),
        )
    };
    let (status, other) = take(json!(["worker-b"])).await;
    assert_eq!(status, StatusCode::OK, "{other}");
    assert!(other.get("process_claim_conflicts").is_none(), "{other}");
    let (_, told) = take(json!(["worker-a"])).await;
    let notices = told["process_claim_conflicts"]
        .as_array()
        .unwrap_or_else(|| panic!("{told}"));
    assert_eq!(notices.len(), 1, "{told}");
    assert_eq!(notices[0]["connection_id"], CONNECTION);
    assert_eq!(notices[0]["native_id"], "42");
    assert_eq!(notices[0]["holder"], "Session B");
    assert_eq!(notices[0]["conflict"], false);
    assert!(
        notices[0]["message"].as_str().unwrap().contains("was lost"),
        "{told}"
    );
    // Told once.
    let (_, again) = take(json!(["worker-a"])).await;
    assert!(again.get("process_claim_conflicts").is_none(), "{again}");
}
