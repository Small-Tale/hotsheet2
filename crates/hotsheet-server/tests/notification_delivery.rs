//! HS2-R5HTZN E2E: notifier administration over HTTP, and real change-bus events (ticket
//! transitions, permission requests, published notifications) delivered through the
//! running notification router to a faithful fake ntfy transport.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_notify::builtin::ntfy::Ntfy;
use hotsheet_notify::http::{HttpRequest, HttpResponse, HttpTransport};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "test-secret";

/// Records each request and wakes the waiting test, replying like ntfy.sh does.
struct SignallingHttp {
    sent: Mutex<tokio::sync::mpsc::UnboundedSender<HttpRequest>>,
    // HS2-NPBQX5: absent in ordinary harnesses; one controlled send return only.
    return_gate: Mutex<Option<SendReturnGate>>,
}

struct SendReturnGate {
    released: std::sync::mpsc::Receiver<()>,
    deadline: Instant,
}

struct ReleaseSend(Option<std::sync::mpsc::Sender<()>>);

impl ReleaseSend {
    fn release(&mut self) {
        self.0
            .take()
            .expect("owned send gate is released once")
            .send(())
            .expect("owned send gate remains within its deadline");
    }
}

impl Drop for ReleaseSend {
    fn drop(&mut self) {
        if let Some(release) = self.0.take() {
            let _ = release.send(());
        }
    }
}

impl HttpTransport for SignallingHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let _ = self.sent.lock().unwrap().send(request.clone());
        let gate = self.return_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            gate.released
                .recv_timeout(gate.deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| {
                    "HS2-NPBQX5 owned send return exceeded delivery deadline".to_string()
                })?;
        }
        Ok(HttpResponse {
            status: 200,
            body: r#"{"id":"ntfy-1","event":"message"}"#.into(),
        })
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    home: std::path::PathBuf,
    store_id: String,
    state: AppState,
    received: tokio::sync::mpsc::UnboundedReceiver<HttpRequest>,
    transport: std::sync::Weak<SignallingHttp>,
}

impl Harness {
    fn hold_next_send(&self, deadline: Instant) -> ReleaseSend {
        let transport = self
            .transport
            .upgrade()
            .expect("owned fake transport is live");
        let (release, released) = std::sync::mpsc::channel();
        let mut gate = transport.return_gate.lock().unwrap();
        assert!(gate.is_none(), "one owned send return gate at a time");
        *gate = Some(SendReturnGate { released, deadline });
        ReleaseSend(Some(release))
    }
}

fn harness() -> Harness {
    hotsheet_aitools::enable_test_permission_vault();
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let home = dir.path().join("machine-home");
    let store_id = hotsheet_server::multistore::store_url_id(&store);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let http = Arc::new(SignallingHttp {
        sent: Mutex::new(tx),
        return_gate: Mutex::new(None),
    });
    let transport = Arc::downgrade(&http);
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_machine_home(&home)
        .with_notifiers(vec![Arc::new(Ntfy::with_transport(http))])
        // A short grace keeps the project-stopped E2E fast (HS2-2MM07G).
        .with_project_idle_grace(Duration::from_millis(300));
    Harness {
        _dir: dir,
        home,
        store_id,
        state,
        received: rx,
        transport,
    }
}

