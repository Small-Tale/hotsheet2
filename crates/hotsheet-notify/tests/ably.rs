//! HS2-BWJWWX: the Ably adapter against a scripted fake Ably Realtime server (a blocking
//! WebSocket server on loopback that speaks the JSON protocol: CONNECTED, ATTACH/ATTACHED,
//! MESSAGE, ERROR, DISCONNECTED), alone and through the real hub with a real registry. Synthetic
//! names and keys only; GitHub payloads are generated, never copied.
//!
//! The fake follows Ably's realtime shapes for resumption: `CONNECTED` carries
//! `connectionDetails` (`connectionKey`, `connectionStateTtl`, `maxIdleInterval`), every
//! published `MESSAGE` and `ATTACHED` carries the channel's `channelSerial`, and an `ATTACH`
//! with a known serial is answered with the `RESUMED` flag and a replay of what was published
//! after it, when the script grants continuity.
//!
//! HS2-3FY66R: the fake also answers Ably's REST `POST /keys/<name>/requestToken` on the same
//! port, issues tokens that expire after the requested `ttl`, refuses a connect whose token it
//! never issued, answers an `AUTH` frame with `CONNECTED`, and ends a connection whose token
//! lapsed with `DISCONNECTED` 40142, as the service does.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::{Message, accept_hdr};

use hotsheet_notify::remote_change::ably::{AblyAdapter, Timing, validate_endpoint};
use hotsheet_notify::remote_change::github::{
    MAX_PAYLOAD_BYTES, Mapped, Skip, map_push, map_value,
};
use hotsheet_notify::remote_change::hub::{
    Backoff, ChangeListener, Hub, RecheckReason, RemoteChange,
};
use hotsheet_notify::remote_change::model::{
    AdapterError, ChangeAdapter, ConnectionContext, Event, Health, RepoIdentity,
};
use hotsheet_notify::remote_change::workflow::Workflow;
use hotsheet_ticketing::secrets::{SecretError, SecretStore};

const KEY: &str = "appid.keyid:synthetic-secret-half";
const TIP_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TIP_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

// ---- the fake service ---------------------------------------------------------------

enum Step {
    Frame(Value),
    /// Publish a push-shaped message on a channel: logged with the next serial, sent if attached.
    Publish(&'static str, &'static str, Value),
    Pause(Duration),
    /// Drop the socket without a close frame.
    Drop,
}

#[derive(Default)]
struct Script {
    steps: Vec<Step>,
    /// Channels the key may not attach: answered with an authorization ERROR.
    deny: Vec<String>,
    /// Refuse the WebSocket handshake with this status.
    refuse: Option<u16>,
    /// Answer the connection with an ERROR frame instead of CONNECTED.
    connect_error: Option<Value>,
    /// Never answer: the connection stays silent after the handshake.
    silent: bool,
    /// The `CONNECTED` frame to send instead of the bare default.
    connected: Option<Value>,
    /// Answer an `ATTACH` whose `channelSerial` the log knows with `RESUMED` and a replay.
    continuity: bool,
    /// Messages published while no client was connected, logged before this connection.
    away: Vec<(&'static str, &'static str, Value)>,
}

/// The fake's answer to one token request.
enum TokenReply {
    /// Issue a token for the requested `ttl`.
    Grant,
    /// Answer with this status and JSON body.
    Status(u16, Value),
}

/// A token the fake issued, and when it lapses.
struct Issued {
    token: hotsheet_sync::secret::SecretString,
    expires: Instant,
}

#[derive(Default)]
struct Server {
    /// Every token request: (path, `Authorization` header, JSON body).
    token_requests: Mutex<Vec<(String, String, Value)>>,
    /// Answers for the next token requests, in order; a grant once they run out.
    token_replies: Mutex<VecDeque<TokenReply>>,
    issued: Mutex<Vec<Issued>>,
    /// The token of every `AUTH` frame the client sent.
    auths: Mutex<Vec<String>>,
    scripts: Mutex<VecDeque<Script>>,
    queries: Mutex<Vec<String>>,
    attached: Mutex<Vec<Vec<String>>>,
    closed_by_client: AtomicUsize,
    connections: AtomicUsize,
    /// Every `ATTACH` frame as the client sent it.
    attaches: Mutex<Vec<Value>>,
    /// Every text frame the client sent, of any action.
    client_frames: AtomicUsize,
    /// The published messages, in order: (channel, serial, MESSAGE frame).
    log: Mutex<Vec<(String, String, Value)>>,
}

impl Server {
    /// Whether `token` was issued here and has not lapsed; `None` when it was never issued.
    fn token_fresh(&self, token: &str) -> Option<bool> {
        let issued = self.issued.lock().unwrap();
        issued
            .iter()
            .find(|i| i.token.expose() == token)
            .map(|i| Instant::now() < i.expires)
    }

    fn token_requests(&self) -> Vec<(String, String, Value)> {
        self.token_requests.lock().unwrap().clone()
    }

    /// Log a message on `channel` with the next serial, returning the MESSAGE frame.
    fn publish(&self, channel: &str, id: &str, data: Value) -> Value {
        let mut log = self.log.lock().unwrap();
        let serial = format!("serial-{}", log.len() + 1);
        let frame = json!({
            "action": 15, "channel": channel, "id": id, "channelSerial": serial,
            "messages": [{ "id": id, "name": "push", "data": data }],
        });
        log.push((channel.to_owned(), serial, frame.clone()));
        frame
    }

    /// Answer an ATTACH: `RESUMED` and the messages after `from` when continuity holds.
    fn attach(&self, channel: &str, from: Option<&str>, continuity: bool) -> Vec<Value> {
        let log = self.log.lock().unwrap();
        let on: Vec<&(String, String, Value)> =
            log.iter().filter(|(c, _, _)| c == channel).collect();
        let latest = on.last().map(|(_, serial, _)| serial.clone());
        let position = from.and_then(|from| on.iter().position(|(_, serial, _)| serial == from));
        let mut attached = frame(11, Some(channel));
        if let Some(latest) = &latest {
            attached["channelSerial"] = json!(latest);
        }
        match position {
            Some(at) if continuity => {
                attached["flags"] = json!(4);
                let mut out = vec![attached];
                out.extend(on[at + 1..].iter().map(|(_, _, frame)| frame.clone()));
                out
            }
            _ => vec![attached],
        }
    }
}

struct Fake {
    server: Arc<Server>,
    endpoint: String,
}

impl Fake {
    fn start(scripts: Vec<Script>) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Arc::new(Server::default());
        server.scripts.lock().unwrap().extend(scripts);
        let shared = Arc::clone(&server);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = Arc::clone(&shared);
                std::thread::spawn(move || serve(&server, stream));
            }
        });
        Fake {
            server,
            endpoint: format!("ws://127.0.0.1:{port}"),
        }
    }

    fn context(&self, key: Option<&str>) -> ConnectionContext {
        let mut settings = BTreeMap::new();
        settings.insert("endpoint".to_owned(), self.endpoint.clone());
        ConnectionContext {
            connection: "ably1".into(),
            settings,
            credential: key.map(hotsheet_sync::secret::SecretString::from),
        }
    }

    fn connections(&self) -> usize {
        self.server.connections.load(Ordering::SeqCst)
    }
}

fn frame(action: u8, channel: Option<&str>) -> Value {
    let mut v = json!({ "action": action });
    if let Some(c) = channel {
        v["channel"] = json!(c);
    }
    v
}

