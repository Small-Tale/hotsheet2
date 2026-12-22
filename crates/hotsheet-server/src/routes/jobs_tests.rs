use super::*;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use hotsheet_jobs::watch::InProcessStream;
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FeedLine, FeedStream, FinalStatus, Job, JobKind,
    JobUpdate, LeaseToken, NewJob, Outcome, StoreConfig,
};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const SECRET: &str = "synthetic-job-secret";
const ORIGIN: &str = "http://localhost:4175";

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    checkout: String,
    state: AppState,
    router: axum::Router,
    /// The deterministic file-event service the Job watcher runs on (HS2-BN9MMJ).
    stream: InProcessStream,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state.begin_stopping();
    }
}

impl Fixture {
    fn new() -> Self {
        Self::configured(|state| state)
    }

    /// A fixture whose state `configure` adjusts before its Job watcher and router start.
    fn configured(configure: impl FnOnce(AppState) -> AppState) -> Self {
        Self::configured_checkout("code", configure)
    }

    fn configured_checkout(name: &str, configure: impl FnOnce(AppState) -> AppState) -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let code = root.path().join(name);
        std::fs::create_dir(&code).unwrap();
        let tickets =
            FsStore::init_git(root.path().join("tickets"), &StoreMetadata::new("SYN")).unwrap();
        let registry =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
        let checkout = registry
            .register(
                &code,
                Some("synthetic"),
                None,
                vec![tickets.root().to_path_buf()],
            )
            .unwrap()
            .id;
        let state = configure(
            AppState::new(tickets, SECRET.into())
                .unwrap()
                .with_machine_home(&home)
                .with_checkout_registry(home.join("checkouts.json"))
                .with_default_codex_home(home.join("no-codex"))
                .with_remote_auth(home.join("remote-auth.json"))
                .unwrap(),
        );
        let stream = InProcessStream::default();
        state
            .job_watch
            .ensure_with(
                &home,
                &state.event_log,
                &state.events,
                stream.start_stream(),
            )
            .unwrap();
        let router = crate::app(state.clone());
        Self {
            _root: root,
            home,
            checkout,
            state,
            router,
            stream,
        }
    }
    fn store(&self) -> JobStore {
        JobStore::at(&self.home)
    }
    /// Report a Job store write for `checkout` the way the platform service would.
    fn job_written(&self, checkout: &str) {
        self.stream.changed(
            &self
                .store()
                .checkout_dir(checkout)
                .unwrap()
                .join("revision"),
        );
    }
    fn route(&self, suffix: &str) -> String {
        format!("/checkouts/{}/jobs{suffix}", self.checkout)
    }
    fn create(&self, cancel: bool) -> Job {
        self.store()
            .create(NewJob {
                checkout_id: self.checkout.clone(),
                title: "Synthetic server Job".into(),
                job_key: "synthetic".into(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic".into(),
                },
                capabilities: Capabilities {
                    cancel,
                    ..Capabilities::default()
                },
                ticket: Some(hotsheet_jobs::TicketLink {
                    connection_id: "synthetic-connection".into(),
                    native_id: "synthetic-ticket".into(),
                }),
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap()
    }
    fn running(&self, cancel: bool) -> (Job, LeaseToken) {
        let job = self.create(cancel);
        self.store()
            .acquire(
                &self.checkout,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap()
    }
    async fn request(&self, method: &str, path: &str) -> (StatusCode, Value) {
        let (status, body, _) = request(
            &self.router,
            method,
            path,
            &[("x-hotsheet-secret", SECRET)],
            None,
        )
        .await;
        (status, body)
    }
}

async fn request(
    router: &axum::Router,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value, HeaderMap) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("origin", ORIGIN);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        headers,
    )
}

