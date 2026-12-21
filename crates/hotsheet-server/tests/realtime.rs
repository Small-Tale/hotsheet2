//! HS2-78H260: the shared real-time channel protocol over a real TCP server: the WebSocket
//! handshake, subscribe and unsubscribe, resend from a cursor across reconnects, resets,
//! stale latest values dropped for a slow client, heartbeats on a quiet socket, and the
//! long-poll fallback with the same semantics.

use futures_util::{SinkExt, StreamExt};
use hotsheet_server::realtime::{ChannelName, Realtime};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as WsMessage;

const SECRET: &str = "synthetic-realtime-secret";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn serve(heartbeat: Duration) -> (tempfile::TempDir, AppState, std::net::SocketAddr) {
    serve_with(heartbeat, |state| state).await
}

async fn serve_with(
    heartbeat: Duration,
    configure: impl FnOnce(AppState) -> AppState,
) -> (tempfile::TempDir, AppState, std::net::SocketAddr) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = configure(
        AppState::new(store, SECRET.into())
            .unwrap()
            .with_machine_home(dir.path().join("home"))
            .with_realtime(Realtime::with_heartbeat(heartbeat)),
    );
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
    (dir, state, addr)
}

struct CapacityReadings(Arc<AtomicUsize>);

impl hotsheet_server::CapacitySource for CapacityReadings {
    fn machine(&mut self) -> hotsheet_server::MachineReading {
        self.0.fetch_add(1, Ordering::SeqCst);
        hotsheet_server::MachineReading::default()
    }

    fn disk(&mut self, checkout: &Path) -> Option<(u64, u64)> {
        let free_mb = if checkout.ends_with("first") {
            10_000
        } else {
            20_000
        };
        Some((free_mb * 1024 * 1024, 50_000 * 1024 * 1024))
    }

    fn resident_bytes(&mut self, _: &[u32]) -> std::collections::HashMap<u32, u64> {
        std::collections::HashMap::new()
    }

    fn tools(&mut self, _: &[PathBuf]) -> Option<Vec<(String, bool)>> {
        Some(Vec::new())
    }
}

#[tokio::test]
async fn hs2_5k3xfw_real_systems_capacity_is_scoped_and_stops_sampling_without_demand() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    let samples = Arc::new(AtomicUsize::new(0));
    let (dir, state, addr) = serve_with(Duration::from_secs(60), |state| {
        state.with_capacity_source(Box::new(CapacityReadings(samples.clone())))
    })
    .await;
    let registry = CheckoutRegistry::new(dir.path().join("home/checkouts.json"));
    let checkout = |name| {
        let root = dir.path().join(name);
        std::fs::create_dir(&root).unwrap();
        registry
            .register(&root, None, None, vec![dir.path().join("store")])
            .unwrap()
            .id
    };
    let first = checkout("first");
    let second = checkout("second");
    let private = |id: &str| format!("ws://{addr}/rt/host/ws?secret={SECRET}&checkout={id}");
    let mut unscoped = connect(addr, "host").await;
    let welcome = hello(&mut unscoped, None, &["systems_capacity", "*"]).await;
    assert!(welcome.get("available_topics").is_none());
    let mut wildcard = tokio_tungstenite::connect_async(private(&first))
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut wildcard, None, &["*"]).await;
    assert_eq!(
        welcome["available_topics"],
        json!([
            "systems_capacity",
            "notifications",
            "permissions",
            "host_health_snapshot",
            "machine_permissions"
        ])
    );
    assert_eq!(samples.load(Ordering::SeqCst), 0);

    let mut authorized = tokio_tungstenite::connect_async(private(&first))
        .await
        .unwrap()
        .0;
    hello(&mut authorized, None, &["systems_capacity"]).await;
    let reading = next(&mut authorized).await.unwrap();
    assert_eq!(reading["topic"], "systems_capacity");
    assert_eq!(reading["data"]["capacity"]["disk"]["free_mb"], 10_000);
    let snapshot = reading["data"]["capacity"].as_object().unwrap();
    for scheduler_field in [
        "checkout_id",
        "server_id",
        "claims",
        "claim_namespaces",
        "pool",
        "speculation",
    ] {
        assert!(!snapshot.contains_key(scheduler_field), "{scheduler_field}");
    }
    state
        .realtime()
        .publish_latest(ChannelName::Host, "marks", json!("ordered"));
    assert_eq!(next(&mut unscoped).await.unwrap()["topic"], "marks");
    assert_eq!(next(&mut wildcard).await.unwrap()["topic"], "marks");

    let (_, with_first) = poll(addr, &format!("protocol=1&checkout={second}&topic=*")).await;
    assert_eq!(
        with_first["latest"],
        json!([{"topic":"marks","version":2,"data":"ordered"}])
    );
    let (_, reply) = poll(
        addr,
        &format!("protocol=1&checkout={second}&topic=systems_capacity"),
    )
    .await;
    assert_eq!(
        reply["available_topics"],
        json!([
            "systems_capacity",
            "notifications",
            "permissions",
            "host_health_snapshot",
            "machine_permissions"
        ])
    );
    let epoch = reply["epoch"].as_str().unwrap();
    let reading = if reply["latest"].as_array().unwrap().is_empty() {
        poll(addr, &format!("protocol=1&checkout={second}&epoch={epoch}&after=0&topic=systems_capacity&wait_ms=1000")).await.1
    } else {
        reply
    };
    assert_eq!(reading["latest"][0]["topic"], "systems_capacity");
    assert_eq!(
        reading["latest"][0]["data"]["capacity"]["disk"]["free_mb"],
        20_000
    );
    let (_, forged) = poll(
        addr,
        &format!("protocol=1&checkout={first}&checkout={second}&topic=systems_capacity"),
    )
    .await;
    assert!(forged.get("available_topics").is_none());
    assert_eq!(forged["latest"], json!([]));

    send(
        &mut authorized,
        json!({"type":"unsubscribe","topics":["systems_capacity"]}),
    )
    .await;
    authorized.close(None).await.unwrap();
    // The fallback poll can keep its producer live during the short inter-request linger.
    tokio::time::sleep(Duration::from_secs(6)).await;
    let stopped = samples.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert_eq!(samples.load(Ordering::SeqCst), stopped);
}