fn message(channel: &str, id: &str, data: Value) -> Step {
    Step::Frame(json!({
        "action": 15, "channel": channel, "id": id,
        "messages": [{ "id": id, "name": "push", "data": data }],
    }))
}

fn push(name: &str, reference: &str, tip: &str) -> Value {
    json!({ "ref": reference, "after": tip, "before": "0".repeat(40), "repository": { "id": 7, "full_name": name } })
}

#[allow(
    clippy::result_large_err,
    reason = "tungstenite's handshake callback fixes its Err type (HS2-BWJWWX)"
)]
fn serve(server: &Server, stream: TcpStream) {
    if is_token_request(&stream) {
        serve_token(server, stream);
        return;
    }
    server.connections.fetch_add(1, Ordering::SeqCst);
    let script = server
        .scripts
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_default();
    let refuse = script.refuse;
    let token = std::cell::RefCell::new(String::new());
    let callback = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        let query = request.uri().query().unwrap_or_default().to_owned();
        server.queries.lock().unwrap().push(query.clone());
        *token.borrow_mut() = query_param(&query, "accessToken");
        // A token the fake never issued is refused like a bad credential.
        let refuse =
            refuse.or_else(|| server.token_fresh(&token.borrow()).is_none().then_some(401));
        match refuse {
            Some(status) => Err(tungstenite::http::Response::builder()
                .status(status)
                .body(None)
                .unwrap()),
            None => Ok(response),
        }
    };
    let Ok(mut ws) = accept_hdr(stream, callback) else {
        return;
    };
    let mut current = token.into_inner();
    let lapsed = json!({ "action": 6, "error": { "code": 40142, "statusCode": 401, "message": "Token expired" } });
    if server.token_fresh(&current) == Some(false) {
        let _ = ws.send(Message::text(lapsed.to_string()));
        return;
    }
    if script.silent {
        std::thread::sleep(Duration::from_secs(5));
        return;
    }
    if let Some(error) = &script.connect_error {
        let _ = ws.send(Message::text(
            json!({ "action": 9, "error": error }).to_string(),
        ));
        return;
    }
    for (channel, id, data) in script.away.iter().cloned() {
        server.publish(channel, id, data);
    }
    let connected = script
        .connected
        .clone()
        .unwrap_or_else(|| json!({ "action": 4, "connectionId": "synthetic" }));
    let _ = ws.send(Message::text(connected.to_string()));
    let _ = ws
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(20)));
    let mut steps = script.steps.into_iter();
    let mut channels: Vec<String> = Vec::new();
    loop {
        match ws.read() {
            Ok(Message::Text(text)) => {
                let value: Value = serde_json::from_str(text.as_str()).unwrap();
                server.client_frames.fetch_add(1, Ordering::SeqCst);
                match value["action"].as_u64() {
                    Some(10) => {
                        server.attaches.lock().unwrap().push(value.clone());
                        let channel = value["channel"].as_str().unwrap().to_owned();
                        if script.deny.contains(&channel) {
                            let error = json!({ "code": 40160, "statusCode": 401, "message": "not permitted" });
                            let reply = json!({ "action": 9, "channel": channel, "error": error });
                            let _ = ws.send(Message::text(reply.to_string()));
                            continue;
                        }
                        channels.push(channel.clone());
                        server.attached.lock().unwrap().push(channels.clone());
                        let from = value["channelSerial"].as_str();
                        for reply in server.attach(&channel, from, script.continuity) {
                            let _ = ws.send(Message::text(reply.to_string()));
                        }
                    }
                    Some(7) => {
                        server.closed_by_client.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                    Some(17) => {
                        let renewed = value["auth"]["accessToken"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        server.auths.lock().unwrap().push(renewed.clone());
                        if server.token_fresh(&renewed) == Some(true) {
                            current = renewed;
                            let _ = ws.send(Message::text(connected.to_string()));
                        } else {
                            let refused = json!({ "action": 9, "error": { "code": 40101, "statusCode": 401, "message": "Invalid token" } });
                            let _ = ws.send(Message::text(refused.to_string()));
                            return;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => {
                server.closed_by_client.fetch_add(1, Ordering::SeqCst);
                return;
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                // The service ends a connection whose token lapsed without renewal.
                if server.token_fresh(&current) == Some(false) {
                    let _ = ws.send(Message::text(lapsed.to_string()));
                    return;
                }
                if channels.is_empty() {
                    continue;
                }
                match steps.next() {
                    Some(Step::Frame(v)) => {
                        let _ = ws.send(Message::text(v.to_string()));
                    }
                    Some(Step::Publish(channel, id, data)) => {
                        let message = server.publish(channel, id, data);
                        if channels.iter().any(|c| c == channel) {
                            let _ = ws.send(Message::text(message.to_string()));
                        }
                    }
                    Some(Step::Pause(d)) => std::thread::sleep(d),
                    Some(Step::Drop) => return,
                    None => {}
                }
            }
            Err(_) => return,
        }
    }
}

/// Whether the connection is a REST token request rather than a WebSocket upgrade.
fn is_token_request(stream: &TcpStream) -> bool {
    let mut head = [0u8; 11];
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match stream.peek(&mut head) {
            Ok(n) if n >= head.len() => return &head == b"POST /keys/",
            Ok(0) | Err(_) => return false,
            Ok(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(1)),
            Ok(_) => return false,
        }
    }
}

fn query_param(query: &str, name: &str) -> String {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .map(|value| {
            percent_encoding::percent_decode_str(value)
                .decode_utf8_lossy()
                .into_owned()
        })
        .unwrap_or_default()
}

/// Answer one `POST /keys/<name>/requestToken` as Ably's REST API does: `TokenDetails`, or the
/// scripted status and error body.
fn serve_token(server: &Server, stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let (mut authorization, mut length) = (String::new(), 0usize);
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        match name.to_ascii_lowercase().as_str() {
            "authorization" => authorization = value.trim().to_owned(),
            "content-length" => length = value.trim().parse().unwrap(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let params: Value = serde_json::from_slice(&body).unwrap();
    let ttl = params["ttl"].as_u64().unwrap();
    server
        .token_requests
        .lock()
        .unwrap()
        .push((path, authorization, params));
    let reply = server
        .token_replies
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or(TokenReply::Grant);
    let (status, answer) = match reply {
        TokenReply::Grant => {
            let mut issued = server.issued.lock().unwrap();
            let token = format!("synthetic-token-{}", issued.len() + 1);
            issued.push(Issued {
                token: token.clone().into(),
                expires: Instant::now() + Duration::from_millis(ttl),
            });
            let now = u64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap();
            (
                201,
                json!({ "token": token, "keyName": "appid.keyid", "issued": now, "expires": now + ttl }),
            )
        }
        TokenReply::Status(status, body) => (status, body),
    };
    let text = answer.to_string();
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
}

const FAST: Timing = Timing {
    tick: Duration::from_millis(20),
    handshake: Duration::from_secs(5),
    silence: Duration::from_millis(600),
    token_ttl: Duration::from_secs(600),
};

fn adapter() -> AblyAdapter {
    AblyAdapter::with_timing(FAST)
}

/// Run the adapter on its own thread, collecting events until `done` holds, then stop it.
fn collect(
    fake: &Fake,
    adapter: &AblyAdapter,
    channels: &[&str],
    done: impl Fn(&[Event]) -> bool,
) -> (Vec<Event>, Result<(), AdapterError>) {
    collect_as(fake, adapter, KEY, channels, done)
}

/// [`collect`] with a chosen credential.
fn collect_as(
    fake: &Fake,
    adapter: &AblyAdapter,
    key: &str,
    channels: &[&str],
    done: impl Fn(&[Event]) -> bool,
) -> (Vec<Event>, Result<(), AdapterError>) {
    let channels: Vec<String> = channels.iter().map(|c| (*c).to_owned()).collect();
    let context = fake.context(Some(key));
    let events = Mutex::new(Vec::new());
    let stop = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            adapter.run(
                &context,
                &channels,
                &mut |e| events.lock().unwrap().push(e),
                &stop,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle.is_finished() && !done(&events.lock().unwrap()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::SeqCst);
        handle.join().unwrap()
    });
    (events.into_inner().unwrap(), result)
}

fn hints(events: &[Event]) -> Vec<(&str, &hotsheet_notify::remote_change::ChangeHint)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Hint { channel, hint } => Some((channel.as_str(), hint)),
            Event::Connected { .. } => None,
        })
        .collect()
}

// ---- payload mapping ----------------------------------------------------------------

#[test]
fn hs2_bwjwwx_a_push_payload_maps_to_a_hint_and_every_other_case_is_a_named_skip() {
    let text = push("acme/app", "refs/heads/main", TIP_A).to_string();
    match map_push(&text, Some("m1"), 42) {
        Mapped::Hint(hint) => {
            assert_eq!(
                hint.repository,
                RepoIdentity {
                    id: Some(7),
                    full_name: Some("acme/app".into())
                }
            );
            assert_eq!(
                (hint.ref_name.as_str(), hint.advertised_tip.as_deref()),
                ("refs/heads/main", Some(TIP_A))
            );
            assert_eq!((hint.event_id.as_deref(), hint.at_ms), (Some("m1"), 42));
        }
        other => panic!("{other:?}"),
    }
    let tag = push("acme/app", "refs/tags/v1", TIP_B);
    assert!(
        matches!(map_value(&tag, None, 1), Mapped::Hint(h) if h.ref_name == "refs/tags/v1"),
        "a tag is a hint; bindings decide whether it is followed"
    );

    let skip = |value: Value| match map_value(&value, None, 1) {
        Mapped::Skipped(skip) => skip,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        skip(json!({ "zen": "Keep it logically awesome.", "hook_id": 1 })),
        Skip::Ping
    );
    assert_eq!(
        skip(json!({ "action": "opened", "issue": {} })),
        Skip::NotAPush
    );
    let mut deleted = push("acme/app", "refs/heads/gone", &"0".repeat(40));
    assert_eq!(skip(deleted.clone()), Skip::RefDeleted);
    deleted["after"] = json!(TIP_A);
    deleted["deleted"] = json!(true);
    assert_eq!(skip(deleted), Skip::RefDeleted);
    assert_eq!(skip(json!([1, 2])), Skip::Malformed);
    for (mutate, field) in [
        (
            json!({ "ref": 5, "after": TIP_A, "repository": { "id": 1 } }),
            "ref",
        ),
        (
            json!({ "ref": "main", "after": TIP_A, "repository": { "id": 1 } }),
            "ref",
        ),
        (
            json!({ "ref": "refs/heads/m", "repository": { "id": 1 } }),
            "after",
        ),
        (
            json!({ "ref": "refs/heads/m", "after": "not-a-sha", "repository": { "id": 1 } }),
            "after",
        ),
        (
            json!({ "ref": "refs/heads/m", "after": TIP_A }),
            "repository",
        ),
        (
            json!({ "ref": "refs/heads/m", "after": TIP_A, "repository": {} }),
            "repository",
        ),
    ] {
        assert_eq!(skip(mutate), Skip::MissingField(field));
    }
    assert!(matches!(
        map_push("not json at all", None, 1),
        Mapped::Skipped(Skip::Malformed)
    ));
    let huge = format!("{{\"pad\":\"{}\"}}", "x".repeat(MAX_PAYLOAD_BYTES));
    assert!(matches!(
        map_push(&huge, None, 1),
        Mapped::Skipped(Skip::Oversized)
    ));
}

// ---- the adapter against the fake service -------------------------------------------

#[test]
fn hs2_bwjwwx_a_connection_attaches_every_channel_and_turns_pushes_into_hints() {
    let fake = Fake::start(vec![Script {
        steps: vec![
            message(
                "code",
                "m1",
                json!(push("acme/app", "refs/heads/main", TIP_A).to_string()),
            ),
            // The same push as an already-decoded JSON object.
            message(
                "tickets",
                "m2",
                push("acme/tickets", "refs/heads/main", TIP_B),
            ),
            message(
                "code",
                "m3",
                json!({ "zen": "ping", "hook_id": 9 }).to_string().into(),
            ),
            message(
                "code",
                "m4",
                json!({ "action": "opened" }).to_string().into(),
            ),
            message(
                "code",
                "m5",
                json!(push("acme/app", "refs/heads/old", &"0".repeat(40)).to_string()),
            ),
            message("code", "m6", json!("{ not json")),
            message("code", "m7", json!(7)),
            message("code", "m8", json!("x".repeat(MAX_PAYLOAD_BYTES + 1))),
            message(
                "code",
                "m9",
                json!(json!({ "ref": "refs/heads/m", "after": TIP_A }).to_string()),
            ),
        ],
        ..Script::default()
    }]);
    let adapter = adapter();
    let (events, result) = collect(&fake, &adapter, &["code", "tickets"], |e| {
        let stats = adapter.stats.snapshot();
        e.len() >= 3 && stats.iter().map(|(_, n)| n).sum::<u64>() >= 9
    });
    assert_eq!(result, Ok(()));
    assert_eq!(
        events[0],
        Event::Connected { resumed: false },
        "announced once every channel is attached"
    );
    let seen = hints(&events);
    assert_eq!(seen.len(), 2, "{events:?}");
    assert_eq!(seen[0].0, "code");
    assert_eq!(seen[0].1.repository.full_name.as_deref(), Some("acme/app"));
    assert_eq!(seen[0].1.event_id.as_deref(), Some("m1"));
    assert_eq!(
        (seen[1].0, seen[1].1.advertised_tip.as_deref()),
        ("tickets", Some(TIP_B))
    );
    let stats: BTreeMap<_, _> = adapter.stats.snapshot().into_iter().collect();
    assert_eq!(stats["hints"], 2);
    assert_eq!(stats["pings"], 1);
    assert_eq!(stats["not_push"], 1);
    assert_eq!(stats["ref_deleted"], 1);
    assert_eq!(stats["malformed"], 2, "bad text and a non-text payload");
    assert_eq!(stats["oversized"], 1);
    assert_eq!(stats["missing_field"], 1);
    let attached = fake
        .server
        .attached
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_eq!(
        attached.len(),
        2,
        "both channels on one connection: {attached:?}"
    );
    assert_eq!(fake.connections(), 1);
    let query = fake.server.queries.lock().unwrap()[0].clone();
    assert!(
        query.contains("format=json") && query.contains("v=2"),
        "{query}"
    );
    // The server reads the CLOSE on its own thread, a moment after the adapter returned.
    let deadline = Instant::now() + Duration::from_secs(5);
    while fake.server.closed_by_client.load(Ordering::SeqCst) < 1 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fake.server.closed_by_client.load(Ordering::SeqCst),
        1,
        "a stop closes politely"
    );
}

#[test]
fn hs2_bwjwwx_a_refused_handshake_connect_error_or_denied_channel_is_an_auth_failure_without_the_key()
 {
    let cases: Vec<(Script, &str)> = vec![
        (
            Script {
                refuse: Some(401),
                ..Script::default()
            },
            "HTTP 401",
        ),
        (
            Script {
                connect_error: Some(
                    json!({ "code": 40101, "statusCode": 401, "message": "Invalid key" }),
                ),
                ..Script::default()
            },
            "code 40101",
        ),
        (
            Script {
                deny: vec!["code".into()],
                ..Script::default()
            },
            "'code' failed",
        ),
    ];
    for (script, needle) in cases {
        let fake = Fake::start(vec![script]);
        let (_, result) = collect(&fake, &adapter(), &["code"], |_| false);
        match result {
            Err(AdapterError::Auth(message)) => {
                assert!(message.contains(needle), "{needle}: {message}");
                assert!(
                    !message.contains("synthetic-secret-half") && !message.contains(KEY),
                    "{message}"
                );
            }
            other => panic!("{needle}: {other:?}"),
        }
        assert!(
            fake.server
                .queries
                .lock()
                .unwrap()
                .iter()
                .all(|q| q.contains("accessToken=synthetic%2Dtoken%2D") && !q.contains("key=")),
            "a connect carries a token, never the key (HS2-3FY66R)"
        );
    }
}

#[test]
fn hs2_bwjwwx_dropped_closed_silent_and_unreachable_connections_are_transient() {
    let cases: Vec<(Script, &str)> = vec![
        (
            Script {
                steps: vec![Step::Drop],
                ..Script::default()
            },
            "",
        ),
        (
            Script {
                steps: vec![Step::Frame(
                    json!({ "action": 6, "error": { "code": 80003, "message": "retry" } }),
                )],
                ..Script::default()
            },
            "code 80003",
        ),
        (
            Script {
                steps: vec![Step::Frame(json!({ "action": 13, "channel": "code" }))],
                ..Script::default()
            },
            "was detached",
        ),
        (
            Script {
                steps: vec![Step::Pause(Duration::from_secs(5))],
                ..Script::default()
            },
            "no traffic",
        ),
        (
            Script {
                silent: true,
                ..Script::default()
            },
            "did not confirm",
        ),
    ];
    for (script, needle) in cases {
        let fake = Fake::start(vec![script]);
        let adapter = AblyAdapter::with_timing(Timing {
            handshake: Duration::from_millis(500),
            ..FAST
        });
        let (_, result) = collect(&fake, &adapter, &["code"], |_| false);
        match result {
            Err(AdapterError::Transient(message)) => {
                assert!(message.contains(needle), "{needle}: {message}")
            }
            other => panic!("{needle}: {other:?}"),
        }
    }
    // Nothing is listening at all.
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = dead.local_addr().unwrap().port();
    drop(dead);
    let mut context = ConnectionContext {
        connection: "c".into(),
        settings: BTreeMap::new(),
        credential: Some(KEY.into()),
    };
    context
        .settings
        .insert("endpoint".into(), format!("ws://127.0.0.1:{port}"));
    let result = adapter().run(
        &context,
        &["code".into()],
        &mut |_| {},
        &AtomicBool::new(false),
    );
    assert!(
        matches!(result, Err(AdapterError::Transient(m)) if !m.contains("synthetic-secret-half"))
    );
}

#[test]
fn hs2_bwjwwx_a_test_connects_and_closes_without_attaching_and_reports_failures() {
    let fake = Fake::start(vec![
        Script::default(),
        Script {
            refuse: Some(401),
            ..Script::default()
        },
    ]);
    assert_eq!(adapter().test(&fake.context(Some(KEY))), Ok(()));
    assert!(
        fake.server.attached.lock().unwrap().is_empty(),
        "a test attaches nothing"
    );
    assert!(matches!(
        adapter().test(&fake.context(Some(KEY))),
        Err(AdapterError::Auth(_))
    ));
    assert!(matches!(
        adapter().test(&fake.context(None)),
        Err(AdapterError::Config(_))
    ));
}

#[test]
fn hs2_bwjwwx_endpoints_are_checked_and_tls_is_built_with_an_explicit_provider() {
    for good in [
        "wss://main.realtime.ably.net",
        "wss://eu.example.net:8443",
        "ws://127.0.0.1:9",
        "ws://localhost",
        "ws://localhost:8080",
        "ws://127.0.0.1",
        "ws://[::1]",
        "ws://[::1]:9",
        "wss://localhost.example.net",
        "wss://127.0.0.1.example.net",
    ] {
        assert!(validate_endpoint(good).is_ok(), "{good}");
    }
    for bad in [
        "ws://example.net",
        // HS2-69T19N: a host that only starts like a loopback one is not loopback.
        "ws://localhost.example.net",
        "ws://127.0.0.1.example.net",
        "ws://[::1].evil",
        "ws://localhostevil",
        "ws://localhost:",
        "ws://localhost:80x",
        "ws://127.0.0.1:9.example.net",
        "https://main.realtime.ably.net",
        "wss://user:pw@host",
        "wss://host/path",
        "wss://host?key=x",
        "wss://host#f",
        "wss://",
        "wss://ho st",
    ] {
        assert!(validate_endpoint(bad).is_err(), "{bad}");
    }
    let mut context = ConnectionContext {
        connection: "c".into(),
        settings: BTreeMap::new(),
        credential: Some(KEY.into()),
    };
    context
        .settings
        .insert("endpoint".into(), "ws://example.net".into());
    let refused = adapter().test(&context).unwrap_err();
    assert!(matches!(refused, AdapterError::Config(_)));
    // Building the wss configuration must not panic for want of a process-wide crypto provider.
    assert!(AblyAdapter::tls_config().is_ok());
}

// ---- through the real hub -----------------------------------------------------------

#[derive(Default)]
struct Memory(Mutex<BTreeMap<String, String>>);

impl SecretStore for Memory {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        Ok(self.0.lock().unwrap().remove(account).is_some())
    }
}