fn authed(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    b.body(body.map_or(Body::empty(), |v| Body::from(v.to_string())))
        .unwrap()
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(authed(method, uri, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// Wait without occupying a Tokio worker; a one-worker runtime must still route the event.
async fn next(h: &mut Harness) -> HttpRequest {
    tokio::time::timeout(Duration::from_secs(20), h.received.recv())
        .await
        .expect("the router delivered a notification")
        .expect("the notification transport stayed open")
}

async fn configure(router: &axum::Router, events: Value) {
    let (status, body) = call(
        router,
        "PUT",
        "/notification-channels/phone",
        Some(json!({"notifier":"ntfy","label":"Phone","settings":{"topic":"hs-e2e"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        router,
        "PUT",
        "/notification-rules/everything",
        Some(json!({"events": events, "channels":["phone"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn admin_routes_validate_store_secrets_by_reference_and_test_channels() {
    let mut h = harness();
    let router = app(h.state.clone());

    let (status, list) = call(&router, "GET", "/notifiers", None).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<_> = list["notifiers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["ntfy"]);
    assert_eq!(
        list["notifiers"][0]["capabilities"]["formats"],
        json!(["markdown", "plain"])
    );

    let (status, body) = call(
        &router,
        "PUT",
        "/notification-channels/phone",
        Some(json!({"notifier":"ntfy","settings":{"topic":"t","token":"raw-token"}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("credential reference"),
        "{body}"
    );

    configure(&router, json!(["ticket.blocked"])).await;
    let channel = format!("phone-{}", ulid::Ulid::new().to_string().to_lowercase());
    let (status, _) = call(
        &router,
        "PUT",
        &format!("/notification-channels/{channel}"),
        Some(json!({"notifier":"ntfy","settings":{"topic":"hs-e2e"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &router,
        "PUT",
        &format!("/notification-channels/{channel}/secrets/token"),
        Some(json!({"value":"tk-e2e"})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, config) = call(&router, "GET", "/notification-config", None).await;
    assert!(!config.to_string().contains("tk-e2e"), "{config}");
    let stored = &config["channels"][1]["settings"]["token"]["secret"];
    assert_eq!(stored, &json!(format!("notify-{channel}-token")));

    let (status, record) = call(
        &router,
        "POST",
        &format!("/notification-channels/{channel}/test"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{record}");
    assert_eq!(record["outcome"], "delivered");
    assert_eq!(record["event"], "test");
    let sent = next(&mut h).await;
    assert_eq!(header(&sent, "Authorization"), Some("Bearer tk-e2e"));
    assert_eq!(header(&sent, "Title"), Some("Hot Sheet test notification"));

    let (status, deliveries) = call(&router, "GET", "/notification-deliveries?limit=5", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deliveries[0]["channel"], json!(channel));
    assert!(
        !deliveries.to_string().contains("test notification"),
        "the log holds no message text"
    );

    let (status, removal) = call(
        &router,
        "DELETE",
        &format!("/notification-channels/{channel}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        removal["deleted_secrets"],
        json!([format!("notify-{channel}-token")])
    );
    // HS2-208RB1: a built-in channel needs no approval; trusting it records none.
    let (status, trusted) = call(&router, "POST", "/notification-channels/phone/trust", None).await;
    assert_eq!(status, StatusCode::OK, "{trusted}");
    assert!(trusted.get("plugin_digest").is_none(), "{trusted}");
    let (status, _) = call(
        &router,
        "POST",
        "/notification-channels/missing/trust",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, "POST", "/notification-channels/missing/test", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, "DELETE", "/notification-rules/missing", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, "DELETE", "/notification-rules/everything", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(h.home.join("notifications.json").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn ticket_transitions_permission_requests_and_published_notifications_reach_channels() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(
        &router,
        json!([
            "ticket.status_changed",
            "ticket.blocked",
            "ticket.feedback_needed",
            "permission.requested",
            "notification"
        ]),
    )
    .await;
    let (_, created) = call(
        &router,
        "POST",
        "/tickets",
        Some(json!({"title":"Ship the *notifier*"})),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    // The router has seeded its snapshots when this returns, so the status write below is
    // a transition from the seeded state.
    let _router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;

    // HS2-04J8WS: a configured client origin turns into a click-through deep link.
    let (status, _) = call(
        &router,
        "PUT",
        "/notification-link-base",
        Some(json!({"url":"http://hotsheet.lan:4174/"})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        &router,
        "PUT",
        "/notification-link-base",
        Some(json!({"url":"ftp://nope"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"status":"started"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let sent = next(&mut h).await;
    let click = header(&sent, "Click").unwrap();
    assert!(
        click.starts_with("http://hotsheet.lan:4174/?project="),
        "{click}"
    );
    assert!(click.contains("demo.hs2&ticket="), "{click}");
    assert!(click.ends_with(&format!("&ticket={slug}")), "{click}");
    assert_eq!(sent.url, "https://ntfy.sh/hs-e2e");
    assert_eq!(
        header(&sent, "Title"),
        Some(format!("{slug} is now Started").as_str())
    );
    let body = String::from_utf8(sent.body.clone()).unwrap();
    assert!(body.contains("Ship the \\*notifier\\*"), "{body}");
    assert!(body.contains("Not Started → Started"), "{body}");

    // A write that changes neither status, feedback, nor blockers notifies nobody, so the
    // next delivery must be the blocked transition below.
    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"title":"Renamed"})),
    )
    .await;
    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"blocked_reason":"waiting on review"})),
    )
    .await;
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some(format!("{slug} is blocked").as_str())
    );
    assert_eq!(header(&sent, "Priority"), Some("4"));
    assert!(
        String::from_utf8(sent.body)
            .unwrap()
            .contains("waiting on review")
    );

    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"note":"Pick A or B?","note_kind":"feedback_needed"})),
    )
    .await;
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some(format!("{slug} needs your feedback").as_str())
    );

    let (status, _) = call(
        &router,
        "POST",
        "/notifications",
        Some(json!({"message":"Build finished\nAll **green**","severity":"success","dedupe_key":"build-1"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let sent = next(&mut h).await;
    assert_eq!(header(&sent, "Title"), Some("Build finished"));
    assert_eq!(header(&sent, "Tags"), Some("white_check_mark"));
    assert_eq!(String::from_utf8(sent.body).unwrap(), "All **green**");

    // Records are appended after each send returns, so the synchronous admin test covers
    // the log; here each delivery was observed at the transport, in order.
    assert!(h.received.try_recv().is_err(), "no extra deliveries");
}

#[test]
fn permission_requests_and_unconfigured_events_route_synchronously() {
    let mut h = harness();
    let event = |kind: &str| hotsheet_server::ChangeEvent {
        live: None,
        cursor: None,
        store: "/work/demo.hs2".into(),
        kind: kind.into(),
        id: "perm-1".into(),
        slug: "claude".into(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    };
    // No configuration: nothing is routed and nothing is written.
    assert!(
        hotsheet_server::notification_router::route_change_event(
            &h.state,
            &event("permission_asked")
        )
        .is_empty()
    );
    let registry = hotsheet_notify::Registry::builtin_only();
    hotsheet_notify::admin::put_channel(
        &h.home,
        &registry,
        hotsheet_notify::ChannelConfig {
            id: "phone".into(),
            notifier: "ntfy".into(),
            label: None,
            enabled: true,
            settings: serde_json::from_value(json!({"topic":"hs-e2e"})).unwrap(),
            plugin_digest: None,
            quiet_hours: None,
            max_per_hour: None,
        },
    )
    .unwrap();
    hotsheet_notify::admin::put_rule(
        &h.home,
        &registry,
        hotsheet_notify::Rule {
            id: "perm".into(),
            events: vec![hotsheet_notify::EventKind::PermissionRequested],
            channels: vec!["phone".into()],
            enabled: true,
            filter: Default::default(),
            cooldown_seconds: 600,
        },
    )
    .unwrap();
    let records = hotsheet_server::notification_router::route_change_event(
        &h.state,
        &event("permission_asked"),
    );
    assert_eq!(records.len(), 1);
    let sent = h.received.try_recv().expect("synchronous route delivered");
    assert_eq!(
        header(&sent, "Title"),
        Some("claude needs permission in demo")
    );
    // The same request again is inside the rule's cooldown.
    let records = hotsheet_server::notification_router::route_change_event(
        &h.state,
        &event("permission_asked"),
    );
    assert_eq!(records[0].outcome, hotsheet_notify::Outcome::Suppressed);
    assert!(
        hotsheet_server::notification_router::route_change_event(&h.state, &event("turn_event"))
            .is_empty()
    );
}

/// HS2-FCBYC8: a Job's success and failure reach a rule naming `job.finished` and
/// `job.failed` through the router, once each, with the title, outcome and duration only.
/// A rule that names neither leaves Job changes unread.
#[test]
fn job_outcomes_reach_channels_once_without_feed_content() {
    use hotsheet_jobs::{
        Acquire, ActiveStatus, Capabilities, FinalStatus, JobKind, JobStore, NewJob, Outcome,
        ProducerFamily,
    };
    let mut h = harness();
    let checkout = "demo-0123456789ab";
    let changed = hotsheet_server::ChangeEvent {
        live: None,
        cursor: None,
        store: checkout.into(),
        kind: "jobs_changed".into(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    };
    let route =
        |h: &Harness| hotsheet_server::notification_router::route_change_event(&h.state, &changed);
    let jobs = JobStore::at(&h.home);
    let run = |title: &str| {
        let job = jobs
            .create(NewJob {
                checkout_id: checkout.into(),
                title: title.into(),
                job_key: "synthetic".into(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic".into(),
                },
                capabilities: Capabilities::default(),
                ticket: None,
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let (job, lease) = jobs
            .acquire(
                checkout,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        (job, lease)
    };
    let registry = hotsheet_notify::Registry::builtin_only();
    hotsheet_notify::admin::put_channel(
        &h.home,
        &registry,
        hotsheet_notify::ChannelConfig {
            id: "phone".into(),
            notifier: "ntfy".into(),
            label: None,
            enabled: true,
            settings: serde_json::from_value(json!({"topic":"hs-e2e"})).unwrap(),
            plugin_digest: None,
            quiet_hours: None,
            max_per_hour: None,
        },
    )
    .unwrap();
    let rule = |events| hotsheet_notify::Rule {
        id: "jobs".into(),
        events,
        channels: vec!["phone".into()],
        enabled: true,
        filter: Default::default(),
        cooldown_seconds: 600,
    };
    // A rule for something else: Job changes route nothing.
    hotsheet_notify::admin::put_rule(
        &h.home,
        &registry,
        rule(vec![hotsheet_notify::EventKind::PermissionRequested]),
    )
    .unwrap();
    let (build, build_lease) = run("Synthetic build");
    assert!(route(&h).is_empty());

    hotsheet_notify::admin::put_rule(
        &h.home,
        &registry,
        rule(vec![
            hotsheet_notify::EventKind::JobFinished,
            hotsheet_notify::EventKind::JobFailed,
        ]),
    )
    .unwrap();
    // The first look at the checkout is its baseline.
    assert!(route(&h).is_empty());
    jobs.finish(
        checkout,
        &build.id,
        &build_lease,
        FinalStatus::Succeeded,
        Outcome {
            summary: Some("synthetic local output".into()),
            ..Outcome::default()
        },
    )
    .unwrap();
    let records = route(&h);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].event, hotsheet_notify::EventKind::JobFinished);
    let sent = h.received.try_recv().expect("synchronous route delivered");
    assert_eq!(header(&sent, "Title"), Some("Synthetic build succeeded"));
    let body = String::from_utf8_lossy(&sent.body);
    assert!(!body.contains("synthetic local output"), "{body}");
    assert!(body.contains("Synthetic build"), "{body}");
    // Routing the same change again sends nothing more.
    assert!(route(&h).is_empty());

    let (tests, tests_lease) = run("Synthetic tests");
    assert!(route(&h).is_empty());
    jobs.finish(
        checkout,
        &tests.id,
        &tests_lease,
        FinalStatus::Failed,
        Outcome::default(),
    )
    .unwrap();
    let records = route(&h);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].event, hotsheet_notify::EventKind::JobFailed);
    let sent = h.received.try_recv().expect("synchronous route delivered");
    assert_eq!(header(&sent, "Title"), Some("Synthetic tests failed"));
}

/// HS2-2MM07G: a real claim, completion, and release through the HTTP routes reach the
/// running router, which reports the stop after the idle grace with the completed ticket.
#[tokio::test(flavor = "multi_thread")]
async fn releasing_the_last_claim_reports_the_project_stopped_after_the_grace() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["project.stopped"])).await;
    let (_, created) = call(
        &router,
        "POST",
        "/tickets",
        Some(json!({"title":"Wire it"})),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    let _router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;

    let (status, _) = call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"status":"completed"})),
    )
    .await;
    let (status, _) = call(
        &router,
        "POST",
        &format!("/tickets/{id}/release"),
        Some(json!({"worker":"w1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some("Hot Sheet project demo has stopped working on tickets")
    );
    assert_eq!(header(&sent, "Priority"), Some("4"));
    let body = String::from_utf8(sent.body).unwrap();
    assert!(body.contains(&format!("Completed: {slug}.")), "{body}");
    // One report per active period: nothing else arrives.
    assert!(
        tokio::time::timeout(Duration::from_secs(1), h.received.recv())
            .await
            .is_err()
    );
}

/// HS2-04NWYT: the router reads a ticket when it routes the event. Under load it can route
/// `claimed` only after the claim, its completion and its release were all written, and
/// then reads the ticket released. The claim still opened an active period: its stop is
/// reported after the grace with the completed ticket, once. The events are routed here by
/// hand after every write, as a lagging router would route them.
#[tokio::test(flavor = "multi_thread")]
async fn a_claim_routed_after_its_release_still_reports_the_stop() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["project.stopped"])).await;
    let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title":"Quick"}))).await;
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w-fast"})),
    )
    .await;
    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"status":"completed"})),
    )
    .await;
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/release"),
        Some(json!({"worker":"w-fast"})),
    )
    .await;
    let event = |kind: &str| hotsheet_server::ChangeEvent {
        live: None,
        cursor: None,
        store: h.store_id.clone(),
        kind: kind.into(),
        id: id.clone(),
        slug: slug.clone(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    };
    let events = [event("claimed"), event("updated"), event("released")];
    let state = h.state.clone();
    let store = h.store_id.clone();
    let records = tokio::task::spawn_blocking(move || {
        for event in &events {
            hotsheet_server::notification_router::route_change_event(&state, event);
        }
        let later = time::OffsetDateTime::now_utc() + time::Duration::seconds(5);
        let records =
            hotsheet_server::notification_router::check_project_activity(&state, &store, later);
        // One report per active period.
        assert!(
            hotsheet_server::notification_router::check_project_activity(
                &state,
                &store,
                later + time::Duration::seconds(5)
            )
            .is_empty()
        );
        records
    })
    .await
    .unwrap();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].event, hotsheet_notify::EventKind::ProjectStopped);
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some("Hot Sheet project demo has stopped working on tickets")
    );
    let body = String::from_utf8(sent.body).unwrap();
    assert!(body.contains(&format!("Completed: {slug}.")), "{body}");
}

/// HS2-2MM07G: a lease that expires without renewal reports the project stalled, naming
/// the ticket and worker; the clock is driven directly so the test needs no real expiry.
#[tokio::test(flavor = "multi_thread")]
async fn an_unrenewed_claim_reports_the_project_stalled() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["project.stopped"])).await;
    let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title":"Hang"}))).await;
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w-stuck","lease_minutes":1})),
    )
    .await;
    let event = hotsheet_server::ChangeEvent {
        live: None,
        cursor: None,
        store: h.store_id.clone(),
        kind: "claimed".into(),
        id: id.clone(),
        slug: slug.clone(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    };
    let state = h.state.clone();
    let store = h.store_id.clone();
    let records = tokio::task::spawn_blocking(move || {
        assert!(
            hotsheet_server::notification_router::route_change_event(&state, &event).is_empty()
        );
        let later = time::OffsetDateTime::now_utc() + time::Duration::minutes(2);
        hotsheet_server::notification_router::check_project_activity(&state, &store, later)
    })
    .await
    .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].event, hotsheet_notify::EventKind::ProjectStopped);
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some("Hot Sheet project demo has stalled")
    );
    assert_eq!(header(&sent, "Priority"), Some("5"));
    let body = String::from_utf8(sent.body).unwrap();
    assert!(
        body.contains(&format!("{slug}** (worker w-stuck)")),
        "{body}"
    );
}

/// HS2-4JG95G: a store-scoped event matches a rule that names a linked checkout, and the
/// checkout's alias is the project name in the message.
#[tokio::test(flavor = "multi_thread")]
async fn rules_match_linked_checkouts_and_use_their_alias() {
    let mut h = harness();
    let project = h._dir.path().join("rocket-src");
    std::fs::create_dir_all(&project).unwrap();
    let registry_path = h._dir.path().join("checkouts.json");
    let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path)
        .register(
            &project,
            Some("Rocket"),
            None,
            vec![h._dir.path().join("demo.hs2")],
        )
        .unwrap();
    let state = h.state.clone().with_checkout_registry(&registry_path);
    let router = app(state.clone());
    let registry = hotsheet_notify::Registry::builtin_only();
    hotsheet_notify::admin::put_channel(
        &h.home,
        &registry,
        hotsheet_notify::ChannelConfig {
            id: "phone".into(),
            notifier: "ntfy".into(),
            label: None,
            enabled: true,
            settings: serde_json::from_value(json!({"topic":"hs-e2e"})).unwrap(),
            plugin_digest: None,
            quiet_hours: None,
            max_per_hour: None,
        },
    )
    .unwrap();
    let rule = |projects: Vec<String>| hotsheet_notify::Rule {
        id: "rocket".into(),
        events: vec![hotsheet_notify::EventKind::ProjectStopped],
        channels: vec!["phone".into()],
        enabled: true,
        filter: hotsheet_notify::RuleFilter {
            projects,
            ..Default::default()
        },
        cooldown_seconds: 0,
    };
    let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title":"Launch"}))).await;
    let id = created["id"].as_str().unwrap().to_string();
    let stall = |projects: Vec<String>| {
        hotsheet_notify::admin::put_rule(&h.home, &registry, rule(projects)).unwrap();
        let state = state.clone();
        let store = h.store_id.clone();
        let event = hotsheet_server::ChangeEvent {
            live: None,
            cursor: None,
            store: store.clone(),
            kind: "claimed".into(),
            id: id.clone(),
            slug: String::new(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        };
        move || {
            hotsheet_server::notification_router::route_change_event(&state, &event);
            let later = time::OffsetDateTime::now_utc() + time::Duration::minutes(2);
            hotsheet_server::notification_router::check_project_activity(&state, &store, later)
        }
    };
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w1","lease_minutes":1})),
    )
    .await;
    let other = tokio::task::spawn_blocking(stall(vec!["another-checkout".into()]))
        .await
        .unwrap();
    assert!(
        other.is_empty(),
        "a rule for another checkout does not match"
    );

    call(
        &router,
        "POST",
        &format!("/tickets/{id}/renew"),
        Some(json!({"worker":"w1","lease_minutes":1})),
    )
    .await;
    let records = tokio::task::spawn_blocking(stall(vec![checkout.id.clone()]))
        .await
        .unwrap();
    assert_eq!(
        records.len(),
        1,
        "the linked checkout id matches the store's event"
    );
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some("Hot Sheet project Rocket has stalled")
    );
}

fn claim_event(h: &Harness, kind: &str, id: &str) -> hotsheet_server::ChangeEvent {
    hotsheet_server::ChangeEvent {
        live: None,
        cursor: None,
        store: h.store_id.clone(),
        kind: kind.into(),
        id: id.into(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    }
}

/// Route `events`, then run the activity check `minutes` from now, off the runtime.
async fn route_then_check(
    h: &Harness,
    events: Vec<hotsheet_server::ChangeEvent>,
    minutes: i64,
) -> Vec<hotsheet_notify::DeliveryRecord> {
    let state = h.state.clone();
    let store = h.store_id.clone();
    tokio::task::spawn_blocking(move || {
        for event in &events {
            hotsheet_server::notification_router::route_change_event(&state, event);
        }
        let later = time::OffsetDateTime::now_utc() + time::Duration::minutes(minutes);
        hotsheet_server::notification_router::check_project_activity(&state, &store, later)
    })
    .await
    .unwrap()
}

/// HS2-P57XHV regression: a server-side renewal moves the lease, so a renewed claim is
/// not reported stalled at its original expiry.
#[tokio::test(flavor = "multi_thread")]
async fn a_renewed_claim_is_not_reported_stalled() {
    let h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["project.stopped"])).await;
    let registry = hotsheet_notify::Registry::builtin_only();
    hotsheet_notify::admin::set_project_timing(&h.home, &registry, None, Some(0)).unwrap();
    let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title":"Long"}))).await;
    let id = created["id"].as_str().unwrap().to_string();
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w1","lease_minutes":1})),
    )
    .await;
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/renew"),
        Some(json!({"worker":"w1","lease_minutes":60})),
    )
    .await;
    let records = route_then_check(
        &h,
        vec![
            claim_event(&h, "claimed", &id),
            claim_event(&h, "renewed", &id),
        ],
        2,
    )
    .await;
    assert!(records.is_empty(), "{records:?}");
}