#[tokio::test]
async fn hs2_5k3xfw_notification_replay_matches_the_checkout_inbox_and_keeps_contents_private() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;

    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let store_root = dir.path().join("store");
    let store = hotsheet_server::multistore::store_url_id(&FsStore::open(&store_root).unwrap());
    let registry = CheckoutRegistry::new(dir.path().join("home/checkouts.json"));
    let checkout = |name: &str, linked: bool| {
        let root = dir.path().join(name);
        std::fs::create_dir(&root).unwrap();
        let git = |arguments: &[&str]| {
            assert!(
                hotsheet_ticketing::git::command_in(&root)
                    .args(arguments)
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        };
        git(&["init"]);
        git(&["config", "user.email", &format!("{name}@example.invalid")]);
        registry
            .register(
                &root,
                None,
                None,
                linked.then(|| store_root.clone()).into_iter().collect(),
            )
            .unwrap()
    };
    let first = checkout("first", true);
    let second = checkout("second", false);
    let url =
        |checkout: &str| format!("ws://{addr}/rt/host/ws?secret={SECRET}&checkout={checkout}");
    let mut initial = tokio_tungstenite::connect_async(url(&first.id))
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut initial, None, &["notifications"]).await;
    assert_eq!(
        welcome["available_topics"],
        json!([
            "systems_capacity",
            "notifications",
            "permissions",
            "host_health_snapshot",
            "machine_permissions"
        ])
    );
    let epoch = welcome["epoch"].as_str().unwrap();
    let cursor = welcome["seq"].as_u64().unwrap();
    initial.close(None).await.unwrap();

    async fn notice(addr: std::net::SocketAddr, audience: Value) -> String {
        let mut body = json!({"message": "Synthetic inbox only"});
        body.as_object_mut()
            .unwrap()
            .extend(audience.as_object().unwrap().clone());
        let (status, response) =
            http_json("POST", &format!("http://{addr}/notifications"), Some(body)).await;
        assert_eq!(status, 201);
        response["id"].as_str().unwrap().to_owned()
    }
    let own = notice(addr, json!({"checkout":first.id})).await;
    let other = notice(addr, json!({"checkout":second.id})).await;
    let linked = notice(
        addr,
        json!({"store":store,"recipient":"first@example.invalid"}),
    )
    .await;
    let global = notice(addr, json!({})).await;
    notice(
        addr,
        json!({"store":store,"recipient":"second@example.invalid"}),
    )
    .await;
    let (status, _) = http_json(
        "POST",
        &format!("http://{addr}/notifications/{own}/ack"),
        None,
    )
    .await;
    assert_eq!(status, 200);
    state
        .realtime()
        .publish_must(ChannelName::Host, "end", json!(null));

    let expected = [
        json!({"kind":"notification","id":own}),
        json!({"kind":"notification","id":linked}),
        json!({"kind":"notification","id":global}),
        json!({"kind":"notification_acknowledged","id":own}),
    ];
    let mut resumed = tokio_tungstenite::connect_async(url(&first.id))
        .await
        .unwrap()
        .0;
    hello(
        &mut resumed,
        Some((epoch, cursor)),
        &["notifications", "end"],
    )
    .await;
    let mut frames = until(&mut resumed, |frame| frame["topic"] == "end").await;
    frames.pop();
    assert!(
        frames
            .iter()
            .all(|frame| frame["type"] == "event" && frame["topic"] == "notifications")
    );
    assert_eq!(
        frames
            .iter()
            .map(|frame| frame["data"].clone())
            .collect::<Vec<_>>(),
        expected
    );

    let query = |id: &str, topics: &str| {
        format!("protocol=1&epoch={epoch}&after={cursor}&checkout={id}&{topics}&wait_ms=0")
    };
    let (_, polled) = poll(addr, &query(&first.id, "topic=notifications")).await;
    let payloads = |reply: &Value| {
        reply["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["data"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(payloads(&polled), expected);
    let (_, polled) = poll(addr, &query(&second.id, "topic=notifications")).await;
    assert_eq!(
        payloads(&polled),
        [
            json!({"kind":"notification","id":other}),
            json!({"kind":"notification","id":global})
        ]
    );
    let (_, wildcard) = poll(addr, &query(&first.id, "topic=*")).await;
    assert!(
        wildcard["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["topic"] == "end")
    );
    let (_, unscoped) = poll(
        addr,
        &format!("protocol=1&epoch={epoch}&after={cursor}&topic=notifications&wait_ms=0"),
    )
    .await;
    assert!(payloads(&unscoped).is_empty());

    // Recipient policy is current at replay, rather than a grant cached in the event ring.
    assert!(
        hotsheet_ticketing::git::command_in(&first.root)
            .args(["config", "user.email", "changed@example.invalid"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let (_, changed_recipient) = poll(addr, &query(&first.id, "topic=notifications")).await;
    assert_eq!(
        payloads(&changed_recipient),
        [
            expected[0].clone(),
            expected[2].clone(),
            expected[3].clone()
        ]
    );

    // A pending poll waits through a notice belonging only to another checkout.
    let after = changed_recipient["seq"].as_u64().unwrap();
    let query = format!(
        "protocol=1&epoch={epoch}&after={after}&checkout={}&topic=notifications&wait_ms=250",
        first.id
    );
    let started = std::time::Instant::now();
    let ((_, quiet), _) = tokio::join!(
        poll(addr, &query),
        notice(addr, json!({"checkout":second.id})),
    );
    assert!(payloads(&quiet).is_empty());
    assert!(started.elapsed() >= Duration::from_millis(230));
}

#[tokio::test]
async fn hs2_5k3xfw_permission_replay_is_limited_to_the_exact_checkout() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;

    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let registry = CheckoutRegistry::new(dir.path().join("home/checkouts.json"));
    let checkout = |name| {
        let root = dir.path().join(name);
        std::fs::create_dir(&root).unwrap();
        registry.register(&root, None, None, vec![]).unwrap()
    };
    let first = checkout("first");
    let second = checkout("second");
    let first_path = format!(
        "ws://{addr}/rt/host/ws?secret={SECRET}&checkout={}",
        first.id
    );
    let second_path = format!(
        "ws://{addr}/rt/host/ws?secret={SECRET}&checkout={}",
        second.id
    );
    let mut first_socket = tokio_tungstenite::connect_async(&first_path)
        .await
        .unwrap()
        .0;
    let mut second_socket = tokio_tungstenite::connect_async(&second_path)
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut first_socket, None, &["permissions"]).await;
    hello(&mut second_socket, None, &["permissions"]).await;
    let epoch = welcome["epoch"].as_str().unwrap();
    let before = welcome["seq"].as_u64().unwrap();

    let ask = |project: String, connection: &'static str| {
        tokio::spawn(async move {
            http_json(
                "POST",
                &format!("http://{addr}/permissions/ask"),
                Some(json!({
                    "project": project,
                    "connection": connection,
                    "tool": "Bash",
                    "action": "echo synthetic-permission-only"
                })),
            )
            .await
        })
    };
    let first_ask = ask(first.permission_identity(), "synthetic-first");
    let second_ask = ask(second.permission_identity(), "synthetic-second");
    let expected_first = next(&mut first_socket).await.unwrap();
    let expected_second = next(&mut second_socket).await.unwrap();
    let first_id = expected_first["data"]["id"].as_str().unwrap();
    let second_id = expected_second["data"]["id"].as_str().unwrap();
    assert_ne!(first_id, second_id);

    let (status, pending) = http_get(&format!("http://{addr}/permissions")).await;
    assert_eq!(status, 200);
    assert!(pending.as_array().unwrap().iter().any(|request| {
        request["id"].as_u64().unwrap().to_string() == first_id
            && request["project"] == first.permission_identity()
            && request["action"] == "echo synthetic-permission-only"
    }));
    let answer = |id: String, scope| async move {
        http_json(
            "POST",
            &format!("http://{addr}/permissions/{id}"),
            Some(json!({"decision":"allow", "scope":scope})),
        )
        .await
    };
    assert_eq!(answer(first_id.to_owned(), "chat").await.0, 200);
    assert_eq!(first_ask.await.unwrap(), (200, json!({"decision":"allow"})));
    assert_eq!(answer(second_id.to_owned(), "once").await.0, 200);
    assert_eq!(second_ask.await.unwrap().0, 200);
    // A general store wildcard, an unrelated checkout and an unscoped literal subscription
    // cannot receive the first request on either transport.
    state
        .realtime()
        .publish_must(ChannelName::Host, "end", json!(null));
    let scoped = |checkout: &str, topic: &str| {
        format!(
            "protocol=1&epoch={epoch}&after={before}&checkout={checkout}&topic={topic}&wait_ms=0"
        )
    };
    let (_, first_poll) = poll(addr, &scoped(&first.id, "permissions")).await;
    let events = first_poll["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["data"]["kind"], "permission_asked");
    assert_eq!(events[1]["data"]["kind"], "permission_resolved");
    assert_eq!(events[1]["data"]["message"], "allow:chat");
    assert_eq!(events[2]["data"]["kind"], "permission_rules_changed");
    assert!(events.iter().all(|event| {
        let value = event["data"].as_object().unwrap();
        event["topic"] == "permissions"
            && value
                .keys()
                .all(|key| matches!(key.as_str(), "kind" | "id" | "cursor" | "message"))
            && event["data"]["id"] != second_id
    }));
    let (_, other) = poll(addr, &scoped(&second.id, "permissions")).await;
    assert_eq!(other["events"].as_array().unwrap().len(), 2);
    assert_eq!(other["events"][0]["data"]["id"], second_id);
    let (_, unscoped) = poll(addr, &scoped("", "permissions")).await;
    assert_eq!(unscoped["events"], json!([]));
    let (_, wildcard) = poll(addr, &scoped(&first.id, "*")).await;
    assert!(
        wildcard["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|frame| frame["topic"] == "end")
    );

    first_socket.close(None).await.unwrap();
    let mut resumed = tokio_tungstenite::connect_async(&first_path)
        .await
        .unwrap()
        .0;
    hello(&mut resumed, Some((epoch, before)), &["permissions", "end"]).await;
    let mut replayed = until(&mut resumed, |frame| frame["topic"] == "end").await;
    replayed.pop();
    assert_eq!(
        replayed
            .iter()
            .map(|frame| &frame["data"])
            .collect::<Vec<_>>(),
        events
            .iter()
            .map(|event| &event["data"])
            .collect::<Vec<_>>(),
    );
    second_socket.close(None).await.unwrap();
    let mut other_socket = tokio_tungstenite::connect_async(&second_path)
        .await
        .unwrap()
        .0;
    hello(
        &mut other_socket,
        Some((epoch, before)),
        &["permissions", "end"],
    )
    .await;
    let mut other_replay = until(&mut other_socket, |frame| frame["topic"] == "end").await;
    other_replay.pop();
    assert_eq!(
        other_replay
            .iter()
            .map(|frame| &frame["data"])
            .collect::<Vec<_>>(),
        other["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| &event["data"])
            .collect::<Vec<_>>(),
    );
}

async fn connect(addr: std::net::SocketAddr, channel: &str) -> Socket {
    let url = format!("ws://{addr}/rt/{channel}/ws?secret={SECRET}");
    tokio_tungstenite::connect_async(url).await.unwrap().0
}

async fn send(socket: &mut Socket, message: Value) {
    socket
        .send(WsMessage::Text(message.to_string().into()))
        .await
        .unwrap();
}

/// The next JSON message, skipping nothing; `None` once the socket closes.
async fn next(socket: &mut Socket) -> Option<Value> {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(10), socket.next())
            .await
            .expect("a frame within 10 s")?;
        match frame.ok()? {
            WsMessage::Text(text) => return Some(serde_json::from_str(&text).unwrap()),
            WsMessage::Close(_) => return None,
            _ => {}
        }
    }
}

/// Collect messages until `done` returns true for one; returns them all.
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

async fn hello(socket: &mut Socket, resume: Option<(&str, u64)>, topics: &[&str]) -> Value {
    let resume = resume.map(|(epoch, after)| json!({"epoch": epoch, "after": after}));
    send(
        socket,
        json!({"type": "hello", "protocol": 1, "resume": resume, "topics": topics}),
    )
    .await;
    let welcome = next(socket).await.unwrap();
    assert_eq!(welcome["type"], "welcome", "{welcome}");
    assert_eq!(welcome["protocol"], 1);
    welcome
}

#[tokio::test]
async fn hs2_78h260_socket_subscribes_resumes_from_its_cursor_and_resets_a_stale_one() {
    let (_dir, state, addr) = serve(Duration::from_secs(60)).await;
    let realtime = state.realtime();
    realtime.publish_latest(ChannelName::Tickets, "summary", json!({"open": 3}));

    // A first connection starts at the end and gets the current latest value it subscribes to.
    let mut socket = connect(addr, "tickets").await;
    let welcome = hello(&mut socket, None, &["changes", "summary"]).await;
    let epoch = welcome["epoch"].as_str().unwrap().to_owned();
    assert_eq!(welcome["seq"], 0);
    let latest = next(&mut socket).await.unwrap();
    assert_eq!(
        latest,
        json!({"type": "latest", "topic": "summary", "version": 1, "data": {"open": 3}})
    );

    // Must-deliver messages arrive in order; an unsubscribed topic stays quiet.
    realtime.publish_must(ChannelName::Tickets, "other", json!("skip"));
    realtime.publish_must(ChannelName::Tickets, "changes", json!({"n": 1}));
    let event = next(&mut socket).await.unwrap();
    assert_eq!(
        event,
        json!({"type": "event", "seq": 2, "topic": "changes", "data": {"n": 1}})
    );
    // Subscribing to a topic with a latest value answers with it, which orders the test.
    realtime.publish_latest(ChannelName::Tickets, "ack", json!(true));
    send(
        &mut socket,
        json!({"type": "unsubscribe", "topics": ["changes"]}),
    )
    .await;
    send(
        &mut socket,
        json!({"type": "subscribe", "topics": ["other", "ack"]}),
    )
    .await;
    assert_eq!(next(&mut socket).await.unwrap()["topic"], "ack");
    realtime.publish_must(ChannelName::Tickets, "changes", json!({"n": 2}));
    realtime.publish_must(ChannelName::Tickets, "other", json!("seen"));
    let event = next(&mut socket).await.unwrap();
    assert_eq!(
        (event["seq"].clone(), event["topic"].clone()),
        (json!(4), json!("other"))
    );
    socket.close(None).await.unwrap();

    // While disconnected, three messages are published; a reconnect resends them in order.
    for n in 3..=5 {
        realtime.publish_must(ChannelName::Tickets, "changes", json!({"n": n}));
    }
    let mut socket = connect(addr, "tickets").await;
    let welcome = hello(&mut socket, Some((&epoch, 4)), &["changes"]).await;
    assert_eq!(welcome["seq"], 7);
    let resent = until(&mut socket, |message| message["seq"] == 7).await;
    let numbers: Vec<Value> = resent
        .iter()
        .map(|event| event["data"]["n"].clone())
        .collect();
    assert_eq!(numbers, [json!(3), json!(4), json!(5)]);
    socket.close(None).await.unwrap();

    // A cursor from another server run is reset, and the latest values come again.
    let mut socket = connect(addr, "tickets").await;
    let foreign = hotsheet_model::Ulid::new().to_string();
    hello(&mut socket, Some((&foreign, 2)), &["summary"]).await;
    assert_eq!(
        next(&mut socket).await.unwrap(),
        json!({"type": "reset", "epoch": epoch, "seq": 7})
    );
    assert_eq!(next(&mut socket).await.unwrap()["type"], "latest");
}

/// HS2-JS45WK: a resubscribed `prefix*` pattern resends the current latest value of every
/// topic it covers, as a resubscribed exact topic does.
#[tokio::test]
async fn hs2_js45wk_resubscribing_a_pattern_resends_its_latest_values() {
    let (_dir, state, addr) = serve(Duration::from_secs(60)).await;
    let realtime = state.realtime();
    realtime.publish_latest(ChannelName::Host, "live_state:a", json!({"revision": 1}));
    let mut socket = connect(addr, "host").await;
    hello(&mut socket, None, &["live_state:*", "marks"]).await;
    let first = next(&mut socket).await.unwrap();
    assert_eq!(first["topic"], "live_state:a");
    assert_eq!(first["version"], 1);
    // Hidden, then shown again: the current value comes back without a new publish.
    send(
        &mut socket,
        json!({"type": "unsubscribe", "topics": ["live_state:*"]}),
    )
    .await;
    send(
        &mut socket,
        json!({"type": "subscribe", "topics": ["live_state:*"]}),
    )
    .await;
    let again = next(&mut socket).await.unwrap();
    assert_eq!(
        again,
        json!({"type": "latest", "topic": "live_state:a", "version": 1, "data": {"revision": 1}})
    );
    // A resubscribe without unsubscribing first resends it too.
    send(
        &mut socket,
        json!({"type": "subscribe", "topics": ["live_state:*"]}),
    )
    .await;
    assert_eq!(next(&mut socket).await.unwrap()["topic"], "live_state:a");
    // A topic still covered by a remaining subscription keeps its seen version on unsubscribe.
    send(
        &mut socket,
        json!({"type": "subscribe", "topics": ["live_state:a"]}),
    )
    .await;
    assert_eq!(next(&mut socket).await.unwrap()["topic"], "live_state:a");
    send(
        &mut socket,
        json!({"type": "unsubscribe", "topics": ["live_state:*"]}),
    )
    .await;
    realtime.publish_must(ChannelName::Host, "marks", json!("ordered"));
    assert_eq!(
        next(&mut socket).await.unwrap(),
        json!({"type": "event", "seq": 1, "topic": "marks", "data": "ordered"})
    );
}

/// A client that falls behind gets the newest value, never every stale one in between.
#[tokio::test(flavor = "current_thread")]
async fn hs2_78h260_a_slow_client_skips_stale_latest_values() {
    let (_dir, state, addr) = serve(Duration::from_secs(60)).await;
    let mut socket = connect(addr, "host").await;
    hello(&mut socket, None, &["cpu", "marks"]).await;
    // The connection task cannot run while this loop publishes without yielding.
    for load in 0..500 {
        state
            .realtime()
            .publish_latest(ChannelName::Host, "cpu", json!({"load": load}));
    }
    state
        .realtime()
        .publish_must(ChannelName::Host, "marks", json!("done"));
    let messages = until(&mut socket, |message| message["topic"] == "cpu").await;
    let cpu: Vec<&Value> = messages.iter().filter(|m| m["topic"] == "cpu").collect();
    assert_eq!(cpu.len(), 1, "{messages:?}");
    assert_eq!(cpu[0]["data"], json!({"load": 499}));
    assert_eq!(cpu[0]["version"], 500);
}

#[tokio::test]
async fn hs2_78h260_a_quiet_socket_sends_heartbeats_and_nothing_else() {
    let (_dir, _state, addr) = serve(Duration::from_millis(150)).await;
    let mut socket = connect(addr, "terminal").await;
    let welcome = hello(&mut socket, None, &["anything"]).await;
    assert_eq!(welcome["heartbeat_ms"], 150);
    for _ in 0..3 {
        assert_eq!(
            next(&mut socket).await.unwrap(),
            json!({"type": "heartbeat", "seq": 0})
        );
    }
}

#[tokio::test]
async fn hs2_78h260_sockets_refuse_another_protocol_bad_messages_and_unknown_channels() {
    let (_dir, _state, addr) = serve(Duration::from_secs(60)).await;
    let mut socket = connect(addr, "tickets").await;
    send(&mut socket, json!({"type": "hello", "protocol": 99})).await;
    assert_eq!(
        next(&mut socket).await.unwrap(),
        json!({"type": "incompatible", "protocol": 1})
    );
    assert!(
        next(&mut socket).await.is_none(),
        "closed after incompatible"
    );

    let mut socket = connect(addr, "tickets").await;
    send(&mut socket, json!({"type": "subscribe", "topics": ["x"]})).await;
    assert_eq!(next(&mut socket).await.unwrap()["type"], "error");
    assert!(next(&mut socket).await.is_none(), "hello must come first");

    let mut socket = connect(addr, "tickets").await;
    hello(&mut socket, None, &[]).await;
    send(&mut socket, json!({"type": "subscribe", "topics": ["a*b"]})).await;
    let error = next(&mut socket).await.unwrap();
    assert_eq!(
        error,
        json!({"type": "error", "message": "invalid topic 'a*b'"})
    );
    assert!(next(&mut socket).await.is_none(), "an invalid topic closes");

    let refused =
        tokio_tungstenite::connect_async(format!("ws://{addr}/rt/sync/ws?secret={SECRET}")).await;
    assert!(refused.is_err());
    let unauthenticated =
        tokio_tungstenite::connect_async(format!("ws://{addr}/rt/tickets/ws")).await;
    assert!(unauthenticated.is_err());
}

async fn poll(addr: std::net::SocketAddr, query: &str) -> (u16, Value) {
    http_get(&format!("http://{addr}/rt/host/poll?{query}")).await
}

async fn http_get(url: &str) -> (u16, Value) {
    http_json("GET", url, None).await
}

#[tokio::test]
async fn hs2_wfnqka_legacy_change_routes_are_absent() {
    let (_dir, _state, addr) = serve(Duration::from_secs(60)).await;
    assert_eq!(
        http_get(&format!("http://{addr}/ws/poll?timeout_ms=0"))
            .await
            .0,
        404
    );
    let upgrade =
        tokio_tungstenite::connect_async(format!("ws://{addr}/ws/sync?secret={SECRET}")).await;
    assert!(matches!(
        upgrade,
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status().as_u16() == 404
    ));
}

/// A minimal HTTP request over the test's TCP connection.
async fn http_json(method: &str, url: &str, body: Option<Value>) -> (u16, Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
    let body = body.map_or_else(String::new, |body| body.to_string());
    let request = format!(
        "{method} /{path} HTTP/1.1\r\nHost: {host}\r\nX-Hotsheet-Secret: {SECRET}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8(raw).unwrap();
    let status = text[9..12].parse().unwrap();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(body)
    } else {
        body.to_owned()
    };
    (
        status,
        serde_json::from_str(&body).unwrap_or(Value::String(body)),
    )
}

/// The change ring's epoch, as a mirrored ticket event names it (HS2-WFNQKA): creates a
/// synthetic ticket and reads its `created` event back from the tickets channel.
async fn ring_epoch(addr: std::net::SocketAddr) -> String {
    let (status, _) = http_json(
        "POST",
        &format!("http://{addr}/tickets"),
        Some(json!({"title": "Synthetic ring epoch probe"})),
    )
    .await;
    assert_eq!(status, 201);
    let base = format!("http://{addr}/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0");
    let (_, handshake) = http_get(&base).await;
    let epoch = handshake["epoch"].as_str().unwrap();
    let (_, replay) = http_get(&format!("{base}&epoch={epoch}&after=0")).await;
    let created = replay["events"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|event| event["data"]["kind"] == "created")
        .unwrap_or_else(|| panic!("no created event: {replay}"));
    created["data"]["epoch"].as_str().unwrap().to_owned()
}

fn dechunk(mut body: &str) -> String {
    let mut out = String::new();
    loop {
        let (size, rest) = body.split_once("\r\n").unwrap();
        let size = usize::from_str_radix(size.trim(), 16).unwrap();
        if size == 0 {
            return out;
        }
        out.push_str(&rest[..size]);
        body = &rest[size + 2..];
    }
}

#[tokio::test]
async fn hs2_78h260_the_long_poll_fallback_has_the_socket_semantics() {
    let (_dir, state, addr) = serve(Duration::from_secs(60)).await;
    let realtime = state.realtime();
    realtime.publish_latest(ChannelName::Host, "cpu", json!(1));

    // The handshake returns at once with the cursor and the current latest values.
    let (status, reply) = poll(addr, "protocol=1&topic=cpu&topic=permissions").await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["seq"], 0);
    assert_eq!(reply["reset"], false);
    assert_eq!(reply["latest"][0]["data"], 1);
    let epoch = reply["epoch"].as_str().unwrap().to_owned();
    let caught_up =
        format!("protocol=1&epoch={epoch}&after=0&topic=cpu&topic=permissions&seen=1:cpu");

    // Caught up, it genuinely waits: an empty reply only after the requested wait.
    let started = std::time::Instant::now();
    let (_, reply) = poll(addr, &format!("{caught_up}&wait_ms=300")).await;
    assert!(
        started.elapsed() >= Duration::from_millis(280),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(reply["events"], json!([]));
    assert_eq!(reply["latest"], json!([]));

    // A publish during the wait answers it at once with the must-deliver message.
    let publisher = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        publisher.realtime().publish_must(
            ChannelName::Host,
            "permissions",
            json!({"ask": "synthetic"}),
        );
    });
    let started = std::time::Instant::now();
    let (_, reply) = poll(addr, &format!("{caught_up}&wait_ms=20000")).await;
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(reply["seq"], 1);
    assert_eq!(reply["events"][0]["data"], json!({"ask": "synthetic"}));

    // Latest values newer than the client's are returned; stale ones in between are not.
    for load in 2..=6 {
        realtime.publish_latest(ChannelName::Host, "cpu", json!(load));
    }
    let (_, reply) = poll(
        addr,
        &format!("protocol=1&epoch={epoch}&after=1&topic=cpu&seen=1:cpu"),
    )
    .await;
    assert_eq!(
        reply["latest"],
        json!([{"topic": "cpu", "version": 6, "data": 6}])
    );

    // A foreign cursor resets; another protocol, a bad request, and a strange channel are refused.
    let foreign = hotsheet_model::Ulid::new();
    let (_, reply) = poll(
        addr,
        &format!("protocol=1&epoch={foreign}&after=0&topic=cpu&seen=6:cpu"),
    )
    .await;
    assert_eq!(reply["reset"], true);
    assert_eq!(reply["latest"][0]["version"], 6);
    let (status, reply) = poll(addr, "protocol=2&topic=cpu").await;
    assert_eq!(status, 409);
    assert_eq!(reply["code"], "realtime_protocol_mismatch");
    let (status, reply) = poll(addr, "protocol=1&after=3").await;
    assert_eq!(status, 400);
    assert!(
        reply["error"].is_string(),
        "a malformed query names its problem"
    );
    assert_eq!(
        http_get(&format!("http://{addr}/rt/sync/poll?protocol=1"))
            .await
            .0,
        404
    );
}

/// HS2-MA5VQA: a real ticket write reaches the `tickets` channel under its store's topic, in the
/// change ring's order, and an announcement reaches the `host` channel; neither leaks across.
#[tokio::test]
async fn hs2_ma5vqa_change_events_are_mirrored_onto_their_channels() {
    use tower::ServiceExt;
    let (_dir, state, addr) = serve(Duration::from_secs(60)).await;
    let mut tickets = connect(addr, "tickets").await;
    hello(&mut tickets, None, &["store:*"]).await;
    let mut host = connect(addr, "host").await;
    hello(&mut host, None, &["store:*"]).await;

    let create = axum::http::Request::builder()
        .method("POST")
        .uri("/tickets")
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            r#"{"title":"Synthetic mirrored ticket"}"#,
        ))
        .unwrap();
    let response = app(state.clone()).oneshot(create).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::CREATED);

    let messages = until(&mut tickets, |message| message["data"]["kind"] == "created").await;
    let created = messages.last().unwrap();
    let store = created["data"]["store"].as_str().unwrap();
    assert_eq!(created["type"], "event");
    assert_eq!(created["topic"], format!("store:{store}"));
    assert!(
        created["data"]["slug"]
            .as_str()
            .unwrap()
            .starts_with("SYN-")
    );
    // The mirrored data keeps the change ring's cursor, and channel order follows the ring.
    let cursors: Vec<u64> = messages
        .iter()
        .filter(|message| message["type"] == "event")
        .map(|message| message["data"]["cursor"].as_u64().unwrap())
        .collect();
    assert!(
        cursors.windows(2).all(|pair| pair[0] < pair[1]),
        "{cursors:?}"
    );

    state.announce(store.to_owned(), "Synthetic announcement".into());
    let announced = until(&mut host, |message| message["type"] == "event").await;
    let announced = announced.last().unwrap();
    assert_eq!(announced["topic"], format!("store:{store}"));
    assert_eq!(announced["data"]["kind"], "announce");
    assert_eq!(announced["data"]["message"], "Synthetic announcement");
    // The ticket write never reached the host channel.
    assert_eq!(announced["seq"], 1);
}