#[derive(Default)]
struct Recorder {
    changes: Mutex<Vec<RemoteChange>>,
    rechecks: Mutex<Vec<String>>,
    health: Mutex<Vec<Health>>,
}

impl ChangeListener for Recorder {
    fn changed(&self, change: &RemoteChange) {
        self.changes.lock().unwrap().push(change.clone());
    }
    fn recheck(&self, source: &str, _: RecheckReason) {
        self.rechecks.lock().unwrap().push(source.to_owned());
    }
    fn health(&self, _: &str, health: &Health) {
        self.health.lock().unwrap().push(health.clone());
    }
}

fn wait_for(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn hs2_bwjwwx_one_connection_serves_the_code_checkout_and_two_ticket_stores_and_survives_a_disconnect()
 {
    let fake = Fake::start(vec![
        // First connection: two pushes, a duplicate of the first, a push for another repository,
        // then the socket drops without a close.
        Script {
            steps: vec![
                message(
                    "repo-events",
                    "m1",
                    json!(push("acme/app", "refs/heads/main", TIP_A).to_string()),
                ),
                message(
                    "repo-events",
                    "m2",
                    json!(push("acme/tickets", "refs/heads/main", TIP_B).to_string()),
                ),
                message(
                    "repo-events",
                    "m3",
                    json!(push("acme/app", "refs/heads/main", TIP_A).to_string()),
                ),
                message(
                    "repo-events",
                    "m4",
                    json!(push("evil/app", "refs/heads/main", TIP_B).to_string()),
                ),
                Step::Pause(Duration::from_millis(100)),
                Step::Drop,
            ],
            ..Script::default()
        },
        // The reconnection: a fresh push.
        Script {
            steps: vec![message(
                "repo-events",
                "m5",
                json!(
                    push(
                        "acme/app",
                        "refs/heads/main",
                        "cccccccccccccccccccccccccccccccccccccccc"
                    )
                    .to_string()
                ),
            )],
            ..Script::default()
        },
    ]);
    let home = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Memory::default());
    let recorder = Arc::new(Recorder::default());
    let adapters: Vec<Arc<dyn ChangeAdapter>> = vec![Arc::new(adapter())];
    let wf = Workflow {
        home: home.path(),
        adapters: &adapters,
        secrets: secrets.as_ref(),
    };
    let mut settings = BTreeMap::new();
    settings.insert("endpoint".to_owned(), fake.endpoint.clone());
    let (_, next) = wf.add_connection("shared", "ably", settings).unwrap();
    assert!(next[0].contains("connection secret shared"), "{next:?}");
    assert_eq!(wf.test("shared").unwrap().code, Some("missing_credential"));
    wf.set_secret("shared", Some(KEY)).unwrap();
    for (source, repository) in [
        ("checkout:code", "acme/app"),
        ("store:tickets-a", "acme/tickets"),
        ("store:tickets-b", "acme/tickets"),
    ] {
        let identity = RepoIdentity {
            id: None,
            full_name: Some(repository.into()),
        };
        wf.bind(source, "shared", "repo-events", identity, vec![])
            .unwrap();
    }
    let hub = Hub::start(
        home.path().to_path_buf(),
        adapters.clone(),
        secrets.clone(),
        recorder.clone(),
        Backoff {
            start: Duration::from_millis(20),
            cap: Duration::from_millis(100),
        },
        Duration::ZERO,
        Arc::new(|| {
            u64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap()
        }),
    );
    hub.reload().unwrap();
    // Three sources, one channel: one attachment per connection, and the second connection is
    // the reconnect after the drop.
    wait_for("the push after the reconnect", || {
        recorder
            .changes
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.event_id.as_deref() == Some("m5"))
    });
    let changes = recorder.changes.lock().unwrap().clone();
    let by = |source: &str| changes.iter().filter(|c| c.source == source).count();
    assert_eq!(
        by("checkout:code"),
        2,
        "m1, then m5 after the reconnect; the duplicate m3 and the foreign m4 never arrive: {changes:?}"
    );
    assert_eq!(by("store:tickets-a"), 1);
    assert_eq!(by("store:tickets-b"), 1);
    assert_eq!(
        fake.server
            .attached
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.len() == 1)
            .count(),
        2,
        "the same single channel, attached on each connection"
    );
    let mut rechecks = recorder.rechecks.lock().unwrap().clone();
    rechecks.sort();
    // Every source is checked when the connection first comes up and again after the drop.
    assert_eq!(rechecks.len(), 6, "{rechecks:?}");
    assert_eq!(rechecks.iter().filter(|s| *s == "checkout:code").count(), 2);
    let health = recorder.health.lock().unwrap().clone();
    assert!(
        health
            .iter()
            .any(|h| matches!(h, Health::Reconnecting { .. })),
        "{health:?}"
    );
    assert!(
        health.iter().any(|h| matches!(h, Health::Connected { .. })),
        "{health:?}"
    );
    assert_eq!(hub.ignored()["wrong_repository"], 1);
    assert!(hub.ignored()["duplicate"] >= 1);
    hub.shutdown();
}