#[tokio::test]
async fn hs2_wpfws8_rest_reads_cursor_gaps_capabilities_and_terminal_dismissal() {
    let fx = Fixture::new();
    let (job, token) = fx.running(false);
    let bounded = JobStore::with(
        &fx.home,
        Arc::new(hotsheet_jobs::SystemClock),
        Arc::new(hotsheet_jobs::UlidSource),
        StoreConfig {
            max_feed_bytes: 16 * 1024,
            ..StoreConfig::default()
        },
    );
    bounded
        .update(
            &fx.checkout,
            &job.id,
            &token,
            JobUpdate {
                feed: (0..20)
                    .map(|_| FeedLine {
                        stream: FeedStream::Info,
                        text: "s".repeat(2000),
                    })
                    .collect(),
                ..JobUpdate::default()
            },
        )
        .unwrap();
    let (status, list) = fx.request("GET", &fx.route("")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["jobs"][0]["id"], job.id);
    assert_eq!(list["jobs"][0]["liveness"], "live");
    assert!(list["epoch"].is_string());
    assert!(list["cursor"].is_u64());
    assert!(list["jobs"][0].get("hook").is_none());
    let (status, page) = fx
        .request(
            "GET",
            &fx.route(&format!("/{}/feed?after=0&limit=2", job.id)),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    assert!(page["gap"]["to_seq"].as_u64().unwrap() > 0);
    let (_, next) = fx
        .request(
            "GET",
            &fx.route(&format!(
                "/{}/feed?after={}&limit=2",
                job.id, page["cursor"]
            )),
        )
        .await;
    assert!(next["cursor"].as_u64().unwrap() > page["cursor"].as_u64().unwrap());
    assert!(next["gap"].is_null());
    assert_eq!(
        fx.request("GET", &fx.route(&format!("/{}/feed?limit=0", job.id)))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        fx.request("POST", &fx.route(&format!("/{}/cancel", job.id)))
            .await
            .1["code"],
        "job_unsupported"
    );
    assert_eq!(
        fx.request("POST", &fx.route(&format!("/{}/dismiss", job.id)))
            .await
            .0,
        StatusCode::CONFLICT
    );
    fx.store()
        .finish(
            &fx.checkout,
            &job.id,
            &token,
            FinalStatus::Succeeded,
            Outcome::default(),
        )
        .unwrap();
    assert_eq!(
        fx.request("GET", &fx.route(&format!("/{}", job.id)))
            .await
            .1["status"],
        "succeeded"
    );
    assert_eq!(
        fx.request("POST", &fx.route(&format!("/{}/dismiss", job.id)))
            .await
            .1["dismissed"],
        true
    );
    assert_eq!(
        fx.request("GET", &fx.route(&format!("/{}", job.id)))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fx.request("GET", "/checkouts/missing/jobs").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        fx.request("GET", &fx.route("/invalid-id")).await.0,
        StatusCode::BAD_REQUEST
    );
}

#[cfg(unix)]
#[tokio::test]
async fn hs2_wpfws8_server_cancellation_uses_the_registered_private_hook_once() {
    let fx = Fixture::new();
    let (job, _) = fx.running(true);
    hotsheet_launch::job_control::ReportedControl::new(
        None,
        Some(vec![
            "sh".into(),
            "-c".into(),
            "printf synthetic >> hook-result".into(),
        ]),
        fx._root.path().to_path_buf(),
        5,
    )
    .unwrap()
    .register(&fx.store(), &fx.checkout, &job.id)
    .unwrap();
    for _ in 0..2 {
        let (status, answer) = fx
            .request("POST", &fx.route(&format!("/{}/cancel", job.id)))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["status"], "cancelled");
        assert!(!answer.to_string().contains("hook-result"));
    }
    assert_eq!(
        std::fs::read_to_string(fx._root.path().join("hook-result")).unwrap(),
        "synthetic"
    );
}