/// HS2-QERXR8: the native turn and activity producers share one ordered Host resend stream.
#[tokio::test]
async fn hs2_qerxr8_host_replays_conversation_in_native_publish_order() {
    use hotsheet_server::turn_stream::ClientTurnEvent;
    use hotsheet_ticketing::{ActivityEvent, ActivityKind};

    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let store = FsStore::open(dir.path().join("store")).unwrap();
    let topic = format!(
        "store:{}",
        hotsheet_server::multistore::store_url_id(&store)
    );
    let turn =
        |event| state.emit_turn_event(&store, "worker-1", None, Some("turn-1"), "fake", event);
    let output = |content: &str| ClientTurnEvent::Output {
        content: content.into(),
        truncated: false,
    };
    // HS2-5Z8HY5: a mirrored conversation event also names the change ring's epoch, the one a
    // mirrored ticket event names, so a client keys every channel alike. HS2-WFNQKA: read it
    // from the tickets channel now that the legacy stream is gone.
    let ring_epoch = ring_epoch(addr).await;
    let mut native = state.subscribe();
    let mut mirrored = move || {
        let mut data = serde_json::to_value(native.try_recv().unwrap()).unwrap();
        data["epoch"] = json!(ring_epoch);
        data
    };

    let mut socket = connect(addr, "host").await;
    let welcome = hello(&mut socket, None, &[&topic]).await;
    let epoch = welcome["epoch"].as_str().unwrap();
    turn(output("before"));
    let first = next(&mut socket).await.unwrap();
    let before = first["seq"].as_u64().unwrap();
    assert_eq!(first["data"]["turn"]["event"]["content"], "before");
    assert_eq!(
        first,
        json!({"type": "event", "seq": before, "topic": topic,
               "data": mirrored()})
    );
    socket.close(None).await.unwrap();
    drop(socket);

    let mut activity = ActivityEvent::new(
        hotsheet_model::Ulid::new().to_string(),
        "2026-01-01T00:00:00Z",
        "fake",
        ActivityKind::Plan,
        json!({"text": "synthetic plan"}),
    );
    activity.session = Some("worker-1".into());
    state.record_activity(&store, activity).unwrap();
    turn(output("after"));
    let expected = [
        json!({"seq": before + 1, "topic": topic, "data": mirrored()}),
        json!({"seq": before + 2, "topic": topic, "data": mirrored()}),
    ];
    assert_eq!(expected[0]["data"]["kind"], "activity");
    assert_eq!(expected[1]["data"]["turn"]["event"]["content"], "after");
    assert!(
        first["data"]["cursor"].as_u64().unwrap() < expected[0]["data"]["cursor"].as_u64().unwrap()
    );
    assert!(
        expected[0]["data"]["cursor"].as_u64().unwrap()
            < expected[1]["data"]["cursor"].as_u64().unwrap()
    );

    let mut resumed = connect(addr, "host").await;
    let welcome = hello(&mut resumed, Some((epoch, before)), &[&topic]).await;
    assert_eq!(welcome["epoch"], epoch);
    assert_eq!(welcome["seq"], before + 2);
    for mut event in expected.clone() {
        event["type"] = json!("event");
        assert_eq!(next(&mut resumed).await.unwrap(), event);
    }
    resumed.close(None).await.unwrap();

    let replay = format!("protocol=1&epoch={epoch}&after={before}&topic={topic}");
    let (status, reply) = poll(addr, &replay).await;
    assert_eq!(status, 200);
    assert_eq!(reply["reset"], false);
    assert_eq!(reply["seq"], before + 2);
    assert_eq!(reply["events"], json!(expected));

    // The unique topic is a handshake witness that this particular poll reached the server.
    let waiting = format!(
        "protocol=1&epoch={epoch}&after={}&topic={topic}&topic=poll-ready&wait_ms=10000",
        before + 2
    );
    let pending = tokio::spawn(async move { poll(addr, &waiting).await });
    let realtime = state.realtime();
    eventually(|| realtime.wanted(ChannelName::Host, "poll-ready")).await;
    assert!(
        !pending.is_finished(),
        "the caught-up poll must wait for done"
    );

    turn(ClientTurnEvent::Done {
        reason: "completed".into(),
        exit_code: None,
        message: None,
        provider_limit: None,
    });
    let done = mirrored();
    assert!(done["cursor"].as_u64().unwrap() > expected[1]["data"]["cursor"].as_u64().unwrap());
    let (status, reply) = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .expect("publishing done wakes a caught-up poll")
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(reply["reset"], false);
    assert_eq!(reply["seq"], before + 3);
    assert_eq!(
        reply["events"],
        json!([{"seq": before + 3, "topic": topic, "data": done}])
    );
}