#[test]
fn hs2_bwjwwx_a_refused_key_through_the_hub_stops_without_a_retry_loop() {
    let fake = Fake::start(vec![
        Script {
            refuse: Some(401),
            ..Script::default()
        },
        Script::default(),
    ]);
    let home = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Memory::default());
    let recorder = Arc::new(Recorder::default());
    let adapters: Vec<Arc<dyn ChangeAdapter>> = vec![Arc::new(adapter())];
    let wf = Workflow {
        home: home.path(),
        adapters: &adapters,
        secrets: secrets.as_ref(),
    };
    wf.add_connection(
        "shared",
        "ably",
        [("endpoint".to_owned(), fake.endpoint.clone())].into(),
    )
    .unwrap();
    wf.set_secret("shared", Some(KEY)).unwrap();
    wf.bind(
        "checkout:code",
        "shared",
        "ch",
        RepoIdentity {
            id: None,
            full_name: Some("acme/app".into()),
        },
        vec![],
    )
    .unwrap();
    let hub = Hub::start(
        home.path().to_path_buf(),
        adapters.clone(),
        secrets.clone(),
        recorder.clone(),
        Backoff {
            start: Duration::from_millis(20),
            cap: Duration::from_millis(50),
        },
        Duration::ZERO,
        Arc::new(|| 0),
    );
    hub.reload().unwrap();
    wait_for("auth failure", || {
        matches!(hub.health().get("shared"), Some(Health::AuthFailed { .. }))
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fake.connections(), 1, "a refused key is not retried");
    let Some(Health::AuthFailed { error }) = hub.health().get("shared").cloned() else {
        unreachable!()
    };
    assert!(!error.contains("synthetic-secret-half"), "{error}");
    hub.shutdown();
}

