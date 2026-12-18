//! HS2-RK9DY5: a checkout's worker views on the `tickets` channel over a real TCP listener
//! (docs/40 §40.14). The scope admits any authenticated caller naming one registered checkout;
//! each value is the `GET /checkouts/{checkout}/workers` read of one linked Git source.
//! Remote sessions and device certificates are covered in `remote_session_lifetime.rs` and
//! `mtls_streams.rs`. Synthetic data only.

use futures_util::{SinkExt, StreamExt};
use hotsheet_server::realtime::{ChannelName, Realtime};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as WsMessage;

const SECRET: &str = "synthetic-workers-secret";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    addr: std::net::SocketAddr,
    checkout: String,
    source: String,
    project: PathBuf,
    store: PathBuf,
    home: PathBuf,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store_root = dir.path().join("store");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("SYN")).unwrap();
    let source = hotsheet_ticketing::git_connection_id(&store);
    let home = dir.path().join("home");
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(home.clone())
        .with_realtime(Realtime::with_heartbeat(Duration::from_secs(60)));
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q"])
            .arg(&project)
            .status()
            .unwrap()
            .success()
    );
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![store_root.clone()])
        .unwrap()
        .id;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = app(state.clone());
    tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Fixture {
        _dir: dir,
        state,
        addr,
        checkout,
        source,
        project,
        store: store_root,
        home,
    }
}

/// Register a worker session; a negative `age` backdates it so its lease has already expired
/// and it becomes a past worker (HS2-V9BXWF).
fn register(fixture: &Fixture, id: &str, age: i64) {
    let coordinator = hotsheet_coordination::Coordinator::open_with_registry_home(
        Path::new(&fixture.project),
        &fixture.store,
        fixture.home.clone(),
    )
    .unwrap();
    coordinator
        .register(
            hotsheet_coordination::Role::Worker,
            id,
            "generation-one",
            time::OffsetDateTime::now_utc().unix_timestamp() - age,
            if age > 0 { 10 } else { 600 },
            hotsheet_coordination::ReturnRoute::HumanRelay,
        )
        .unwrap();
}

async fn connect(fixture: &Fixture, query: &str) -> Socket {
    let url = format!("ws://{}/rt/tickets/ws?secret={SECRET}{query}", fixture.addr);
    tokio_tungstenite::connect_async(url).await.unwrap().0
}

async fn send(socket: &mut Socket, message: Value) {
    socket
        .send(WsMessage::Text(message.to_string().into()))
        .await
        .unwrap();
}

async fn next(socket: &mut Socket) -> Option<Value> {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(20), socket.next())
            .await
            .expect("a frame within 20 s")?;
        match frame.ok()? {
            WsMessage::Text(text) => return Some(serde_json::from_str(&text).unwrap()),
            WsMessage::Close(_) => return None,
            _ => {}
        }
    }
}

async fn until(socket: &mut Socket, mut done: impl FnMut(&Value) -> bool) -> Vec<Value> {
    let mut messages = Vec::new();
    loop {
        let message = next(socket).await.expect("socket open");
        let finished = done(&message);
        messages.push(message);
        if finished {
            return messages;
        }
    }
}

async fn hello(socket: &mut Socket, topics: &[&str], seen: Value) -> Value {
    send(
        socket,
        json!({"type": "hello", "protocol": 1, "topics": topics, "seen": seen}),
    )
    .await;
    let welcome = next(socket).await.unwrap();
    assert_eq!(welcome["type"], "welcome", "{welcome}");
    welcome
}

/// `GET /rt/tickets/poll?{query}` with the machine secret.
async fn poll(fixture: &Fixture, query: &str) -> (u16, Value) {
    let response = reqwest_like(fixture.addr, &format!("/rt/tickets/poll?{query}")).await;
    (
        response.0,
        serde_json::from_str(&response.1).unwrap_or(Value::Null),
    )
}

/// A minimal HTTP/1.1 GET carrying the machine secret.
async fn reqwest_like(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nX-Hotsheet-Secret: {SECRET}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8(raw).unwrap();
    let status = text[9..12].parse().unwrap();
    let (head, mut body) = text.split_once("\r\n\r\n").unwrap();
    let mut out = String::new();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        loop {
            let (size, rest) = body.split_once("\r\n").unwrap();
            let size = usize::from_str_radix(size.trim(), 16).unwrap();
            if size == 0 {
                break;
            }
            out.push_str(&rest[..size]);
            body = &rest[size + 2..];
        }
    } else {
        out.push_str(body);
    }
    (status, out)
}

