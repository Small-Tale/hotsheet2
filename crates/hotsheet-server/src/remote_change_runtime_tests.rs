use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND;
use hotsheet_notify::remote_change::{
    AdapterDescriptor, AdapterError, Binding, CONTRACT_VERSION, Connection, ConnectionContext,
    Event, RepoIdentity,
};
use hotsheet_ticketing::secrets::SecretError;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::realtime::Topics;

const CREDENTIAL: &str = "synthetic-remote-change-fixture-value";
const CONNECTION: &str = "fixture";
const SOURCE: &str = "checkout:synthetic-0123456789ab";

#[derive(Default)]
struct Adapter {
    starts: AtomicUsize,
    running: AtomicUsize,
}

impl ChangeAdapter for Adapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            id: "scripted",
            display_name: "Scripted",
            contract: CONTRACT_VERSION,
            settings: Vec::new(),
            credential: true,
            credential_help: "Synthetic test credential",
        }
    }

    fn run(
        &self,
        context: &ConnectionContext,
        channels: &[String],
        emit: &mut dyn FnMut(Event),
        stop: &AtomicBool,
    ) -> Result<(), AdapterError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        assert!(context.credential.is_some());
        if channels == ["refused"] {
            return Err(AdapterError::Auth(CREDENTIAL.to_owned()));
        }
        self.running.fetch_add(1, Ordering::SeqCst);
        emit(Event::Connected { resumed: false });
        while !stop.load(Ordering::Acquire) {
            std::thread::park_timeout(Duration::from_millis(5));
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }

    fn test(&self, _context: &ConnectionContext) -> Result<(), AdapterError> {
        Ok(())
    }
}

struct Secrets;

impl SecretStore for Secrets {
    fn get(&self, _account: &str) -> Result<Option<String>, SecretError> {
        Ok(Some(CREDENTIAL.to_owned()))
    }

    fn set(&self, _account: &str, _secret: &str) -> Result<(), SecretError> {
        panic!("the host must only read its credential");
    }

    fn delete(&self, _account: &str) -> Result<bool, SecretError> {
        panic!("the host must only read its credential");
    }
}

fn bind(registry: &mut Registry, channel: &str) -> Result<(), registry::RegistryError> {
    registry.bind(Binding {
        source: SOURCE.to_owned(),
        connection: CONNECTION.to_owned(),
        channel: channel.to_owned(),
        repository: RepoIdentity {
            id: Some(123),
            full_name: None,
        },
        refs: vec!["refs/heads/*".into()],
    })?;
    Ok(())
}