/// HS2-5Z8HY5: a checkout-scoped Host socket receives turn output, activity and a machine-scope
/// permission's ask and answer in the native publish order, and resends them in that order after
/// a reconnect and over the long poll. Unscoped and wildcard followers get no permission nudges.
#[tokio::test]
async fn hs2_5z8hy5_host_orders_conversation_and_machine_permissions_together() {
    use hotsheet_server::turn_stream::ClientTurnEvent;
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    use hotsheet_ticketing::{ActivityEvent, ActivityKind};

    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let registry = CheckoutRegistry::new(dir.path().join("home/checkouts.json"));
    let root = dir.path().join("first");
    std::fs::create_dir(&root).unwrap();
    let checkout = registry.register(&root, None, None, vec![]).unwrap();
    let store = FsStore::open(dir.path().join("store")).unwrap();
    let topics = ["store:*", "machine_permissions"];
    let scoped_url = format!(
        "ws://{addr}/rt/host/ws?secret={SECRET}&checkout={}",
        checkout.id
    );
    let mut scoped = tokio_tungstenite::connect_async(&scoped_url)
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut scoped, None, &topics).await;
    assert!(
        welcome["available_topics"]
            .as_array()
            .unwrap()
            .contains(&json!("machine_permissions"))
    );
    let epoch = welcome["epoch"].as_str().unwrap().to_owned();
    let start = welcome["seq"].as_u64().unwrap();
    let mut unscoped = connect(addr, "host").await;
    hello(&mut unscoped, None, &topics).await;
    let mut native = state.subscribe();

    let turn =
        |event| state.emit_turn_event(&store, "worker-1", None, Some("turn-1"), "fake", event);
    let output = |content: &str| ClientTurnEvent::Output {
        content: content.into(),
        truncated: false,
    };
    turn(output("before the ask"));
    // A permission alias names no checkout: only the browser can place it in a machine scope.
    let ask = tokio::spawn(async move {
        http_json(
            "POST",
            &format!("http://{addr}/permissions/ask"),
            Some(json!({
                "project": "synthetic-alias",
                "connection": "synthetic-connection",
                "tool": "Bash",
                "action": "echo synthetic-machine-permission"
            })),
        )
        .await
    });
    let mut frames = vec![next(&mut scoped).await.unwrap()];
    frames.push(next(&mut scoped).await.unwrap());
    assert_eq!(frames[1]["topic"], "machine_permissions");
    let id = frames[1]["data"]["id"].as_str().unwrap().to_owned();
    let mut activity = ActivityEvent::new(
        hotsheet_model::Ulid::new().to_string(),
        "2026-01-01T00:00:00Z",
        "fake",
        ActivityKind::Plan,
        json!({"text": "synthetic plan"}),
    );
    activity.session = Some("worker-1".into());
    state.record_activity(&store, activity).unwrap();
    turn(output("while asking"));
    let (status, _) = http_json(
        "POST",
        &format!("http://{addr}/permissions/{id}"),
        Some(json!({"decision": "allow", "scope": "once"})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(ask.await.unwrap().0, 200);
    turn(ClientTurnEvent::Done {
        reason: "completed".into(),
        exit_code: None,
        message: None,
        provider_limit: None,
    });
    turn(output("after done"));
    state
        .realtime()
        .publish_must(ChannelName::Host, "store:end", json!({"kind": "end"}));
    frames.extend(until(&mut scoped, |frame| frame["topic"] == "store:end").await);
    frames.pop();

    let described: Vec<(String, u64)> = frames
        .iter()
        .map(|frame| {
            (
                frame["data"]["kind"].as_str().unwrap().to_owned(),
                frame["data"]["cursor"].as_u64().unwrap(),
            )
        })
        .collect();
    let mut expected = Vec::new();
    while let Ok(event) = native.try_recv() {
        if matches!(
            event.kind.as_str(),
            "turn_event" | "activity" | "permission_asked" | "permission_resolved"
        ) {
            expected.push((event.kind.clone(), event.cursor.unwrap()));
        }
    }
    assert_eq!(described, expected);
    assert_eq!(
        described
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        [
            "turn_event",
            "permission_asked",
            "activity",
            "turn_event",
            "permission_resolved",
            "turn_event",
            "turn_event",
        ]
    );
    assert!(described.windows(2).all(|pair| pair[0].1 < pair[1].1));
    let resolved = &frames[4];
    assert_eq!(resolved["topic"], "machine_permissions");
    assert_eq!(
        resolved["data"],
        json!({"kind": "permission_resolved", "id": id, "cursor": described[4].1,
               "store": "synthetic-alias", "message": "allow:once"})
    );
    assert!(
        frames
            .windows(2)
            .all(|pair| pair[0]["seq"].as_u64() < pair[1]["seq"].as_u64())
    );
    // Conversation events name the change ring's epoch, as a mirrored ticket event does.
    let ring_epoch = ring_epoch(addr).await;
    assert!(
        frames
            .iter()
            .filter(|frame| frame["topic"] != "machine_permissions")
            .all(|frame| frame["data"]["epoch"] == ring_epoch.as_str())
    );

    // The unscoped follower sees the conversation but no permission nudge.
    let mut public = until(&mut unscoped, |frame| frame["topic"] == "store:end").await;
    public.pop();
    assert_eq!(
        public,
        frames
            .iter()
            .filter(|frame| frame["topic"] != "machine_permissions")
            .cloned()
            .collect::<Vec<_>>()
    );

    // Resend after a reconnect, then over the long poll, in the same order.
    scoped.close(None).await.unwrap();
    let mut resumed = tokio_tungstenite::connect_async(&scoped_url)
        .await
        .unwrap()
        .0;
    hello(
        &mut resumed,
        Some((&epoch, start)),
        &["store:*", "machine_permissions"],
    )
    .await;
    let mut replayed = until(&mut resumed, |frame| frame["topic"] == "store:end").await;
    replayed.pop();
    assert_eq!(replayed, frames);
    let (status, reply) = poll(
        addr,
        &format!(
            "protocol=1&epoch={epoch}&after={start}&checkout={}&topic=store:*&topic=machine_permissions&wait_ms=0",
            checkout.id
        ),
    )
    .await;
    assert_eq!(status, 200);
    let mut polled: Vec<Value> = reply["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| {
            let mut event = event.clone();
            event["type"] = json!("event");
            event
        })
        .collect();
    polled.pop();
    assert_eq!(polled, frames);
    let (_, unscoped_poll) = poll(
        addr,
        &format!("protocol=1&epoch={epoch}&after={start}&topic=machine_permissions&wait_ms=0"),
    )
    .await;
    assert_eq!(unscoped_poll["events"], json!([]));
    let (_, wildcard) = poll(
        addr,
        &format!(
            "protocol=1&epoch={epoch}&after={start}&checkout={}&topic=*&wait_ms=0",
            checkout.id
        ),
    )
    .await;
    assert!(
        wildcard["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["topic"] != "machine_permissions")
    );
}

/// HS2-5K3XFW: a socket keeps its topics wanted while it follows them and releases them when it
/// unsubscribes or closes; a long poll keeps its topics wanted for its wait plus a linger.
#[tokio::test]
async fn hs2_5k3xfw_sockets_and_long_polls_report_which_topics_are_wanted() {
    let (_dir, state, addr) = serve(Duration::from_secs(60)).await;
    let realtime = state.realtime();
    let wanted = |topic: &str| realtime.wanted(ChannelName::Host, topic);
    assert!(!wanted("host_cpu"));

    let mut socket = connect(addr, "host").await;
    hello(&mut socket, None, &["host_cpu", "store:*"]).await;
    assert!(wanted("host_cpu") && wanted("store:abc") && !wanted("host_gpu"));
    assert!(
        !realtime.wanted(ChannelName::Tickets, "host_cpu"),
        "demand is per channel"
    );

    // A second socket on the same topic: the first leaving keeps it wanted.
    let mut other = connect(addr, "host").await;
    hello(&mut other, None, &["host_cpu"]).await;
    send(
        &mut socket,
        json!({"type": "unsubscribe", "topics": ["host_cpu"]}),
    )
    .await;
    send(
        &mut socket,
        json!({"type": "subscribe", "topics": ["host_gpu"]}),
    )
    .await;
    eventually(|| wanted("host_gpu")).await;
    assert!(wanted("host_cpu"), "the other socket still follows it");
    other.close(None).await.unwrap();
    drop(other);
    eventually(|| !wanted("host_cpu")).await;
    socket.close(None).await.unwrap();
    drop(socket);
    eventually(|| !wanted("host_gpu") && !wanted("store:abc")).await;

    // A long poll without a cursor answers at once and keeps its topic wanted for the linger.
    let (status, _) = poll(addr, "protocol=1&topic=host_cpu&wait_ms=0").await;
    assert_eq!(status, 200);
    assert!(
        wanted("host_cpu"),
        "a long poll's topic stays wanted between its requests"
    );
}

/// Wait, without blocking the server on this runtime, until `check` holds.
///
/// HS2-A63F2P: the budget only bounds a failure. Some checks wait out a long poll's demand
/// linger (`POLL_LINGER`, 5 s) or a producer's next recheck after it, so the budget must sit
/// well above them; a 5 s budget raced the 5 s linger by the few milliseconds since the poll.
async fn eventually(check: impl Fn() -> bool) {
    let settled = async {
        while !check() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), settled)
        .await
        .expect("demand settles");
}

