use axum::{Router, body::Body, http::Request, response::Response};
use hotsheet_ai_drive::claude_status_line::parse_status_line;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;

async fn request(router: &Router, method: &str, uri: &str, body: Value, secret: bool) -> Response {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    let builder = if secret {
        builder.header("x-hotsheet-secret", "synthetic-secret")
    } else {
        builder
    };
    router
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}

async fn json_body(response: Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

fn report(session: &str, used: u64, at: u64) -> Value {
    let input = json!({
        "session_id": session, "session_name": "never publish",
        "account": format!("synthetic-account-{used}"),
        "context_window": {"context_window_size": 200000, "used_percentage": used},
        "rate_limits": {"five_hour": {"used_percentage": used}}
    });
    let typed = parse_status_line(input.to_string().as_bytes(), at).unwrap();
    serde_json::to_value(typed).unwrap()
}

#[tokio::test]
async fn hs2_1f2yab_codex_rollout_context_reaches_only_the_bound_terminal_session() {
    use hotsheet_ai_drive::codex_rollout_watch::ContextReading;
    let tmp = tempfile::tempdir().unwrap();
    let store = FsStore::init(tmp.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(tmp.path().join("machine"));
    let router = crate::app(state.clone());
    let id = "terminal-codex";
    assert!(
        request(
            &router,
            "POST",
            "/terminals",
            json!({"command":"cat","id":id}),
            true
        )
        .await
        .status()
        .is_success()
    );
    let bind = |session: &'static str| {
        let router = router.clone();
        async move {
            request(
                &router,
                "POST",
                "/terminals/terminal-codex/ai-connection",
                json!({"agent":"codex","session_id":session}),
                true,
            )
            .await
            .status()
        }
    };
    assert_eq!(bind("synthetic-codex-a").await, StatusCode::NO_CONTENT);
    state
        .terminal_ai_connections
        .lock_or_recover()
        .get_mut(id)
        .unwrap()
        .at = (OffsetDateTime::now_utc() - time::Duration::seconds(10))
        .format(&Rfc3339)
        .unwrap();
    let at = time_ms(OffsetDateTime::now_utc()) - 1000;
    let reading = |used_tokens, context_window_tokens, observed_at_ms| {
        super::super::codex_watch::codex_context_observation(&ContextReading {
            observed_at_ms,
            used_tokens,
            context_window_tokens,
        })
    };
    let endpoint = "/terminals/terminal-codex/provider-usage";
    let read = || {
        let router = router.clone();
        async move { json_body(request(&router, "GET", endpoint, Value::Null, true).await).await }
    };
    assert!(read().await["observation"].is_null());
    // Another provider or native session never takes the reading.
    assert!(!record_session_usage(
        &state,
        id,
        "claude",
        "synthetic-codex-a",
        reading(9, None, at)
    ));
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        "synthetic-codex-b",
        reading(9, None, at)
    ));
    assert!(record_session_usage(
        &state,
        id,
        "codex",
        "synthetic-codex-a",
        reading(1000, Some(272_000), at)
    ));
    let first = read().await;
    assert_eq!(first["provider"], "codex");
    assert_eq!(first["observation"]["context"]["used_tokens"], 1000);
    assert_eq!(
        first["observation"]["context"]["context_window_tokens"],
        272_000
    );
    assert!(first["observation"]["context"]["used_percentage"].is_null());
    // A later record of the same millisecond replaces it; an older one does not.
    assert!(record_session_usage(
        &state,
        id,
        "codex",
        "synthetic-codex-a",
        reading(1500, None, at)
    ));
    assert!(record_session_usage(
        &state,
        id,
        "codex",
        "synthetic-codex-a",
        reading(700, Some(1), at - 1)
    ));
    let latest = read().await;
    assert_eq!(latest["observation"]["context"]["used_tokens"], 1500);
    assert!(latest["observation"]["context"]["context_window_tokens"].is_null());
    // A replaced session clears the reading and refuses the old session's late ones.
    assert_eq!(bind("synthetic-codex-b").await, StatusCode::NO_CONTENT);
    assert!(read().await["observation"].is_null());
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        "synthetic-codex-a",
        reading(2000, None, at + 1)
    ));
    assert!(read().await["observation"].is_null());
    assert!(
        request(
            &router,
            "DELETE",
            "/terminals/terminal-codex",
            Value::Null,
            true
        )
        .await
        .status()
        .is_success()
    );
}