/// HS2-C51KNF: the Ably WebSocket offers the hybrid post-quantum key exchange first.
#[test]
fn hs2_c51knf_ably_tls_offers_post_quantum_key_exchange_first() {
    let config = AblyAdapter::tls_config().unwrap();
    let groups: Vec<rustls::NamedGroup> = config
        .crypto_provider()
        .kx_groups
        .iter()
        .map(|group| group.name())
        .collect();
    assert_eq!(
        groups.first(),
        Some(&rustls::NamedGroup::X25519MLKEM768),
        "{groups:?}"
    );
}

// ---- resumption, replay and idle traffic (HS2-BWJWWX) -------------------------------

const TIP_C: &str = "cccccccccccccccccccccccccccccccccccccccc";

/// A realistic `CONNECTED` frame: Ably's `connectionDetails` with a resume key.
fn connected(connection_key: &str, state_ttl_ms: u64, max_idle_ms: u64) -> Option<Value> {
    Some(json!({
        "action": 4,
        "connectionId": format!("id-{connection_key}"),
        "connectionDetails": {
            "connectionKey": connection_key,
            "connectionStateTtl": state_ttl_ms,
            "maxIdleInterval": max_idle_ms,
            "maxMessageSize": 65536,
        },
    }))
}

fn push_text(name: &str, tip: &str) -> Value {
    json!(push(name, "refs/heads/main", tip).to_string())
}

fn connected_events(events: &[Event]) -> Vec<bool> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Connected { resumed } => Some(*resumed),
            Event::Hint { .. } => None,
        })
        .collect()
}

fn queries(fake: &Fake) -> Vec<String> {
    fake.server.queries.lock().unwrap().clone()
}

fn attaches(fake: &Fake) -> Vec<Value> {
    fake.server.attaches.lock().unwrap().clone()
}