async fn browser(fx: &Fixture, role: &str) -> (String, String, String) {
    let (_, pair, _) = request(
        &fx.router,
        "POST",
        "/remote-auth/pair",
        &[],
        Some(json!({"label":"Synthetic Jobs reader"})),
    )
    .await;
    let id = pair["id"].as_str().unwrap().to_owned();
    let (status, _, _) = request(
        &fx.router,
        "POST",
        "/remote-auth/owner/approve",
        &[("x-hotsheet-secret", SECRET)],
        Some(json!({"id":id,"role":role})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, device, headers) = request(
        &fx.router,
        "POST",
        "/remote-auth/redeem",
        &[],
        Some(json!({"id":id,"challenge":pair["challenge"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cookies: Vec<_> = headers
        .get_all("set-cookie")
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
    let csrf = cookies[1].split_once('=').unwrap().1.to_owned();
    (
        device["id"].as_str().unwrap().to_owned(),
        cookies[0].clone(),
        csrf,
    )
}

#[tokio::test]
async fn hs2_wpfws8_read_only_csrf_and_revocation_guard_job_actions_and_feed() {
    let fx = Fixture::new();
    let job = fx.create(true);
    assert_eq!(
        request(&fx.router, "GET", &fx.route(""), &[], None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (id, cookie, csrf) = browser(&fx, "read_only").await;
    let headers = [
        ("cookie", cookie.as_str()),
        ("x-hotsheet-csrf", csrf.as_str()),
    ];
    assert_eq!(
        request(&fx.router, "GET", &fx.route(""), &headers, None)
            .await
            .0,
        StatusCode::OK
    );
    // HS2-R31A38: stop watching is a write too.
    for action in ["cancel", "stop-watching", "dismiss"] {
        assert_eq!(
            request(
                &fx.router,
                "POST",
                &fx.route(&format!("/{}/{action}", job.id)),
                &headers,
                None
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let (status, _, _) = request(
        &fx.router,
        "DELETE",
        &format!("/remote-auth/owner/devices/{id}"),
        &[("x-hotsheet-secret", SECRET)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        request(
            &fx.router,
            "GET",
            &fx.route(&format!("/{}/feed", job.id)),
            &headers,
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (_, cookie, csrf) = browser(&fx, "read_write").await;
    let path = fx.route(&format!("/{}/cancel", job.id));
    assert_eq!(
        request(
            &fx.router,
            "POST",
            &path,
            &[("cookie", cookie.as_str())],
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, answer, _) = request(
        &fx.router,
        "POST",
        &path,
        &[
            ("cookie", cookie.as_str()),
            ("x-hotsheet-csrf", csrf.as_str()),
        ],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["status"], "cancelled");
}

struct Serving(tokio::task::JoinHandle<()>);
impl Drop for Serving {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[tokio::test]
async fn hs2_my5648_real_idle_socket_receives_deadlines_and_journal_changes_without_polling() {
    use futures_util::StreamExt;
    use hotsheet_jobs::{Clock, Liveness, ManualClock, SequenceIds, Status, SystemClock};
    use hotsheet_process_journal::{ExitReason, LaunchMeta, ProcessJournal, Purpose};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct ReceiveEvidence<'a> {
        state: &'a AppState,
        checkout: &'a str,
        clock: &'a ManualClock,
        requests: &'a AtomicUsize,
        last_job_cursor: Option<u64>,
    }

    impl ReceiveEvidence<'_> {
        async fn next(
            &mut self,
            socket: &mut tokio_tungstenite::WebSocketStream<
                tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
            >,
            phase: &str,
            after_cursor: Option<u64>,
        ) -> Value {
            let mut ignored_frames = 0;
            let result = tokio::time::timeout(Duration::from_secs(30), async {
                loop {
                    let message = match socket.next().await {
                        Some(Ok(message)) => message,
                        Some(Err(_)) => return Err("socket read failed"),
                        None => return Err("socket ended"),
                    };
                    if let Some(event) = mirrored(&message)
                        && event["kind"] == "jobs_changed"
                    {
                        return Ok(event);
                    }
                    ignored_frames += 1;
                }
            })
            .await;
            let failure = match result {
                Ok(Ok(event)) => {
                    self.last_job_cursor = event["cursor"].as_u64();
                    return event;
                }
                Ok(Err(failure)) => failure,
                Err(_) => "30-second receive timed out",
            };
            // HS2-EKK06W: distinguish a missing publication from a missing socket frame
            // without a request or a watcher scan. Inspect cursor metadata only on failure.
            let (ring_cursor, recent_job_cursors) = self.state.event_log.try_lock().map_or_else(
                |_| (None, Vec::new()),
                |log| (Some(log.seq), log.recent_job_change_cursors(self.checkout)),
            );
            panic!(
                "{phase}: {failure}; clock_ms={}, http_requests={}, ignored_frames={ignored_frames}, \
                 after_cursor={after_cursor:?}, last_socket_job_cursor={:?}, \
                 ring_cursor={ring_cursor:?}, recent_checkout_job_cursors={recent_job_cursors:?}",
                self.clock.now_ms(),
                self.requests.load(Ordering::SeqCst),
                self.last_job_cursor,
            );
        }
    }

    let fx = Fixture::new();
    fx.state.job_watch.stop();
    // HS2-0A766B: the socket and HTTP server are real, but file events come from the
    // in-process stream, so an fseventsd backlog cannot hold a write's push past the receive
    // deadline. `job_watch_tests` keeps the real-stream smoke test.
    let clock = Arc::new(ManualClock::at(SystemClock.now_ms()));
    let store = JobStore::with(
        &fx.home,
        clock.clone(),
        Arc::new(SequenceIds::default()),
        StoreConfig {
            lease_ms: 1_000,
            lost_after_ms: 2_000,
            retain_failed_ms: 4_000,
            ..StoreConfig::default()
        },
    );
    fx.state
        .job_watch
        .ensure_store(
            &fx.home,
            &fx.state.event_log,
            &fx.state.events,
            fx.stream.start_stream(),
            store.clone(),
        )
        .unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let router = fx.router.clone().layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            count.fetch_add(1, Ordering::SeqCst);
            next.run(request)
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let _server = Serving(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    }));
    let base = format!("http://{address}");
    let (mut socket, _) = tickets_socket(address, &fx.checkout).await;
    let mut evidence = ReceiveEvidence {
        state: &fx.state,
        checkout: &fx.checkout,
        clock: &clock,
        requests: &requests,
        last_job_cursor: None,
    };
    let job = fx.create(false);
    let (job, _) = store
        .acquire(
            &fx.checkout,
            &job.id,
            Acquire {
                owner: "synthetic".into(),
                status: ActiveStatus::Running,
                launch_id: None,
                external: None,
            },
        )
        .unwrap();
    fx.job_written(&fx.checkout);
    evidence
        .next(&mut socket, "reported create/acquire", None)
        .await;
    // An explicit initial snapshot settles any overlapping native write delivery.
    let initial = http_get(format!("{base}{}", fx.route(""))).await;
    let cursor = initial["cursor"].as_u64().unwrap();
    let before = requests.load(Ordering::SeqCst);
    let revision = store.revision(&fx.checkout).unwrap();
    clock.advance(1_000);
    fx.state.job_watch.wake_deadlines();
    let event = loop {
        let event = evidence
            .next(&mut socket, "reported stalled", Some(cursor))
            .await;
        if event["cursor"].as_u64().unwrap() > cursor {
            break event;
        }
    };
    assert_eq!(event["store"], fx.checkout);
    assert!(event.get("message").is_none());
    assert_eq!(
        store
            .get(&fx.checkout, &job.id)
            .unwrap()
            .liveness(store.now_ms()),
        Liveness::Stalled
    );
    assert_eq!(store.revision(&fx.checkout).unwrap(), revision);
    clock.advance(2_000);
    fx.state.job_watch.wake_deadlines();
    evidence.next(&mut socket, "reported lost", None).await;
    assert_eq!(
        store.get(&fx.checkout, &job.id).unwrap().status,
        Status::Lost
    );
    clock.advance(4_000);
    fx.state.job_watch.wake_deadlines();
    evidence.next(&mut socket, "reported retention", None).await;
    assert!(store.list(&fx.checkout).unwrap().jobs.is_empty());
    assert_eq!(
        requests.load(Ordering::SeqCst),
        before,
        "deadlines issue no HTTP requests"
    );
    assert!(
        http_get(format!("{base}{}", fx.route(""))).await["jobs"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let journal = ProcessJournal::at(&fx.home);
    let launch = journal
        .start(LaunchMeta {
            pid: 1,
            supervisor_pid: 1,
            supervisor: "synthetic".into(),
            purpose: Purpose::CliExternal,
            project_id: None,
            session_id: None,
            binary_revision: None,
        })
        .unwrap();
    let request = NewJob {
        checkout_id: fx.checkout.clone(),
        title: "Synthetic owned Job".into(),
        job_key: "synthetic-owned".into(),
        kind: JobKind {
            family: ProducerFamily::Owned,
            name: "synthetic".into(),
        },
        capabilities: Capabilities::default(),
        ticket: None,
        external: None,
        retry_of: None,
        url: None,
    };
    let job = store.create(request).unwrap();
    let (job, _) = store
        .acquire(
            &fx.checkout,
            &job.id,
            Acquire {
                owner: "synthetic-owned".into(),
                status: ActiveStatus::Running,
                launch_id: Some(launch.launch_id.clone()),
                external: None,
            },
        )
        .unwrap();
    fx.job_written(&fx.checkout);
    evidence
        .next(&mut socket, "owned create/acquire", None)
        .await;
    let initial = http_get(format!("{base}{}", fx.route(""))).await;
    let cursor = initial["cursor"].as_u64().unwrap();
    let before = requests.load(Ordering::SeqCst);
    clock.advance(1_000);
    fx.state.job_watch.wake_deadlines();
    loop {
        if evidence
            .next(&mut socket, "owned stalled", Some(cursor))
            .await["cursor"]
            .as_u64()
            .unwrap()
            > cursor
        {
            break;
        }
    }
    assert_eq!(
        store.get(&fx.checkout, &job.id).unwrap().status,
        Status::Running
    );
    journal
        .finish(&launch.launch_id, ExitReason::Completed)
        .unwrap();
    fx.stream.changed(
        &fx.home
            .join("processes")
            .join(format!("{}.json", launch.launch_id)),
    );
    evidence
        .next(&mut socket, "owned journal finish", None)
        .await;
    assert_eq!(
        store.get(&fx.checkout, &job.id).unwrap().status,
        Status::Lost
    );
    assert_eq!(
        requests.load(Ordering::SeqCst),
        before,
        "journal delivery issues no HTTP requests"
    );
}

/// HS2-WFNQKA: the checkout-scoped `tickets` channel socket, after its welcome (returned). Its
/// hello holds the checkout's presence lease, as the removed `/ws/sync` socket did.
async fn tickets_socket(
    address: std::net::SocketAddr,
    checkout: &str,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    Value,
) {
    use futures_util::{SinkExt, StreamExt};
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://{address}/rt/tickets/ws?secret={SECRET}&scope=checkout&checkout={checkout}&client=jobs-tab"
    ))
    .await
    .unwrap();
    socket
        .send(tokio_tungstenite::tungstenite::Message::Text(
            serde_json::json!({"type": "hello", "protocol": 1, "topics": ["store:*"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let welcome = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            if let Ok(text) = message.to_text()
                && let Ok(message) = serde_json::from_str::<Value>(text)
                && message["type"] == "welcome"
            {
                break message;
            }
        }
    })
    .await
    .expect("the tickets channel welcomes the socket");
    (socket, welcome)
}

/// The change event a channel frame mirrors, if it is an event frame.
fn mirrored(message: &tokio_tungstenite::tungstenite::Message) -> Option<Value> {
    let frame: Value = serde_json::from_str(message.to_text().ok()?).ok()?;
    (frame["type"] == "event").then(|| frame["data"].clone())
}

async fn http_get(url: String) -> Value {
    tokio::task::spawn_blocking(move || {
        let mut response = hotsheet_http::run(
            &hotsheet_http::agent(),
            "GET",
            &url,
            &[("x-hotsheet-secret", SECRET)],
            None,
        )
        .unwrap();
        serde_json::from_str(&response.body_mut().read_to_string().unwrap()).unwrap()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn hs2_v9jf3z_rest_and_socket_use_the_full_registered_checkout_identity() {
    use futures_util::{SinkExt, StreamExt};
    let fx = Fixture::configured_checkout(&"x".repeat(148), |state| state);
    assert_eq!(fx.checkout.len(), 161);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = fx.router.clone();
    let _server = Serving(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    }));
    let (mut socket, welcome) = tickets_socket(address, &fx.checkout).await;
    assert_eq!(welcome["checkout_scope"], fx.checkout);
    let epoch = welcome["epoch"].as_str().unwrap();
    let job = fx.create(true);
    fx.job_written(&fx.checkout);
    let (event, seq) = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            let frame: Value = message
                .to_text()
                .ok()
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or_default();
            if frame["type"] == "event" && frame["data"]["kind"] == "jobs_changed" {
                break (frame["data"].clone(), frame["seq"].as_u64().unwrap());
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(event["store"], fx.checkout);
    let (status, listing) = fx.request("GET", &fx.route("")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listing["jobs"][0]["checkout_id"], fx.checkout);
    let (status, read) = fx.request("GET", &fx.route(&format!("/{}", job.id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read["checkout_id"], fx.checkout);

    socket
        .send(tokio_tungstenite::tungstenite::Message::Close(None))
        .await
        .unwrap();
    fx.create(false);
    fx.job_written(&fx.checkout);
    // HS2-V9JF3Z: replay through the same registered checkout scope after reconnect.
    let replay = http_get(format!(
        "http://{address}/rt/tickets/poll?protocol=1&topic=store:*&scope=checkout&checkout={}&client=jobs-tab&epoch={epoch}&after={seq}&wait_ms=30000",
        fx.checkout
    ))
    .await;
    assert!(
        replay["events"].as_array().unwrap().iter().any(|event| {
            event["data"]["kind"] == "jobs_changed" && event["data"]["store"] == fx.checkout
        }),
        "{replay}"
    );
}

#[tokio::test]
async fn hs2_wpfws8_real_socket_native_push_reconnect_idle_and_restart() {
    use futures_util::{SinkExt, StreamExt};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let fx = Fixture::new();
    // HS2-0A766B: real socket, long poll and restart on the fixture's in-process stream, so an
    // fseventsd backlog cannot leave the replay without its change. The platform service has
    // its own smoke test in `job_watch_tests`.
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let router = fx.router.clone().layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            count.fetch_add(1, Ordering::SeqCst);
            next.run(request)
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let _server = Serving(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    }));
    let base = format!("http://{address}");
    let initial = http_get(format!("{base}{}", fx.route(""))).await;
    let (mut socket, welcome) = tickets_socket(address, &fx.checkout).await;
    let epoch = welcome["epoch"].as_str().unwrap().to_owned();
    fx.create(false);
    fx.job_written(&fx.checkout);
    let (pushed, pushed_seq): (Value, u64) = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            let frame: Value = message
                .to_text()
                .ok()
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or_default();
            if frame["type"] == "event" && frame["data"]["kind"] == "jobs_changed" {
                break (frame["data"].clone(), frame["seq"].as_u64().unwrap());
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(pushed["store"], fx.checkout);
    assert!(
        pushed.get("message").is_none(),
        "events contain no feed content"
    );
    socket
        .send(tokio_tungstenite::tungstenite::Message::Close(None))
        .await
        .unwrap();
    fx.create(false);
    fx.job_written(&fx.checkout);
    // HS2-WFNQKA: the scoped channel's long poll replays from the socket's last sequence.
    let channel_poll = |after: u64, wait_ms: u64| {
        format!(
            "{base}/rt/tickets/poll?protocol=1&topic=store:*&scope=checkout&checkout={}&client=jobs-tab&epoch={epoch}&after={after}&wait_ms={wait_ms}",
            fx.checkout
        )
    };
    let replay = http_get(channel_poll(pushed_seq, 30_000)).await;
    assert!(
        replay["events"].as_array().unwrap().iter().any(|event| {
            event["data"]["kind"] == "jobs_changed" && event["data"]["store"] == fx.checkout
        }),
        "{replay}"
    );
    let current = http_get(format!("{base}{}", fx.route(""))).await;
    assert_eq!(current["jobs"].as_array().unwrap().len(), 2);
    // Wait until the replay has reached every change this write published.
    let mut seq = replay["seq"].as_u64().unwrap();
    loop {
        let page = http_get(channel_poll(seq, 0)).await;
        if page["events"].as_array().unwrap().is_empty() {
            break;
        }
        seq = page["seq"].as_u64().unwrap();
    }
    let before = requests.load(Ordering::SeqCst);
    let began = std::time::Instant::now();
    let idle = http_get(channel_poll(seq, 200)).await;
    assert!(idle["events"].as_array().unwrap().is_empty(), "{idle}");
    assert!(began.elapsed() >= Duration::from_millis(150));
    assert_eq!(
        requests.load(Ordering::SeqCst),
        before + 1,
        "one genuine idle wait"
    );

    fx.state.begin_stopping();
    let restarted = AppState::new(fx.state.store.clone(), SECRET.into())
        .unwrap()
        .with_machine_home(&fx.home)
        .with_checkout_registry(fx.home.join("checkouts.json"));
    let router = crate::app(restarted.clone());
    let (status, page, _) = request(
        &router,
        "GET",
        &fx.route(""),
        &[("x-hotsheet-secret", SECRET)],
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        page["jobs"].as_array().unwrap().len(),
        2,
        "records survive server restart"
    );
    assert_ne!(
        page["epoch"], initial["epoch"],
        "client can detect a new replay ring"
    );
    restarted.begin_stopping();
}

async fn mcp_job_call(base: &str, checkout: &str, action: &str, args: Value) -> Value {
    let base = base.to_owned();
    let checkout = checkout.to_owned();
    let name = format!("hotsheet_job_{action}");
    tokio::task::spawn_blocking(move || {
        let backend = hotsheet_mcp::HttpBackend::new(base, SECRET);
        let response = hotsheet_mcp::handle_message_for_checkout(
            &json!({
                "jsonrpc":"2.0", "id":1, "method":"tools/call",
                "params":{"name":name,"arguments":args}
            }),
            &backend,
            Some(&checkout),
        )
        .unwrap();
        assert_ne!(response["result"]["isError"], true, "{response}");
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn hs2_b2pavj_http_mcp_reports_on_the_host_and_read_only_cannot_report() {
    let fx = Fixture::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = fx.router.clone();
    let _server = Serving(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    }));
    let job = mcp_job_call(
        &base,
        &fx.checkout,
        "start",
        json!({
            "title":"Synthetic HTTP producer", "job_key":"synthetic-http",
            "ticket":{"connection_id":"synthetic-source","native_id":"synthetic-ticket"}
        }),
    )
    .await;
    let id = &job["id"];
    let token = &job["producer_token"];
    assert_eq!(
        fx.store()
            .get(&fx.checkout, id.as_str().unwrap())
            .unwrap()
            .title,
        "Synthetic HTTP producer"
    );
    mcp_job_call(&base, &fx.checkout, "step", json!({"id":id,"producer_token":token,"step":{"id":"tests","label":"Synthetic tests","status":"active","weight":1,"total":2},"report_seq":1})).await;
    mcp_job_call(
        &base,
        &fx.checkout,
        "progress",
        json!({"id":id,"producer_token":token,"step":"tests","done":1,"report_seq":2}),
    )
    .await;
    mcp_job_call(&base, &fx.checkout, "feed", json!({"id":id,"producer_token":token,"text":"synthetic detail","stream":"info","report_seq":3})).await;
    let read = mcp_job_call(&base, &fx.checkout, "get", json!({"id":id,"after":0})).await;
    assert_eq!(read["job"]["steps"][0]["done"], 1);
    assert_eq!(read["feed"]["entries"][0]["text"], "synthetic detail");
    assert_eq!(
        mcp_job_call(&base, &fx.checkout, "list", json!({})).await["jobs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (_, cookie, csrf) = browser(&fx, "read_only").await;
    let (status, _, _) = request(
        &fx.router,
        "POST",
        &fx.route("/report"),
        &[
            ("cookie", cookie.as_str()),
            ("x-hotsheet-csrf", csrf.as_str()),
        ],
        Some(json!({"action":"finish","id":id,"producer_token":token,"status":"failed"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        mcp_job_call(
            &base,
            &fx.checkout,
            "finish",
            json!({"id":id,"producer_token":token,"status":"succeeded"})
        )
        .await["status"],
        "succeeded"
    );
    assert_eq!(fx.store().list(&fx.checkout).unwrap().jobs.len(), 1);
}

/// HS2-3HV327: a feed report is bounded by its 1 MiB of text, not the store's 256-line update
/// batch, over HTTP-backed MCP and the REST report route alike, and is accepted whole or not at
/// all.
#[tokio::test]
async fn hs2_3hv327_http_feed_reports_take_300_lines_and_exactly_1_mib() {
    let fx = Fixture::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = fx.router.clone();
    let _server = Serving(tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    }));
    let job = mcp_job_call(
        &base,
        &fx.checkout,
        "start",
        json!({"title":"Synthetic long output", "job_key":"synthetic-feed"}),
    )
    .await;
    let id = job["id"].as_str().unwrap().to_owned();
    let token = job["producer_token"].clone();
    // 300 short lines through HTTP-backed MCP: one report, in order.
    let text: String = (1..=300)
        .map(|line| format!("synthetic {line}\n"))
        .collect();
    mcp_job_call(
        &base,
        &fx.checkout,
        "feed",
        json!({"id":id,"producer_token":token,"text":text,"stream":"out","report_seq":1}),
    )
    .await;
    let read = mcp_job_call(
        &base,
        &fx.checkout,
        "get",
        json!({"id":id,"after":0,"limit":1000}),
    )
    .await;
    let entries = read["feed"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 300);
    assert_eq!(entries[0]["text"], "synthetic 1");
    assert_eq!(entries[299]["text"], "synthetic 300");
    assert!(read["feed"]["gap"].is_null());

    let report = |text: String, report_seq: u64| {
        let router = fx.router.clone();
        let path = fx.route("/report");
        let body = json!({"action":"feed","id":id,"producer_token":token,"text":text,"stream":"out","report_seq":report_seq});
        async move {
            request(
                &router,
                "POST",
                &path,
                &[("x-hotsheet-secret", SECRET)],
                Some(body),
            )
            .await
            .0
        }
    };
    // One byte over 1 MiB through REST: refused, and nothing is appended.
    assert_eq!(
        report("y".repeat(1_048_577), 2).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        fx.store().get(&fx.checkout, &id).unwrap().feed.next_seq,
        301
    );
    // Exactly 1 MiB through REST: accepted whole, so every line takes its sequence number.
    let line = format!("{}\n", "z".repeat(1023));
    let exact = line.repeat(1_048_576 / line.len());
    assert_eq!(exact.len(), 1_048_576);
    assert_eq!(report(exact, 3).await, StatusCode::OK);
    assert_eq!(
        fx.store().get(&fx.checkout, &id).unwrap().feed.next_seq,
        301 + 1024
    );
}

#[tokio::test]
async fn hs2_eywd98_reported_writes_publish_jobs_changed_without_a_file_event() {
    // The fixture's file-event service delivers nothing unless a test reports a write, so every
    // invalidation below comes from the route itself, as it must when fseventsd is backlogged.
    let fx = Fixture::new();
    let published = |fx: &Fixture| {
        fx.state
            .event_log
            .lock()
            .unwrap()
            .recent_job_change_cursors(&fx.checkout)
            .len()
    };
    let report = |body: Value| {
        let router = fx.router.clone();
        let path = fx.route("/report");
        async move {
            let (status, answer, _) = request(
                &router,
                "POST",
                &path,
                &[("x-hotsheet-secret", SECRET)],
                Some(body),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            answer
        }
    };
    assert_eq!(published(&fx), 0);
    let job = report(json!({
        "action": "start",
        "title": "Synthetic announced Job",
        "job_key": "synthetic-announced",
    }))
    .await;
    assert_eq!(published(&fx), 1, "a reported start publishes at once");
    report(json!({
        "action": "finish",
        "id": job["id"],
        "producer_token": job["producer_token"],
        "status": "succeeded",
    }))
    .await;
    assert_eq!(published(&fx), 2, "a reported finish publishes at once");
    let (status, answer) = fx
        .request(
            "POST",
            &fx.route(&format!("/{}/dismiss", job["id"].as_str().unwrap())),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(published(&fx), 3, "a dismissal publishes at once");
    // A rejected report changes nothing and publishes nothing.
    let (status, _, _) = request(
        &fx.router,
        "POST",
        &fx.route("/report"),
        &[("x-hotsheet-secret", SECRET)],
        Some(json!({
            "action": "finish",
            "id": "missing",
            "producer_token": job["producer_token"],
            "status": "failed",
        })),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(published(&fx), 3);
}

#[tokio::test]
async fn hs2_h36qps_a_followed_ci_report_publishes_its_watch_job_without_a_file_event() {
    // The server writes the GitHub Actions watch Job inside the CI report. An open client must
    // hear of it at once, not when the platform file-event service delivers the write, which
    // this fixture never does unless a test reports one.
    struct Monitor;
    impl hotsheet_orchestration::JobMonitor for Monitor {
        fn ensure(&self, _home: &std::path::Path) -> std::io::Result<bool> {
            Ok(false)
        }
    }
    struct Token;
    impl crate::ci_follow::TokenProbe for Token {
        fn available(&self, _home: &std::path::Path) -> bool {
            true
        }
    }
    let fx = Fixture::configured(|state| {
        state.with_ci_follow(crate::ci_follow::CiFollow::new(
            Some(Arc::new(Monitor)),
            Arc::new(Token),
        ))
    });
    let published = |fx: &Fixture| {
        fx.state
            .event_log
            .lock()
            .unwrap()
            .recent_job_change_cursors(&fx.checkout)
            .len()
    };
    assert_eq!(published(&fx), 0);
    let (status, answer, _) = request(
        &fx.router,
        "POST",
        &format!("/checkouts/{}/ci-status", fx.checkout),
        &[("x-hotsheet-secret", SECRET)],
        Some(json!({
            "status": "in_progress",
            "branch": "main",
            "sha": "9f8e7d6c5b4a0000000000000000000000000000",
            "workflow": "Platforms",
            "run_url": "https://github.com/acme/widgets/actions/runs/2",
            "started_at_ms": 1_000,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["follow"], "started", "{answer}");
    assert_eq!(fx.store().list(&fx.checkout).unwrap().jobs.len(), 1);
    assert_eq!(
        published(&fx),
        1,
        "the followed report publishes its watch Job at once"
    );
}

/// HS2-R31A38 (docs/33 §33.7): a watch Job without the `cancel` capability cannot be cancelled,
/// but every watch Job can be stopped watching. A queued Job ends at once as `cancelled` with
/// `refs.cancel = stopped_watching`; an active Job records the request for its monitor; a
/// repeated request answers again; other Job kinds are refused.
#[tokio::test]
async fn hs2_r31a38_rest_stops_watching_a_watch_job_without_cancelling_it() {
    let fx = Fixture::new();
    let watch = |title: &str| {
        fx.store()
            .create(NewJob {
                checkout_id: fx.checkout.clone(),
                title: title.into(),
                job_key: "synthetic-watch".into(),
                kind: JobKind {
                    family: ProducerFamily::Watch,
                    name: "synthetic".into(),
                },
                capabilities: Capabilities::default(),
                ticket: None,
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap()
    };
    let queued = watch("Synthetic queued watch");
    let path = |job: &Job, action: &str| fx.route(&format!("/{}/{action}", job.id));
    // The failure scenario: cancel is refused for a watch Job without the capability.
    let (status, refused) = fx.request("POST", &path(&queued, "cancel")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "job_unsupported");
    for _ in 0..2 {
        let (status, stopped) = fx.request("POST", &path(&queued, "stop-watching")).await;
        assert_eq!(status, StatusCode::OK, "{stopped}");
        assert_eq!(stopped["status"], "cancelled");
        assert_eq!(stopped["outcome"]["refs"]["cancel"], "stopped_watching");
        assert!(stopped["stop_watching_requested_ms"].is_u64());
        assert!(
            stopped["cancel_requested_ms"].is_null(),
            "not a cancel request"
        );
    }
    // An active watch Job keeps running until its monitor confirms the request.
    let active = watch("Synthetic running watch");
    fx.store()
        .acquire(
            &fx.checkout,
            &active.id,
            Acquire {
                owner: "synthetic-monitor".into(),
                status: ActiveStatus::Waiting,
                launch_id: None,
                external: None,
            },
        )
        .unwrap();
    let (status, requested) = fx.request("POST", &path(&active, "stop-watching")).await;
    assert_eq!(status, StatusCode::OK, "{requested}");
    assert_eq!(requested["status"], "waiting");
    assert!(requested["stop_watching_requested_ms"].is_u64());
    assert_eq!(
        fx.request("POST", &path(&active, "stop-watching")).await.1["stop_watching_requested_ms"],
        requested["stop_watching_requested_ms"],
        "a repeated request keeps the first time"
    );
    // Other Job kinds have no watch to stop.
    let reported = fx.create(true);
    let (status, other) = fx.request("POST", &path(&reported, "stop-watching")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{other}");
    assert_eq!(other["code"], "job_unsupported");
    assert_eq!(
        fx.request(
            "POST",
            &fx.route(&format!("/{}/stop-watching", hotsheet_model::Ulid::new()))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}