fn worker_ids(view: &Value) -> Vec<String> {
    view["workers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|worker| worker["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn settled(check: impl Fn() -> bool, what: &str) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_rk9dy5_worker_views_follow_the_registered_checkout_on_the_tickets_channel() {
    let fixture = fixture().await;
    let topic = format!("checkout_workers:{}", fixture.source);
    let past = format!("checkout_workers_past:{}", fixture.source);
    let private = format!("\0checkout_workers:{}:{}", fixture.checkout, fixture.source);
    let scoped = format!("&checkout={}", fixture.checkout);
    let realtime = fixture.state.realtime();

    // An unauthenticated socket is refused outright.
    let refused = tokio_tungstenite::connect_async(format!(
        "ws://{}/rt/tickets/ws?checkout={}",
        fixture.addr, fixture.checkout
    ))
    .await;
    assert!(refused.is_err());
    // Unscoped, wildcard, unknown and repeated-checkout followers are offered nothing.
    for query in [
        String::new(),
        "&checkout=synthetic-missing-0000".to_owned(),
        format!("{scoped}{scoped}"),
    ] {
        let mut socket = connect(&fixture, &query).await;
        let welcome = hello(&mut socket, &[&topic, "checkout_workers*", "*"], json!({})).await;
        assert!(
            welcome.get("available_topics").is_none(),
            "{query}: {welcome}"
        );
        realtime.publish_latest(ChannelName::Tickets, "marks", json!(query));
        for message in until(&mut socket, |message| message["topic"] == "marks").await {
            assert!(
                !message["topic"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("checkout_workers"),
                "{query}: {message}"
            );
        }
    }
    assert!(!realtime.wanted(ChannelName::Tickets, &private));

    // The registered checkout's follower gets the source's current view at once.
    let mut follower = connect(&fixture, &scoped).await;
    let welcome = hello(&mut follower, &[&topic, "marks"], json!({})).await;
    assert!(
        welcome["available_topics"]
            .as_array()
            .unwrap()
            .contains(&json!("checkout_workers")),
        "{welcome}"
    );
    let first = until(&mut follower, |message| message["topic"] == topic.as_str())
        .await
        .pop()
        .unwrap();
    assert_eq!(first["type"], "latest");
    assert_eq!(first["data"]["state"], "ready");
    assert_eq!(
        first["data"]["view"]["project_id"],
        fixture.checkout.as_str()
    );
    assert!(worker_ids(&first["data"]["view"]).is_empty());
    assert!(realtime.wanted(ChannelName::Tickets, &private));

    // A registration arrives as the next value; a past worker only on the past variant.
    register(&fixture, "synthetic-live-worker", 0);
    register(&fixture, "synthetic-past-worker", 1_000);
    let live = loop {
        let message = until(&mut follower, |message| message["topic"] == topic.as_str())
            .await
            .pop()
            .unwrap();
        if worker_ids(&message["data"]["view"]).contains(&"synthetic-live-worker".to_owned())
            && message["data"]["view"]["past_workers"] == 1
        {
            break message;
        }
    };
    assert_ne!(
        live["data"]["view"]["cursor"],
        first["data"]["view"]["cursor"]
    );
    assert!(!worker_ids(&live["data"]["view"]).contains(&"synthetic-past-worker".to_owned()));
    send(
        &mut follower,
        json!({"type": "subscribe", "topics": [past]}),
    )
    .await;
    let listed = until(&mut follower, |message| message["topic"] == past.as_str())
        .await
        .pop()
        .unwrap();
    assert_eq!(listed["data"]["state"], "ready");
    let ids = worker_ids(&listed["data"]["view"]);
    assert!(ids.contains(&"synthetic-past-worker".to_owned()), "{ids:?}");
    assert!(ids.contains(&"synthetic-live-worker".to_owned()), "{ids:?}");

    // A source the checkout does not link is unavailable; the HTTP read says why.
    let unlinked = "checkout_workers:0000000000000000";
    send(
        &mut follower,
        json!({"type": "subscribe", "topics": [unlinked]}),
    )
    .await;
    let refused = until(&mut follower, |message| message["topic"] == unlinked)
        .await
        .pop()
        .unwrap();
    assert_eq!(refused["data"], json!({"state": "unavailable"}));

    // A reconnect that has seen the current version gets no resend.
    let version = live["version"].as_u64().unwrap();
    follower.close(None).await.unwrap();
    let mut again = connect(&fixture, &scoped).await;
    let marks = realtime.publish_latest(ChannelName::Tickets, "marks", json!("seen"));
    hello(
        &mut again,
        &[&topic, "marks"],
        json!({ topic.as_str(): version, "marks": marks }),
    )
    .await;
    realtime.publish_latest(ChannelName::Tickets, "marks", json!("quiet"));
    let quiet = next(&mut again).await.unwrap();
    assert_eq!(quiet["data"], "quiet", "only the unseen marker: {quiet}");

    // The long poll has the same scope; a forged poll gets nothing.
    let (status, reply) = poll(
        &fixture,
        &format!(
            "protocol=1&wait_ms=0&checkout={}&topic={topic}",
            fixture.checkout
        ),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert!(
        reply["available_topics"]
            .as_array()
            .unwrap()
            .contains(&json!("checkout_workers"))
    );
    assert_eq!(reply["latest"][0]["topic"], topic.as_str());
    assert!(
        worker_ids(&reply["latest"][0]["data"]["view"])
            .contains(&"synthetic-live-worker".to_owned())
    );
    let (_, forged) = poll(
        &fixture,
        &format!(
            "protocol=1&wait_ms=0&checkout={0}&checkout={0}&topic={topic}",
            fixture.checkout
        ),
    )
    .await;
    assert!(forged.get("available_topics").is_none(), "{forged}");
    assert_eq!(forged["latest"], json!([]));

    // Without followers the reader stops and its value is dropped; a new follower refills it.
    again.close(None).await.unwrap();
    settled(
        || !realtime.wanted(ChannelName::Tickets, &private),
        "the worker view stops being wanted",
    )
    .await;
    register(&fixture, "synthetic-later-worker", 0);
    let mut refill = connect(&fixture, &scoped).await;
    hello(&mut refill, &[&topic], json!({})).await;
    let refilled = loop {
        let message = until(&mut refill, |message| message["topic"] == topic.as_str())
            .await
            .pop()
            .unwrap();
        if worker_ids(&message["data"]["view"]).contains(&"synthetic-later-worker".to_owned()) {
            break message;
        }
    };
    assert_eq!(refilled["data"]["state"], "ready");
}
