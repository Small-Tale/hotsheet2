//! HS2-JTTQMY E2E: the per-store live state follows real server writes through the running
//! notification router, is pushed as cursor-replayable `live_state` change events, and is
//! read back through `GET /live-state` and `GET /stores/{store_id}/live-state`. No
//! notification rule is configured: the claim tracker feeds the live state regardless.

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_server::{AppState, ChangeEvent, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "support/change_feed.rs"]
mod change_feed;

const SECRET: &str = "test-secret";

struct Harness {
    _dir: tempfile::TempDir,
    store_id: String,
    state: AppState,
}

fn harness() -> Harness {
    hotsheet_aitools::enable_test_permission_vault();
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("demo.hs2"), &StoreMetadata::new("HS")).unwrap();
    let store_id = hotsheet_server::multistore::store_url_id(&store);
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_machine_home(dir.path().join("machine-home"))
        .with_project_idle_grace(Duration::from_millis(300));
    Harness {
        _dir: dir,
        store_id,
        state,
    }
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("X-Hotsheet-Secret", SECRET);
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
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
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// How long a pushed `live_state` may take (HS2-VB0BN1). A Codex rollout reaches the store
/// through up to three subscription changes (home, `sessions/`, the rollout), and starting each
/// native stream can take seconds on a loaded Mac, so a full gate exceeded the former 10 s. This
/// bound only stops a push that never comes; a passing test returns as soon as it arrives.
const LIVE_PUSH_TIMEOUT: Duration = Duration::from_secs(30);

/// The next pushed `live_state` for the store that satisfies `want`.
async fn next_live(
    events: &mut tokio::sync::broadcast::Receiver<ChangeEvent>,
    store: &str,
    want: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(LIVE_PUSH_TIMEOUT, async {
        loop {
            let event = events.recv().await.expect("change bus open");
            if event.kind != "live_state" || event.store != store {
                continue;
            }
            let live =
                serde_json::to_value(event.live.expect("live_state carries a snapshot")).unwrap();
            if want(&live) {
                return live;
            }
        }
    })
    .await
    .expect("the expected live state was pushed")
}

