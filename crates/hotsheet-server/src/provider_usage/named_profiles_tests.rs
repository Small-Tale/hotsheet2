use super::*;
use crate::provider_usage::{snapshot, unavailable_codex};
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, StatusCode};
use hotsheet_aitools::account_readings::AllowanceReading;
use hotsheet_ticketing::provider_usage::{AllowanceBucket, AllowanceWindow, ProviderUsageSnapshot};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn fixture() -> (tempfile::TempDir, AppState) {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init(directory.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(directory.path().join("machine"));
    (directory, state)
}

fn profile(directory: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    let path = directory.path().join(name);
    std::fs::create_dir(&path).unwrap();
    hotsheet_sync::paths::canonicalize(path).unwrap()
}

fn reading(left: f64) -> AccountReadings {
    AccountReadings {
        subscription: AllowanceReading {
            availability: UsageAvailability::Available,
            allowance: SubscriptionAllowance {
                buckets: [(
                    "codex".into(),
                    AllowanceBucket {
                        windows: [(
                            "primary".into(),
                            AllowanceWindow {
                                availability: UsageAvailability::Available,
                                percent_remaining: Some(left),
                                duration_minutes: Some(300),
                                resets_at_ms: None,
                                observed_at_ms: super::super::now_ms(),
                            },
                        )]
                        .into(),
                        credits: None,
                    },
                )]
                .into(),
                reset_credits: None,
            },
            subscription_authenticated: true,
            sequence: 1,
        },
        activity: AccountTokenActivity::empty(UsageAvailability::Unavailable),
    }
}

fn allowance(account: &ProviderAccountUsage) -> Option<f64> {
    account
        .subscription
        .buckets
        .get("codex")?
        .windows
        .get("primary")?
        .percent_remaining
}

#[tokio::test]
async fn hs2_62m866_registry_generation_and_observer_epoch_fence_late_results() {
    let (directory, state) = fixture();
    let first = profile(&directory, "first");
    let second = profile(&directory, "second");
    let registry = state.native_auth_profile_registry();
    let named = &state.provider_usage.named_profiles;
    let mut events = state.events.subscribe();
    registry
        .register(NativeAuthProvider::Codex, "work", &first)
        .unwrap();
    registry
        .register(NativeAuthProvider::Claude, "work", &second)
        .unwrap();
    let [old] = named.reconcile(&state, true).try_into().ok().unwrap();
    assert!(named.reconcile(&state, true).is_empty());
    assert_eq!(events.try_recv().unwrap().id, "codex");
    assert_eq!(events.try_recv().unwrap().id, "claude");
    named.publish_codex(&state, &old, &reading(80.0));
    assert_eq!(events.try_recv().unwrap().id, "codex");
    let before = named.snapshot(&state, &BTreeMap::new());
    assert_eq!(allowance(&before[0]), Some(80.0));
    assert_eq!(before[1].provider, "claude");
    assert_eq!(before[1].availability, UsageAvailability::Unavailable);

    // A rebind is visible to a snapshot immediately, before the monitor sees it.
    registry
        .register(NativeAuthProvider::Codex, "work", &second)
        .unwrap();
    named.publish_codex(&state, &old, &reading(10.0));
    let rebound = named.snapshot(&state, &BTreeMap::new());
    assert_eq!(rebound[0].availability, UsageAvailability::Unavailable);
    assert!(rebound[0].subscription.is_empty());
    let [new] = named.reconcile(&state, true).try_into().ok().unwrap();
    assert_ne!(old.profile.generation, new.profile.generation);
    named.publish_codex(&state, &new, &reading(60.0));
    named.finished(&state, &old);
    named.publish_codex(&state, &old, &reading(1.0));
    assert_eq!(
        allowance(&named.snapshot(&state, &BTreeMap::new())[0]),
        Some(60.0)
    );

    // Same-generation replacement of an observer also fences a late result.
    named.finished(&state, &new);
    let [restarted] = named.reconcile(&state, true).try_into().ok().unwrap();
    assert_eq!(restarted.profile.generation, new.profile.generation);
    assert_ne!(restarted.epoch, new.epoch);
    named.publish_codex(&state, &restarted, &reading(40.0));
    named.publish_codex(&state, &new, &reading(2.0));
    assert_eq!(
        allowance(&named.snapshot(&state, &BTreeMap::new())[0]),
        Some(40.0)
    );

    // A physical replacement at the same path is unavailable until explicitly rebound.
    std::fs::rename(&second, directory.path().join("old-second")).unwrap();
    std::fs::create_dir(&second).unwrap();
    assert!(
        named
            .snapshot(&state, &BTreeMap::new())
            .iter()
            .all(|account| account.availability == UsageAvailability::Unavailable)
    );
    assert!(named.reconcile(&state, true).is_empty());
    registry
        .register(NativeAuthProvider::Codex, "work", &second)
        .unwrap();
    let [replacement] = named.reconcile(&state, true).try_into().ok().unwrap();
    named.publish_codex(&state, &replacement, &reading(25.0));
    let axum::Json(host) = snapshot(State(state.clone())).await;
    assert_eq!(
        host.accounts
            .iter()
            .find(|account| account.provider == "codex")
            .and_then(allowance),
        Some(25.0)
    );
    assert!(registry.unbind(NativeAuthProvider::Codex, "work").unwrap());
    named.publish_codex(&state, &replacement, &reading(3.0));
    assert_eq!(named.snapshot(&state, &BTreeMap::new()).len(), 1);
    assert_eq!(
        named.snapshot(&state, &BTreeMap::new())[0].provider,
        "claude"
    );
}

async fn read_host(state: &AppState) -> ProviderUsageSnapshot {
    let response = crate::app(state.clone())
        .oneshot(
            Request::builder()
                .uri("/host-health/provider-usage")
                .header("x-hotsheet-secret", "synthetic-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("synthetic@example.invalid"));
    assert!(!text.contains("native-profile-private"));
    serde_json::from_slice(&bytes).unwrap()
}

#[cfg(unix)]
mod daemon {
    use super::*;
    use hotsheet_ai_drive::codex::{CodexAppServer, UdsWsTransport};
    use serde_json::{Value, json};
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::thread::JoinHandle;
    use tokio_tungstenite::tungstenite::{Message, accept};

    enum Command {
        Switch,
        Disconnect,
    }

    struct Daemon {
        control: mpsc::Sender<Command>,
        requests: JoinHandle<Vec<String>>,
    }

    fn start_daemon(socket: &Path, home: PathBuf, used: u64) -> Daemon {
        let listener = UnixListener::bind(socket).unwrap();
        let (control, commands) = mpsc::channel();
        let requests = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut ws = accept(stream).unwrap();
            let mut seen = Vec::new();
            let mut used = used;
            while let Ok(Message::Text(text)) = ws.read() {
                let request: Value = serde_json::from_str(&text).unwrap();
                let method = request["method"].as_str().unwrap();
                seen.push(method.to_owned());
                let result = match method {
                    "initialize" => json!({"codexHome": home, "userAgent":"synthetic"}),
                    "initialized" => continue,
                    "account/read" => {
                        assert_eq!(request["params"]["refreshToken"], false);
                        json!({"account":{"type":"chatgpt","email":"synthetic@example.invalid"}})
                    }
                    "account/rateLimits/read" => {
                        json!({"rateLimits":{"limitId":"codex","primary":{"usedPercent":used}}})
                    }
                    "account/usage/read" => json!({"summary":{"lifetimeTokens":used * 100}}),
                    _ => panic!("unexpected provider method {method}"),
                };
                let reply = json!({"jsonrpc":"2.0","id":request["id"],"result":result});
                ws.send(Message::Text(reply.to_string().into())).unwrap();
                if method == "account/usage/read" {
                    match commands.recv_timeout(Duration::from_secs(10)).unwrap() {
                        Command::Switch => {
                            used += 15;
                            let changed = json!({"jsonrpc":"2.0","method":"account/updated","params":{"authMode":"chatgpt"}});
                            ws.send(Message::Text(changed.to_string().into())).unwrap();
                        }
                        Command::Disconnect => break,
                    }
                }
            }
            seen
        });
        Daemon { control, requests }
    }

    async fn wait_for_host(
        state: &AppState,
        events: &mut tokio::sync::broadcast::Receiver<crate::ChangeEvent>,
        predicate: impl Fn(&ProviderUsageSnapshot) -> bool,
    ) -> ProviderUsageSnapshot {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let host = read_host(state).await;
                if predicate(&host) {
                    return host;
                }
                events.recv().await.unwrap();
            }
        })
        .await
        .unwrap()
    }

    fn account<'a>(
        snapshot: &'a ProviderUsageSnapshot,
        alias: &str,
    ) -> Option<&'a ProviderAccountUsage> {
        snapshot
            .accounts
            .iter()
            .find(|account| account.provider == "codex" && account.account == alias)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hs2_62m866_two_real_transports_keep_named_allowances_separate_and_follow_account_change()
     {
        let (directory, state) = fixture();
        let first = profile(&directory, "native-profile-private-first");
        let second = profile(&directory, "native-profile-private-second");
        let registry = state.native_auth_profile_registry();
        registry
            .register(NativeAuthProvider::Codex, "alpha", &first)
            .unwrap();
        registry
            .register(NativeAuthProvider::Codex, "beta", &second)
            .unwrap();
        let named = &state.provider_usage.named_profiles;
        let contexts = named.reconcile(&state, true);
        let mut events = state.events.subscribe();
        let mut daemons = Vec::new();
        let mut watchers = Vec::new();
        for (index, context) in contexts.into_iter().enumerate() {
            let socket = directory.path().join(format!("{index}.sock"));
            let daemon = start_daemon(
                &socket,
                context.profile.directory.clone(),
                20 + index as u64 * 30,
            );
            let state = state.clone();
            watchers.push(tokio::task::spawn_blocking(move || {
                observe_codex_profile_with(
                    &state,
                    &context,
                    || {
                        UdsWsTransport::connect(&socket).ok().and_then(|transport| {
                            CodexAppServer::connect_verified_profile(
                                transport,
                                &context.profile.directory,
                            )
                            .ok()
                            .map(|app| Box::new(app) as Box<dyn AccountConnection>)
                        })
                    },
                    || None,
                );
            }));
            daemons.push(daemon);
        }
        let initial = wait_for_host(&state, &mut events, |snapshot| {
            account(snapshot, "alpha").and_then(allowance) == Some(80.0)
                && account(snapshot, "beta").and_then(allowance) == Some(50.0)
        })
        .await;
        assert_eq!(
            account(&initial, "alpha")
                .unwrap()
                .token_activity
                .as_ref()
                .unwrap()
                .summary
                .lifetime_tokens,
            Some(2000)
        );
        assert_eq!(
            account(&initial, "beta")
                .unwrap()
                .token_activity
                .as_ref()
                .unwrap()
                .summary
                .lifetime_tokens,
            Some(5000)
        );
        daemons[0].control.send(Command::Switch).unwrap();
        let changed = wait_for_host(&state, &mut events, |snapshot| {
            account(snapshot, "alpha").and_then(allowance) == Some(65.0)
        })
        .await;
        assert_eq!(account(&changed, "beta").and_then(allowance), Some(50.0));
        assert_eq!(
            account(&changed, "alpha")
                .unwrap()
                .token_activity
                .as_ref()
                .unwrap()
                .summary
                .lifetime_tokens,
            Some(3500)
        );
        daemons[0].control.send(Command::Disconnect).unwrap();
        let stale = wait_for_host(&state, &mut events, |snapshot| {
            account(snapshot, "alpha")
                .is_some_and(|account| account.availability == UsageAvailability::Stale)
        })
        .await;
        assert_eq!(
            account(&stale, "beta").unwrap().availability,
            UsageAvailability::Available
        );

        let previous = daemons.remove(0);
        let requests = previous.requests.join().unwrap();
        assert!(
            requests
                .iter()
                .all(|method| !method.starts_with("turn/") && !method.starts_with("thread/"))
        );
        let socket = directory.path().join("0.sock");
        std::fs::remove_file(&socket).unwrap();
        let replacement = start_daemon(&socket, first, 10);
        let reconnected = wait_for_host(&state, &mut events, |snapshot| {
            account(snapshot, "alpha").and_then(allowance) == Some(90.0)
        })
        .await;
        assert_eq!(
            account(&reconnected, "alpha").unwrap().availability,
            UsageAvailability::Available
        );
        assert_eq!(
            account(&reconnected, "beta").and_then(allowance),
            Some(50.0)
        );
        daemons.insert(0, replacement);

        registry.unbind(NativeAuthProvider::Codex, "beta").unwrap();
        assert!(account(&read_host(&state).await, "beta").is_none());
        daemons[1].control.send(Command::Disconnect).unwrap();
        daemons[0].control.send(Command::Disconnect).unwrap();
        state.begin_stopping();
        for watcher in watchers {
            tokio::time::timeout(Duration::from_secs(10), watcher)
                .await
                .unwrap()
                .unwrap();
        }
        for daemon in daemons {
            let requests = daemon.requests.join().unwrap();
            assert!(
                requests
                    .iter()
                    .all(|method| !method.starts_with("turn/") && !method.starts_with("thread/"))
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_62m866_registry_changes_invalidate_the_host_snapshot_even_without_probes() {
    let (directory, state) = fixture();
    let path = profile(&directory, "named");
    let registry = state.native_auth_profile_registry();
    let mut events = state.events.subscribe();
    let monitor_state = state.clone();
    let monitor = tokio::task::spawn_blocking(move || super::monitor(&monitor_state, None));
    registry
        .register(NativeAuthProvider::Codex, "work", &path)
        .unwrap();
    let event = tokio::time::timeout(Duration::from_secs(15), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (event.kind.as_str(), event.id.as_str()),
        ("provider_usage", "codex")
    );
    let host = read_host(&state).await;
    assert_eq!(host.accounts.len(), 1);
    assert_eq!(
        host.accounts[0].availability,
        unavailable_codex(0).subscription.availability
    );
    registry.unbind(NativeAuthProvider::Codex, "work").unwrap();
    let event = tokio::time::timeout(Duration::from_secs(15), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (event.kind.as_str(), event.id.as_str()),
        ("provider_usage", "codex")
    );
    assert!(read_host(&state).await.accounts.is_empty());
    state.begin_stopping();
    tokio::time::timeout(Duration::from_secs(3), monitor)
        .await
        .unwrap()
        .unwrap();
}