/// The first connection of a resume scenario: two pushes, then a drop. A short TTL also
/// shortens `maxIdleInterval`, so the saved state expires quickly.
fn dropped_after_two_pushes(state_ttl_ms: u64) -> Script {
    Script {
        connected: connected("key1", state_ttl_ms, state_ttl_ms.min(15_000)),
        continuity: true,
        steps: vec![
            Step::Publish("code", "m1", push_text("acme/app", TIP_A)),
            Step::Publish("tickets", "m2", push_text("acme/tickets", TIP_B)),
            Step::Pause(Duration::from_millis(100)),
            Step::Drop,
        ],
        ..Script::default()
    }
}

/// The reconnection: one push was published on `code` while the client was away.
fn reconnect(continuity: bool) -> Script {
    Script {
        connected: connected("key2", 120_000, 15_000),
        continuity,
        away: vec![("code", "m3", push_text("acme/app", TIP_C))],
        ..Script::default()
    }
}

#[test]
fn hs2_bwjwwx_a_dropped_connection_resumes_from_its_channel_serials_and_replays_the_gap() {
    let fake = Fake::start(vec![dropped_after_two_pushes(120_000), reconnect(true)]);
    let adapter = adapter();
    let (first, result) = collect(&fake, &adapter, &["code", "tickets"], |_| false);
    assert!(
        matches!(&result, Err(AdapterError::Transient(_))),
        "{result:?}"
    );
    assert_eq!(
        connected_events(&first),
        vec![false],
        "a first connect is a gap"
    );
    assert_eq!(hints(&first).len(), 2, "{first:?}");

    let (second, result) = collect(&fake, &adapter, &["code", "tickets"], |e| {
        !hints(e).is_empty()
    });
    assert_eq!(result, Ok(()));
    assert_eq!(
        connected_events(&second),
        vec![true],
        "every channel came back RESUMED: no gap to check"
    );
    let replayed = hints(&second);
    assert_eq!(replayed.len(), 1, "{second:?}");
    assert_eq!(
        (replayed[0].0, replayed[0].1.event_id.as_deref()),
        ("code", Some("m3")),
        "the push published during the gap is replayed"
    );
    let queries = queries(&fake);
    assert!(!queries[0].contains("resume="), "{}", queries[0]);
    assert!(queries[1].contains("resume=key1"), "{}", queries[1]);
    let attaches = attaches(&fake);
    assert_eq!(attaches.len(), 4);
    assert!(
        attaches[..2]
            .iter()
            .all(|a| a.get("channelSerial").is_none())
    );
    let serial = |channel: &str| {
        attaches[2..]
            .iter()
            .find(|a| a["channel"] == channel)
            .map(|a| a["channelSerial"].clone())
    };
    assert_eq!(serial("code"), Some(json!("serial-1")));
    assert_eq!(serial("tickets"), Some(json!("serial-2")));
}

#[test]
fn hs2_bwjwwx_a_reconnect_reports_a_gap_when_the_service_or_the_saved_state_cannot_bridge_it() {
    // The service grants no continuity: the resume is attempted, the gap is reported and nothing
    // is replayed.
    let fake = Fake::start(vec![dropped_after_two_pushes(120_000), reconnect(false)]);
    let ably = adapter();
    let _ = collect(&fake, &ably, &["code", "tickets"], |_| false);
    let (events, result) = collect(&fake, &ably, &["code", "tickets"], |e| {
        !connected_events(e).is_empty()
    });
    assert_eq!(result, Ok(()));
    assert_eq!(connected_events(&events), vec![false]);
    assert!(hints(&events).is_empty(), "{events:?}");
    assert!(queries(&fake)[1].contains("resume=key1"));

    // The state outlived the connection's TTL: a fresh connection without serials.
    let fake = Fake::start(vec![dropped_after_two_pushes(1), reconnect(true)]);
    let ably = adapter();
    let _ = collect(&fake, &ably, &["code", "tickets"], |_| false);
    std::thread::sleep(Duration::from_millis(50));
    let (events, _) = collect(&fake, &ably, &["code", "tickets"], |e| {
        !connected_events(e).is_empty()
    });
    assert_eq!(connected_events(&events), vec![false]);
    assert!(!queries(&fake)[1].contains("resume="));
    assert!(
        attaches(&fake)[2..]
            .iter()
            .all(|a| a.get("channelSerial").is_none())
    );

    // A different credential (or endpoint) never resumes another's connection.
    let fake = Fake::start(vec![dropped_after_two_pushes(120_000), reconnect(true)]);
    let ably = adapter();
    let _ = collect(&fake, &ably, &["code", "tickets"], |_| false);
    let (events, _) = collect_as(
        &fake,
        &ably,
        "appid.keyid:another-secret",
        &["code", "tickets"],
        |e| !connected_events(e).is_empty(),
    );
    assert_eq!(connected_events(&events), vec![false]);
    assert!(!queries(&fake)[1].contains("resume="));

    // A channel that was not attached before has no serial, so the set cannot be continuous.
    let fake = Fake::start(vec![dropped_after_two_pushes(120_000), reconnect(true)]);
    let ably = adapter();
    let _ = collect(&fake, &ably, &["code", "tickets"], |_| false);
    let (events, _) = collect(&fake, &ably, &["code", "tickets", "more"], |e| {
        !connected_events(e).is_empty()
    });
    assert_eq!(connected_events(&events), vec![false]);

    // A stop closes the connection on purpose: the next run starts afresh.
    let fake = Fake::start(vec![
        Script {
            connected: connected("key1", 120_000, 15_000),
            continuity: true,
            steps: vec![Step::Publish("code", "m1", push_text("acme/app", TIP_A))],
            ..Script::default()
        },
        reconnect(true),
    ]);
    let ably = adapter();
    let (_, result) = collect(&fake, &ably, &["code"], |e| !hints(e).is_empty());
    assert_eq!(result, Ok(()));
    let (events, _) = collect(&fake, &ably, &["code"], |e| !connected_events(e).is_empty());
    assert_eq!(connected_events(&events), vec![false]);
    assert!(!queries(&fake)[1].contains("resume="));
}

#[test]
fn hs2_bwjwwx_an_unsolicited_attached_without_resumed_reports_a_gap() {
    let fake = Fake::start(vec![Script {
        connected: connected("key1", 120_000, 15_000),
        steps: vec![
            // RTL12: the service re-attached the channel and kept continuity: nothing to do.
            Step::Frame(
                json!({ "action": 11, "channel": "code", "flags": 4, "channelSerial": "s9" }),
            ),
            // It re-attached and lost continuity: every source needs a check.
            Step::Frame(json!({ "action": 11, "channel": "code", "channelSerial": "s10" })),
            Step::Publish("code", "m1", push_text("acme/app", TIP_A)),
        ],
        ..Script::default()
    }]);
    let adapter = adapter();
    let (events, result) = collect(&fake, &adapter, &["code"], |e| !hints(e).is_empty());
    assert_eq!(result, Ok(()));
    assert_eq!(connected_events(&events), vec![false, false], "{events:?}");
}