async fn latest_snapshot(
    state: &AppState,
    expected: &str,
    matches: impl Fn(&Value) -> bool,
) -> Value {
    let host = state.realtime().hub(ChannelName::Host);
    let mut changes = host.subscribe_wake();
    let topics = Topics::new([HEALTH_TOPIC.to_owned()]).unwrap();
    tokio::time::timeout(REAL_STREAM_TEST_BOUND, async {
        loop {
            let delta = host.delta(None, &topics, &HashMap::new());
            if let Some(event) = delta.latest.into_iter().next()
                && matches(&event.data)
            {
                return event.data;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the host stream did not publish {expected}"))
}

async fn latest_health(state: &AppState, expected: &str) -> Value {
    latest_snapshot(state, expected, |snapshot| {
        snapshot["connections"][CONNECTION]["state"] == expected
    })
    .await
}

async fn read_health(state: &AppState, authorized: bool) -> (StatusCode, Value) {
    let mut request = Request::builder().uri("/remote-change/health");
    if authorized {
        request = request.header("x-hotsheet-secret", "synthetic-server-secret");
    }
    let response = crate::app(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let code = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (code, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_6269xg_host_watches_registry_and_publishes_safe_health_until_shutdown() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    Registry::update(&home, |registry| {
        let mut connection = Connection::new(CONNECTION, "scripted")?;
        connection.credential = Some(Connection::default_credential(CONNECTION));
        registry.upsert_connection(connection)
    })
    .unwrap();
    let store = FsStore::init(directory.path().join("store"), &StoreMetadata::new("TEST")).unwrap();
    let state = AppState::new(store, "synthetic-server-secret".to_owned())
        .unwrap()
        .with_machine_home(&home);
    let adapter = Arc::new(Adapter::default());
    let listener = Arc::new(Listener::default());
    state.start_job_watcher().unwrap();
    let task = state.remote_changes.start_with(
        state.clone(),
        home.clone(),
        vec![adapter.clone()],
        Arc::new(Secrets),
        listener.clone(),
    );
    let idle = latest_health(&state, "idle").await;
    assert_eq!(
        read_health(&state, true).await,
        (StatusCode::OK, idle.clone())
    );
    assert_eq!(read_health(&state, false).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 0);

    Registry::update(&home, |registry| bind(registry, "ready")).unwrap();
    let connected = latest_health(&state, "connected").await;
    assert!(
        connected["connections"][CONNECTION]["since_ms"]
            .as_u64()
            .is_some()
    );
    tokio::time::timeout(REAL_STREAM_TEST_BOUND, listener.recheck_observed.notified())
        .await
        .unwrap();
    assert_eq!(*listener.rechecks.lock_or_recover(), [SOURCE]);
    assert_eq!(adapter.running.load(Ordering::SeqCst), 1);

    Registry::update(&home, |registry| {
        registry.upsert_connection(Connection::new("unbound", "scripted")?)
    })
    .unwrap();
    let with_unbound = latest_snapshot(&state, "the added idle connection", |snapshot| {
        snapshot["connections"]["unbound"]["state"] == "idle"
    })
    .await;
    assert_eq!(
        with_unbound["connections"][CONNECTION],
        connected["connections"][CONNECTION]
    );
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 1);

    let path = registry::registry_path(&home);
    let valid = std::fs::read(&path).unwrap();
    let replacement = path.with_extension("fixture");
    std::fs::write(&replacement, b"{").unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    tokio::time::timeout(
        REAL_STREAM_TEST_BOUND,
        state.remote_changes.invalid_registry.notified(),
    )
    .await
    .unwrap();
    assert_eq!(
        read_health(&state, true).await,
        (StatusCode::OK, with_unbound)
    );
    assert_eq!(adapter.running.load(Ordering::SeqCst), 1);
    std::fs::write(&replacement, valid).unwrap();
    std::fs::rename(&replacement, &path).unwrap();

    Registry::update(&home, |registry| {
        registry.unbind(SOURCE, CONNECTION, "ready");
        bind(registry, "refused")
    })
    .unwrap();
    let refused = latest_health(&state, "auth_failed").await;
    assert_eq!(
        refused["connections"][CONNECTION],
        json!({"state": "auth_failed"})
    );
    assert_eq!(read_health(&state, true).await, (StatusCode::OK, refused));
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);

    Registry::update(&home, |registry| {
        Ok(registry.unbind(SOURCE, CONNECTION, "refused"))
    })
    .unwrap();
    assert_eq!(
        latest_health(&state, "idle").await["connections"][CONNECTION],
        idle["connections"][CONNECTION]
    );

    Registry::update(&home, |registry| bind(registry, "ready")).unwrap();
    latest_health(&state, "connected").await;
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 3);
    std::fs::remove_file(path).unwrap();
    let empty = latest_snapshot(&state, "the removed registry", |snapshot| {
        snapshot["connections"] == json!({})
    })
    .await;
    assert_eq!(read_health(&state, true).await, (StatusCode::OK, empty));
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);
    Registry::update(&home, |registry| {
        let mut connection = Connection::new(CONNECTION, "scripted")?;
        connection.credential = Some(Connection::default_credential(CONNECTION));
        registry.upsert_connection(connection)?;
        bind(registry, "ready")
    })
    .unwrap();
    latest_health(&state, "connected").await;
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 4);
    state.begin_stopping();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);
}

#[test]
fn hs2_6269xg_health_conversion_omits_every_adapter_error_message() {
    for (health, expected) in [
        (
            Health::AuthFailed {
                error: CREDENTIAL.into(),
            },
            json!({"state": "auth_failed"}),
        ),
        (
            Health::Misconfigured {
                error: CREDENTIAL.into(),
            },
            json!({"state": "misconfigured"}),
        ),
        (
            Health::Reconnecting {
                error: CREDENTIAL.into(),
                retry_in_ms: 500,
            },
            json!({"state": "reconnecting", "retry_in_ms": 500}),
        ),
    ] {
        assert_eq!(json!(ConnectionHealth::from(health)), expected);
    }
}
