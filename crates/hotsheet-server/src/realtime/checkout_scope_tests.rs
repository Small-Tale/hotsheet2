//! HS2-BR4TFX: the checkout-scoped `tickets` channel holds the checkout's presence lease through
//! the real router. Synthetic data only.

use crate::presence::POLL_RECONNECT_GAP;
use crate::{AppState, app};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures_util::{SinkExt, StreamExt};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use hyper::server::conn::http1;
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::DuplexStream;
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};
use tower::ServiceExt;

const SECRET: &str = "synthetic-scope-secret";
const BOUND: Duration = Duration::from_secs(10);

type Socket = WebSocketStream<DuplexStream>;

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    router: Router,
    checkout: String,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("store");
    let store = FsStore::init_git(&root, &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"));
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = state
        .checkout_registry
        .register(&project, None, None, vec![root])
        .unwrap()
        .id;
    let router = app(state.clone());
    Fixture {
        _dir: dir,
        state,
        router,
        checkout,
    }
}

async fn upgrade(router: &Router, path: &str) -> Socket {
    let (peer, server) = tokio::io::duplex(64 * 1024);
    let router = router.clone();
    tokio::spawn(async move {
        let _ = http1::Builder::new()
            .serve_connection(TokioIo::new(server), TowerToHyperService::new(router))
            .with_upgrades()
            .await;
    });
    let (socket, response) =
        tokio::time::timeout(BOUND, client_async(format!("ws://localhost{path}"), peer))
            .await
            .expect("the upgrade finishes")
            .unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    socket
}

fn scoped_path(checkout: &str, client: &str) -> String {
    format!("/rt/tickets/ws?secret={SECRET}&scope=checkout&checkout={checkout}&client={client}")
}

async fn welcome(socket: &mut Socket) -> Value {
    socket
        .send(Message::Text(
            json!({"type": "hello", "protocol": 1, "topics": ["store:*"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    loop {
        let frame = tokio::time::timeout(BOUND, socket.next())
            .await
            .expect("a frame")
            .expect("socket open")
            .unwrap();
        if let Message::Text(text) = frame {
            let message: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(message["type"], "welcome", "{message}");
            return message;
        }
    }
}

/// Wait until the lease's transports reach `expected`, without a fixed delay.
async fn transports(state: &AppState, checkout: &str, client: &str, expected: Option<(u32, u32)>) {
    tokio::time::timeout(BOUND, async {
        while state.presence.transports(checkout, client) != expected {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "lease {checkout}/{client} reached {:?}, expected {expected:?}",
            state.presence.transports(checkout, client)
        )
    });
}

async fn get(router: &Router, uri: &str, method: &str) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("x-hotsheet-secret", SECRET)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_br4tfx_a_scoped_hello_holds_the_presence_lease_until_close() {
    let fixture = fixture();
    let (state, router, checkout) = (&fixture.state, &fixture.router, fixture.checkout.as_str());

    // An upgrade without its hello holds no lease.
    let mut pending = upgrade(router, &scoped_path(checkout, "tab-pending")).await;
    let mut scoped = upgrade(router, &scoped_path(checkout, "tab")).await;
    assert_eq!(welcome(&mut scoped).await["checkout_scope"], checkout);
    transports(state, checkout, "tab", Some((1, 0))).await;
    assert_eq!(state.presence.transports(checkout, "tab-pending"), None);

    // A second scoped socket of the same tab (another window's relay) adds to the same lease
    // (HS2-WFNQKA: it replaces the removed legacy change socket here).
    let mut second = upgrade(router, &scoped_path(checkout, "tab")).await;
    welcome(&mut second).await;
    transports(state, checkout, "tab", Some((2, 0))).await;

    // Closing the scoped socket releases only its own transport.
    scoped.close(None).await.unwrap();
    transports(state, checkout, "tab", Some((1, 0))).await;

    // An explicit close ends the lease at once; a reopened scoped socket starts a fresh one,
    // and the second socket's late teardown cannot reduce it (HS2-ZRC3VS).
    let (status, _) = get(
        router,
        &format!("/checkouts/{checkout}/close?client=tab"),
        "POST",
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!state.presence.live().checkouts.contains(checkout));
    let mut reopened = upgrade(router, &scoped_path(checkout, "tab")).await;
    welcome(&mut reopened).await;
    transports(state, checkout, "tab", Some((1, 0))).await;
    // The server ends the second socket's loop, and drops its lease, once it answers the close.
    second.close(None).await.unwrap();
    tokio::time::timeout(BOUND, async { while second.next().await.is_some() {} })
        .await
        .expect("the second socket tears down");
    tokio::task::yield_now().await;
    assert_eq!(state.presence.transports(checkout, "tab"), Some((1, 0)));
    assert!(
        state
            .presence
            .live_after(POLL_RECONNECT_GAP)
            .checkouts
            .contains(checkout),
        "the reopened scoped socket keeps the checkout open"
    );
    reopened.close(None).await.unwrap();
    transports(state, checkout, "tab", Some((0, 0))).await;
    assert!(
        state.presence.live().checkouts.contains(checkout),
        "an implicit close keeps the reconnect gap"
    );
    pending.close(None).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_br4tfx_a_scoped_poll_holds_the_lease_for_its_request() {
    let fixture = fixture();
    let (state, router, checkout) = (&fixture.state, &fixture.router, fixture.checkout.as_str());
    let base = format!(
        "/rt/tickets/poll?protocol=1&scope=checkout&checkout={checkout}&client=tab-poll&topic=store:*"
    );
    let (status, handshake) = get(router, &base, "GET").await;
    assert_eq!(status, StatusCode::OK, "{handshake}");
    assert_eq!(handshake["checkout_scope"], checkout);
    assert_eq!(
        state.presence.transports(checkout, "tab-poll"),
        Some((0, 0))
    );
    assert!(state.presence.live().checkouts.contains(checkout));

    // While a poll waits, it holds the lease's poll transport.
    let waiting = {
        let router = router.clone();
        let uri = format!(
            "{base}&epoch={}&after={}&wait_ms=30000",
            handshake["epoch"].as_str().unwrap(),
            handshake["seq"]
        );
        tokio::spawn(async move { get(&router, &uri, "GET").await })
    };
    transports(state, checkout, "tab-poll", Some((0, 1))).await;
    // An explicit close ends it; the poll's late end cannot touch a later lease.
    let (status, _) = get(
        router,
        &format!("/checkouts/{checkout}/close?client=tab-poll"),
        "POST",
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(state.presence.transports(checkout, "tab-poll"), None);
    state.emit(crate::events::ChangeEvent {
        cursor: None,
        store: String::new(),
        kind: "drive_updated".into(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    });
    let (status, reply) = tokio::time::timeout(BOUND, waiting).await.unwrap().unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        reply["events"][0]["data"]["kind"], "drive_updated",
        "{reply}"
    );
    assert_eq!(state.presence.transports(checkout, "tab-poll"), None);
    assert!(!state.presence.live().checkouts.contains(checkout));
}