/// HS2-1BK0TS: a Codex watch restored after a server restart keeps the terminal's context
/// reading with no new report, for its own session from its report time only. The same
/// session reporting again keeps it; another session or provider replaces it and refuses
/// the old watch's late readings; stopping a restored watch drops its reading.
#[tokio::test]
async fn hs2_1bk0ts_a_restored_codex_watch_keeps_its_session_context_reading() {
    use hotsheet_ai_drive::codex_rollout_watch::ContextReading;
    let tmp = tempfile::tempdir().unwrap();
    let store = FsStore::init(tmp.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(tmp.path().join("machine"));
    let router = crate::app(state.clone());
    let home = tmp.path().join("codex");
    std::fs::create_dir_all(&home).unwrap();
    let (a, b) = (
        "00000000-0000-0000-0000-0000000001a1",
        "00000000-0000-0000-0000-0000000001b2",
    );
    let reported = OffsetDateTime::now_utc() - time::Duration::seconds(10);
    let reported_ms = time_ms(reported);
    let dir = state.machine_home().join("codex-usage");
    std::fs::create_dir_all(&dir).unwrap();
    for id in ["terminal-restored", "terminal-ended"] {
        assert!(
            request(
                &router,
                "POST",
                "/terminals",
                json!({"command":"cat","id":id}),
                true
            )
            .await
            .status()
            .is_success()
        );
        std::fs::write(
            dir.join(format!("{id}.json")),
            json!({"terminal":id,"session_id":a,"codex_home":home,
                "reported_at":reported.format(&Rfc3339).unwrap()})
            .to_string(),
        )
        .unwrap();
    }
    // The restart: no connection, only the persisted watches of live terminals.
    super::super::codex_watch::resume_codex_session_watches(
        &state,
        &["terminal-restored".to_owned(), "terminal-ended".to_owned()],
    );
    let id = "terminal-restored";
    assert!(
        state
            .terminal_ai_connections
            .lock_or_recover()
            .get(id)
            .is_none()
    );
    let reading = |used_tokens, observed_at_ms| {
        super::super::codex_watch::codex_context_observation(&ContextReading {
            observed_at_ms,
            used_tokens,
            context_window_tokens: Some(272_000),
        })
    };
    let read = |id: &'static str| {
        let router = router.clone();
        async move {
            let response = request(
                &router,
                "GET",
                &format!("/terminals/{id}/provider-usage"),
                Value::Null,
                true,
            )
            .await;
            (response.status(), json_body(response).await)
        }
    };
    let (status, empty) = read(id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["provider"], "codex");
    assert!(empty["observation"].is_null());
    let at = time_ms(OffsetDateTime::now_utc()) - 1000;
    // Only the watch's own Codex session, from its report time on.
    assert!(!record_session_usage(
        &state,
        id,
        "claude",
        a,
        reading(9, at)
    ));
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        b,
        reading(9, at)
    ));
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        a,
        reading(9, reported_ms - 1)
    ));
    assert!(record_session_usage(
        &state,
        id,
        "codex",
        a,
        reading(1200, at)
    ));
    let (_, restored) = read(id).await;
    assert_eq!(restored["observation"]["context"]["used_tokens"], 1200);
    // The same session reporting again keeps the reading and the binding.
    let bind = |agent: &'static str, session: &'static str| {
        let router = router.clone();
        let home = home.clone();
        async move {
            request(
                &router,
                "POST",
                "/terminals/terminal-restored/ai-connection",
                json!({"agent":agent,"session_id":session,"codex_home":home}),
                true,
            )
            .await
            .status()
        }
    };
    assert_eq!(bind("codex", a).await, StatusCode::NO_CONTENT);
    let (_, kept) = read(id).await;
    assert_eq!(kept["observation"]["context"]["used_tokens"], 1200);
    // The live connection now bounds the readings from its own report time.
    let after = time_ms(OffsetDateTime::now_utc());
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        a,
        reading(1250, at + 1)
    ));
    assert!(record_session_usage(
        &state,
        id,
        "codex",
        a,
        reading(1300, after)
    ));
    assert_eq!(
        read(id).await.1["observation"]["context"]["used_tokens"],
        1300
    );
    // Another session replaces it: cleared, and the old session's late readings refused.
    assert_eq!(bind("codex", b).await, StatusCode::NO_CONTENT);
    let (_, replaced) = read(id).await;
    assert!(replaced["observation"].is_null());
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        a,
        reading(1400, after)
    ));
    assert!(read(id).await.1["observation"].is_null());

    // A restored watch replaced by another provider's first report loses its reading too.
    let ended = "terminal-ended";
    assert!(record_session_usage(
        &state,
        ended,
        "codex",
        a,
        reading(500, at)
    ));
    assert_eq!(
        read(ended).await.1["observation"]["context"]["used_tokens"],
        500
    );
    // Stopping the restored watch with no live connection drops its reading and binding.
    super::super::codex_watch::stop_codex_session_watch(&state, ended);
    assert_eq!(read(ended).await.0, StatusCode::NOT_FOUND);
    assert!(!record_session_usage(
        &state,
        ended,
        "codex",
        a,
        reading(600, at + 1)
    ));
    assert!(
        state
            .terminal_provider_usage
            .observations
            .lock_or_recover()
            .get(ended)
            .is_none()
    );
    for id in ["terminal-restored", "terminal-ended"] {
        let path = format!("/terminals/{id}");
        assert!(
            request(&router, "DELETE", &path, Value::Null, true)
                .await
                .status()
                .is_success()
        );
    }
}