/// HS2-P57XHV: claims renewed without progress report "may be stuck" once.
#[tokio::test(flavor = "multi_thread")]
async fn held_claims_without_progress_report_the_project_may_be_stuck() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["project.stopped"])).await;
    let (status, timing) = call(
        &router,
        "PUT",
        "/notification-project-timing",
        Some(json!({"idle_minutes":1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{timing}");
    assert_eq!(timing["idle_minutes"], 1);
    let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title":"Spin"}))).await;
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w-spin","lease_minutes":60})),
    )
    .await;
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/renew"),
        Some(json!({"worker":"w-spin","lease_minutes":60})),
    )
    .await;
    let records = route_then_check(
        &h,
        vec![
            claim_event(&h, "claimed", &id),
            claim_event(&h, "renewed", &id),
        ],
        2,
    )
    .await;
    assert_eq!(records.len(), 1);
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some("Hot Sheet project demo may be stuck")
    );
    let body = String::from_utf8(sent.body).unwrap();
    assert!(
        body.contains(&format!("{slug}** (worker w-spin) is claimed")),
        "{body}"
    );
    // Reported once per idle episode.
    assert!(route_then_check(&h, Vec::new(), 3).await.is_empty());
}

/// HS2-P57XHV: a halt report from the terminal whose worker holds a claim reaches the
/// running router and names the claim and the halt reason.
// HS2-QXG1JQ: the router and the delivery wait must work with only one Tokio worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_halted_session_with_a_claim_reports_its_project() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["project.stopped"])).await;
    let (_, created) = call(
        &router,
        "POST",
        "/tickets",
        Some(json!({"title":"Halting"})),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    let _router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;
    let (status, _) = call(
        &router,
        "POST",
        "/terminals",
        Some(json!({"command":"cat","id":"halt-me"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"terminal-halt-me","lease_minutes":60})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &router,
        "POST",
        "/terminals/halt-me/halt",
        Some(json!({"error_type":"overloaded","message":"Model at capacity","agent":"claude"})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let sent = next(&mut h).await;
    assert_eq!(
        header(&sent, "Title"),
        Some("Hot Sheet project demo: an AI session halted")
    );
    assert_eq!(header(&sent, "Priority"), Some("5"));
    let body = String::from_utf8(sent.body).unwrap();
    assert!(
        body.contains(&format!(
            "{slug}** (worker terminal-halt-me) halted: Model at capacity"
        )),
        "{body}"
    );
    call(&router, "DELETE", "/terminals/halt-me", None).await;
}

/// HS2-G8NXNC: a rule naming a linked checkout's saved view (set through the REST route)
/// forwards a ticket transition only when the server router finds the ticket in that view.
#[tokio::test(flavor = "multi_thread")]
async fn saved_view_rules_forward_only_tickets_in_the_view() {
    let mut h = harness();
    let project = h._dir.path().join("rocket-src");
    std::fs::create_dir_all(&project).unwrap();
    let registry_path = h._dir.path().join("checkouts.json");
    let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path)
        .register(&project, None, None, vec![h._dir.path().join("demo.hs2")])
        .unwrap();
    hotsheet_ticketing::saved_views::replace(
        &checkout.settings(),
        &[hotsheet_ticketing::saved_views::SavedView {
            id: "release".into(),
            name: "Release".into(),
            query: "tag:release OR \"ship it\"".into(),
        }],
    )
    .unwrap();
    let state = h.state.clone().with_checkout_registry(&registry_path);
    let router = app(state.clone());
    configure(&router, json!(["ticket.status_changed"])).await;
    let (status, body) = call(
        &router,
        "PUT",
        "/notification-rules/everything",
        Some(
            json!({"events":["ticket.status_changed"],"channels":["phone"],
                    "filter":{"views":[{"checkout": checkout.id, "view":"release"}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["filter"]["views"][0]["view"], "release", "{body}");
    let (status, body) = call(
        &router,
        "PUT",
        "/notification-rules/broken",
        Some(
            json!({"events":["ticket.status_changed"],"channels":["phone"],
                    "filter":{"views":[{"checkout": "", "view":"release"}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let mut ids = Vec::new();
    for title in ["Fix a crash", "Ship it this week"] {
        let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title": title}))).await;
        ids.push((
            created["id"].as_str().unwrap().to_string(),
            created["slug"].as_str().unwrap().to_string(),
        ));
    }
    let _router_task = hotsheet_server::notification_router::spawn_notification_router(state).await;
    for (id, _) in &ids {
        let (status, _) = call(
            &router,
            "PATCH",
            &format!("/tickets/{id}"),
            Some(json!({"status":"started"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let sent = next(&mut h).await;
    let expected = format!("{} is now Started", ids[1].1);
    assert_eq!(header(&sent, "Title"), Some(expected.as_str()));
    assert!(
        tokio::time::timeout(Duration::from_millis(800), h.received.recv())
            .await
            .is_err(),
        "the ticket outside the view sends nothing"
    );
}

/// HS2-CFMSP2: the server flushes a summary of deliveries a channel held, from the shared
/// delivery log, once the channel is no longer holding; the summary then shows in the
/// deliveries route and is not sent again.
#[tokio::test(flavor = "multi_thread")]
async fn held_deliveries_are_flushed_as_one_summary() {
    let mut h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["ticket.blocked"])).await;
    let held = |slug: &str| {
        json!({"id": format!("held-{slug}"), "at": "2026-10-29T23:00:00Z", "event": "ticket.blocked",
               "channel": "phone", "notifier": "ntfy", "rule": "everything", "outcome": "suppressed",
               "attempts": 0, "error": "quiet hours 22:00-07:00 (+00:00)", "ticket": slug,
               "truncated": false, "omitted_attachments": 0, "held": true})
        .to_string()
    };
    std::fs::create_dir_all(&h.home).unwrap();
    std::fs::write(
        h.home.join("notification-deliveries.jsonl"),
        format!("{}\n{}\n", held("HS-1"), held("HS-2")),
    )
    .unwrap();
    // Exercise the real scheduled path: the interval's first tick flushes the log
    // without a new ticket event or an explicit call to flush_held.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut release = h.hold_next_send(deadline);
    let deadline = tokio::time::Instant::from_std(deadline);
    let routing = tokio::time::timeout_at(
        deadline,
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()),
    )
    .await
    .expect("scheduled router starts within the delivery deadline");
    let sent = tokio::time::timeout_at(deadline, next(&mut h))
        .await
        .expect("request arrives within the same delivery deadline");
    assert_eq!(header(&sent, "Title"), Some("2 notifications were held"));
    let state = h.state.clone();
    let flush = move || hotsheet_server::notification_router::flush_held(&state);
    assert!(tokio::task::spawn_blocking(flush).await.unwrap().is_empty());
    let (status, unpublished) = call(&router, "GET", "/notification-deliveries", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unpublished.as_array().unwrap().len(), 2, "{unpublished}");
    assert!(
        unpublished
            .as_array()
            .unwrap()
            .iter()
            .all(|record| record["event"] == "ticket.blocked" && record["held"] == true),
        "{unpublished}"
    );
    release.release();
    // HS2-NPBQX5: request arrival and a busy flush's empty result do not mean
    // delivery-log publication. Await that actual boundary at the SAME deadline.
    let deliveries = tokio::time::timeout_at(deadline, async {
        loop {
            let (status, deliveries) = call(&router, "GET", "/notification-deliveries", None).await;
            assert_eq!(status, StatusCode::OK);
            let records = deliveries.as_array().expect("delivery log is an array");
            if records
                .iter()
                .any(|record| record["event"] == "notifications.held")
            {
                break deliveries;
            }
            assert_eq!(records.len(), 2, "{deliveries}");
            assert!(
                records
                    .iter()
                    .all(|record| record["event"] == "ticket.blocked" && record["held"] == true),
                "{deliveries}"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("scheduled summary is published within the original delivery deadline");
    assert_eq!(deliveries[0]["event"], "notifications.held", "{deliveries}");
    assert_eq!(deliveries[1]["held"], true, "{deliveries}");
    let records = deliveries.as_array().unwrap();
    assert_eq!(records.len(), 3, "{deliveries}");
    assert_eq!(
        records
            .iter()
            .filter(|record| record["event"] == "notifications.held")
            .count(),
        1
    );
    assert_eq!(
        records
            .iter()
            .filter(|record| record["held"] == true)
            .count(),
        2
    );
    let state = h.state.clone();
    assert!(
        tokio::task::spawn_blocking(move || hotsheet_server::notification_router::flush_held(
            &state
        ))
        .await
        .unwrap()
        .is_empty()
    );
    assert!(
        matches!(
            h.received.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "no duplicate transport request after publication"
    );
    // Aborting the returned task must stop its timer too. The transport's weak
    // reference detects a detached timer retaining AppState after shutdown.
    routing.abort();
    assert!(routing.await.unwrap_err().is_cancelled());
    drop(router);
    drop(h.state);
    tokio::time::timeout(Duration::from_secs(5), async {
        while h.transport.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("HS2-CFMSP2 router shutdown released scheduled delivery state");
}

/// HS2-VPG8XA: a saved view using `has:commit` matches, in the server router, only the
/// ticket a commit in the checkout's repository names.
#[tokio::test(flavor = "multi_thread")]
async fn saved_view_rules_answer_has_commit_from_the_checkout_repository() {
    fn git(path: &std::path::Path, args: &[&str]) {
        assert!(
            hotsheet_ticketing::git::command()
                .arg("-C")
                .arg(path)
                .args([
                    "-c",
                    "user.name=Hot Sheet Test",
                    "-c",
                    "user.email=test@localhost"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let mut h = harness();
    let project = h._dir.path().join("rocket-src");
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q"]);
    let registry_path = h._dir.path().join("checkouts.json");
    let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path)
        .register(&project, None, None, vec![h._dir.path().join("demo.hs2")])
        .unwrap();
    hotsheet_ticketing::saved_views::replace(
        &checkout.settings(),
        &[hotsheet_ticketing::saved_views::SavedView {
            id: "committed".into(),
            name: "Committed".into(),
            query: "has:commit".into(),
        }],
    )
    .unwrap();
    let state = h.state.clone().with_checkout_registry(&registry_path);
    let router = app(state.clone());
    configure(&router, json!(["ticket.status_changed"])).await;
    let (status, body) = call(
        &router,
        "PUT",
        "/notification-rules/everything",
        Some(
            json!({"events":["ticket.status_changed"],"channels":["phone"],
                    "filter":{"views":[{"checkout": checkout.id, "view":"committed"}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut tickets = Vec::new();
    for title in ["Not yet", "Already built"] {
        let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title": title}))).await;
        tickets.push((
            created["id"].as_str().unwrap().to_string(),
            created["slug"].as_str().unwrap().to_string(),
        ));
    }
    std::fs::write(project.join("main.rs"), "fn main() {}\n").unwrap();
    git(&project, &["add", "main.rs"]);
    let subject = format!("{} Build the launcher", tickets[1].1);
    git(&project, &["commit", "-q", "-m", &subject]);

    let _router_task = hotsheet_server::notification_router::spawn_notification_router(state).await;
    for (id, _) in &tickets {
        let (status, _) = call(
            &router,
            "PATCH",
            &format!("/tickets/{id}"),
            Some(json!({"status":"started"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let sent = next(&mut h).await;
    let expected = format!("{} is now Started", tickets[1].1);
    assert_eq!(header(&sent, "Title"), Some(expected.as_str()));
    assert!(
        tokio::time::timeout(Duration::from_millis(800), h.received.recv())
            .await
            .is_err(),
        "the ticket without a commit sends nothing"
    );
}

/// HS2-SDDD2A: the router's bus task ends when the server starts stopping, while idle and
/// with its minute timer pending, so it cannot hold shutdown open.
#[tokio::test(flavor = "multi_thread")]
async fn the_router_ends_when_the_server_stops_hs2_sddd2a() {
    let h = harness();
    let router = app(h.state.clone());
    configure(&router, json!(["ticket.blocked"])).await;
    let task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;
    assert!(!task.is_finished());
    h.state.begin_stopping();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("the notification router stops with the server")
        .unwrap();
}

/// HS2-0JTWR2: a project's `digest.schedule` sends its activity digest through the rules'
/// channels once per due window: the first look only records a baseline, activity in a due
/// window sends one digest, a repeat tick sends nothing, and a quiet window sends nothing
/// while still advancing. The record keeps the sent digest for the Digest view.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_0jtwr2_a_scheduled_digest_is_sent_once_per_due_window() {
    hotsheet_aitools::enable_test_permission_vault();
    let dir = tempfile::tempdir().unwrap();
    let store_root = dir.path().join("digest.hs2");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
    let home = dir.path().join("machine-home");
    let registry_path = home.join("checkouts.json");
    let code = dir.path().join("code");
    std::fs::create_dir_all(&code).unwrap();
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
    let checkout = registry
        .register(
            &code,
            Some("Synthetic Digest"),
            None,
            vec![store_root.clone()],
        )
        .unwrap();
    checkout
        .settings()
        .set(
            hotsheet_ticketing::digest_schedule::DIGEST_SCHEDULE_SETTING,
            json!({"every": "1h"}),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let (tx, mut received) = tokio::sync::mpsc::unbounded_channel();
    let http = Arc::new(SignallingHttp {
        sent: Mutex::new(tx),
        return_gate: Mutex::new(None),
    });
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_machine_home(&home)
        .with_checkout_registry(&registry_path)
        .with_notifiers(vec![Arc::new(Ntfy::with_transport(http))]);
    let router = app(state.clone());
    configure(&router, json!(["digest"])).await;
    let send = |at: time::OffsetDateTime| {
        let state = state.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                hotsheet_server::digest_delivery::send_due(&state, at).len()
            })
            .await
            .unwrap()
        }
    };
    let record = || hotsheet_server::digest_delivery::read_record(&home, &checkout.id);

    let start = time::OffsetDateTime::now_utc() - time::Duration::minutes(1);
    assert_eq!(send(start).await, 0, "the first look records a baseline");
    assert!(record().last_sent.is_some());
    let (status, body) = call(
        &router,
        "POST",
        "/tickets",
        Some(json!({"title": "Synthetic digest ticket"})),
    )
    .await;
    assert!(status.is_success(), "{body}");
    // HS2-JK134R: a finished main CI run the linked checkout reported joins the digest.
    let millis = |at: time::OffsetDateTime| (at.unix_timestamp_nanos() / 1_000_000) as i64;
    let report = |workflow: &str, status: &str, finished: time::OffsetDateTime| {
        json!({
            "status": status,
            "branch": "main",
            "sha": "0123456789abcdef",
            "workflow": workflow,
            "started_at_ms": millis(finished - time::Duration::minutes(5)),
            "finished_at_ms": millis(finished),
        })
    };
    let ci_route = format!("/checkouts/{}/ci-status", checkout.id);
    let (status, body) = call(
        &router,
        "POST",
        &ci_route,
        Some(report("CI", "failure", start + time::Duration::minutes(60))),
    )
    .await;
    assert!(status.is_success(), "{body}");
    assert_eq!(
        send(start + time::Duration::minutes(30)).await,
        0,
        "not due yet"
    );
    let due = start + time::Duration::hours(2);
    assert_eq!(send(due).await, 1, "one digest for the due window");
    let request = tokio::time::timeout(Duration::from_secs(20), received.recv())
        .await
        .expect("the digest reached the channel")
        .expect("the transport stayed open");
    assert!(
        request
            .headers
            .iter()
            .any(|(name, value)| name == "Title" && value == "Activity digest: Synthetic Digest"),
        "{request:?}"
    );
    let body = String::from_utf8_lossy(&request.body);
    assert!(body.contains("Created: 1"), "{body}");
    assert!(body.contains("Main CI (1)"), "{body}");
    assert!(body.contains("CI on main failed for 0123456789"), "{body}");
    assert_eq!(record().recent.len(), 1);
    assert_eq!(record().recent[0].created_count, 1);
    assert_eq!(record().recent[0].main_ci.len(), 1);
    assert_eq!(record().recent[0].main_ci[0].status, "failure");

    assert_eq!(send(due).await, 0, "a repeat tick sends nothing");
    // A later window without activity advances quietly, even with a main CI run in it.
    let (status, body) = call(
        &router,
        "POST",
        &ci_route,
        Some(report(
            "Nightly",
            "success",
            due + time::Duration::minutes(30),
        )),
    )
    .await;
    assert!(status.is_success(), "{body}");
    let quiet = due + time::Duration::hours(2);
    assert_eq!(send(quiet).await, 0);
    assert_eq!(record().recent.len(), 1);
    assert_eq!(
        record().last_sent.as_deref(),
        Some(
            quiet
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap()
                .as_str()
        )
    );
    assert!(received.try_recv().is_err(), "nothing else was sent");
}