/// One synthetic display line another machine pushes for `ticket` of `connection`.
fn pushed_line(connection: &str, ticket: &str, state: &str) -> Value {
    json!({
        "owner_checkout_id": "atlas",
        "owner_label": "Atlas",
        "proposed": false,
        "item": {
            "step_id": format!("step-{ticket}"),
            "goal": {"connection_id": "goals", "native_id": "goal-1"},
            "goal_slug": "ATL-1",
            "target": {
                "target_id": "01ARZ3NDEKTSV4RRFFQ69G5FJ8",
                "connection_id": connection,
                "native_id": ticket,
            },
            "slug": "SYN-1",
            "project_label": "Synthetic",
            "location": "local",
            "state": state,
            "level": "confirmed",
        },
    })
}

async fn tickets_poll(addr: std::net::SocketAddr, query: &str) -> (u16, Value) {
    http_get(&format!("http://{addr}/rt/tickets/poll?{query}")).await
}

#[tokio::test]
async fn hs2_pyp3p1_target_lines_follow_the_verified_checkout_on_the_tickets_channel() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    const TOPIC: &str = "orchestration_target_lines";
    const OWNER: &str = "01ARZ3NDEKTSV4RRFFQ69G5FA0";
    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let registry = CheckoutRegistry::new(dir.path().join("home/checkouts.json"));
    let root = dir.path().join("lines");
    std::fs::create_dir(&root).unwrap();
    let checkout = registry
        .register(&root, None, None, vec![dir.path().join("store")])
        .unwrap();
    let (id, connection) = (
        checkout.id.clone(),
        checkout.sources[0].connection_id.clone(),
    );
    let observations = format!("http://{addr}/checkouts/{id}/target-line-observations");
    let push = |sequence: u64, lines: Vec<Value>| {
        let url = observations.clone();
        async move {
            let (status, outcome) = http_json(
                "PUT",
                &url,
                Some(json!({"owner_server_id": OWNER, "sequence": sequence, "lines": lines})),
            )
            .await;
            assert_eq!(status, 200, "{outcome}");
        }
    };
    let scoped =
        |checkout: &str| format!("ws://{addr}/rt/tickets/ws?secret={SECRET}&checkout={checkout}");
    let private = format!("\0{TOPIC}:{id}");
    let available = json!([
        TOPIC,
        "orchestration_remote_target_lines",
        "orchestration_timeline",
        "orchestration_run_events",
        "checkout_workers"
    ]);

    // No checkout, an unregistered one, or two of them: nothing advertised and nothing wanted.
    let mut unscoped = connect(addr, "tickets").await;
    let welcome = hello(&mut unscoped, None, &[TOPIC, "*"]).await;
    assert!(welcome.get("available_topics").is_none());
    for refused in [
        scoped("unregistered-0123456789ab"),
        format!("ws://{addr}/rt/tickets/ws?secret={SECRET}&checkout={id}&checkout={id}"),
    ] {
        let mut socket = tokio_tungstenite::connect_async(refused).await.unwrap().0;
        let welcome = hello(&mut socket, None, &[TOPIC]).await;
        assert!(welcome.get("available_topics").is_none());
    }
    // A host-channel checkout never follows tickets-channel lines.
    let mut host = tokio_tungstenite::connect_async(format!(
        "ws://{addr}/rt/host/ws?secret={SECRET}&checkout={id}"
    ))
    .await
    .unwrap()
    .0;
    hello(&mut host, None, &[TOPIC]).await;
    assert!(!state.realtime().wanted(ChannelName::Tickets, &private));
    // A wildcard on a scoped socket gets nothing private.
    let mut wildcard = tokio_tungstenite::connect_async(scoped(&id))
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut wildcard, None, &["*"]).await;
    assert_eq!(welcome["available_topics"], available);
    assert!(!state.realtime().wanted(ChannelName::Tickets, &private));

    // The exact topic starts one reader, which publishes the current lines.
    let mut follower = tokio_tungstenite::connect_async(scoped(&id))
        .await
        .unwrap()
        .0;
    hello(&mut follower, None, &[TOPIC, "marks"]).await;
    assert!(state.realtime().wanted(ChannelName::Tickets, &private));
    let first = next(&mut follower).await.unwrap();
    assert_eq!(first["type"], "latest");
    assert_eq!(first["topic"], TOPIC);
    assert_eq!(first["data"]["state"], "ready");
    assert_eq!(first["data"]["lines"]["orchestrated"], false);
    assert_eq!(first["data"]["lines"]["lines"], json!([]));

    // A hosted push changes the lines; the reader's wait ends and the new version follows.
    push(1, vec![pushed_line(&connection, "ticket-1", "ready")]).await;
    let pushed = next(&mut follower).await.unwrap();
    assert_eq!(pushed["topic"], TOPIC);
    assert_eq!(pushed["data"]["lines"]["orchestrated"], true);
    assert_eq!(
        pushed["data"]["lines"]["lines"][0]["item"]["state"],
        "ready"
    );
    assert!(pushed["version"].as_u64() > first["version"].as_u64());
    assert_ne!(
        pushed["data"]["lines"]["version"],
        first["data"]["lines"]["version"]
    );

    // A reconnect that has seen this version gets nothing until something changes.
    let mut resumed = tokio_tungstenite::connect_async(scoped(&id))
        .await
        .unwrap()
        .0;
    send(
        &mut resumed,
        json!({"type":"hello","protocol":1,"resume":null,"topics":[TOPIC, "marks"],"seen":{TOPIC: pushed["version"]}}),
    )
    .await;
    assert_eq!(next(&mut resumed).await.unwrap()["type"], "welcome");
    state
        .realtime()
        .publish_latest(ChannelName::Tickets, "marks", json!("after-resume"));
    assert_eq!(next(&mut resumed).await.unwrap()["topic"], "marks");
    assert_eq!(next(&mut follower).await.unwrap()["topic"], "marks");
    // A reconnect with an older version gets the current one again.
    let mut behind = tokio_tungstenite::connect_async(scoped(&id))
        .await
        .unwrap()
        .0;
    send(
        &mut behind,
        json!({"type":"hello","protocol":1,"resume":null,"topics":[TOPIC],"seen":{TOPIC: first["version"]}}),
    )
    .await;
    assert_eq!(next(&mut behind).await.unwrap()["type"], "welcome");
    let replay = next(&mut behind).await.unwrap();
    assert_eq!(replay["topic"], TOPIC);
    assert_eq!(replay["version"], pushed["version"]);

    // The long-poll fallback has the same scope: the handshake advertises and replays the lines.
    let (status, reply) =
        tickets_poll(addr, &format!("protocol=1&checkout={id}&topic={TOPIC}")).await;
    assert_eq!(status, 200);
    assert_eq!(reply["available_topics"], available);
    assert_eq!(reply["latest"][0]["topic"], TOPIC);
    assert_eq!(reply["latest"][0]["version"], pushed["version"]);
    let (_, forged) = tickets_poll(addr, &format!("protocol=1&topic={TOPIC}&topic=*")).await;
    assert!(forged.get("available_topics").is_none());
    assert!(
        forged["latest"]
            .as_array()
            .unwrap()
            .iter()
            .all(|latest| latest["topic"] == "marks"),
        "{forged}"
    );

    // Empty, then refilled: each change arrives in order.
    push(2, Vec::new()).await;
    let emptied = next(&mut follower).await.unwrap();
    assert_eq!(emptied["data"]["lines"]["lines"], json!([]));
    assert_eq!(emptied["data"]["lines"]["orchestrated"], false);
    let epoch = reply["epoch"].as_str().unwrap();
    let (_, held) = tickets_poll(
        addr,
        &format!(
            "protocol=1&checkout={id}&epoch={epoch}&after={}&topic={TOPIC}&seen={}:{TOPIC}&wait_ms=300",
            reply["seq"], emptied["version"]
        ),
    )
    .await;
    assert_eq!(
        held["latest"],
        json!([]),
        "a poll that saw the version waits"
    );
    push(3, vec![pushed_line(&connection, "ticket-2", "running")]).await;
    let refilled = next(&mut follower).await.unwrap();
    assert_eq!(
        refilled["data"]["lines"]["lines"][0]["item"]["target"]["native_id"],
        "ticket-2"
    );
    assert!(refilled["version"].as_u64() > emptied["version"].as_u64());

    // A remote checkout bound here is named by its topic; its reader answers from this machine.
    let remote = "orchestration_remote_target_lines:01ARZ3NDEKTSV4RRFFQ69G5FAV:peer-0123456789ab";
    send(&mut follower, json!({"type":"subscribe","topics":[remote]})).await;
    let remote_lines = next(&mut follower).await.unwrap();
    assert_eq!(remote_lines["topic"], remote);
    assert_eq!(remote_lines["data"]["lines"]["orchestrated"], false);

    // Once every follower and poll has gone, the readers stop: a change publishes nothing.
    for mut socket in [unscoped, wildcard, follower, resumed, behind, host] {
        socket.close(None).await.unwrap();
    }
    // HS2-A63F2P: wait for the state, never a guessed delay. The poll linger lapses, then the
    // producer's next recheck cancels both readers and forgets their values in one step.
    let remote_private = format!("\0{remote}");
    eventually(|| {
        let realtime = state.realtime();
        !realtime.wanted(ChannelName::Tickets, &private)
            && realtime
                .latest_version(ChannelName::Tickets, &private)
                .is_none()
            && realtime
                .latest_version(ChannelName::Tickets, &remote_private)
                .is_none()
    })
    .await;
    let before = state
        .realtime()
        .publish_latest(ChannelName::Tickets, "marks", json!("before"));
    push(4, vec![pushed_line(&connection, "ticket-3", "ready")]).await;
    // A follower returning restarts a reader, whose first value is the next version: the
    // stopped reader published nothing for the change.
    let mut returned = tokio_tungstenite::connect_async(scoped(&id))
        .await
        .unwrap()
        .0;
    hello(&mut returned, None, &[TOPIC]).await;
    let restarted = next(&mut returned).await.unwrap();
    assert_eq!(restarted["topic"], TOPIC);
    assert_eq!(
        restarted["data"]["lines"]["lines"][0]["item"]["target"]["native_id"],
        "ticket-3"
    );
    assert_eq!(
        restarted["version"],
        before + 1,
        "no reader published after its demand left"
    );
    returned.close(None).await.unwrap();
}