#[test]
fn hs2_bwjwwx_silence_follows_the_services_max_idle_interval() {
    let fake = Fake::start(vec![Script {
        connected: connected("key1", 120_000, 100),
        steps: vec![Step::Pause(Duration::from_secs(5))],
        ..Script::default()
    }]);
    let adapter = AblyAdapter::with_timing(Timing {
        tick: Duration::from_millis(20),
        handshake: Duration::from_millis(300),
        silence: Duration::from_secs(30),
        token_ttl: Duration::from_secs(600),
    });
    let started = Instant::now();
    let (_, result) = collect(&fake, &adapter, &["code"], |_| false);
    match result {
        Err(AdapterError::Transient(message)) => {
            assert!(message.contains("no traffic for 400 ms"), "{message}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "maxIdleInterval plus a request timeout, not the configured 30 s"
    );
}

#[test]
fn hs2_bwjwwx_an_idle_connection_sends_nothing_on_a_timer() {
    let mut steps = Vec::new();
    for _ in 0..8 {
        steps.push(Step::Frame(json!({ "action": 0 })));
        steps.push(Step::Pause(Duration::from_millis(150)));
    }
    let fake = Fake::start(vec![Script {
        connected: connected("key1", 120_000, 15_000),
        steps,
        ..Script::default()
    }]);
    let adapter = adapter();
    let started = Instant::now();
    let (events, result) = collect(&fake, &adapter, &["code"], |_| {
        started.elapsed() > Duration::from_millis(1500)
    });
    assert_eq!(result, Ok(()), "heartbeats keep a quiet connection alive");
    assert_eq!(connected_events(&events), vec![false]);
    wait_for("the closing frame", || {
        fake.server.closed_by_client.load(Ordering::SeqCst) == 1
    });
    assert_eq!(
        fake.server.client_frames.load(Ordering::SeqCst),
        2,
        "1.5 s idle: the ATTACH and the closing CLOSE, no request on a timer"
    );
    assert_eq!(fake.connections(), 1, "no reconnect while healthy");
}

#[test]
fn hs2_bwjwwx_the_hub_skips_the_recheck_after_a_resumed_reconnect_and_delivers_the_replay() {
    let fake = Fake::start(vec![
        Script {
            connected: connected("key1", 120_000, 15_000),
            continuity: true,
            steps: vec![
                Step::Publish("code", "m1", push_text("acme/app", TIP_A)),
                Step::Pause(Duration::from_millis(100)),
                Step::Drop,
            ],
            ..Script::default()
        },
        Script {
            connected: connected("key2", 120_000, 15_000),
            continuity: true,
            away: vec![("code", "m2", push_text("acme/app", TIP_B))],
            ..Script::default()
        },
    ]);
    let home = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Memory::default());
    let recorder = Arc::new(Recorder::default());
    let adapters: Vec<Arc<dyn ChangeAdapter>> = vec![Arc::new(adapter())];
    let wf = Workflow {
        home: home.path(),
        adapters: &adapters,
        secrets: secrets.as_ref(),
    };
    wf.add_connection(
        "shared",
        "ably",
        [("endpoint".to_owned(), fake.endpoint.clone())].into(),
    )
    .unwrap();
    wf.set_secret("shared", Some(KEY)).unwrap();
    let identity = RepoIdentity {
        id: None,
        full_name: Some("acme/app".into()),
    };
    wf.bind("checkout:code", "shared", "code", identity, vec![])
        .unwrap();
    let hub = Hub::start(
        home.path().to_path_buf(),
        adapters.clone(),
        secrets.clone(),
        recorder.clone(),
        Backoff {
            start: Duration::from_millis(20),
            cap: Duration::from_millis(100),
        },
        Duration::ZERO,
        Arc::new(|| {
            u64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap()
        }),
    );
    hub.reload().unwrap();
    wait_for("the replayed push", || {
        recorder
            .changes
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.event_id.as_deref() == Some("m2"))
    });
    let events: Vec<_> = recorder
        .changes
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.event_id.clone())
        .collect();
    assert_eq!(events, vec![Some("m1".into()), Some("m2".into())]);
    assert_eq!(
        recorder.rechecks.lock().unwrap().clone(),
        vec!["checkout:code".to_owned()],
        "checked on the first connect only; the resumed reconnect lost nothing"
    );
    assert_eq!(fake.connections(), 2);
    assert!(queries(&fake)[1].contains("resume=key1"));
    let health = recorder.health.lock().unwrap().clone();
    assert!(
        health
            .iter()
            .any(|h| matches!(h, Health::Reconnecting { .. })),
        "{health:?}"
    );
    hub.shutdown();
}

// ---- HS2-3FY66R: token authentication ------------------------------------------------

/// No message, event or connect URL may carry the key, its secret half or a token.
fn assert_no_secret(text: &str) {
    for secret in [KEY, "synthetic-secret-half", "synthetic-token-"] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
}

fn basic(key: &str) -> String {
    use base64::Engine;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(key)
    )
}

#[test]
fn hs2_3fy66r_connects_with_a_subscribe_only_token_and_never_puts_the_key_in_a_url() {
    let fake = Fake::start(vec![Script::default()]);
    let (events, result) = collect(&fake, &adapter(), &["code", "tickets"], |e| {
        !connected_events(e).is_empty()
    });
    assert_eq!(result, Ok(()));
    assert_eq!(connected_events(&events), vec![false]);
    let requests = fake.server.token_requests();
    assert_eq!(requests.len(), 1, "one token per connection");
    let (path, authorization, params) = &requests[0];
    assert_eq!(path, "/keys/appid.keyid/requestToken");
    assert_eq!(
        authorization,
        &basic(KEY),
        "the key travels only in the header"
    );
    assert_eq!(params["keyName"], "appid.keyid");
    assert_eq!(params["ttl"], 600_000);
    let capability: Value = serde_json::from_str(params["capability"].as_str().unwrap()).unwrap();
    assert_eq!(
        capability,
        json!({ "code": ["subscribe"], "tickets": ["subscribe"] }),
        "subscribe on exactly the bound channels"
    );
    let queries = queries(&fake);
    assert_eq!(queries.len(), 1);
    assert!(
        queries[0].contains("accessToken=synthetic%2Dtoken%2D1"),
        "{}",
        queries[0]
    );
    assert!(!queries[0].contains("key="), "{}", queries[0]);
    assert!(
        !queries[0].contains("synthetic-secret-half"),
        "{}",
        queries[0]
    );
}

#[test]
fn hs2_3fy66r_a_reconnect_inside_the_tokens_life_reuses_it_and_a_new_channel_set_does_not() {
    let fake = Fake::start(vec![
        Script::default(),
        Script::default(),
        Script::default(),
    ]);
    let ably = adapter();
    let once =
        |channels: &[&str]| collect(&fake, &ably, channels, |e| !connected_events(e).is_empty()).1;
    assert_eq!(once(&["code"]), Ok(()));
    assert_eq!(once(&["code"]), Ok(()));
    assert_eq!(
        fake.server.token_requests().len(),
        1,
        "the fresh token served both"
    );
    assert_eq!(once(&["code", "tickets"]), Ok(()));
    assert_eq!(
        fake.server.token_requests().len(),
        2,
        "a token is scoped to its channels"
    );
}