/// HS2-21YW0A: the next pushed live state for `store` that satisfies `want`, waiting on the
/// change bus alone. For state that a file watcher reports: the Codex rollout watch starts its
/// platform stream on its own thread (FSEventStreamStart can take seconds under load) and reads
/// once more three seconds after each new subscription, so under load the push can come after
/// a fixed 10 s bound although nothing is wrong. nextest's hang guard bounds the wait.
async fn awaited_live(
    events: &mut tokio::sync::broadcast::Receiver<ChangeEvent>,
    store: &str,
    want: impl Fn(&Value) -> bool,
) -> Value {
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            // Each live state is a whole snapshot, so a missed one is replaced by the next.
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => panic!("change bus closed"),
        };
        if event.kind != "live_state" || event.store != store {
            continue;
        }
        let live =
            serde_json::to_value(event.live.expect("live_state carries a snapshot")).unwrap();
        if want(&live) {
            return live;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_jttqmy_live_state_follows_claims_release_and_feedback_without_rules() {
    let h = harness();
    let router = app(h.state.clone());
    let _router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;
    let mut events = h.state.subscribe();
    let since = change_feed::mark(|uri: String| {
        let router = &router;
        async move { call(router, "GET", &uri, None).await.1 }
    })
    .await;

    let (status, created) = call(
        &router,
        "POST",
        "/tickets",
        Some(json!({"title":"Glance work"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["id"].as_str().unwrap().to_string();
    let slug = created["slug"].as_str().unwrap().to_string();
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w1","lease_minutes":30,"eta":"45m"})),
    )
    .await;
    let active = next_live(&mut events, &h.store_id, |live| live["state"] == "active").await;
    assert_eq!(active["claims"][0]["slug"], slug.as_str());
    assert_eq!(active["claims"][0]["worker"], "w1");
    assert!(
        active["claims"][0]["eta_at_ms"].as_i64().unwrap()
            > active["claims"][0]["claimed_at_ms"].as_i64().unwrap()
    );
    assert_eq!(active["workers"], json!({"live":1,"expected":1}));
    assert_eq!(active["rates"]["tokens"]["window_minutes"], 5);
    assert_eq!(active["rates"]["tickets_updated"]["window_minutes"], 60);
    assert!(
        !active["rates"]["tickets_updated"]["at_ms"]
            .as_array()
            .unwrap()
            .is_empty(),
        "creating the ticket is a progress write"
    );

    // The REST reads return the pushed snapshot and revision.
    let (status, one) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-state", h.store_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one["state"], "active");
    assert!(one["revision"].as_u64().unwrap() >= active["revision"].as_u64().unwrap());
    let (_, all) = call(&router, "GET", "/live-state", None).await;
    assert_eq!(all["stores"].as_array().unwrap().len(), 1);
    assert_eq!(all["stores"][0]["store"], h.store_id.as_str());
    assert_eq!(all["epoch_ms"], one["epoch_ms"]);
    let (status, _) = call(&router, "GET", "/stores/no-such-store/live-state", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A feedback request outranks Active: Waiting on you.
    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"note":"Pick A or B?","note_kind":"feedback_needed"})),
    )
    .await;
    let waiting = next_live(&mut events, &h.store_id, |live| {
        live["state"] == "waiting_on_you"
    })
    .await;
    assert_eq!(waiting["activity"]["word"], "active");
    assert_eq!(waiting["waiting"]["count"], 1);
    assert_eq!(waiting["waiting"]["tickets"][0]["reason"], "feedback");

    // Release: the grace still reads Active underneath, then the tracker stops. The open
    // feedback request still outranks Stopped.
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/release"),
        Some(json!({"worker":"w1"})),
    )
    .await;
    let stopped = next_live(&mut events, &h.store_id, |live| {
        live["activity"]["word"] == "stopped"
    })
    .await;
    assert_eq!(stopped["state"], "waiting_on_you");
    assert!(stopped["claims"].as_array().unwrap().is_empty());
    assert_eq!(stopped["workers"], json!({"live":0,"expected":0}));
    assert!(stopped["activity"]["stopped_at_ms"].is_i64());
    let activity_stopped_revision = stopped["revision"].as_u64().unwrap();
    // Closing the ticket ends the wait: Stopped.
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/close"),
        Some(json!({"reason":"not_planned"})),
    )
    .await;
    let stopped = next_live(&mut events, &h.store_id, |live| live["state"] == "stopped").await;
    assert_eq!(stopped["waiting"]["count"], 0);
    let revisions = [
        active["revision"].as_u64().unwrap(),
        waiting["revision"].as_u64().unwrap(),
        activity_stopped_revision,
        stopped["revision"].as_u64().unwrap(),
    ];
    assert!(
        revisions.windows(2).all(|pair| pair[0] < pair[1]),
        "{revisions:?}"
    );

    // Cursor replay (HS2-WFNQKA): `live_state` is a latest-value kind on the host channel, so a
    // client reconnecting from before the claim gets the newest snapshot once, not each one.
    let get = |uri: String| {
        let router = &router;
        async move { call(router, "GET", &uri, None).await.1 }
    };
    let (replay, _) = change_feed::since(get, &since).await;
    let live: Vec<&Value> = replay
        .iter()
        .filter(|event| event["kind"] == "live_state")
        .collect();
    assert_eq!(live.len(), 1, "{replay:?}");
    assert_eq!(live[0]["live"]["state"], "stopped", "{replay:?}");
    assert!(
        live[0]["live"]["revision"].as_u64().unwrap() >= revisions[3],
        "{replay:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_jttqmy_an_unrenewed_lease_reads_stalled_and_an_unchanged_state_pushes_nothing() {
    let h = harness();
    let router = app(h.state.clone());
    let (_, created) = call(&router, "POST", "/tickets", Some(json!({"title":"Stalls"}))).await;
    let id = created["id"].as_str().unwrap().to_string();
    call(
        &router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":"w1","lease_minutes":1})),
    )
    .await;
    let state = h.state.clone();
    let store = h.store_id.clone();
    let (claimed, again, stalled, quiet) = tokio::task::spawn_blocking(move || {
        // Drive the router synchronously, as the bus would.
        let claim = ChangeEvent {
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
        hotsheet_server::notification_router::route_change_event(&state, &claim);
        let now = time::OffsetDateTime::now_utc();
        let claimed = hotsheet_server::live_state::refresh_at(&state, &store, now).unwrap();
        let mut bus = state.subscribe();
        let again = hotsheet_server::live_state::refresh_at(&state, &store, now).unwrap();
        let quiet_after_repeat = bus.try_recv().is_err();
        let later = now + time::Duration::minutes(2);
        hotsheet_server::notification_router::check_project_activity(&state, &store, later);
        let stalled = hotsheet_server::live_state::refresh_at(&state, &store, later).unwrap();
        (claimed, again, stalled, quiet_after_repeat)
    })
    .await
    .unwrap();
    assert_eq!(serde_json::to_value(claimed.state).unwrap(), "active");
    assert_eq!(
        again.revision, claimed.revision,
        "nothing changed, nothing pushed"
    );
    assert!(quiet, "an unchanged rebuild emits no event");
    assert_eq!(serde_json::to_value(stalled.state).unwrap(), "stalled");
    assert!(stalled.revision > claimed.revision);
    assert_eq!(stalled.activity.stalled[0].worker, "w1");
    assert_eq!(stalled.workers.expected, 1);
    assert_eq!(stalled.workers.live, 0);
}

/// A ticket claimed by the session of a live `cat` terminal `terminal` (worker
/// `terminal-<terminal>`, the id that terminal's session claims with).
async fn claimed_terminal(router: &axum::Router, terminal: &str) -> String {
    let (status, _) = call(
        router,
        "POST",
        "/terminals",
        Some(json!({"command":"cat","id":terminal})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, created) = call(
        router,
        "POST",
        "/tickets",
        Some(json!({"title":format!("Work in {terminal}")})),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();
    call(
        router,
        "POST",
        &format!("/tickets/{id}/claim"),
        Some(json!({"worker":format!("terminal-{terminal}"),"lease_minutes":60})),
    )
    .await;
    id
}

fn causes(live: &Value) -> Vec<Value> {
    live["activity"]["causes"].as_array().unwrap().clone()
}

/// HS2-EGKKA0 E2E: a usage-limit halt reported by the terminal's hook becomes a cause with
/// the reset time the message states, an unstated reset is explicitly null, an overload is
/// no cause, and resuming clears it, all through the running router without rules.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_egkka0_usage_limit_pause_carries_its_reset_and_clears_on_resume() {
    let h = harness();
    let router = app(h.state.clone());
    let _router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;
    let mut events = h.state.subscribe();
    claimed_terminal(&router, "lim").await;
    next_live(&mut events, &h.store_id, |live| live["state"] == "active").await;

    let (status, _) = call(
        &router,
        "POST",
        "/terminals/lim/halt",
        Some(json!({"error_type":"rate_limit","message":"Usage limit reached. Resets in 2h 15m.","agent":"claude"})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let paused = next_live(&mut events, &h.store_id, |live| !causes(live).is_empty()).await;
    assert_eq!(paused["state"], "halted", "the word is unchanged");
    let cause = &causes(&paused)[0];
    assert_eq!(cause["kind"], "usage_limit");
    assert_eq!(cause["worker"], "terminal-lim");
    assert_eq!(cause["terminal"], "lim");
    assert_eq!(cause["prompt"], Value::Null);
    let since = cause["since_ms"].as_i64().unwrap();
    let resets = cause["resets_at_ms"].as_i64().unwrap();
    assert!(
        (resets - since - 135 * 60_000).abs() < 5_000,
        "2h 15m after the report: {since} -> {resets}"
    );

    // A named-zone reset reaches the live state through the real halt route.
    call(
        &router,
        "POST",
        "/terminals/lim/halt",
        Some(json!({"error_type":"usage_limit_exceeded","message":"You've hit your usage limit. Try again at 12:10 PM (America/Los_Angeles).","agent":"codex"})),
    )
    .await;
    let named = next_live(&mut events, &h.store_id, |live| {
        causes(live)
            .first()
            .and_then(|cause| cause["resets_at_ms"].as_i64())
            .is_some()
    })
    .await;
    let named_cause = &causes(&named)[0];
    let named_since = named_cause["since_ms"].as_i64().unwrap();
    let named_reset = named_cause["resets_at_ms"].as_i64().unwrap();
    assert!(named_reset >= named_since - 5 * 60_000);
    assert!(named_reset <= named_since + 26 * 60 * 60_000);

    // An invalid named zone is unknown rather than guessed from the host.
    call(
        &router,
        "POST",
        "/terminals/lim/halt",
        Some(json!({"error_type":"usage_limit_exceeded","message":"Try again at 3:10 PM (No/Such_Zone).","agent":"codex"})),
    )
    .await;
    let unknown = next_live(&mut events, &h.store_id, |live| {
        causes(live)
            .first()
            .is_some_and(|cause| cause["resets_at_ms"].is_null())
    })
    .await;
    assert_eq!(causes(&unknown)[0]["kind"], "usage_limit");

    // An overload is a halt but no usage-limit cause.
    call(
        &router,
        "POST",
        "/terminals/lim/halt",
        Some(json!({"error_type":"overloaded","message":"Selected model is at capacity."})),
    )
    .await;
    let overloaded = next_live(&mut events, &h.store_id, |live| causes(live).is_empty()).await;
    assert_eq!(overloaded["state"], "halted");

    // Usage limit again, then the user prompts again (resume): the cause clears.
    call(
        &router,
        "POST",
        "/terminals/lim/halt",
        Some(json!({"error_type":"rate_limit","message":"Usage limit reached."})),
    )
    .await;
    next_live(&mut events, &h.store_id, |live| !causes(live).is_empty()).await;
    call(&router, "DELETE", "/terminals/lim/halt", None).await;
    let resumed = next_live(&mut events, &h.store_id, |live| live["state"] == "active").await;
    assert!(causes(&resumed).is_empty());
    let (_, read) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-state", h.store_id),
        None,
    )
    .await;
    assert_eq!(read["activity"]["causes"], json!([]));
    call(&router, "DELETE", "/terminals/lim", None).await;
}

/// HS2-EGKKA0 E2E: a terminal session waiting at an `AskUserQuestion` or a bridged permission
/// prompt marks its worker's project awaiting input; answering each clears it.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_egkka0_terminal_prompts_mark_awaiting_input_until_answered() {
    let h = harness();
    let router = app(h.state.clone());
    let _router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;
    let mut events = h.state.subscribe();
    claimed_terminal(&router, "ask").await;
    // An unclaimed terminal's prompt never shows on the store.
    let (status, _) = call(
        &router,
        "POST",
        "/terminals",
        Some(json!({"command":"cat","id":"idle"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    next_live(&mut events, &h.store_id, |live| live["state"] == "active").await;

    // A question.
    let (status, _) = call(
        &router,
        "POST",
        "/terminals/ask/question",
        Some(json!({"question":"Which?","tool_use_id":"tu-1","session_id":"s-ask","questions":[]})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let asked = next_live(&mut events, &h.store_id, |live| !causes(live).is_empty()).await;
    let cause = &causes(&asked)[0];
    assert_eq!(cause["kind"], "awaiting_input");
    assert_eq!(cause["prompt"], "question");
    assert_eq!(cause["terminal"], "ask");
    assert_eq!(cause["worker"], "terminal-ask");
    assert_eq!(cause["resets_at_ms"], Value::Null);
    assert_eq!(
        asked["state"], "active",
        "a prompt is a cause, not a new word"
    );
    call(
        &router,
        "POST",
        "/terminals/idle/question",
        Some(json!({"question":"Idle?","tool_use_id":"tu-9","questions":[]})),
    )
    .await;
    call(
        &router,
        "DELETE",
        "/terminals/ask/question?tool_use_id=tu-1",
        None,
    )
    .await;
    let answered = next_live(&mut events, &h.store_id, |live| causes(live).is_empty()).await;
    assert_eq!(answered["state"], "active");

    // A permission prompt raised by the terminal's hook, matched by its session id.
    let ask_router = router.clone();
    let ask = tokio::spawn(async move {
        call(
            &ask_router,
            "POST",
            "/permissions/ask",
            Some(
                json!({"connection":"s-ask","tool":"Bash","action":"rm x","agent":"claude",
                "terminal_id":"ask","session_id":"s-ask"}),
            ),
        )
        .await
    });
    let waiting = next_live(&mut events, &h.store_id, |live| !causes(live).is_empty()).await;
    assert_eq!(causes(&waiting)[0]["prompt"], "permission");
    assert_eq!(causes(&waiting)[0]["terminal"], "ask");
    let (_, pending) = call(&router, "GET", "/permissions", None).await;
    let request = pending[0]["id"].as_u64().unwrap();
    let (status, _) = call(
        &router,
        "POST",
        &format!("/permissions/{request}"),
        Some(json!({"decision":"allow","scope":"once"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ask.await.unwrap().1["decision"], "allow");
    let resolved = next_live(&mut events, &h.store_id, |live| causes(live).is_empty()).await;
    assert_eq!(resolved["state"], "active");
    for terminal in ["ask", "idle"] {
        call(&router, "DELETE", &format!("/terminals/{terminal}"), None).await;
    }
}

/// A machine server whose primary store is `demo.hs2` (A), hosting project B's checkout
/// (`project-b`, linked to `project-b.hs2`), with a `cat` terminal opened in a subdirectory
/// of that checkout (HS2-B4EQ87).
struct ProjectB {
    state: AppState,
    router: axum::Router,
    primary: FsStore,
    store: FsStore,
    id: String,
    checkout: String,
}

impl ProjectB {
    async fn open(h: &Harness, terminal: &str) -> Self {
        let primary = FsStore::open(h._dir.path().join("demo.hs2")).unwrap();
        let project = h._dir.path().join("project-b");
        std::fs::create_dir_all(project.join("src")).unwrap();
        let path = h._dir.path().join("project-b.hs2");
        let store = FsStore::init_git(&path, &StoreMetadata::new("PB")).unwrap();
        let id = hotsheet_server::multistore::store_url_id(&store);
        let state = h
            .state
            .clone()
            .with_checkout_registry(h._dir.path().join("checkouts.json"));
        let router = app(state.clone());
        let (status, opened) = call(
            &router,
            "POST",
            "/projects/open",
            Some(json!({"root": project, "stores": [path]})),
        )
        .await;
        assert!(status.is_success(), "{status} {opened}");
        let checkout = opened["checkout"]["id"].as_str().unwrap().to_string();
        // The hook that reports the AI session names no checkout: the directory decides.
        let (status, _) = call(
            &router,
            "POST",
            "/terminals",
            Some(json!({"command":"cat","id":terminal,"cwd":project.join("src")})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        Self {
            state,
            router,
            primary,
            store,
            id,
            checkout,
        }
    }
}

/// One Claude turn in `terminal` for the session its transcript names: prompt, a transcript
/// row with one input and `tokens` output tokens, then stop.
async fn claude_turn(
    router: &axum::Router,
    terminal: &str,
    transcript: &std::path::Path,
    tokens: u64,
) {
    use std::io::Write as _;
    let session = transcript
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_string();
    let path = transcript.to_string_lossy().to_string();
    let endpoint = format!("/terminals/{terminal}/claude-turn");
    let turn =
        |event: &str| json!({"event": event, "session_id": session, "transcript_path": path});
    let (status, _) = call(router, "POST", &endpoint, Some(turn("start"))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let row = json!({
        // Usage is recorded at the message's own time (HS2-SSMDQ1): keep it current.
        "type":"assistant", "timestamp": time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339).unwrap(),
        "message":{"id":format!("message-{tokens}"),"model":"claude-opus-4-8",
            "usage":{"input_tokens":1,"output_tokens":tokens}}
    });
    writeln!(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(transcript)
            .unwrap(),
        "{row}"
    )
    .unwrap();
    let (status, _) = call(router, "POST", &endpoint, Some(turn("stop"))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// HS2-B4EQ87 regression: a machine server whose primary store is A hosts project B. A
/// Claude terminal opened in B's checkout records every turn in B's store (attributed to B's
/// claim when the terminal holds one), never in A, and B's live tokens per minute and the
/// project's Stats usage both show it.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_b4eq87_terminal_usage_records_in_its_project_store_not_the_primary() {
    let h = harness();
    let b = ProjectB::open(&h, "b-term").await;
    let (router, b_id, checkout) = (&b.router, b.id.clone(), b.checkout.clone());
    let mut events = b.state.subscribe();
    let (status, _) = call(
        router,
        "POST",
        "/terminals/b-term/ai-connection",
        Some(json!({"agent":"claude","session_id":"b-session"})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let transcripts = h._dir.path().join("claude").join("projects").join("b");
    std::fs::create_dir_all(&transcripts).unwrap();
    let transcript = transcripts.join("b-session.jsonl");

    // Without a claim the turn still belongs to B, unattributed.
    claude_turn(router, "b-term", &transcript, 40).await;
    let recorded = hotsheet_ticketing::metrics::read_raw(&b.store).unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!((recorded[0].tokens_in, recorded[0].tokens_out), (1, 40));
    assert_eq!(recorded[0].ticket, None);
    let live = next_live(&mut events, &b_id, |live| {
        live["rates"]["tokens"]["minutes"]
            .as_array()
            .is_some_and(|minutes| minutes.iter().any(|minute| minute["tokens"] == 41))
    })
    .await;
    assert_eq!(live["rates"]["tokens"]["window_minutes"], 5);

    // A claim in B attributes the next turn to B's ticket.
    let (status, created) = call(
        router,
        "POST",
        &format!("/stores/{b_id}/tickets"),
        Some(json!({"title":"Project B work"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let ticket = created["id"].as_str().unwrap().to_string();
    let (status, claimed) = call(
        router,
        "POST",
        &format!("/checkouts/{checkout}/tickets/{ticket}/claim"),
        Some(json!({"worker":"terminal-b-term","lease_minutes":60})),
    )
    .await;
    assert!(status.is_success(), "{status} {claimed}");
    claude_turn(router, "b-term", &transcript, 7).await;
    let recorded = hotsheet_ticketing::metrics::read_raw(&b.store).unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1].ticket.as_deref(), Some(ticket.as_str()));

    assert!(
        hotsheet_ticketing::metrics::read_raw(&b.primary)
            .unwrap()
            .is_empty(),
        "the primary store records none of B's usage"
    );
    let (status, analytics) = call(
        router,
        "GET",
        &format!("/checkouts/{checkout}/analytics"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(analytics["stores"][0]["store_id"], b_id.as_str());
    assert_eq!(analytics["stores"][0]["usage"]["events"], 2);
    assert_eq!(analytics["stores"][0]["usage"]["tokens_out"], 47);
    call(router, "DELETE", "/terminals/b-term", None).await;
}

/// HS2-B4EQ87: a Codex terminal in project B records each rollout response in B's store,
/// attributed to the claim its session holds there, and moves B's live tokens per minute.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_b4eq87_codex_terminal_usage_records_in_its_project_store() {
    const SESSION: &str = "00000000-0000-4000-8000-0000000000b4";
    let h = harness();
    let b = ProjectB::open(&h, "codex-b").await;
    let router = &b.router;
    let mut events = b.state.subscribe();
    let (_, created) = call(
        router,
        "POST",
        &format!("/stores/{}/tickets", b.id),
        Some(json!({"title":"Codex work in B"})),
    )
    .await;
    let ticket = created["id"].as_str().unwrap().to_string();
    let (status, _) = call(
        router,
        "POST",
        &format!("/checkouts/{}/tickets/{ticket}/claim", b.checkout),
        Some(
            json!({"worker":hotsheet_aitools::session_worker_id("codex", "codex-b"),
            "lease_minutes":60}),
        ),
    )
    .await;
    assert!(status.is_success(), "{status}");
    let home = h._dir.path().join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    let (status, _) = call(
        router,
        "POST",
        "/terminals/codex-b/ai-connection",
        Some(json!({"agent":"codex","session_id":SESSION,"codex_home":home})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let at = (time::OffsetDateTime::now_utc() + time::Duration::seconds(1))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let day = home.join("sessions/2026/11/06");
    std::fs::create_dir_all(&day).unwrap();
    let rows = [
        json!({"timestamp": "2026-11-06T00:00:00Z", "type": "session_meta",
            "payload": {"id": SESSION, "originator": "codex-tui"}}),
        json!({"timestamp": at, "type": "event_msg",
            "payload": {"type": "task_started", "turn_id": "t1"}}),
        json!({"timestamp": at, "type": "token_usage_record", "payload": {
            "response_id": "resp_b", "turn_id": "t1", "root_turn_id": "t1",
            "usage": {"input_tokens": 30, "output_tokens": 3}}}),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    std::fs::write(
        day.join(format!("rollout-2026-11-06T00-00-00-{SESSION}.jsonl")),
        text,
    )
    .unwrap();
    awaited_live(&mut events, &b.id, |live| {
        live["rates"]["tokens"]["minutes"]
            .as_array()
            .is_some_and(|minutes| minutes.iter().any(|minute| minute["tokens"] == 33))
    })
    .await;
    let recorded = hotsheet_ticketing::metrics::read_raw(&b.store).unwrap();
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].ticket.as_deref(), Some(ticket.as_str()));
    assert!(
        hotsheet_ticketing::metrics::read_raw(&b.primary)
            .unwrap()
            .is_empty()
    );
    call(router, "DELETE", "/terminals/codex-b", None).await;
}

/// HS2-WH40WD: an interactive Codex terminal session is narrated from its rollout: the turn's
/// start, its commands and file changes, and its end become activity in the project's store,
/// attributed to the session and the claimed ticket, with no diff, content, or output.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_wh40wd_codex_terminal_session_is_narrated_from_its_rollout() {
    const SESSION: &str = "00000000-0000-4000-8000-0000000000c5";
    let h = harness();
    let b = ProjectB::open(&h, "codex-say").await;
    let router = &b.router;
    let (_, created) = call(
        router,
        "POST",
        &format!("/stores/{}/tickets", b.id),
        Some(json!({"title":"Codex narration in B"})),
    )
    .await;
    let ticket = created["id"].as_str().unwrap().to_string();
    let (status, _) = call(
        router,
        "POST",
        &format!("/checkouts/{}/tickets/{ticket}/claim", b.checkout),
        Some(
            json!({"worker":hotsheet_aitools::session_worker_id("codex", "codex-say"),
            "lease_minutes":60}),
        ),
    )
    .await;
    assert!(status.is_success(), "{status}");
    let home = h._dir.path().join("codex-say-home");
    std::fs::create_dir_all(&home).unwrap();
    let (status, _) = call(
        router,
        "POST",
        "/terminals/codex-say/ai-connection",
        Some(json!({"agent":"codex","session_id":SESSION,"codex_home":home})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let at = (time::OffsetDateTime::now_utc() + time::Duration::seconds(1))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let completed = |item: serde_json::Value| {
        json!({"timestamp": at, "type": "event_msg", "payload": {"type": "item_completed",
            "thread_id": SESSION, "turn_id": "t1", "item": item,
            "started_at_ms": 1, "completed_at_ms": 2}})
    };
    let rows = [
        json!({"timestamp": "2026-11-06T00:00:00Z", "type": "session_meta",
            "payload": {"id": SESSION, "originator": "codex-tui"}}),
        json!({"timestamp": at, "type": "event_msg",
            "payload": {"type": "task_started", "turn_id": "t1"}}),
        completed(
            json!({"type": "CommandExecution", "id": "c1", "command": ["cargo", "test"],
            "status": "completed", "aggregated_output": "secret output"}),
        ),
        completed(
            json!({"type": "FileChange", "id": "f1", "status": "completed",
            "changes": {"src/lib.rs": {"type": "update", "unified_diff": "secret diff"}}}),
        ),
        json!({"timestamp": at, "type": "event_msg",
            "payload": {"type": "task_complete", "turn_id": "t1"}}),
    ];
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    let day = home.join("sessions/2026/11/06");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(
        day.join(format!("rollout-2026-11-06T00-00-00-{SESSION}.jsonl")),
        text,
    )
    .unwrap();
    // The watch follows the rollout off the request path; wait for its narration to land.
    let deadline = std::time::Instant::now() + LIVE_PUSH_TIMEOUT;
    let events = loop {
        let events = hotsheet_ticketing::activity::read_recent(&b.store).unwrap();
        if events.len() >= 4 || std::time::Instant::now() >= deadline {
            break events;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let kinds: Vec<_> = events
        .iter()
        .map(|event| serde_json::to_value(event.kind).unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            json!("turn_start"),
            json!("command"),
            json!("edit"),
            json!("turn_end")
        ],
        "{events:?}"
    );
    assert!(events.iter().all(|event| event.tool == "codex"
        && event.session.as_deref() == Some(SESSION)
        && event.ticket.as_deref() == Some(ticket.as_str())));
    assert_eq!(events[1].detail["command"], "cargo test");
    assert_eq!(events[2].detail["path"], "src/lib.rs");
    let text = serde_json::to_string(&events).unwrap();
    assert!(!text.contains("secret"), "{text}");
    // Nothing is narrated into the machine's bootstrap store.
    assert!(
        hotsheet_ticketing::activity::read_recent(&b.primary)
            .unwrap()
            .is_empty()
    );
    call(router, "DELETE", "/terminals/codex-say", None).await;
}

// ---- HS2-MHW3SX: persisted inputs and the minute rebuild ----------------------------------

/// A bus event for a ticket write, as a server route or the store watcher publishes it.
fn ticket_event(store: &str, kind: &str, id: &str) -> ChangeEvent {
    ChangeEvent {
        live: None,
        cursor: None,
        store: store.into(),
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

/// Route events on a plain thread, as the router's blocking worker does but without a
/// runtime, so each live-state refresh runs synchronously instead of after the coalescing
/// delay.
fn route(state: &AppState, events: Vec<ChangeEvent>) {
    let state = state.clone();
    std::thread::spawn(move || {
        for event in &events {
            hotsheet_server::notification_router::route_change_event(&state, event);
        }
    })
    .join()
    .unwrap();
}

/// [`hotsheet_server::live_state::refresh_at`] on a plain thread.
fn refresh(state: &AppState, store: &str, now: time::OffsetDateTime) -> Value {
    let state = state.clone();
    let store = store.to_string();
    std::thread::spawn(move || {
        serde_json::to_value(hotsheet_server::live_state::refresh_at(&state, &store, now).unwrap())
            .unwrap()
    })
    .join()
    .unwrap()
}

/// A rebuild time whose next few minutes stay inside one UTC clock hour. The snapshot's hourly
/// token buckets (HS2-TRZGT3) roll when the hour turns, which is a real change; a test that
/// expects "nothing changed" over a few minutes must not straddle that turn, so a time in the
/// last minutes of an hour moves just past the next one.
fn within_one_clock_hour(now: time::OffsetDateTime) -> time::OffsetDateTime {
    if now.minute() < 55 {
        return now;
    }
    now.replace_minute(0)
        .unwrap()
        .replace_second(0)
        .unwrap()
        .replace_nanosecond(0)
        .unwrap()
        + time::Duration::minutes(61)
}

/// [`hotsheet_server::live_state::refresh_all_at`] on a plain thread.
fn refresh_all(state: &AppState, now: time::OffsetDateTime) {
    let state = state.clone();
    std::thread::spawn(move || hotsheet_server::live_state::refresh_all_at(&state, now))
        .join()
        .unwrap();
}

/// A second server on the same store, as after a restart.
fn restarted(h: &Harness) -> AppState {
    let root = h._dir.path().join("demo.hs2");
    AppState::new(FsStore::open(root).unwrap(), SECRET.into())
        .unwrap()
        .with_default_codex_home(h._dir.path().join("no-codex-home"))
        .with_machine_home(h._dir.path().join("machine-home"))
        .with_project_idle_grace(Duration::from_millis(300))
}

fn record_path(h: &Harness) -> std::path::PathBuf {
    h._dir
        .path()
        .join("demo.hs2")
        .join("metrics")
        .join("local")
        .join("live-state.json")
}

fn updated(live: &Value) -> Vec<i64> {
    live["rates"]["tickets_updated"]["at_ms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|at| at.as_i64().unwrap())
        .collect()
}

/// The `live_state` snapshots pushed since the last drain.
fn pushed(bus: &mut tokio::sync::broadcast::Receiver<ChangeEvent>) -> Vec<Value> {
    let mut live = Vec::new();
    while let Ok(event) = bus.try_recv() {
        if event.kind == "live_state" {
            live.push(serde_json::to_value(event.live.unwrap()).unwrap());
        }
    }
    live
}

async fn create(router: &axum::Router, title: &str) -> String {
    let (status, created) = call(router, "POST", "/tickets", Some(json!({"title":title}))).await;
    assert_eq!(status, StatusCode::CREATED);
    created["id"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_mhw3sx_a_restart_keeps_tickets_updated_baselines_and_ordering() {
    let h = harness();
    let router = app(h.state.clone());
    let first = create(&router, "First").await;
    let second = create(&router, "Second").await;
    call(
        &router,
        "POST",
        &format!("/tickets/{second}/claim"),
        Some(json!({"worker":"w1","lease_minutes":30,"eta":"40m"})),
    )
    .await;
    route(
        &h.state,
        vec![
            ticket_event(&h.store_id, "created", &first),
            ticket_event(&h.store_id, "created", &second),
            ticket_event(&h.store_id, "claimed", &second),
        ],
    );
    let before = refresh(&h.state, &h.store_id, time::OffsetDateTime::now_utc());
    assert_eq!(before["state"], "active");
    assert_eq!(updated(&before).len(), 2, "both new tickets are progress");
    // The machine-local record holds the inputs, gitignored beside the peak book.
    let record: Value = serde_json::from_slice(&std::fs::read(record_path(&h)).unwrap()).unwrap();
    assert_eq!(record["version"], 1);
    assert_eq!(record["revision"], before["revision"]);
    assert_eq!(record["epoch_ms"], before["epoch_ms"]);
    assert!(record["fingerprints"][&first]["hash"].is_u64());
    assert!(record["fingerprints"][&second]["hash"].is_u64());
    assert_eq!(record["activity"]["updated"].as_object().unwrap().len(), 2);
    assert_eq!(record["activity"]["claims"][&second]["worker"], "w1");
    // Queue runway is gone (HS2-5A83MR): neither the record nor the snapshot carries it.
    assert!(record.get("eta_samples").is_none());
    assert!(before.get("runway").is_none());
    // Twelve hourly token buckets ride the snapshot for the Stats sparkline (HS2-TRZGT3).
    assert_eq!(
        before["rates"]["tokens"]["hours"].as_array().unwrap().len(),
        12
    );
    let ignore = std::fs::read_to_string(h._dir.path().join("demo.hs2/.gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l.trim() == "metrics/local/"));

    // Restart: a new server restores the rates and the period, and orders its snapshots after the old server's.
    let restarted = restarted(&h);
    let router = app(restarted.clone());
    let after = refresh(&restarted, &h.store_id, time::OffsetDateTime::now_utc());
    assert_eq!(updated(&after), updated(&before), "tickets updated survive");
    assert_eq!(
        after["activity"]["active_since_ms"],
        before["activity"]["active_since_ms"]
    );
    assert_eq!(after["state"], "active");
    assert!(after["epoch_ms"].as_i64().unwrap() > before["epoch_ms"].as_i64().unwrap());
    assert!(after["revision"].as_u64().unwrap() > before["revision"].as_u64().unwrap());

    // The persisted fingerprints are the baseline: a renewal seen by the watcher is not
    // progress, though the ticket is new enough for the no-baseline fallback to count it.
    call(
        &router,
        "POST",
        &format!("/tickets/{second}/renew"),
        Some(json!({"worker":"w1","lease_minutes":30})),
    )
    .await;
    route(
        &restarted,
        vec![ticket_event(&h.store_id, "changed", &second)],
    );
    let renewed = refresh(&restarted, &h.store_id, time::OffsetDateTime::now_utc());
    assert_eq!(
        updated(&renewed),
        updated(&before),
        "a renewal is not progress"
    );
    // The first real edit after the restart is progress, not a baseline.
    call(
        &router,
        "PATCH",
        &format!("/tickets/{first}"),
        Some(json!({"note":"Progress after the restart"})),
    )
    .await;
    route(
        &restarted,
        vec![ticket_event(&h.store_id, "changed", &first)],
    );
    let edited = refresh(&restarted, &h.store_id, time::OffsetDateTime::now_utc());
    let times = updated(&edited);
    assert_eq!(times.len(), 2);
    assert!(
        times[1] > *updated(&before).iter().max().unwrap(),
        "the edited ticket moved to now: {times:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_mhw3sx_without_a_record_tickets_updated_recover_from_the_tickets() {
    let h = harness();
    let router = app(h.state.clone());
    let id = create(&router, "Noted").await;
    call(
        &router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({"note":"A note"})),
    )
    .await;
    route(&h.state, vec![ticket_event(&h.store_id, "created", &id)]);
    refresh(&h.state, &h.store_id, time::OffsetDateTime::now_utc());
    std::fs::remove_file(record_path(&h)).unwrap();
    let restarted = restarted(&h);
    let now = time::OffsetDateTime::now_utc();
    let live = refresh(&restarted, &h.store_id, now);
    let times = updated(&live);
    assert_eq!(times.len(), 1, "recovered from the ticket's own note");
    let now_ms = (now.unix_timestamp_nanos() / 1_000_000) as i64;
    assert!(
        times[0] <= now_ms && times[0] > now_ms - 60_000,
        "{times:?}"
    );
    // An hour later the recovered time has aged out like any other.
    let later = refresh(&restarted, &h.store_id, now + time::Duration::minutes(61));
    assert!(updated(&later).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_mhw3sx_the_minute_rebuild_decays_a_quiet_store_and_pushes_only_changes() {
    let h = harness();
    let router = app(h.state.clone());
    let mut bus = h.state.subscribe();
    // The router's minute timer rebuilds every hosted store, starting at once: a snapshot is
    // pushed although nothing was written since the server started.
    let router_task =
        hotsheet_server::notification_router::spawn_notification_router(h.state.clone()).await;
    let first = next_live(&mut bus, &h.store_id, |_| true).await;
    assert_eq!(first["state"], "stopped");
    router_task.abort();
    let _ = router_task.await;

    let id = create(&router, "Busy").await;
    route(&h.state, vec![ticket_event(&h.store_id, "created", &id)]);
    let now = within_one_clock_hour(time::OffsetDateTime::now_utc());
    let busy = refresh(&h.state, &h.store_id, now);
    assert_eq!(updated(&busy).len(), 1);
    let mut bus = h.state.subscribe();
    // Inside the hour nothing changed: no push.
    refresh_all(&h.state, now + time::Duration::seconds(60));
    refresh_all(&h.state, now + time::Duration::seconds(120));
    assert!(
        pushed(&mut bus).is_empty(),
        "an unchanged rebuild pushes nothing"
    );
    // After the hour the minute rebuild drops the ticket and pushes the decay to zero.
    refresh_all(&h.state, now + time::Duration::minutes(61));
    let decayed = pushed(&mut bus);
    assert_eq!(decayed.len(), 1);
    assert!(updated(&decayed[0]).is_empty());
    assert!(decayed[0]["revision"].as_u64().unwrap() > busy["revision"].as_u64().unwrap());
    // Once at zero, further minutes push nothing.
    refresh_all(&h.state, now + time::Duration::minutes(62));
    refresh_all(&h.state, now + time::Duration::minutes(63));
    assert!(pushed(&mut bus).is_empty());
}

/// HS2-BHPPAS: a linked checkout's coordination worker plan sets who is expected, so a
/// registered worker that never claimed reads as missing; a claimant outside the plan still
/// counts, and without a plan the period's workers remain the expectation.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_bhppas_expected_workers_come_from_the_coordination_worker_plan() {
    use sha2::Digest;
    let h = harness();
    let store_root = h._dir.path().join("demo.hs2");
    let project = h._dir.path().join("demo-src");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let registry_path = h._dir.path().join("checkouts.json");
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path)
        .register(&project, Some("Demo"), None, vec![store_root.clone()])
        .unwrap();
    let state = h.state.clone().with_checkout_registry(&registry_path);
    let router = app(state.clone());
    let now = time::OffsetDateTime::now_utc();
    // No plan yet: nobody is expected while nothing is claimed.
    let before = refresh(&state, &h.store_id, now);
    assert_eq!(before["workers"], json!({"live": 0, "expected": 0}));

    // The dispatcher's pool registers two worker sessions for this store; neither claimed.
    let source = format!(
        "{:x}",
        sha2::Sha256::digest(
            hotsheet_sync::paths::canonicalize(&store_root)
                .unwrap()
                .to_string_lossy()
                .as_bytes()
        )
    );
    let pool = project.join(".git/hotsheet-coordination");
    std::fs::create_dir_all(&pool).unwrap();
    let session = |id: &str| {
        json!({"id": id, "generation": "g1", "expires_at": now.unix_timestamp() + 600,
               "return_route": {"kind": "native_parent", "recipient": "parent"}})
    };
    std::fs::write(
        pool.join("state.json"),
        json!({"version": 9, "project_id": "demo", "source_id": source, "revision": 1,
               "integrator": null, "assignments": {}, "stopped": null,
               "workers": {"w1": session("w1"), "w2": session("w2")}})
        .to_string(),
    )
    .unwrap();
    let planned = refresh(&state, &h.store_id, now);
    assert_eq!(planned["workers"], json!({"live": 0, "expected": 2}));

    // A planned worker claims and an unplanned one claims: both are live, three expected.
    let first = create(&router, "Planned").await;
    let second = create(&router, "Unplanned").await;
    for (ticket, worker) in [(&first, "w1"), (&second, "w9")] {
        let (status, _) = call(
            &router,
            "POST",
            &format!("/tickets/{ticket}/claim"),
            Some(json!({"worker": worker, "lease_minutes": 30})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let claimed = refresh(&state, &h.store_id, now);
    assert_eq!(claimed["workers"], json!({"live": 2, "expected": 3}));

    // Once the plan's sessions expire, the live claimants are expected again.
    let later = now + time::Duration::minutes(11);
    let expired = refresh(&state, &h.store_id, later);
    assert_eq!(expired["workers"]["expected"], 2);
}

/// HS2-M8HHEA E2E: a local tool reports main CI through the authenticated
/// `POST /checkouts/{reference}/ci-status`; the newest run among the store's linked
/// checkouts is pushed as `ci` in a `live_state` event, stale reports leave it unchanged, an
/// unreported store says `unavailable` explicitly, and a restarted server keeps the run.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_m8hhea_reported_ci_runs_are_pushed_in_the_live_state() {
    let h = harness();
    let store_root = h._dir.path().join("demo.hs2");
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        h._dir.path().join("machine-home/checkouts.json"),
    );
    let mut ids = Vec::new();
    for name in ["main-src", "worktree-src"] {
        let project = h._dir.path().join(name);
        std::fs::create_dir_all(project.join(".git")).unwrap();
        ids.push(
            registry
                .register(&project, Some(name), None, vec![store_root.clone()])
                .unwrap()
                .id,
        );
    }
    let unlinked = h._dir.path().join("other-src");
    std::fs::create_dir_all(unlinked.join(".git")).unwrap();
    let other = h._dir.path().join("other.hs2");
    FsStore::init_git(&other, &StoreMetadata::new("OT")).unwrap();
    let unlinked_id = registry
        .register(&unlinked, Some("other"), None, vec![other])
        .unwrap()
        .id;
    let (main_id, worktree_id) = (ids[0].clone(), ids[1].clone());
    let router = app(h.state.clone());
    let mut events = h.state.subscribe();

    // Nothing reported yet: CI is explicitly unavailable.
    let (status, before) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-state", h.store_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(before["ci"]["status"], "unavailable");
    assert_eq!(before["ci"]["checkout"], Value::Null);

    // A run starts on the main checkout.
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let (status, started) = call(
        &router,
        "POST",
        &format!("/checkouts/{main_id}/ci-status"),
        Some(
            json!({"status": "in_progress", "branch": "main", "sha": sha, "workflow": "CI",
                    "started_at_ms": 1_000}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["applied"], true);
    assert_eq!(started["checkout"], main_id.as_str());
    assert_eq!(started["stores"], json!([h.store_id]));
    // HS2-CC7TCB: no GitHub Actions run page, so nothing follows the run.
    assert_eq!(started["follow"], "none");
    assert_eq!(started["ci"]["verification"], "unverifiable");
    let (_, live) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-state", h.store_id),
        None,
    )
    .await;
    assert_eq!(live["ci"]["status"], "unavailable");
    assert_eq!(live["ci_runs"], json!([]));

    // It finishes green.
    let url = "https://github.com/Small-Tale/hotsheet2/actions/runs/42";
    let (status, done) = call(
        &router,
        "POST",
        &format!("/checkouts/{}/ci-status", "main-src"),
        Some(
            json!({"status": "success", "branch": "main", "sha": sha, "workflow": "CI",
                    "run_url": url, "started_at_ms": 1_000, "finished_at_ms": 2_000}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let live = next_live(&mut events, &h.store_id, |live| {
        live["ci"]["status"] == "success"
    })
    .await;
    assert_eq!(live["ci"]["run_url"], url);
    assert_eq!(live["ci"]["finished_at_ms"], 2_000);
    assert!(live["ci"]["reported_at_ms"].as_i64().unwrap() > 0);

    // A late in-progress report of the same run is stale and changes nothing.
    let (status, stale) = call(
        &router,
        "POST",
        &format!("/checkouts/{main_id}/ci-status"),
        Some(
            json!({"status": "in_progress", "branch": "main", "sha": sha, "workflow": "CI",
                    "started_at_ms": 1_000}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stale["applied"], false);
    assert_eq!(stale["follow"], "none");
    assert_eq!(stale["ci"]["status"], "success");

    // A newer run reported by the other linked checkout wins.
    let (status, _) = call(
        &router,
        "POST",
        &format!("/checkouts/{worktree_id}/ci-status"),
        Some(
            json!({"status": "failure", "branch": "main", "sha": "abcdef1", "workflow": "CI",
                    "started_at_ms": 3_000, "finished_at_ms": 4_000}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let live = next_live(&mut events, &h.store_id, |live| {
        live["ci"]["status"] == "failure"
    })
    .await;
    assert_eq!(live["ci"]["checkout"], worktree_id.as_str());

    // A checkout linked to another store does not reach this one.
    let (status, elsewhere) = call(
        &router,
        "POST",
        &format!("/checkouts/{unlinked_id}/ci-status"),
        Some(json!({"status": "queued", "started_at_ms": 9_000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(elsewhere["stores"], json!([]));
    let (_, read) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-state", h.store_id),
        None,
    )
    .await;
    assert_eq!(read["ci"]["status"], "failure");

    // Invalid reports, unknown checkouts, and unauthenticated calls are refused.
    let (status, error) = call(
        &router,
        "POST",
        &format!("/checkouts/{main_id}/ci-status"),
        Some(json!({"status": "passed"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error["error"].as_str().unwrap().contains("status must be"));
    let (status, _) = call(
        &router,
        "POST",
        "/checkouts/no-such-checkout/ci-status",
        Some(json!({"status": "success"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let anonymous = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/checkouts/{main_id}/ci-status"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({"status": "success"}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    // A restarted server reads the persisted run.
    let restarted_state = restarted(&h);
    let after = refresh(
        &restarted_state,
        &h.store_id,
        time::OffsetDateTime::now_utc(),
    );
    assert_eq!(after["ci"]["status"], "failure");
    assert_eq!(after["ci"]["checkout"], worktree_id.as_str());
}

/// HS2-AHG7HW E2E: a usage-limit halt reported through the real halt route is also a
/// capacity signal for its tool, and the session's resume clears it. A halt that is not a
/// limit, a halt without a known tool, and a user's dismissal record nothing.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_ahg7hw_usage_limit_halts_and_resumes_record_tool_capacity_signals() {
    use hotsheet_ticketing::orchestration::{CapacityEntry, SignalKind, ToolCapacityRegistry};
    let h = harness();
    let router = app(h.state.clone());
    let registry = ToolCapacityRegistry::new(h.state.machine_home());
    let entry = |tool: &str| -> Option<CapacityEntry> {
        registry
            .entries()
            .unwrap()
            .into_iter()
            .find(|entry| entry.tool == tool)
    };
    let (status, _) = call(
        &router,
        "POST",
        "/terminals",
        Some(json!({"command":"cat","id":"cap"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let halt = |error_type: &'static str, message: &'static str, agent: Option<&'static str>| {
        let router = router.clone();
        async move {
            let (status, _) = call(
                &router,
                "POST",
                "/terminals/cap/halt",
                Some(json!({"error_type":error_type,"message":message,"agent":agent})),
            )
            .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
    };
    // Not a limit, and a limit from an unidentified tool: nothing is recorded.
    halt(
        "overloaded",
        "Selected model is at capacity.",
        Some("claude"),
    )
    .await;
    halt("rate_limit", "Usage limit reached.", None).await;
    assert!(registry.entries().unwrap().is_empty());

    // Claude's rate limit with a stated reset time.
    halt(
        "rate_limit",
        "Usage limit reached. Resets in 2h 15m.",
        Some("claude"),
    )
    .await;
    let claude = entry("claude").unwrap();
    let limit = claude.limit.clone().unwrap();
    assert_eq!(limit.kind, SignalKind::RateLimit);
    assert!(limit.reset_reported);
    assert!((limit.until_ms - limit.since_ms).abs_diff(135 * 60_000) < 5_000);
    assert_eq!(
        (claude.account.as_deref(), claude.consecutive_limits),
        (None, 1)
    );
    // The stored record holds no message text.
    let stored = std::fs::read_to_string(
        h.state
            .machine_home()
            .join("orchestration-tool-capacity.json"),
    )
    .unwrap();
    assert!(!stored.contains("Usage limit") && !stored.contains("Resets"));
    // The identical report again is one episode, not a second signal.
    halt(
        "rate_limit",
        "Usage limit reached. Resets in 2h 15m.",
        Some("claude"),
    )
    .await;
    assert_eq!(entry("claude").unwrap().recent.len(), 1);

    // The user dismissing the stopped state proves nothing about the limit.
    let (_, terminal) = call(&router, "GET", "/terminals/cap", None).await;
    let at = terminal["halt"]["at"].as_str().unwrap().to_owned();
    let dismissed = format!("/terminals/cap/halt?at={}", at.replace('+', "%2B"));
    call(&router, "DELETE", &dismissed, None).await;
    assert!(entry("claude").unwrap().limit.is_some());

    // Codex's usage limit without a reset time backs off; its resume clears it.
    halt(
        "usage_limit_exceeded",
        "You've hit your usage limit.",
        Some("codex"),
    )
    .await;
    let codex = entry("codex").unwrap();
    let limit = codex.limit.clone().unwrap();
    assert_eq!(
        (limit.kind, limit.reset_reported),
        (SignalKind::UsageLimit, false)
    );
    assert_eq!(limit.until_ms - limit.since_ms, 5 * 60_000);
    call(&router, "DELETE", "/terminals/cap/halt", None).await;
    let codex = entry("codex").unwrap();
    assert_eq!((codex.limit, codex.consecutive_limits), (None, 0));
    assert!(codex.last_ok_at_ms.is_some());
    assert_eq!(
        codex
            .recent
            .iter()
            .map(|signal| signal.kind)
            .collect::<Vec<_>>(),
        [SignalKind::UsageLimit, SignalKind::Recovered]
    );
    // One tool's recovery leaves the other tool's limit alone.
    assert!(entry("claude").unwrap().limit.is_some());
    // A resume with no halt, and the resume of a halt that was not a limit, add nothing.
    call(&router, "DELETE", "/terminals/cap/halt", None).await;
    halt(
        "overloaded",
        "Selected model is at capacity.",
        Some("codex"),
    )
    .await;
    call(&router, "DELETE", "/terminals/cap/halt", None).await;
    assert_eq!(entry("codex").unwrap().recent.len(), 2);
    call(&router, "DELETE", "/terminals/cap", None).await;
}

/// HS2-PFHRS9 E2E: a terminal an orchestrator started for a tool account carries that
/// account, so its limit limits that one account and its resume recovers it; a terminal
/// nobody declared an account for stays unattributed. Only the account id is stored.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_pfhrs9_a_session_started_for_an_account_limits_only_that_account() {
    use hotsheet_ticketing::orchestration::{
        HostedSessionRegistry, NewHostedSession, SessionOrigin, SessionRole, ToolCapacityRegistry,
        Transaction,
    };
    struct Fixed;
    impl hotsheet_ticketing::Clock for Fixed {
        fn now_ms(&self) -> u64 {
            1_794_000_000_000
        }
    }
    struct Counter(u128);
    impl hotsheet_ticketing::Rng for Counter {
        fn next_u128(&mut self) -> u128 {
            self.0 += 1;
            self.0
        }
    }
    let h = harness();
    let router = app(h.state.clone());
    let registry = ToolCapacityRegistry::new(h.state.machine_home());
    let entry = |account: Option<&str>| {
        registry
            .entries()
            .unwrap()
            .into_iter()
            .find(|entry| entry.tool == "claude" && entry.account.as_deref() == account)
    };
    // The orchestrator's start for account team-a reserved this terminal on the host.
    let mut rng = Counter(7);
    let mut tx = Transaction {
        clock: &Fixed,
        rng: &mut rng,
    };
    let (hosted, _) = HostedSessionRegistry::new(h.state.machine_home())
        .reserve(
            "target-0123456789ab",
            &NewHostedSession {
                operation_id: "op-team-a".into(),
                tool: "claude".into(),
                model: None,
                effort: None,
                role: SessionRole::Worker,
                origin: SessionOrigin {
                    owner_checkout_id: "owner-0123456789ab".into(),
                    project: "Launch".into(),
                    run_id: None,
                    ticket: None,
                },
                account: Some("team-a".into()),
            },
            &mut tx,
        )
        .unwrap();
    let terminal = hosted.session_id.clone();
    for id in [terminal.as_str(), "plain"] {
        let (status, _) = call(
            &router,
            "POST",
            "/terminals",
            Some(json!({"command":"cat","id":id})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{id}");
    }
    let halt = |id: String| {
        let router = router.clone();
        async move {
            let (status, _) = call(
                &router,
                "POST",
                &format!("/terminals/{id}/halt"),
                Some(json!({"error_type":"rate_limit","message":"Usage limit reached. Resets in 2h.","agent":"claude"})),
            )
            .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
    };
    halt(terminal.clone()).await;
    let team = entry(Some("team-a")).expect("the limit is the account's");
    assert!(team.limit.is_some());
    assert!(entry(None).is_none(), "nothing unattributed was recorded");
    // A terminal nobody declared an account for stays unattributed.
    halt("plain".into()).await;
    assert!(entry(None).unwrap().limit.is_some());
    // The account's resume recovers that account only.
    call(
        &router,
        "DELETE",
        &format!("/terminals/{terminal}/halt"),
        None,
    )
    .await;
    assert!(entry(Some("team-a")).unwrap().limit.is_none());
    assert!(entry(None).unwrap().limit.is_some());
    let stored = std::fs::read_to_string(
        h.state
            .machine_home()
            .join("orchestration-tool-capacity.json"),
    )
    .unwrap();
    assert!(stored.contains("team-a") && !stored.contains("Usage limit"));
    for id in [terminal.as_str(), "plain"] {
        call(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}

/// HS2-9V4CGN: the window read also sums the recorded cost and counts the tokens of events
/// recorded without one (an unpriced model), so the away digest can show cost or tokens alone.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_9v4cgn_live_tokens_sums_recorded_cost_and_unpriced_tokens() {
    use time::format_description::well_known::Rfc3339;
    let h = harness();
    let router = app(h.state.clone());
    let now = time::OffsetDateTime::now_utc();
    let raw = h._dir.path().join("demo.hs2").join("metrics").join("raw");
    std::fs::create_dir_all(&raw).unwrap();
    // Priced, priced, and one unpriced event (no cost recorded); synthetic numbers only.
    for (minutes_ago, tokens, cost) in [
        (25, 1000_u64, Some(1.25_f64)),
        (15, 3000, Some(4.95)),
        (5, 400, None),
    ] {
        let at = now - time::Duration::minutes(minutes_ago);
        let file = raw.join(format!(
            "{:04}-{:02}-{:02}.jsonl",
            at.year(),
            u8::from(at.month()),
            at.day()
        ));
        let cost = cost.map_or(String::new(), |usd| format!(",\"cost_usd\":{usd}"));
        let line = format!(
            "{{\"ts\":\"{}\",\"tool\":\"claude\",\"model\":\"m\",\"tokens_in\":{tokens},\"tokens_out\":0{cost}}}\n",
            at.format(&Rfc3339).unwrap()
        );
        let mut text = std::fs::read_to_string(&file).unwrap_or_default();
        text.push_str(&line);
        std::fs::write(&file, text).unwrap();
    }
    let ms = |at: time::OffsetDateTime| (at.unix_timestamp_nanos() / 1_000_000) as i64;
    let read = |since: i64, until: Option<i64>| {
        let router = router.clone();
        let path = match until {
            Some(until) => format!(
                "/stores/{}/live-tokens?since_ms={since}&until_ms={until}",
                h.store_id
            ),
            None => format!("/stores/{}/live-tokens?since_ms={since}", h.store_id),
        };
        async move { call(&router, "GET", &path, None).await }
    };
    let (status, all) = read(ms(now - time::Duration::minutes(30)), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all["tokens"], 4400, "{all}");
    assert!(
        (all["cost_usd"].as_f64().unwrap() - 6.2).abs() < 1e-9,
        "{all}"
    );
    assert_eq!(all["unpriced_tokens"], 400, "{all}");
    // A window holding only priced usage has no unpriced tokens; an empty one costs nothing.
    let (_, priced) = read(
        ms(now - time::Duration::minutes(30)),
        Some(ms(now - time::Duration::minutes(10))),
    )
    .await;
    assert_eq!(priced["tokens"], 4000, "{priced}");
    assert_eq!(priced["unpriced_tokens"], 0, "{priced}");
    let (_, empty) = read(ms(now - time::Duration::minutes(2)), None).await;
    assert_eq!(empty["tokens"], 0, "{empty}");
    assert_eq!(empty["cost_usd"], 0.0, "{empty}");
    assert_eq!(empty["unpriced_tokens"], 0, "{empty}");
}

/// HS2-ZTRF4Q: the standby digest reads one store's recorded tokens for its whole window, so a
/// long gap between pushed snapshots (each carries only five minutes) cannot read as zero.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_ztrf4q_live_tokens_sums_the_recorded_window() {
    use time::format_description::well_known::Rfc3339;
    let h = harness();
    let router = app(h.state.clone());
    let now = time::OffsetDateTime::now_utc();
    let raw = h._dir.path().join("demo.hs2").join("metrics").join("raw");
    std::fs::create_dir_all(&raw).unwrap();
    // 40 and 20 minutes ago, and a minute ago; each line lands in its own UTC day file.
    for (minutes_ago, tokens) in [(40, 1000_u64), (20, 2000), (1, 500)] {
        let at = now - time::Duration::minutes(minutes_ago);
        let file = raw.join(format!(
            "{:04}-{:02}-{:02}.jsonl",
            at.year(),
            u8::from(at.month()),
            at.day()
        ));
        let line = format!(
            "{{\"ts\":\"{}\",\"tool\":\"claude\",\"tokens_in\":{tokens},\"tokens_out\":0}}\n",
            at.format(&Rfc3339).unwrap()
        );
        let mut text = std::fs::read_to_string(&file).unwrap_or_default();
        text.push_str(&line);
        std::fs::write(&file, text).unwrap();
    }
    let ms = |at: time::OffsetDateTime| (at.unix_timestamp_nanos() / 1_000_000) as i64;
    let since = ms(now - time::Duration::minutes(30));
    let (status, total) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-tokens?since_ms={since}", h.store_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(total["tokens"], 2500, "{total}");
    assert_eq!(total["complete"], true);
    assert_eq!(total["store"], h.store_id.as_str());
    // A window that ends before the newest line excludes it; one that starts before the
    // retained two days is marked incomplete.
    let until = ms(now - time::Duration::minutes(10));
    let (_, early) = call(
        &router,
        "GET",
        &format!(
            "/stores/{}/live-tokens?since_ms={since}&until_ms={until}",
            h.store_id
        ),
        None,
    )
    .await;
    assert_eq!(early["tokens"], 2000, "{early}");
    let old = ms(now - time::Duration::days(3));
    let (_, wide) = call(
        &router,
        "GET",
        &format!("/stores/{}/live-tokens?since_ms={old}", h.store_id),
        None,
    )
    .await;
    assert_eq!(wide["tokens"], 3500, "{wide}");
    assert_eq!(wide["complete"], false);
    // An unknown store is a 404, and the route needs authentication like every live read.
    let (missing, _) = call(
        &router,
        "GET",
        "/stores/unknown/live-tokens?since_ms=0",
        None,
    )
    .await;
    assert_eq!(missing, StatusCode::NOT_FOUND);
    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/stores/{}/live-tokens?since_ms={since}",
                    h.store_id
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
}

/// HS2-X0ZSZ8 E2E: a Claude session started outside any Hot Sheet terminal reports its
/// subagents through the installed hooks. Each report moves the last progress of the store
/// linked to the checkout containing the session's directory, so its live word reads Active
/// while a background agent works, then Stopped after the grace once it goes quiet. A
/// directory outside every checkout records nothing; a malformed or unauthenticated report
/// is refused.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_x0zsz8_external_claude_subagent_hooks_move_last_progress() {
    let h = harness();
    let project = h._dir.path().join("project-x");
    std::fs::create_dir_all(project.join("src")).unwrap();
    let path = h._dir.path().join("project-x.hs2");
    let store = FsStore::init_git(&path, &StoreMetadata::new("PX")).unwrap();
    let store_id = hotsheet_server::multistore::store_url_id(&store);
    let state = h
        .state
        .clone()
        .with_checkout_registry(h._dir.path().join("checkouts.json"));
    let router = app(state.clone());
    let (status, opened) = call(
        &router,
        "POST",
        "/projects/open",
        Some(json!({"root": project, "stores": [path]})),
    )
    .await;
    assert!(status.is_success(), "{status} {opened}");
    let mut events = state.subscribe();
    let (_, before) = call(
        &router,
        "GET",
        &format!("/stores/{store_id}/live-state"),
        None,
    )
    .await;
    assert_ne!(before["state"], "active", "nothing has happened yet");
    let before_progress = before["activity"]["last_progress_ms"].as_i64();

    let cwd = project.join("src").to_string_lossy().to_string();
    let report = |event: &str| {
        json!({"event": event, "session_id": "external-1", "cwd": cwd,
               "agent_id": "agent-7", "agent_type": "general-purpose"})
    };
    let endpoint = "/ai-hooks/subagent-progress";
    let (status, reply) = call(&router, "POST", endpoint, Some(report("start"))).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply, json!({"recorded": true, "store": store_id}));
    let started = next_live(&mut events, &store_id, |live| live["state"] == "active").await;
    let first = started["activity"]["last_progress_ms"].as_i64().unwrap();
    assert!(before_progress.is_none_or(|before| first > before));

    // With no further report the store goes quiet after the grace (300 ms here).
    next_live(&mut events, &store_id, |live| live["state"] == "stopped").await;

    // A tool call of the background agent is a heartbeat; its stop is progress too.
    for event in ["tool", "stop"] {
        let (status, reply) = call(&router, "POST", endpoint, Some(report(event))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reply["recorded"], true);
    }
    let resumed = next_live(&mut events, &store_id, |live| live["state"] == "active").await;
    assert!(resumed["activity"]["last_progress_ms"].as_i64().unwrap() >= first);

    // A directory outside every registered checkout records nothing and stays quiet.
    let outside = h
        ._dir
        .path()
        .join("elsewhere")
        .to_string_lossy()
        .to_string();
    let (status, reply) = call(
        &router,
        "POST",
        endpoint,
        Some(json!({"event": "start", "session_id": "external-2", "cwd": outside})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply, json!({"recorded": false, "store": null}));

    // Malformed reports are refused before any store is touched.
    for bad in [
        json!({"event": "start", "session_id": "", "cwd": cwd}),
        json!({"event": "start", "session_id": "s", "cwd": "relative/dir"}),
        json!({"event": "start", "session_id": "s", "cwd": cwd, "agent_id": "x".repeat(200)}),
    ] {
        let (status, _) = call(&router, "POST", endpoint, Some(bad.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (status, _) = call(
        &router,
        "POST",
        endpoint,
        Some(json!({"event": "finish", "session_id": "s", "cwd": cwd})),
    )
    .await;
    assert!(status.is_client_error(), "unknown event: {status}");
    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(endpoint)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(report("start").to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
}

/// HS2-23AEMM: live state carries the store's stable instance id, which every clone of a Git
/// store shares, so a client can count one store hosted on two machines once.
#[test]
fn hs2_23aemm_live_state_reports_the_store_instance_id() {
    let h = harness();
    let root = h._dir.path().join("demo.hs2");
    let metadata: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("hotsheet-store.json")).unwrap())
            .unwrap();
    let instance = metadata["instanceId"]
        .as_str()
        .expect("new stores have an instance id");
    let live = refresh(&h.state, &h.store_id, time::OffsetDateTime::now_utc());
    assert_eq!(live["store"], h.store_id);
    assert_eq!(live["instance_id"], instance);
}