/// HS2-MA5VQA: the orchestration timeline follows the verified checkout on the `tickets`
/// channel, over the socket and the long-poll fallback, and stops being wanted without followers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_ma5vqa_orchestration_timeline_is_a_checkout_scoped_latest_value() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(dir.path().join("home/checkouts.json"))
        .register(&project, None, None, vec![dir.path().join("store")])
        .unwrap()
        .id;
    let scoped = |id: &str| format!("ws://{addr}/rt/tickets/ws?secret={SECRET}&checkout={id}");
    let private = format!("\0orchestration_timeline:{checkout}");
    let realtime = state.realtime();

    // Unscoped, wildcard and unknown-checkout followers are offered nothing private.
    let mut unscoped = connect(addr, "tickets").await;
    let welcome = hello(&mut unscoped, None, &["orchestration_timeline", "*"]).await;
    assert!(welcome.get("available_topics").is_none());
    let mut unknown = tokio_tungstenite::connect_async(scoped("synthetic-missing-0000"))
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut unknown, None, &["orchestration_timeline", "marks"]).await;
    assert!(welcome.get("available_topics").is_none());
    assert!(!realtime.wanted(ChannelName::Tickets, &private));

    // The exact checkout gets the current timeline at once.
    let mut follower = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut follower, None, &["orchestration_timeline", "marks"]).await;
    // HS2-PYP3P1's verified checkout scope offers the timeline beside the target lines.
    let available = json!([
        "orchestration_target_lines",
        "orchestration_remote_target_lines",
        "orchestration_timeline",
        "orchestration_run_events",
        "checkout_workers"
    ]);
    assert_eq!(welcome["available_topics"], available);
    let first = next(&mut follower).await.unwrap();
    assert_eq!(first["type"], "latest");
    assert_eq!(first["topic"], "orchestration_timeline");
    assert_eq!(first["data"]["state"], "ready");
    assert_eq!(first["data"]["timeline"]["phase"], "no_projects");
    assert!(realtime.wanted(ChannelName::Tickets, &private));

    // A change the timeline shows arrives as its next latest value, to that follower only.
    let (status, _) = http_json(
        "POST",
        &format!("http://{addr}/checkouts/{checkout}/orchestration/targets"),
        Some(json!({"target_id":"01ARZ3NDEKTSV4RRFFQ69G5FS1","label":"Self","expected_revision":null})),
    )
    .await;
    assert_eq!(status, 200);
    let changed = until(&mut follower, |message| {
        message["topic"] == "orchestration_timeline"
    })
    .await
    .pop()
    .unwrap();
    assert_eq!(changed["data"]["timeline"]["phase"], "no_plan");
    assert_ne!(
        changed["data"]["timeline"]["version"],
        first["data"]["timeline"]["version"]
    );
    realtime.publish_latest(ChannelName::Tickets, "marks", json!("after-change"));
    for message in until(&mut unscoped, |message| message["topic"] == "marks").await {
        assert_ne!(message["topic"], "orchestration_timeline", "{message}");
        assert!(!message.to_string().contains("no_plan"), "{message}");
    }
    for message in until(&mut unknown, |message| message["topic"] == "marks").await {
        assert_ne!(message["topic"], "orchestration_timeline", "{message}");
    }

    // A reconnect that has seen the current version gets no resend; a quiet socket stays quiet.
    let version = changed["version"].as_u64().unwrap();
    follower.close(None).await.unwrap();
    let mut again = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    let marks_version = realtime.publish_latest(ChannelName::Tickets, "marks", json!("seen"));
    send(
        &mut again,
        json!({"type":"hello","protocol":1,"resume":null,"topics":["orchestration_timeline","marks"],
            "seen":{"orchestration_timeline":version,"marks":marks_version}}),
    )
    .await;
    assert_eq!(next(&mut again).await.unwrap()["type"], "welcome");
    realtime.publish_latest(ChannelName::Tickets, "marks", json!("quiet"));
    let marks = next(&mut again).await.unwrap();
    assert_eq!(marks["data"], "quiet", "only the unseen marker: {marks}");

    // The long-poll fallback has the same scope and semantics.
    let (status, reply) = tickets_poll(
        addr,
        &format!("protocol=1&checkout={checkout}&topic=orchestration_timeline"),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(reply["available_topics"], available);
    assert_eq!(reply["latest"][0]["topic"], "orchestration_timeline");
    assert_eq!(reply["latest"][0]["data"]["timeline"]["phase"], "no_plan");
    let (_, forged) = tickets_poll(
        addr,
        &format!("protocol=1&checkout={checkout}&checkout={checkout}&topic=orchestration_timeline"),
    )
    .await;
    assert!(forged.get("available_topics").is_none());
    assert_eq!(forged["latest"], json!([]));
    let (_, unscoped_poll) =
        tickets_poll(addr, "protocol=1&topic=orchestration_timeline&topic=*").await;
    assert!(
        !unscoped_poll.to_string().contains("no_plan"),
        "{unscoped_poll}"
    );

    // Without followers the private topic stops being wanted once the poll linger passes.
    again.close(None).await.unwrap();
    let settled = async {
        while realtime.wanted(ChannelName::Tickets, &private) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), settled)
        .await
        .expect("the timeline stops being wanted");
}

