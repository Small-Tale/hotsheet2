//! Passive provider measurements on one live Hot Sheet terminal (HS2-B93V1H).

use std::collections::HashMap;
use std::sync::Mutex;

use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use hotsheet_aitools::claude_status_line::ClaudeStatusLineReport;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_usage::session::{SessionUsageObservation, SessionUsageSnapshot};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::term_key;
use crate::{AppState, ChangeEvent, api_error::ApiError, routes::auth::Caller};

#[derive(Default)]
pub(crate) struct TerminalProviderUsage {
    observations: Mutex<HashMap<String, SessionUsageObservation>>,
}

impl TerminalProviderUsage {
    /// Called with the terminal connection lock held, before its binding changes are visible.
    pub(crate) fn forget(&self, terminal_id: &str) {
        self.observations.lock_or_recover().remove(terminal_id);
    }
}

pub(crate) async fn read_terminal_provider_usage(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SessionUsageSnapshot>, ApiError> {
    if !terminal_live(&state, &id).await {
        return Err(ApiError::not_found(&id));
    }
    let connections = state.terminal_ai_connections.lock_or_recover();
    let provider = match connections
        .get(&id)
        .filter(|connection| connection.session_id.is_some())
    {
        Some(connection) => connection.agent.clone().ok_or_else(session_unavailable)?,
        // HS2-1BK0TS: a Codex watch restored after a restart, before Codex reports again.
        None => super::codex_watch::watched_binding(&state, &id)
            .map(|binding| binding.provider.to_owned())
            .ok_or_else(session_unavailable)?,
    };
    let now = time_ms(OffsetDateTime::now_utc());
    let mut observation = state
        .terminal_provider_usage
        .observations
        .lock_or_recover()
        .get(&id)
        .cloned();
    if let Some(observation) = &mut observation {
        observation.refresh_availability(now);
    }
    Ok(Json(SessionUsageSnapshot {
        provider,
        as_of_ms: now,
        observation,
    }))
}

pub(crate) async fn report_claude_status_line(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Extension(caller): Extension<Caller>,
    Json(report): Json<ClaudeStatusLineReport>,
) -> Result<StatusCode, ApiError> {
    if caller != Caller::LocalBearer {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "status-line reports need the local host bearer",
        ));
    }
    if !terminal_live(&state, &id).await {
        return Err(ApiError::not_found(&id));
    }
    let session_id = report.session_id.clone();
    if !record_session_usage(
        &state,
        &id,
        "claude",
        &session_id,
        report.into_observation(),
    ) {
        return Err(session_unavailable());
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Publish usage only for the existing registered binding. Lock the connection before
/// the cache, as the lifecycle code does when retiring an observation. With no live session
/// connection, a terminal's current Codex watch is that binding for its own session from its
/// report time (HS2-1BK0TS); a live connection always takes precedence.
pub(crate) fn record_session_usage(
    state: &AppState,
    terminal_id: &str,
    provider: &str,
    native_session_id: &str,
    observation: SessionUsageObservation,
) -> bool {
    let now = time_ms(OffsetDateTime::now_utc());
    if observation.observed_at_ms > now || observation.observed_at_ms == 0 {
        return false;
    }
    {
        let connections = state.terminal_ai_connections.lock_or_recover();
        let started_ms = match connections
            .get(terminal_id)
            .filter(|connection| connection.session_id.is_some())
        {
            Some(connection) => {
                if connection.agent.as_deref() != Some(provider)
                    || connection.session_id.as_deref() != Some(native_session_id)
                {
                    return false;
                }
                OffsetDateTime::parse(&connection.at, &Rfc3339)
                    .ok()
                    .map(time_ms)
            }
            None => match super::codex_watch::watched_binding(state, terminal_id) {
                Some(binding)
                    if binding.provider == provider && binding.session_id == native_session_id =>
                {
                    Some(binding.reported_at_ms)
                }
                _ => return false,
            },
        };
        if started_ms.is_some_and(|started| observation.observed_at_ms < started) {
            return false;
        }
        let mut observations = state.terminal_provider_usage.observations.lock_or_recover();
        // A later record with the same millisecond replaces the earlier one: callers deliver a
        // source's records in order (HS2-1F2YAB). Only a strictly older reading is ignored.
        if observations
            .get(terminal_id)
            .is_some_and(|previous| previous.observed_at_ms > observation.observed_at_ms)
        {
            return true;
        }
        observations.insert(terminal_id.to_owned(), observation);
    }
    state.emit(ChangeEvent {
        cursor: None,
        store: String::new(),
        kind: "terminal_provider_usage".into(),
        id: terminal_id.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    });
    true
}

async fn terminal_live(state: &AppState, id: &str) -> bool {
    if let Some(broker) = &state.terminal_broker {
        return broker
            .info(id)
            .await
            .is_ok_and(|info| info.is_some_and(|info| info.alive));
    }
    state
        .terminals
        .get(&term_key(state, id))
        .is_some_and(|term| term.is_alive())
}

fn session_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "terminal provider session is unavailable",
    )
}

fn time_ms(time: OffsetDateTime) -> u64 {
    u64::try_from(time.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[cfg(all(test, unix))]
mod tests {
    use axum::{Router, body::Body, http::Request, response::Response};
    use hotsheet_aitools::claude_status_line::parse_status_line;
    use hotsheet_ticketing::{FsStore, StoreMetadata};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;

    async fn request(
        router: &Router,
        method: &str,
        uri: &str,
        body: Value,
        secret: bool,
    ) -> Response {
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
        use hotsheet_aitools::codex_rollout_watch::ContextReading;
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
        use hotsheet_aitools::codex_rollout_watch::ContextReading;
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
        use hotsheet_aitools::codex_rollout_watch::ContextReading;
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
}