#[test]
fn hs2_3fy66r_renews_the_token_in_place_before_it_expires() {
    let fake = Fake::start(vec![Script {
        connected: connected("key1", 120_000, 15_000),
        ..Script::default()
    }]);
    let ably = AblyAdapter::with_timing(Timing {
        silence: Duration::from_secs(30),
        token_ttl: Duration::from_millis(400),
        ..FAST
    });
    let server = Arc::clone(&fake.server);
    let (events, result) = collect(&fake, &ably, &["code"], move |_| {
        server.auths.lock().unwrap().len() >= 2
    });
    assert_eq!(result, Ok(()), "renewal never drops the connection");
    assert_eq!(connected_events(&events), vec![false], "announced once");
    assert_eq!(fake.connections(), 1, "one connection throughout");
    assert_eq!(
        fake.server.auths.lock().unwrap()[..2],
        [
            "synthetic-token-2".to_owned(),
            "synthetic-token-3".to_owned()
        ],
        "each AUTH carries the newest token"
    );
    let requests = fake.server.token_requests();
    assert!(requests.len() >= 3);
    assert!(requests.iter().all(|(_, auth, _)| auth == &basic(KEY)));
}

#[test]
fn hs2_3fy66r_a_service_auth_request_renews_at_once() {
    let fake = Fake::start(vec![Script {
        steps: vec![Step::Frame(json!({ "action": 17 }))],
        ..Script::default()
    }]);
    let server = Arc::clone(&fake.server);
    let (_, result) = collect(&fake, &adapter(), &["code"], move |_| {
        !server.auths.lock().unwrap().is_empty()
    });
    assert_eq!(result, Ok(()));
    assert_eq!(fake.server.token_requests().len(), 2);
    assert_eq!(fake.server.auths.lock().unwrap()[0], "synthetic-token-2");
    assert_eq!(fake.connections(), 1);
}

#[test]
fn hs2_3fy66r_a_token_that_lapses_mid_connection_reconnects_with_a_new_token_and_resumes() {
    let fake = Fake::start(vec![
        Script {
            connected: connected("key1", 120_000, 15_000),
            continuity: true,
            steps: vec![Step::Publish("code", "m1", push_text("acme/app", TIP_A))],
            ..Script::default()
        },
        reconnect(true),
    ]);
    // The first token is granted; every renewal fails, so it lapses on the open connection.
    {
        let mut replies = fake.server.token_replies.lock().unwrap();
        replies.push_back(TokenReply::Grant);
        for _ in 0..50 {
            replies.push_back(TokenReply::Status(
                503,
                json!({ "error": { "code": 50003, "statusCode": 503, "message": "busy" } }),
            ));
        }
    }
    let ably = AblyAdapter::with_timing(Timing {
        silence: Duration::from_secs(30),
        token_ttl: Duration::from_millis(500),
        ..FAST
    });
    let (events, result) = collect(&fake, &ably, &["code"], |_| false);
    let Err(AdapterError::Transient(message)) = result else {
        panic!("a lapsed token is transient: {result:?}");
    };
    assert!(message.contains("40142"), "{message}");
    assert_no_secret(&message);
    assert_eq!(hints(&events).len(), 1);
    assert!(fake.server.token_requests().len() >= 2, "it tried to renew");

    // The next connection asks for a new token and resumes where the lapsed one stopped.
    fake.server.token_replies.lock().unwrap().clear();
    let (events, result) = collect(&fake, &ably, &["code"], |e| !connected_events(e).is_empty());
    assert_eq!(result, Ok(()));
    assert_eq!(connected_events(&events), vec![true], "resumed");
    let queries = queries(&fake);
    assert!(queries[1].contains("resume=key1"), "{}", queries[1]);
    assert!(
        queries[1].contains("accessToken=synthetic%2Dtoken%2D2"),
        "a fresh token: {}",
        queries[1]
    );
}

#[test]
fn hs2_3fy66r_a_refused_token_request_is_an_auth_failure_and_a_failed_one_is_transient() {
    let cases = [
        (
            TokenReply::Status(
                401,
                json!({ "error": { "code": 40101, "statusCode": 401,
                    "message": "Invalid key appid.keyid:synthetic-secret-half" } }),
            ),
            "auth",
        ),
        (TokenReply::Status(403, json!({})), "auth"),
        (
            TokenReply::Status(
                400,
                json!({ "error": { "code": 40160, "statusCode": 401, "message": "capability" } }),
            ),
            "auth",
        ),
        (
            TokenReply::Status(500, json!({ "error": { "code": 50000 } })),
            "transient",
        ),
        (TokenReply::Status(201, json!({ "token": "" })), "transient"),
        (
            TokenReply::Status(200, json!({ "token": "has space" })),
            "transient",
        ),
    ];
    for (reply, kind) in cases {
        let fake = Fake::start(vec![Script::default()]);
        fake.server.token_replies.lock().unwrap().push_back(reply);
        let (events, result) = collect(&fake, &adapter(), &["code"], |_| false);
        assert!(events.is_empty());
        let message = match (&result, kind) {
            (Err(AdapterError::Auth(m)), "auth")
            | (Err(AdapterError::Transient(m)), "transient") => m,
            _ => panic!("{kind}: {result:?}"),
        };
        assert_no_secret(message);
        assert_eq!(fake.connections(), 0, "no connect without a token");
    }
}

#[test]
fn hs2_3fy66r_a_connection_test_asks_for_a_token_with_the_keys_own_capability() {
    let fake = Fake::start(vec![Script::default()]);
    assert_eq!(adapter().test(&fake.context(Some(KEY))), Ok(()));
    let requests = fake.server.token_requests();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].2.get("capability").is_none(),
        "no channels to name"
    );
    assert!(queries(&fake)[0].contains("accessToken="));
    for key in ["no-colon", ":secret", "name:", "name:has space"] {
        assert!(matches!(
            adapter().test(&fake.context(Some(key))),
            Err(AdapterError::Config(_))
        ));
    }
    assert_eq!(
        fake.server.token_requests().len(),
        1,
        "a malformed key is never sent"
    );
}

#[test]
fn hs2_3fy66r_a_refused_token_request_through_the_hub_stops_without_a_retry_loop() {
    let fake = Fake::start(vec![Script::default()]);
    fake.server
        .token_replies
        .lock()
        .unwrap()
        .push_back(TokenReply::Status(401, json!({})));
    let home = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Memory::default());
    let recorder = Arc::new(Recorder::default());
    let adapters: Vec<Arc<dyn ChangeAdapter>> = vec![Arc::new(adapter())];
    let wf = Workflow {
        home: home.path(),
        adapters: &adapters,
        secrets: secrets.as_ref(),
    };
    wf.add_connection(
        "shared",
        "ably",
        [("endpoint".to_owned(), fake.endpoint.clone())].into(),
    )
    .unwrap();
    wf.set_secret("shared", Some(KEY)).unwrap();
    wf.bind(
        "checkout:code",
        "shared",
        "ch",
        RepoIdentity {
            id: None,
            full_name: Some("acme/app".into()),
        },
        vec![],
    )
    .unwrap();
    let hub = Hub::start(
        home.path().to_path_buf(),
        adapters.clone(),
        secrets.clone(),
        recorder.clone(),
        Backoff {
            start: Duration::from_millis(20),
            cap: Duration::from_millis(50),
        },
        Duration::ZERO,
        Arc::new(|| 0),
    );
    hub.reload().unwrap();
    wait_for("auth failure", || {
        matches!(hub.health().get("shared"), Some(Health::AuthFailed { .. }))
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        fake.server.token_requests().len(),
        1,
        "a refused key is not retried"
    );
    assert_eq!(fake.connections(), 0);
    let Some(Health::AuthFailed { error }) = hub.health().get("shared").cloned() else {
        unreachable!()
    };
    assert_no_secret(&error);
    hub.shutdown();
}
