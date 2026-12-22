//! HS2-BR4TFX: the checkout-scoped `tickets` channel over a real TCP listener (docs/40 §40.15).
//! Two checkouts with their own linked Git stores, followed under the native secret, a paired
//! bearer and a browser cookie session. Each scoped follower receives only its checkout's store
//! events, live and on replay, and an invalid, ambiguous, unknown or stale scope fails closed.
//! The presence lease and the watcher witness are in-crate (`realtime/checkout_scope_tests.rs`,
//! `watcher.rs`). Synthetic data only.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures_util::{SinkExt, StreamExt};
use hotsheet_server::realtime::Realtime;
use hotsheet_server::{AppState, app};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

const SECRET: &str = "synthetic-checkout-scope-secret";
const ORIGIN: &str = "http://localhost:4175";
const BOUND: Duration = Duration::from_secs(20);

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    /// The served state, for waiting on channel demand instead of sleeping.
    state: AppState,
    router: axum::Router,
    addr: std::net::SocketAddr,
    /// Checkout A links the server's own store, checkout B a second store.
    a: String,
    b: String,
    store_a: String,
    store_b: PathBuf,
    store_b_id: String,
}

fn git_project(root: &Path) {
    std::fs::create_dir(root).unwrap();
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q"])
            .arg(root)
            .status()
            .unwrap()
            .success()
    );
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let store_a_root = dir.path().join("store-a");
    let store_a = FsStore::init_git(&store_a_root, &StoreMetadata::new("SYA")).unwrap();
    let store_a_id = hotsheet_ticketing::git_connection_id(&store_a);
    let store_b = dir.path().join("store-b");
    let store_b_id = hotsheet_ticketing::git_connection_id(
        &FsStore::init_git(&store_b, &StoreMetadata::new("SYB")).unwrap(),
    );
    let state = AppState::new(store_a, SECRET.into())
        .unwrap()
        .with_machine_home(home.clone())
        .with_remote_auth(home.join("remote-auth.json"))
        .unwrap()
        .with_realtime(Realtime::with_heartbeat(Duration::from_secs(60)));
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let (project_a, project_b) = (dir.path().join("project-a"), dir.path().join("project-b"));
    git_project(&project_a);
    git_project(&project_b);
    let a = registry
        .register(&project_a, None, None, vec![store_a_root])
        .unwrap()
        .id;
    let b = registry
        .register(&project_b, None, None, vec![store_b.clone()])
        .unwrap()
        .id;
    let router = app(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = app(state.clone());
    tokio::spawn(async move {
        axum::serve(
            listener,
            served.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Fixture {
        _dir: dir,
        home,
        state,
        router,
        addr,
        a,
        b,
        store_a: store_a_id,
        store_b,
        store_b_id,
    }
}

/// A caller's credential: the machine secret, a paired bearer, or a browser cookie session.
#[derive(Clone)]
enum Principal {
    Native,
    Bearer(SecretString),
    Cookie {
        cookie: SecretString,
        csrf: SecretString,
    },
}

impl Principal {
    fn apply(&self, headers: &mut axum::http::HeaderMap) {
        match self {
            Self::Native => {
                headers.insert("x-hotsheet-secret", SECRET.parse().unwrap());
            }
            Self::Bearer(token) => {
                let mut value =
                    header::HeaderValue::from_str(&format!("Bearer {}", token.expose())).unwrap();
                value.set_sensitive(true);
                headers.insert(header::AUTHORIZATION, value);
            }
            Self::Cookie { cookie, csrf } => {
                headers.insert(header::ORIGIN, ORIGIN.parse().unwrap());
                let mut value = header::HeaderValue::from_str(&format!(
                    "{}; hs2_remote_csrf={}",
                    cookie.expose(),
                    csrf.expose()
                ))
                .unwrap();
                value.set_sensitive(true);
                headers.insert(header::COOKIE, value);
            }
        }
    }
}

async fn call(
    router: &axum::Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    principal: &Principal,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(path);
    principal.apply(request.headers_mut().unwrap());
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
        None => request.body(Body::empty()).unwrap(),
    };
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Pair a browser device and approve it; returns its session cookie, CSRF token and id.
async fn pair(router: &axum::Router, label: &str) -> (String, String, String) {
    let browser = |method: &str, path: &str, body: Value, owner: bool| {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json");
        if owner {
            request = request.header("x-hotsheet-secret", SECRET);
        }
        request.body(Body::from(body.to_string())).unwrap()
    };
    let response = router
        .clone()
        .oneshot(browser(
            "POST",
            "/remote-auth/pair",
            json!({"label": label}),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let pairing: Value =
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let approved = router
        .clone()
        .oneshot(browser(
            "POST",
            "/remote-auth/owner/approve",
            json!({"id": pairing["id"], "role": "read_write"}),
            true,
        ))
        .await
        .unwrap();
    assert_eq!(approved.status(), StatusCode::NO_CONTENT);
    let redeemed = router
        .clone()
        .oneshot(browser(
            "POST",
            "/remote-auth/redeem",
            json!({"id": pairing["id"], "challenge": pairing["challenge"]}),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(redeemed.status(), StatusCode::OK);
    let cookies: Vec<String> = redeemed
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| {
            value
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    let device: Value =
        serde_json::from_slice(&redeemed.into_body().collect().await.unwrap().to_bytes()).unwrap();
    (
        cookies[0].clone(),
        cookies[1].split_once('=').unwrap().1.to_owned(),
        device["id"].as_str().unwrap().to_owned(),
    )
}

fn scope_query(checkout: &str, client: &str) -> String {
    format!("scope=checkout&checkout={checkout}&client={client}")
}

async fn open(
    fixture: &Fixture,
    query: &str,
    principal: &Principal,
) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
    let mut upgrade = format!("ws://{}/rt/tickets/ws?{query}", fixture.addr)
        .into_client_request()
        .unwrap();
    principal.apply(upgrade.headers_mut());
    tokio_tungstenite::connect_async(upgrade)
        .await
        .map(|(socket, _)| socket)
}

fn refused_status(error: &tokio_tungstenite::tungstenite::Error) -> u16 {
    match error {
        tokio_tungstenite::tungstenite::Error::Http(response) => response.status().as_u16(),
        other => panic!("expected an HTTP refusal, got {other}"),
    }
}

async fn next(socket: &mut Socket) -> Option<Value> {
    loop {
        let frame = tokio::time::timeout(BOUND, socket.next())
            .await
            .expect("a frame in time")?;
        match frame.ok()? {
            Message::Text(text) => return Some(serde_json::from_str(&text).unwrap()),
            Message::Close(frame) => {
                return Some(json!({
                    "type": "closed",
                    "reason": frame.map(|frame| frame.reason.to_string()),
                }));
            }
            _ => {}
        }
    }
}

async fn hello(socket: &mut Socket, resume: Option<(&str, u64)>) -> Value {
    let resume = resume.map(|(epoch, after)| json!({"epoch": epoch, "after": after}));
    socket
        .send(Message::Text(
            json!({"type": "hello", "protocol": 1, "resume": resume, "topics": ["store:*"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let welcome = next(socket).await.unwrap();
    assert_eq!(welcome["type"], "welcome", "{welcome}");
    welcome
}

/// Every `created` event up to the `count`th whose slug starts with `slug_prefix`.
async fn created_until(socket: &mut Socket, slug_prefix: &str, count: usize) -> Vec<Value> {
    let mut created = Vec::new();
    let mut matched = 0;
    while matched < count {
        let message = next(socket).await.expect("socket open");
        assert_ne!(message["type"], "closed", "{message}");
        if message["type"] == "event" && message["data"]["kind"] == "created" {
            if message["data"]["slug"]
                .as_str()
                .unwrap_or_default()
                .starts_with(slug_prefix)
            {
                matched += 1;
            }
            created.push(message);
        }
    }
    created
}

async fn create(fixture: &Fixture, checkout: &str, title: &str) -> String {
    let (status, ticket) = call(
        &fixture.router,
        "POST",
        &format!("/checkouts/{checkout}/tickets"),
        Some(json!({"title": title})),
        &Principal::Native,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    ticket["slug"].as_str().unwrap().to_owned()
}

fn stores(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| event["data"]["store"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_br4tfx_each_principal_follows_only_its_checkouts_stores_live_and_on_replay() {
    let fixture = fixture().await;
    let router = &fixture.router;
    let (cookie, csrf, _) = pair(router, "Synthetic tablet").await;
    let (bearer_cookie, _, _) = pair(router, "Synthetic machine").await;
    let cookie_principal = Principal::Cookie {
        cookie: cookie.into(),
        csrf: csrf.into(),
    };
    let bearer = Principal::Bearer(bearer_cookie.split_once('=').unwrap().1.into());

    // The native client and the cookie session follow A; the paired bearer follows B; an
    // unscoped native follower is the control that sees both.
    let mut native_a = open(
        &fixture,
        &format!("secret={SECRET}&{}", scope_query(&fixture.a, "tab-native")),
        &Principal::Native,
    )
    .await
    .unwrap();
    let welcome = hello(&mut native_a, None).await;
    assert_eq!(welcome["checkout_scope"], fixture.a.as_str());
    let epoch = welcome["epoch"].as_str().unwrap().to_owned();
    let start = welcome["seq"].as_u64().unwrap();
    let mut cookie_a = open(
        &fixture,
        &scope_query(&fixture.a, "tab-cookie"),
        &cookie_principal,
    )
    .await
    .unwrap();
    assert_eq!(
        hello(&mut cookie_a, None).await["checkout_scope"],
        fixture.a.as_str()
    );
    let mut bearer_b = open(&fixture, &scope_query(&fixture.b, "tab-bearer"), &bearer)
        .await
        .unwrap();
    assert_eq!(
        hello(&mut bearer_b, None).await["checkout_scope"],
        fixture.b.as_str()
    );
    let mut unscoped = open(&fixture, &format!("secret={SECRET}"), &Principal::Native)
        .await
        .unwrap();
    assert!(
        hello(&mut unscoped, None)
            .await
            .get("checkout_scope")
            .is_none()
    );

    create(&fixture, &fixture.b, "Synthetic B one").await;
    create(&fixture, &fixture.a, "Synthetic A one").await;
    create(&fixture, &fixture.b, "Synthetic B two").await;
    create(&fixture, &fixture.a, "Synthetic A two").await;

    for socket in [&mut native_a, &mut cookie_a] {
        let created = created_until(socket, "SYA-", 2).await;
        assert_eq!(
            stores(&created),
            [fixture.store_a.as_str(); 2],
            "{created:?}"
        );
    }
    let created = created_until(&mut bearer_b, "SYB-", 2).await;
    assert_eq!(
        stores(&created),
        [fixture.store_b_id.as_str(); 2],
        "{created:?}"
    );
    let created = created_until(&mut unscoped, "SYA-", 2).await;
    assert_eq!(created.len(), 4, "the unscoped control sees both stores");

    // Replay from the cursor before the writes resends only checkout A's store events.
    let mut replay = open(
        &fixture,
        &scope_query(&fixture.a, "tab-cookie"),
        &cookie_principal,
    )
    .await
    .unwrap();
    hello(&mut replay, Some((&epoch, start))).await;
    let created = created_until(&mut replay, "SYA-", 2).await;
    assert_eq!(
        stores(&created),
        [fixture.store_a.as_str(); 2],
        "{created:?}"
    );

    // The long poll has the same scope for each principal, from the same cursor.
    for (principal, checkout, expected) in [
        (&Principal::Native, &fixture.a, &fixture.store_a),
        (&cookie_principal, &fixture.a, &fixture.store_a),
        (&bearer, &fixture.b, &fixture.store_b_id),
    ] {
        let (status, reply) = call(
            router,
            "GET",
            &format!(
                "/rt/tickets/poll?protocol=1&{}&topic=store:*&epoch={epoch}&after={start}&wait_ms=0",
                scope_query(checkout, "tab-poll")
            ),
            None,
            principal,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(reply["checkout_scope"], checkout.as_str());
        let created: Vec<Value> = reply["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["data"]["kind"] == "created")
            .cloned()
            .collect();
        assert_eq!(stores(&created), [expected.as_str(); 2], "{reply}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_br4tfx_invalid_ambiguous_and_unknown_scopes_fail_closed() {
    let fixture = fixture().await;
    let secret = format!("secret={SECRET}");
    for (query, status) in [
        (format!("{secret}&scope=checkout&client=tab"), 400),
        (
            format!("{secret}&scope=checkout&checkout={}", fixture.a),
            400,
        ),
        (
            format!(
                "{secret}&scope=checkout&checkout={}&checkout={}&client=tab",
                fixture.a, fixture.b
            ),
            400,
        ),
        (
            format!(
                "{secret}&scope=checkout&checkout={}&client=tab&client=other",
                fixture.a
            ),
            400,
        ),
        (
            format!("{secret}&scope=store&checkout={}&client=tab", fixture.a),
            400,
        ),
        (
            format!("{secret}&scope=checkout&checkout=synthetic-unregistered&client=tab"),
            404,
        ),
    ] {
        let error = open(&fixture, &query, &Principal::Native)
            .await
            .expect_err(&query);
        assert_eq!(refused_status(&error), status, "{query}");
        let (code, reply) = call(
            &fixture.router,
            "GET",
            &format!("/rt/tickets/poll?protocol=1&topic=store:*&{query}"),
            None,
            &Principal::Native,
        )
        .await;
        assert_eq!(code.as_u16(), status, "{query}: {reply}");
    }
    // Another channel never takes a checkout scope.
    let error = open_channel(
        &fixture,
        "host",
        &format!("{secret}&{}", scope_query(&fixture.a, "tab")),
    )
    .await;
    assert_eq!(refused_status(&error), 400);
    // An unauthenticated scoped request is refused like any other.
    let error = open_channel(&fixture, "tickets", &scope_query(&fixture.a, "tab")).await;
    assert_eq!(refused_status(&error), 401);
}

async fn open_channel(
    fixture: &Fixture,
    channel: &str,
    query: &str,
) -> tokio_tungstenite::tungstenite::Error {
    tokio_tungstenite::connect_async(format!("ws://{}/rt/{channel}/ws?{query}", fixture.addr))
        .await
        .err()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_br4tfx_relink_stale_checkout_and_revocation_apply_before_the_next_delivery() {
    let fixture = fixture().await;
    let router = &fixture.router;
    let registry = CheckoutRegistry::new(fixture.home.join("checkouts.json"));
    let (cookie, csrf, device) = pair(router, "Synthetic tablet").await;
    let cookie_principal = Principal::Cookie {
        cookie: cookie.into(),
        csrf: csrf.into(),
    };
    let mut socket = open(
        &fixture,
        &format!("secret={SECRET}&{}", scope_query(&fixture.a, "tab")),
        &Principal::Native,
    )
    .await
    .unwrap();
    hello(&mut socket, None).await;
    let mut remote = open(
        &fixture,
        &scope_query(&fixture.a, "tab-remote"),
        &cookie_principal,
    )
    .await
    .unwrap();
    hello(&mut remote, None).await;

    // Linking B's store to A delivers its events to A's scope at once.
    registry
        .add_source(&fixture.a, TicketSource::git(&fixture.store_b), false)
        .unwrap();
    create(&fixture, &fixture.b, "Synthetic B linked").await;
    let created = created_until(&mut socket, "SYB-", 1).await;
    assert_eq!(stores(&created), [fixture.store_b_id.as_str()]);

    // Unlinking it withholds them again: the next delivered event is A's own.
    registry
        .remove_source(&fixture.a, &fixture.store_b_id)
        .unwrap();
    create(&fixture, &fixture.b, "Synthetic B unlinked").await;
    create(&fixture, &fixture.a, "Synthetic A after unlink").await;
    let created = created_until(&mut socket, "SYA-", 1).await;
    assert_eq!(stores(&created), [fixture.store_a.as_str()], "{created:?}");

    // Revoking the cookie session ends its scoped socket and refuses its poll.
    let (status, _) = call(
        router,
        "DELETE",
        &format!("/remote-auth/owner/devices/{device}"),
        None,
        &Principal::Native,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Frames delivered before the revocation may still be queued; the socket then closes.
    while let Some(message) = next(&mut remote).await {
        if message["type"] == "closed" {
            break;
        }
    }
    let (status, _) = call(
        router,
        "GET",
        &format!(
            "/rt/tickets/poll?protocol=1&topic=store:*&{}",
            scope_query(&fixture.a, "tab-remote")
        ),
        None,
        &cookie_principal,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A checkout that is no longer registered ends the scoped socket before its next store
    // event, and a new scope naming it is refused.
    let path = fixture.home.join("checkouts.json");
    let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    file["checkouts"]
        .as_array_mut()
        .unwrap()
        .retain(|checkout| checkout["id"] != fixture.a.as_str());
    std::fs::write(&path, serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    create(&fixture, &fixture.b, "Synthetic B after removal").await;
    loop {
        let message = next(&mut socket).await.expect("a close frame");
        if message["type"] == "closed" {
            assert_eq!(message["reason"], "checkout scope is stale");
            break;
        }
        assert_ne!(message["data"]["kind"], "created", "{message}");
    }
    let (status, _) = call(
        router,
        "GET",
        &format!(
            "/rt/tickets/poll?protocol=1&topic=store:*&{}",
            scope_query(&fixture.a, "tab")
        ),
        None,
        &Principal::Native,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// HS2-44YMZ1: a scoped ticket event names the change ring's epoch and cursor, live and on a
/// resumed replay. HS2-WFNQKA: the ring position comes from the scoped channel's own reply and
/// ring replay, now that the legacy change stream is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_44ymz1_scoped_ticket_events_name_the_ring_cursor_live_and_on_replay() {
    let fixture = fixture().await;
    let router = &fixture.router;
    let scoped_poll = |extra: &str| {
        format!(
            "/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0&{}{extra}",
            scope_query(&fixture.a, "tab-ledger")
        )
    };
    let (status, handshake) = call(router, "GET", &scoped_poll(""), None, &Principal::Native).await;
    assert_eq!(status, StatusCode::OK, "{handshake}");
    let ring_epoch = handshake["change_ring"]["epoch"]
        .as_str()
        .unwrap()
        .to_owned();
    let since = handshake["change_ring"]["cursor"].as_u64().unwrap();

    let query = format!("secret={SECRET}&{}", scope_query(&fixture.a, "tab-ledger"));
    let mut socket = open(&fixture, &query, &Principal::Native).await.unwrap();
    let welcome = hello(&mut socket, None).await;
    let epoch = welcome["epoch"].as_str().unwrap().to_owned();
    let start = welcome["seq"].as_u64().unwrap();
    let slug = create(&fixture, &fixture.a, "Synthetic ledger ticket").await;
    let live = created_until(&mut socket, "SYA-", 1).await;
    let live = live.last().unwrap();
    assert_eq!(live["data"]["slug"], slug.as_str());
    assert_eq!(live["data"]["epoch"], ring_epoch.as_str(), "{live}");
    assert!(live["data"]["cursor"].as_u64().unwrap() > since, "{live}");

    // A ring replay from the handshake's position has the same write at the same cursor.
    let (status, ring) = call(
        router,
        "GET",
        &scoped_poll(&format!("&ring_epoch={ring_epoch}&ring_after={since}")),
        None,
        &Principal::Native,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ring}");
    let ring_created = ring["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["data"]["kind"] == "created" && event["data"]["slug"] == slug.as_str())
        .unwrap_or_else(|| panic!("the ring replay has the write: {ring}"))["data"]
        .clone();
    assert_eq!(ring_created["epoch"], ring_epoch.as_str());
    assert_eq!(live["data"]["cursor"], ring_created["cursor"]);
    socket.close(None).await.unwrap();

    // A reconnect from the channel cursor resends the same ring identity.
    let mut resumed = open(&fixture, &query, &Principal::Native).await.unwrap();
    hello(&mut resumed, Some((&epoch, start))).await;
    let replayed = created_until(&mut resumed, "SYA-", 1).await;
    let replayed = replayed.last().unwrap();
    assert_eq!(replayed["data"]["slug"], slug.as_str());
    assert_eq!(replayed["data"]["epoch"], ring_epoch.as_str());
    assert_eq!(replayed["data"]["cursor"], ring_created["cursor"]);
}

/// The change cursor an authenticated read was served at (`X-Hotsheet-Change-Cursor`).
async fn read_stamp(router: &axum::Router, path: &str) -> u64 {
    let mut request = Request::builder().method("GET").uri(path);
    Principal::Native.apply(request.headers_mut().unwrap());
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.headers()["x-hotsheet-change-cursor"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_x5arxn_a_scoped_welcome_names_its_ring_position_and_replays_a_read_gap() {
    let fixture = fixture().await;
    let router = &fixture.router;
    let scope = scope_query(&fixture.a, "tab-gap");
    // A ticket read, then a write in this checkout's store and another store, before the channel
    // handshakes: the read cannot hold them and the channel will not deliver them.
    let stamp = read_stamp(router, &format!("/checkouts/{}/tickets", fixture.a)).await;
    let gap_slug = create(&fixture, &fixture.a, "Synthetic write in the read gap").await;
    create(&fixture, &fixture.b, "Synthetic write in another store").await;
    let ring_now = read_stamp(router, "/tickets").await;
    assert!(ring_now > stamp);

    let mut socket = open(
        &fixture,
        &format!("secret={SECRET}&{scope}"),
        &Principal::Native,
    )
    .await
    .unwrap();
    let welcome = hello(&mut socket, None).await;
    let ring = welcome["change_ring"].clone();
    let ring_epoch = ring["epoch"]
        .as_str()
        .expect("the scoped welcome names the ring")
        .to_owned();
    let watermark = ring["cursor"].as_u64().unwrap();
    assert!(watermark >= ring_now, "{welcome}");

    // The gap replays from the scoped channel: this checkout's write only, exactly once.
    let replay = |epoch: &str, after: u64, scoped: bool| {
        let scope = if scoped {
            format!("&{scope}")
        } else {
            String::new()
        };
        format!(
            "/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0&ring_epoch={epoch}&ring_after={after}{scope}"
        )
    };
    let native = Principal::Native;
    let (status, gap) = call(
        router,
        "GET",
        &replay(&ring_epoch, stamp, true),
        None,
        &native,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gap}");
    assert_eq!(gap["reset"], false, "{gap}");
    let events = gap["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .all(|event| event["data"]["store"] != fixture.store_b_id.as_str()),
        "{gap}"
    );
    let created: Vec<_> = events
        .iter()
        .filter(|event| event["data"]["kind"] == "created")
        .collect();
    assert_eq!(created.len(), 1, "{gap}");
    assert_eq!(created[0]["data"]["slug"], gap_slug.as_str());
    assert_eq!(created[0]["data"]["store"], fixture.store_a.as_str());
    assert_eq!(created[0]["data"]["epoch"], ring_epoch.as_str());
    let gap_cursor = created[0]["data"]["cursor"].as_u64().unwrap();
    assert!(gap_cursor > stamp && gap_cursor <= watermark);
    assert!(gap["change_ring"]["cursor"].as_u64() >= Some(watermark));
    // A read stamped at the watermark has no created ticket to replay.
    let (_, none) = call(
        router,
        "GET",
        &replay(&ring_epoch, watermark, true),
        None,
        &native,
    )
    .await;
    assert!(
        none["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["data"]["kind"] != "created"),
        "{none}"
    );

    // A write after the welcome arrives on the channel, above the watermark.
    let live_slug = create(&fixture, &fixture.a, "Synthetic write after the welcome").await;
    let live = created_until(&mut socket, "SYA-", 1).await;
    let live = live.last().unwrap();
    assert_eq!(live["data"]["slug"], live_slug.as_str());
    assert!(live["data"]["cursor"].as_u64().unwrap() > watermark);

    // Another server run's position resets; an unscoped or mixed request is refused.
    let other_run = replay("01ARZ3NDEKTSV4RRFFQ69G5FAV", stamp, true);
    let (status, other) = call(router, "GET", &other_run, None, &native).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(other["reset"], true, "{other}");
    assert_eq!(other["events"], json!([]));
    let (status, unscoped) = call(
        router,
        "GET",
        &replay(&ring_epoch, stamp, false),
        None,
        &native,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(unscoped["code"], "ring_replay_needs_checkout_scope");
    let mixed = format!(
        "{}&epoch={}&after=0",
        replay(&ring_epoch, stamp, true),
        welcome["epoch"].as_str().unwrap()
    );
    let (status, _) = call(router, "GET", &mixed, None, &native).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let half = format!("/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0&ring_after=1&{scope}");
    let (status, _) = call(router, "GET", &half, None, &native).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The scoped long poll's handshake names the ring too; unscoped connections never do.
    let now = read_stamp(router, "/tickets").await;
    let scoped_poll = format!("/rt/tickets/poll?protocol=1&topic=store:*&{scope}");
    let (_, handshake) = call(router, "GET", &scoped_poll, None, &native).await;
    assert_eq!(handshake["change_ring"]["epoch"], ring_epoch.as_str());
    assert!(
        handshake["change_ring"]["cursor"].as_u64() >= Some(now),
        "{handshake}"
    );
    let plain_poll = "/rt/tickets/poll?protocol=1&topic=store:*";
    let (_, plain) = call(router, "GET", plain_poll, None, &native).await;
    assert!(plain.get("change_ring").is_none(), "{plain}");
    let mut unscoped = open(&fixture, &format!("secret={SECRET}"), &native)
        .await
        .unwrap();
    let welcome = hello(&mut unscoped, None).await;
    assert!(welcome.get("change_ring").is_none(), "{welcome}");
}

/// One HTTP/1.1 GET over the real TCP listener under the native secret, read to its close.
async fn tcp_get(fixture: &Fixture, path: &str) -> Value {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(fixture.addr).await.unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nX-Hotsheet-Secret: {SECRET}\r\nConnection: close\r\n\r\n",
        fixture.addr
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(BOUND, stream.read_to_end(&mut raw))
        .await
        .expect("a reply in time")
        .unwrap();
    let text = String::from_utf8(raw).unwrap();
    assert_eq!(&text[9..12], "200", "{text}");
    let (head, mut body) = text.split_once("\r\n\r\n").unwrap();
    let mut plain = String::new();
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
            plain.push_str(&rest[..size]);
            body = &rest[size + 2..];
        }
    } else {
        plain.push_str(body);
    }
    serde_json::from_str(&plain).unwrap()
}

/// The mirrored `group_registry_changed` events of `reply` for `checkout`.
fn registry_changes<'a>(reply: &'a Value, checkout: &str) -> Vec<&'a Value> {
    reply["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| {
            event["data"]["kind"] == "group_registry_changed" && event["data"]["id"] == checkout
        })
        .collect()
}

/// Rename `group` in `checkout`'s registry through the HTTP API.
async fn rename_group(router: &axum::Router, checkout: &str, group: &str, to: &str) {
    let (status, body) = call(
        router,
        "POST",
        &format!("/checkouts/{checkout}/groups/rename"),
        Some(json!({"group": group, "to": to})),
        &Principal::Native,
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
}

/// HS2-TRRA7H: a group registry write reaches a checkout-scoped tickets long poll over real TCP,
/// both ways the client can learn of it. A rename between the project's group read and the
/// channel's handshake is inside the handshake's change-ring watermark, so only the ring replay
/// carries it; a rename after the handshake reaches the client polling from the handshake's
/// sequence, possibly after a `repository_changed` wake (HS2-F8SHC8).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_trra7h_a_group_registry_write_reaches_the_scoped_long_poll_on_replay_and_live() {
    let fixture = fixture().await;
    let router = &fixture.router;
    let groups = format!("/checkouts/{}/groups", fixture.a);
    let (status, created) = call(
        router,
        "POST",
        &groups,
        Some(json!({"name": "Synthetic board"})),
        &Principal::Native,
    )
    .await;
    assert!(status.is_success(), "{status} {created}");
    let group = created["id"].as_str().unwrap().to_owned();

    // The project reads its groups, then another client renames one before the channel handshakes.
    let stamp = read_stamp(router, &groups).await;
    rename_group(router, &fixture.a, &group, "Synthetic polish").await;
    let scope = scope_query(&fixture.a, "tab-groups");
    let handshake = tcp_get(
        &fixture,
        &format!("/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0&{scope}"),
    )
    .await;
    assert_eq!(
        handshake["checkout_scope"],
        fixture.a.as_str(),
        "{handshake}"
    );
    let ring_epoch = handshake["change_ring"]["epoch"]
        .as_str()
        .unwrap()
        .to_owned();
    let watermark = handshake["change_ring"]["cursor"].as_u64().unwrap();
    assert!(watermark > stamp, "{handshake}");

    // The handshake-gap replay holds the rename, inside the watermark.
    let gap = tcp_get(
        &fixture,
        &format!(
            "/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0&ring_epoch={ring_epoch}&ring_after={stamp}&{scope}"
        ),
    )
    .await;
    assert_eq!(gap["reset"], false, "{gap}");
    let replayed = registry_changes(&gap, &fixture.a);
    assert_eq!(replayed.len(), 1, "{gap}");
    let replayed = &replayed[0]["data"];
    assert_eq!(replayed["store"], fixture.a.as_str());
    assert_eq!(replayed["epoch"], ring_epoch.as_str());
    let cursor = replayed["cursor"].as_u64().unwrap();
    assert!(cursor > stamp && cursor <= watermark, "{gap}");

    // A rename after the handshake reaches a scoped poll waiting from its sequence. The
    // fixture's checkouts ignore nothing, so the group file's writes also change Git status, and
    // the scoped repository monitor may announce `repository_changed` after the handshake. That
    // event legitimately ends a wait first (HS2-F8SHC8), so the client keeps polling from each
    // reply's sequence until the rename arrives, as the web client does.
    let epoch = handshake["epoch"].as_str().unwrap().to_owned();
    let mut after = handshake["seq"].as_u64().unwrap();
    let mut demand = fixture
        .state
        .realtime()
        .subscribe_demand(hotsheet_server::realtime::ChannelName::Tickets);
    demand.mark_unchanged();
    let deadline = tokio::time::Instant::now() + BOUND;
    let mut renamed = false;
    let mut seen = Vec::new();
    let changes = loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !left.is_zero(),
            "no registry change after {after}: {seen:?}"
        );
        let waiting = format!(
            "/rt/tickets/poll?protocol=1&topic=store:*&epoch={epoch}&after={after}&wait_ms={}&{scope}",
            left.as_millis()
        );
        let live = if renamed {
            tcp_get(&fixture, &waiting).await
        } else {
            // The poll touches the channel's demand before it reads its delta, so a rename after
            // that touch either wakes the waiting poll or is in its first read.
            let (live, ()) = tokio::join!(tcp_get(&fixture, &waiting), async {
                tokio::time::timeout(BOUND, demand.changed())
                    .await
                    .expect("the poll reached the channel")
                    .unwrap();
                rename_group(router, &fixture.a, &group, "Synthetic polish again").await;
            });
            renamed = true;
            live
        };
        assert_eq!(live["reset"], false, "{live}");
        for event in live["events"].as_array().unwrap() {
            let data = &event["data"];
            assert!(
                data["kind"] == "group_registry_changed"
                    || (data["kind"] == "repository_changed" && data["id"] == fixture.a.as_str()),
                "only checkout A's repository change may precede the rename: {live}"
            );
        }
        let changes: Vec<Value> = registry_changes(&live, &fixture.a)
            .into_iter()
            .cloned()
            .collect();
        after = live["seq"].as_u64().unwrap();
        seen.push(live);
        if !changes.is_empty() {
            break changes;
        }
    };
    assert_eq!(changes.len(), 1, "{seen:?}");
    assert!(
        changes[0]["data"]["cursor"].as_u64().unwrap() > watermark,
        "{seen:?}"
    );
}