/// Record one synthetic `lease` run event for `run` in `owner`'s journal under `home`.
fn record_run_event(home: &Path, owner: &str, run: &str) {
    use hotsheet_ticketing::orchestration::{
        RunEvent, RunEventJournal, RunEventKind, RunEventSource,
    };
    RunEventJournal::new(home, owner)
        .unwrap()
        .record(RunEvent {
            at_ms: 1,
            run_id: Some(run.to_owned()),
            step_id: None,
            kind: RunEventKind::Lease,
            source: RunEventSource::Orchestrator,
            state: None,
            reason: None,
            actor_id: None,
            dedupe: None,
            gate_id: None,
            gate_state: None,
        })
        .unwrap();
}

/// The next `orchestration_run_events` event or latest value (or a reset), skipping other traffic.
async fn next_run_events(socket: &mut Socket) -> Value {
    until(socket, |message| {
        message["topic"] == "orchestration_run_events" || message["type"] == "reset"
    })
    .await
    .pop()
    .unwrap()
}

/// HS2-MV2YGD: the orchestration run events follow the verified checkout on the `tickets`
/// channel as ordered must-deliver events, with the journal head as the topic's latest value.
/// A reconnect resends what it missed from its cursor, a stale cursor resets, and the reader runs
/// only while someone follows, over the socket and the long-poll fallback.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_mv2ygd_run_events_are_checkout_scoped_must_deliver_events() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    const TOPIC: &str = "orchestration_run_events";
    let (dir, state, addr) = serve(Duration::from_secs(60)).await;
    let home = dir.path().join("home");
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![dir.path().join("store")])
        .unwrap()
        .id;
    let scoped = |id: &str| format!("ws://{addr}/rt/tickets/ws?secret={SECRET}&checkout={id}");
    let private = format!("\0{TOPIC}:{checkout}");
    let realtime = state.realtime();
    let available = json!([
        "orchestration_target_lines",
        "orchestration_remote_target_lines",
        "orchestration_timeline",
        TOPIC,
        "checkout_workers"
    ]);
    // An event recorded before anyone follows is history: the follower reads it over HTTP.
    record_run_event(&home, &checkout, "01ARZ3NDEKTSV4RRFFQ69G5FR1");

    // Unscoped, wildcard, forged and unknown-checkout followers are offered nothing private.
    let mut unscoped = connect(addr, "tickets").await;
    let welcome = hello(&mut unscoped, None, &[TOPIC, "*", "orchestration_*"]).await;
    assert!(welcome.get("available_topics").is_none());
    for refused in [
        scoped("synthetic-missing-0000"),
        format!(
            "ws://{addr}/rt/tickets/ws?secret={SECRET}&checkout={checkout}&checkout={checkout}"
        ),
    ] {
        let mut socket = tokio_tungstenite::connect_async(refused).await.unwrap().0;
        let welcome = hello(&mut socket, None, &[TOPIC]).await;
        assert!(welcome.get("available_topics").is_none());
    }
    assert!(!realtime.wanted(ChannelName::Tickets, &private));

    // The exact checkout is told the journal head at once, without the history before it.
    let mut follower = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    let welcome = hello(&mut follower, None, &[TOPIC, "marks"]).await;
    assert_eq!(welcome["available_topics"], available);
    let head = next_run_events(&mut follower).await;
    assert_eq!(head["type"], "latest", "{head}");
    assert_eq!(head["data"], json!({"state": "ready", "cursor": 1}));
    assert!(realtime.wanted(ChannelName::Tickets, &private));

    // A burst of events arrives in journal order, each once, then the new head.
    for run in [
        "01ARZ3NDEKTSV4RRFFQ69G5FR1",
        "01ARZ3NDEKTSV4RRFFQ69G5FR2",
        "01ARZ3NDEKTSV4RRFFQ69G5FR1",
    ] {
        record_run_event(&home, &checkout, run);
    }
    let mut events = Vec::new();
    let mut last_head = 1;
    while last_head < 4 {
        let message = next_run_events(&mut follower).await;
        if message["type"] == "event" {
            events.push(message);
        } else {
            assert_eq!(message["type"], "latest", "{message}");
            last_head = message["data"]["cursor"].as_u64().unwrap();
        }
    }
    let cursors: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event["data"]["after"].clone(),
                event["data"]["cursor"].clone(),
            )
        })
        .collect();
    assert_eq!(
        cursors,
        vec![
            (json!(1), json!(2)),
            (json!(2), json!(3)),
            (json!(3), json!(4))
        ]
    );
    assert_eq!(
        events[1]["data"]["event"]["run_id"],
        "01ARZ3NDEKTSV4RRFFQ69G5FR2"
    );
    assert_eq!(events[1]["data"]["event"]["kind"], "lease");
    let seqs: Vec<u64> = events
        .iter()
        .map(|event| event["seq"].as_u64().unwrap())
        .collect();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "{seqs:?}");
    // Nobody else saw them.
    realtime.publish_latest(ChannelName::Tickets, "marks", json!("after-events"));
    for message in until(&mut unscoped, |message| message["topic"] == "marks").await {
        assert_ne!(message["topic"], TOPIC, "{message}");
        assert!(
            !message.to_string().contains("01ARZ3NDEKTSV4RRFFQ69G5FR2"),
            "{message}"
        );
    }

    // A reconnect resumes from its cursor: an event recorded while it was away is resent, in
    // order, while another follower keeps the reader running.
    let epoch = welcome["epoch"].as_str().unwrap().to_owned();
    let seen_seq = *seqs.last().unwrap();
    let mut keeper = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    hello(&mut keeper, None, &[TOPIC]).await;
    assert_eq!(next_run_events(&mut keeper).await["data"]["cursor"], 4);
    follower.close(None).await.unwrap();
    record_run_event(&home, &checkout, "01ARZ3NDEKTSV4RRFFQ69G5FR3");
    let missed = next_run_events(&mut keeper).await;
    assert_eq!(missed["data"]["cursor"], 5, "{missed}");
    let mut resumed = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    hello(&mut resumed, Some((&epoch, seen_seq)), &[TOPIC]).await;
    let resent = next_run_events(&mut resumed).await;
    assert_eq!(resent["type"], "event", "{resent}");
    assert_eq!(resent["seq"], missed["seq"]);
    assert_eq!(
        resent["data"]["event"]["run_id"],
        "01ARZ3NDEKTSV4RRFFQ69G5FR3"
    );

    // A cursor from another server run resets; the head is sent again so the client re-reads.
    let mut stale = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    hello(
        &mut stale,
        Some(("01ARZ3NDEKTSV4RRFFQ69G5FAV", 1)),
        &[TOPIC],
    )
    .await;
    let reset = next(&mut stale).await.unwrap();
    assert_eq!(reset["type"], "reset", "{reset}");
    let again = next_run_events(&mut stale).await;
    assert_eq!(again["type"], "latest");
    assert_eq!(again["data"]["cursor"], 5);

    // The long-poll fallback has the same scope and semantics.
    let (status, reply) = tickets_poll(
        addr,
        &format!("protocol=1&checkout={checkout}&topic={TOPIC}"),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(reply["available_topics"], available);
    assert_eq!(reply["latest"][0]["topic"], TOPIC);
    assert_eq!(reply["latest"][0]["data"]["cursor"], 5);
    let (poll_epoch, poll_seq, head_version) = (
        reply["epoch"].as_str().unwrap().to_owned(),
        reply["seq"].as_u64().unwrap(),
        reply["latest"][0]["version"].as_u64().unwrap(),
    );
    let query = format!(
        "protocol=1&checkout={checkout}&topic={TOPIC}&epoch={poll_epoch}&after={poll_seq}&wait_ms=10000&seen={head_version}:{TOPIC}"
    );
    let waiting = tokio::spawn(async move { tickets_poll(addr, &query).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    record_run_event(&home, &checkout, "01ARZ3NDEKTSV4RRFFQ69G5FR4");
    let (status, woke) = waiting.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(woke["events"][0]["topic"], TOPIC, "{woke}");
    assert_eq!(
        woke["events"][0]["data"]["event"]["run_id"],
        "01ARZ3NDEKTSV4RRFFQ69G5FR4"
    );
    let (_, forged) = tickets_poll(
        addr,
        &format!(
            "protocol=1&checkout={checkout}&checkout={checkout}&topic={TOPIC}&epoch={poll_epoch}&after={poll_seq}&wait_ms=0"
        ),
    )
    .await;
    assert!(forged.get("available_topics").is_none());
    assert_eq!(forged["events"], json!([]), "{forged}");
    assert_eq!(forged["latest"], json!([]));

    // Without followers the reader stops and its head is forgotten.
    for socket in [&mut keeper, &mut resumed, &mut stale] {
        socket.close(None).await.unwrap();
    }
    let settled = async {
        while realtime.wanted(ChannelName::Tickets, &private) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(15), settled)
        .await
        .expect("the run events stop being wanted");
    // An event recorded with nobody following is history again; a new follower starts from the
    // head and then gets the next event live.
    record_run_event(&home, &checkout, "01ARZ3NDEKTSV4RRFFQ69G5FR5");
    let mut refill = tokio_tungstenite::connect_async(scoped(&checkout))
        .await
        .unwrap()
        .0;
    hello(&mut refill, None, &[TOPIC]).await;
    let head = next_run_events(&mut refill).await;
    assert_eq!(
        head["data"],
        json!({"state": "ready", "cursor": 7}),
        "{head}"
    );
    record_run_event(&home, &checkout, "01ARZ3NDEKTSV4RRFFQ69G5FR6");
    let live = next_run_events(&mut refill).await;
    assert_eq!(live["type"], "event", "{live}");
    assert_eq!(live["data"]["after"], 7);
    assert_eq!(
        live["data"]["event"]["run_id"],
        "01ARZ3NDEKTSV4RRFFQ69G5FR6"
    );
}