/// HS2-1BK0TS: a restored Codex watch's reading never survives another provider's report.
#[tokio::test]
async fn hs2_1bk0ts_another_providers_report_replaces_a_restored_reading() {
    use hotsheet_ai_drive::codex_rollout_watch::ContextReading;
    let tmp = tempfile::tempdir().unwrap();
    let store = FsStore::init(tmp.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(tmp.path().join("machine"));
    let router = crate::app(state.clone());
    let home = tmp.path().join("codex");
    std::fs::create_dir_all(&home).unwrap();
    let session = "00000000-0000-0000-0000-0000000001c3";
    let id = "terminal-switched";
    assert!(
        request(
            &router,
            "POST",
            "/terminals",
            json!({"command":"cat","id":id}),
            true
        )
        .await
        .status()
        .is_success()
    );
    let dir = state.machine_home().join("codex-usage");
    std::fs::create_dir_all(&dir).unwrap();
    let reported = OffsetDateTime::now_utc() - time::Duration::seconds(10);
    std::fs::write(
        dir.join(format!("{id}.json")),
        json!({"terminal":id,"session_id":session,"codex_home":home,
            "reported_at":reported.format(&Rfc3339).unwrap()})
        .to_string(),
    )
    .unwrap();
    super::super::codex_watch::resume_codex_session_watches(&state, &[id.to_owned()]);
    let at = time_ms(OffsetDateTime::now_utc()) - 1000;
    let observation = super::super::codex_watch::codex_context_observation(&ContextReading {
        observed_at_ms: at,
        used_tokens: 800,
        context_window_tokens: None,
    });
    assert!(record_session_usage(
        &state,
        id,
        "codex",
        session,
        observation.clone()
    ));
    let status = request(
        &router,
        "POST",
        &format!("/terminals/{id}/ai-connection"),
        json!({"agent":"claude","session_id":"synthetic-claude"}),
        true,
    )
    .await
    .status();
    assert_eq!(status, StatusCode::NO_CONTENT);
    let response = request(
        &router,
        "GET",
        &format!("/terminals/{id}/provider-usage"),
        Value::Null,
        true,
    )
    .await;
    let body = json_body(response).await;
    assert_eq!(body["provider"], "claude");
    assert!(body["observation"].is_null(), "{body}");
    assert!(!record_session_usage(
        &state,
        id,
        "codex",
        session,
        observation
    ));
    assert!(
        request(
            &router,
            "DELETE",
            &format!("/terminals/{id}"),
            Value::Null,
            true
        )
        .await
        .status()
        .is_success()
    );
}

/// A Claude Code status line in the documented shape (`rate_limits.five_hour` and
/// `seven_day` with `used_percentage` and `resets_at` in Unix seconds, as parsed by
/// `hotsheet_ai_drive::claude_status_line`), with synthetic values and identifiers.
fn windows_report(session: &str, five_hour_used: u64, weekly_used: u64, at: u64) -> Value {
    let resets = at / 1000 + 3600;
    let input = json!({
        "session_id": session, "session_name": "never publish",
        "account": "synthetic-account-private",
        "context_window": {"context_window_size": 200000, "used_percentage": 12},
        "rate_limits": {
            "five_hour": {"used_percentage": five_hour_used, "resets_at": resets},
            "seven_day": {"used_percentage": weekly_used, "resets_at": resets + 86_400}
        }
    });
    serde_json::to_value(parse_status_line(input.to_string().as_bytes(), at).unwrap()).unwrap()
}

/// HS2-6Q98HJ: the host snapshot carries the newest bound Claude Code session's windows as
/// a session-scoped reading, refreshed only through `provider_usage` events. A context-only
/// report keeps another session's windows; a rebind, the terminal's end, and the reading's
/// age each take effect; native identifiers and context never reach the host snapshot.
#[tokio::test]
async fn hs2_6q98hj_host_snapshot_carries_the_newest_bound_claude_session_windows() {
    let tmp = tempfile::tempdir().unwrap();
    let store = FsStore::init(tmp.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(tmp.path().join("machine"));
    let router = crate::app(state.clone());
    crate::provider_usage::record_session_base(&state, "claude");
    let host = || {
        let router = router.clone();
        async move {
            let snapshot = json_body(
                request(
                    &router,
                    "GET",
                    "/host-health/provider-usage",
                    Value::Null,
                    true,
                )
                .await,
            )
            .await;
            let claude = snapshot["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|account| account["provider"] == "claude")
                .cloned()
                .unwrap();
            (snapshot, claude)
        }
    };
    // No bound session has reported: session-scoped, unavailable, no windows.
    let (_, base) = host().await;
    assert_eq!(base["scope"], "session");
    assert_eq!(base["account"], "session");
    assert_eq!(base["availability"], "unavailable");
    assert_eq!(base["subscription"]["buckets"], json!({}));

    let connected = OffsetDateTime::now_utc() - time::Duration::minutes(30);
    for (id, session) in [
        ("terminal-a", "synthetic-native-a"),
        ("terminal-b", "synthetic-native-b"),
    ] {
        let path = "/terminals";
        let body = json!({"command":"cat","id":id});
        assert!(
            request(&router, "POST", path, body, true)
                .await
                .status()
                .is_success()
        );
        let path = format!("/terminals/{id}/ai-connection");
        let body = json!({"agent":"claude","session_id":session});
        let status = request(&router, "POST", &path, body, true).await.status();
        assert_eq!(status, StatusCode::NO_CONTENT);
        state
            .terminal_ai_connections
            .lock_or_recover()
            .get_mut(id)
            .unwrap()
            .at = connected.format(&Rfc3339).unwrap();
    }
    let mut events = state.events.subscribe();
    let drain = |events: &mut tokio::sync::broadcast::Receiver<ChangeEvent>| {
        let mut kinds = Vec::new();
        while let Ok(event) = events.try_recv() {
            assert!(event.message.is_none());
            kinds.push((event.kind, event.id));
        }
        kinds
    };
    let host_event = ("provider_usage".to_owned(), "claude".to_owned());
    let now = time_ms(OffsetDateTime::now_utc());
    let post = |id: &'static str, body: Value| {
        let router = router.clone();
        async move {
            let path = format!("/terminals/{id}/provider-usage");
            request(&router, "POST", &path, body, true).await.status()
        }
    };

    let report_a = windows_report("synthetic-native-a", 30, 60, now - 2000);
    assert_eq!(post("terminal-a", report_a).await, StatusCode::NO_CONTENT);
    assert!(drain(&mut events).contains(&host_event));
    let (snapshot, claude) = host().await;
    assert_eq!(claude["scope"], "session");
    assert_eq!(claude["account"], "session");
    assert_eq!(claude["availability"], "available");
    let windows = &claude["subscription"]["buckets"]["claude_code"]["windows"];
    assert_eq!(windows["five_hour"]["percent_remaining"], 70.0);
    assert_eq!(windows["five_hour"]["duration_minutes"], 300);
    assert_eq!(
        windows["five_hour"]["resets_at_ms"],
        ((now - 2000) / 1000 + 3600) * 1000
    );
    assert_eq!(windows["seven_day"]["percent_remaining"], 40.0);
    assert_eq!(windows["seven_day"]["duration_minutes"], 10_080);
    let raw = snapshot.to_string();
    for private in [
        "synthetic-native-",
        "never publish",
        "synthetic-account-",
        "terminal-a",
        "context",
    ] {
        assert!(
            !raw.contains(private),
            "{private} reached the host snapshot"
        );
    }

    // A newer context-only report (before Claude's first response) keeps A's windows and
    // leaves the host snapshot, and its event, alone.
    let context_only = json!({
        "session_id": "synthetic-native-b",
        "context_window": {"context_window_size": 200000, "used_percentage": 20}
    });
    let context_only = serde_json::to_value(
        parse_status_line(context_only.to_string().as_bytes(), now - 1500).unwrap(),
    )
    .unwrap();
    assert_eq!(
        post("terminal-b", context_only).await,
        StatusCode::NO_CONTENT
    );
    assert!(!drain(&mut events).contains(&host_event));
    let (_, claude) = host().await;
    let windows = &claude["subscription"]["buckets"]["claude_code"]["windows"];
    assert_eq!(windows["five_hour"]["percent_remaining"], 70.0);

    // The newest session with windows wins; an older one does not.
    let report_b = windows_report("synthetic-native-b", 55, 80, now - 1000);
    assert_eq!(post("terminal-b", report_b).await, StatusCode::NO_CONTENT);
    assert!(drain(&mut events).contains(&host_event));
    let (_, claude) = host().await;
    let windows = &claude["subscription"]["buckets"]["claude_code"]["windows"];
    assert_eq!(windows["five_hour"]["percent_remaining"], 45.0);
    let delayed = windows_report("synthetic-native-a", 1, 1, now - 3000);
    assert_eq!(post("terminal-a", delayed).await, StatusCode::NO_CONTENT);
    let (_, claude) = host().await;
    let windows = &claude["subscription"]["buckets"]["claude_code"]["windows"];
    assert_eq!(windows["five_hour"]["percent_remaining"], 45.0);

    // B's rebind forgets its reading: A's windows return, and readers are told.
    let path = "/terminals/terminal-b/ai-connection";
    let body = json!({"agent":"claude","session_id":"synthetic-replacement"});
    assert_eq!(
        request(&router, "POST", path, body, true).await.status(),
        StatusCode::NO_CONTENT
    );
    assert!(drain(&mut events).contains(&host_event));
    let (_, claude) = host().await;
    let windows = &claude["subscription"]["buckets"]["claude_code"]["windows"];
    assert_eq!(windows["five_hour"]["percent_remaining"], 70.0);
    // The old session's late report is refused and changes nothing.
    let late = windows_report("synthetic-native-b", 99, 99, now);
    assert_eq!(post("terminal-b", late).await, StatusCode::NOT_FOUND);
    assert!(!drain(&mut events).contains(&host_event));

    // A's end leaves no reporting session: the reading is unavailable again, never zero.
    let path = "/terminals/terminal-a";
    assert!(
        request(&router, "DELETE", path, Value::Null, true)
            .await
            .status()
            .is_success()
    );
    assert!(drain(&mut events).contains(&host_event));
    let (_, claude) = host().await;
    assert_eq!(claude["availability"], "unavailable");
    assert_eq!(claude["subscription"]["buckets"], json!({}));

    // A reading older than the freshness window is stale, with its windows kept.
    state
        .terminal_ai_connections
        .lock_or_recover()
        .get_mut("terminal-b")
        .unwrap()
        .at = connected.format(&Rfc3339).unwrap();
    let aged = windows_report("synthetic-replacement", 10, 20, now - 20 * 60 * 1000);
    assert_eq!(post("terminal-b", aged).await, StatusCode::NO_CONTENT);
    let (_, claude) = host().await;
    assert_eq!(claude["availability"], "stale");
    let windows = &claude["subscription"]["buckets"]["claude_code"]["windows"];
    assert_eq!(windows["five_hour"]["availability"], "stale");
    assert_eq!(windows["five_hour"]["percent_remaining"], 90.0);
    let path = "/terminals/terminal-b";
    assert!(
        request(&router, "DELETE", path, Value::Null, true)
            .await
            .status()
            .is_success()
    );
}

#[tokio::test]
async fn hs2_b93v1h_terminal_route_binds_the_exact_session_and_ignores_delayed_updates() {
    let tmp = tempfile::tempdir().unwrap();
    let store = FsStore::init(tmp.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(tmp.path().join("machine"));
    let mut events = state.events.subscribe();
    let router = crate::app(state.clone());
    let previous_connection = OffsetDateTime::now_utc() - time::Duration::seconds(10);
    for (id, session) in [
        ("terminal-a", "synthetic-native-a"),
        ("terminal-b", "synthetic-native-b"),
    ] {
        let response = request(
            &router,
            "POST",
            "/terminals",
            json!({"command":"cat","id":id}),
            true,
        )
        .await;
        assert!(response.status().is_success());
        let response = request(
            &router,
            "POST",
            &format!("/terminals/{id}/ai-connection"),
            json!({"agent":"claude","session_id":session}),
            true,
        )
        .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        // Allow two known distinct sample timestamps without sleeping on the wall clock.
        state
            .terminal_ai_connections
            .lock_or_recover()
            .get_mut(id)
            .unwrap()
            .at = previous_connection.format(&Rfc3339).unwrap();
    }
    while events.try_recv().is_ok() {}

    let endpoint = "/terminals/terminal-a/provider-usage";
    let response = request(&router, "GET", endpoint, Value::Null, false).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let initial = json_body(request(&router, "GET", endpoint, Value::Null, true).await).await;
    assert_eq!(initial["provider"], "claude");
    assert!(initial["observation"].is_null());
    let at = time_ms(OffsetDateTime::now_utc());
    let alternate = report("synthetic-native-b", 90, at);
    assert_eq!(
        request(&router, "POST", endpoint, alternate, true)
            .await
            .status(),
        StatusCode::NOT_FOUND,
    );
    let remote = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(endpoint)
                .header("content-type", "application/json")
                .extension(crate::tls::CertificateAuthenticated)
                .body(Body::from(report("synthetic-native-a", 80, at).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(remote.status(), StatusCode::FORBIDDEN);
    let last = report("synthetic-native-a", 30, at);
    assert_eq!(
        request(&router, "POST", endpoint, last, true)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let event = events.try_recv().unwrap();
    assert_eq!(
        (event.kind.as_str(), event.id.as_str()),
        ("terminal_provider_usage", "terminal-a")
    );
    assert!(event.message.is_none());
    // HS2-6Q98HJ: its five-hour window changes the host snapshot, named only by provider.
    let event = events.try_recv().unwrap();
    assert_eq!(
        (event.kind.as_str(), event.id.as_str()),
        ("provider_usage", "claude")
    );
    let delayed = report("synthetic-native-a", 12, at - 1);
    assert_eq!(
        request(&router, "POST", endpoint, delayed, true)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert!(events.try_recv().is_err());
    let reading = json_body(request(&router, "GET", endpoint, Value::Null, true).await).await;
    assert_eq!(reading["observation"]["context"]["used_percentage"], 30.0);
    let raw = reading.to_string();
    assert!(
        !raw.contains("synthetic-native-")
            && !raw.contains("never publish")
            && !raw.contains("synthetic-account-")
    );
    let second = "/terminals/terminal-b/provider-usage";
    let other = json_body(request(&router, "GET", second, Value::Null, true).await).await;
    assert!(other["observation"].is_null());
    let report_b = report("synthetic-native-b", 65, at);
    assert_eq!(
        request(&router, "POST", second, report_b, true)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let other = json_body(request(&router, "GET", second, Value::Null, true).await).await;
    assert_eq!(other["observation"]["context"]["used_percentage"], 65.0);
    let first = json_body(request(&router, "GET", endpoint, Value::Null, true).await).await;
    assert_eq!(first["observation"]["context"]["used_percentage"], 30.0);
    let host = json_body(
        request(
            &router,
            "GET",
            "/host-health/provider-usage",
            Value::Null,
            true,
        )
        .await,
    )
    .await;
    assert!(!host.to_string().contains("terminal-a"));

    let cleared = request(
        &router,
        "POST",
        "/terminals/terminal-a/ai-connection",
        json!({"agent":"claude","session_id":"synthetic-replacement"}),
        true,
    )
    .await;
    assert_eq!(cleared.status(), StatusCode::NO_CONTENT);
    let next = json_body(request(&router, "GET", endpoint, Value::Null, true).await).await;
    assert!(next["observation"].is_null());
    let stale = report("synthetic-native-a", 40, at);
    assert_eq!(
        request(&router, "POST", endpoint, stale, true)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    for id in ["terminal-a", "terminal-b"] {
        assert!(
            request(
                &router,
                "DELETE",
                &format!("/terminals/{id}"),
                Value::Null,
                true
            )
            .await
            .status()
            .is_success()
        );
    }
}

#[tokio::test]
async fn hs2_62m866_named_claude_pty_proof_isolates_profiles_and_never_relabels_latest_session() {
    use hotsheet_terminals::native_profile::{
        PROFILE_ALIAS_ENV, PROFILE_GENERATION_ENV, PROFILE_TOKEN_ENV,
    };
    use hotsheet_terminals::{TermSpec, TerminalKind};
    use hotsheet_ticketing::provider_auth_profiles::{
        NativeAuthProfileRegistry, NativeAuthProvider,
    };

    let tmp = tempfile::tempdir().unwrap();
    let store = FsStore::init(tmp.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(tmp.path().join("machine"));
    let registry = NativeAuthProfileRegistry::new(
        state.machine_home(),
        hotsheet_plugins::native_auth_profile::effective_defaults(),
    );
    let first = tmp.path().join("private-native-first");
    let second = tmp.path().join("private-native-second");
    let replacement = tmp.path().join("private-native-replacement");
    for directory in [&first, &second, &replacement] {
        std::fs::create_dir(directory).unwrap();
    }
    registry
        .register(NativeAuthProvider::Claude, "team", &first)
        .unwrap();
    registry
        .register(NativeAuthProvider::Claude, "session", &second)
        .unwrap();
    let router = crate::app(state.clone());
    let spawn = |id: &str, alias: Option<&str>, token: &str| {
        let mut spec = TermSpec::new("cat");
        spec.kind = TerminalKind::Ai;
        if let Some(alias) = alias {
            let profile = registry
                .resolve(NativeAuthProvider::Claude, alias)
                .unwrap()
                .unwrap();
            spec.env = vec![
                (PROFILE_ALIAS_ENV.into(), alias.into()),
                (
                    PROFILE_GENERATION_ENV.into(),
                    profile.generation.to_string(),
                ),
                (PROFILE_TOKEN_ENV.into(), token.into()),
            ];
        }
        state
            .terminals
            .get_or_spawn_with_status(term_key(&state, id), spec)
            .unwrap()
    };
    let bind = |id: String, session: String| {
        let router = router.clone();
        let state = state.clone();
        async move {
            assert_eq!(
                request(
                    &router,
                    "POST",
                    &format!("/terminals/{id}/ai-connection"),
                    json!({"agent":"claude","session_id":session}),
                    true
                )
                .await
                .status(),
                StatusCode::NO_CONTENT
            );
            state
                .terminal_ai_connections
                .lock_or_recover()
                .get_mut(&id)
                .unwrap()
                .at = (OffsetDateTime::now_utc() - time::Duration::seconds(10))
                .format(&Rfc3339)
                .unwrap();
        }
    };
    let submit = |id: String, session: String, used: u64, at: u64, token: Option<&'static str>| {
        let router = router.clone();
        async move {
            let mut builder = Request::post(format!("/terminals/{id}/provider-usage"))
                .header("content-type", "application/json")
                .header("x-hotsheet-secret", "synthetic-secret");
            if let Some(token) = token {
                builder = builder.header(PROFILE_TOKEN_HEADER, token);
            }
            router
                .oneshot(
                    builder
                        .body(Body::from(report(&session, used, at).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status()
        }
    };
    let host = || {
        let router = router.clone();
        async move {
            json_body(
                request(
                    &router,
                    "GET",
                    "/host-health/provider-usage",
                    Value::Null,
                    true,
                )
                .await,
            )
            .await
        }
    };
    let account = |host: &Value, alias: &str, session: bool| -> Value {
        host["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|account| {
                account["provider"] == "claude"
                    && account["account"] == alias
                    && (account["scope"] == "session") == session
            })
            .cloned()
            .unwrap_or(Value::Null)
    };
    let percent = |account: &Value| {
        account["subscription"]["buckets"]["claude_code"]["windows"]["five_hour"]["percent_remaining"].as_f64()
    };

    let (old, created) = spawn("a", Some("team"), "proof-a");
    assert!(created);
    let old_proof = old.native_profile().unwrap().clone();
    let (_, created) = spawn("a", Some("session"), "other-launch");
    assert!(
        !created,
        "reattachment never replaces immutable PTY provenance"
    );
    assert_eq!(old.native_profile().unwrap(), &old_proof);
    spawn("b", Some("session"), "proof-b");
    spawn("generic", None, "");
    for (id, session) in [
        ("a", "native-a"),
        ("b", "native-b"),
        ("generic", "native-generic"),
    ] {
        bind(id.into(), session.into()).await;
    }
    let at = time_ms(OffsetDateTime::now_utc()) - 1000;
    for (id, session, used, token) in [
        ("a", "native-a", 20, Some("proof-a")),
        ("b", "native-b", 40, Some("proof-b")),
        ("generic", "native-generic", 10, None),
    ] {
        assert_eq!(
            submit(id.into(), session.into(), used, at, token).await,
            StatusCode::NO_CONTENT
        );
    }
    let initial = host().await;
    assert_eq!(percent(&account(&initial, "team", false)), Some(80.0));
    assert_eq!(percent(&account(&initial, "session", false)), Some(60.0));
    assert_eq!(percent(&account(&initial, "session", true)), Some(90.0));
    let encoded = initial.to_string();
    for private in [
        "private-native",
        "proof-a",
        "proof-b",
        "native-a",
        "native-b",
        "synthetic-account",
    ] {
        assert!(!encoded.contains(private));
    }
    let terminal_list = json_body(request(&router, "GET", "/terminals", Value::Null, true).await)
        .await
        .to_string();
    assert!(!terminal_list.contains("proof_digest"));
    assert!(!terminal_list.contains("proof-a"));
    assert_eq!(
        submit(
            "a".into(),
            "native-a".into(),
            99,
            at + 1,
            Some("other-launch")
        )
        .await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(percent(&account(&host().await, "team", false)), Some(80.0));
    assert_eq!(
        submit(
            "a".into(),
            "native-a".into(),
            98,
            at + 2,
            Some("unverified")
        )
        .await,
        StatusCode::NO_CONTENT
    );
    let unverified = host().await;
    assert_eq!(
        account(&unverified, "team", false)["availability"],
        "unavailable"
    );
    assert_eq!(percent(&account(&unverified, "session", true)), Some(90.0));
    assert_eq!(
        submit("a".into(), "native-a".into(), 25, at + 3, Some("proof-a")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(percent(&account(&host().await, "team", false)), Some(75.0));

    // Revocation masks old profile data even if a live PTY keeps reporting that session.
    registry
        .register(NativeAuthProvider::Claude, "team", &replacement)
        .unwrap();
    assert_eq!(
        submit("a".into(), "native-a".into(), 5, at + 4, Some("proof-a")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        account(&host().await, "team", false)["availability"],
        "unavailable"
    );
    assert!(
        request(&router, "DELETE", "/terminals/a", Value::Null, true)
            .await
            .status()
            .is_success()
    );
    spawn("a", Some("team"), "proof-replacement");
    bind("a".into(), "native-replacement".into()).await;
    assert_eq!(
        submit(
            "a".into(),
            "native-replacement".into(),
            65,
            at + 5,
            Some("proof-replacement")
        )
        .await,
        StatusCode::NO_CONTENT
    );
    forget_native_launch(&state, "a", Some(&old_proof));
    assert_eq!(percent(&account(&host().await, "team", false)), Some(35.0));
    assert!(
        registry
            .unbind(NativeAuthProvider::Claude, "session")
            .unwrap()
    );
    let after = host().await;
    assert!(account(&after, "session", false).is_null());
    assert_eq!(percent(&account(&after, "session", true)), Some(90.0));
    for id in ["a", "b", "generic"] {
        assert!(
            request(
                &router,
                "DELETE",
                &format!("/terminals/{id}"),
                Value::Null,
                true
            )
            .await
            .status()
            .is_success()
        );
    }
}
