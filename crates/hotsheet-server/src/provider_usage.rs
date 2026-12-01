//! Host-local provider allowances (HS2-81BSTR). Observation events invalidate the
//! authorized snapshot read; the event carries only the configured provider id.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use axum::{Json, extract::State};
use hotsheet_aitools::codex::{CodexAccountReadings, CodexAllowanceEventKind, CodexAppServer};
use hotsheet_aitools::provider_usage::{antigravity_allowance, merge_codex_allowance_update};
use hotsheet_plugins::{Plugin, SubscriptionAllowanceSource};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_usage::account_activity::AccountTokenActivity;
use hotsheet_ticketing::provider_usage::{
    ProviderAccountUsage, ProviderUsageSnapshot, SubscriptionAllowance, UsageAvailability,
};

use crate::{AppState, ChangeEvent};

// This process only opens the established default provider credential context. An
// orchestration account label alone does not select a separate native auth profile.
const DEFAULT_ACCOUNT: &str = "default";
// A native allowance event can refresh account totals, at most once in this window.
// An idle daemon sends no event and triggers no activity request.
const ACTIVITY_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(crate) struct ProviderUsage {
    accounts: Mutex<BTreeMap<String, ProviderAccountUsage>>,
}

pub(crate) async fn snapshot(State(state): State<AppState>) -> Json<ProviderUsageSnapshot> {
    let now = now_ms();
    let accounts = state
        .provider_usage
        .accounts
        .lock_or_recover()
        .values()
        .cloned()
        .map(|mut reading| {
            reading.refresh_availability(now);
            reading
        })
        .collect();
    Json(ProviderUsageSnapshot {
        host_id: state
            .remote_auth
            .as_ref()
            .map(crate::remote_auth::RemoteAuth::server_id),
        as_of_ms: now,
        accounts,
    })
}

impl AppState {
    /// Discover the configured local tools and read the supported ones once. An existing
    /// Codex daemon can send further changes. Merely reading the HTTP snapshot never starts
    /// a probe or makes a provider request.
    pub fn spawn_provider_usage(&self) {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            for plugin in hotsheet_plugins::detected_drivable_plugins(&state.plugin_dirs) {
                if state.is_stopping() {
                    return;
                }
                let Some(source) = plugin
                    .manifest
                    .provider_usage
                    .map(|usage| usage.subscription)
                else {
                    record(
                        &state,
                        plugin.id(),
                        UsageAvailability::Unsupported,
                        SubscriptionAllowance::default(),
                    );
                    continue;
                };
                record_with_activity(
                    &state,
                    plugin.id(),
                    UsageAvailability::Unavailable,
                    SubscriptionAllowance::default(),
                    matches!(source, SubscriptionAllowanceSource::CodexAppServer)
                        .then(|| AccountTokenActivity::empty(UsageAvailability::Unavailable)),
                );
                if hotsheet_aitools::ai_tool_probes_enabled() {
                    observe(&state, &plugin, source);
                }
            }
        });
    }
}

fn observe(state: &AppState, plugin: &Plugin, source: SubscriptionAllowanceSource) {
    let Some(drive) = plugin.manifest.drive.as_ref() else {
        return;
    };
    match source {
        SubscriptionAllowanceSource::CodexAppServer => {
            let profile = hotsheet_aitools::launch_safety::default_codex_home();
            drop(observe_codex(
                state,
                plugin.id(),
                move || CodexAppServer::connect_existing_allowance(&profile),
                || {
                    CodexAppServer::probe_account_readings(
                        &drive.program,
                        drive.model_catalog_identity.as_deref(),
                    )
                },
                watch_codex,
            ));
        }
        SubscriptionAllowanceSource::AntigravityUsage => {
            if let Ok(workspace) = hotsheet_aitools::probe::probe_workspace()
                && let Some(buckets) = hotsheet_aitools::usage_resets::query_buckets(
                    &drive.program,
                    &drive.usage_query_args,
                    drive.model_catalog_identity.as_deref(),
                    workspace.path(),
                )
            {
                let observed = now_ms();
                let allowance = antigravity_allowance(&buckets, observed);
                record(
                    state,
                    plugin.id(),
                    allowance.availability_at(observed),
                    allowance,
                );
            }
        }
    }
}

fn observe_codex<C: Send + 'static>(
    state: &AppState,
    provider: &str,
    connect: impl Fn() -> Option<C> + Send + 'static,
    initial_probe: impl FnOnce() -> Option<CodexAccountReadings>,
    watch: impl Fn(&AppState, &str, C) + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let mut next = connect();
    if next.is_none()
        && let Some(reading) = initial_probe()
    {
        record_codex(state, provider, &reading);
    }
    let state = state.clone();
    let provider = provider.to_owned();
    tokio::task::spawn_blocking(move || {
        while !state.is_stopping() {
            let Some(app) = next.take().or_else(|| reconnect_codex(&state, &connect)) else {
                return;
            };
            watch(&state, &provider, app);
        }
    })
}

fn reconnect_codex<C>(state: &AppState, connect: &impl Fn() -> Option<C>) -> Option<C> {
    let mut delay = Duration::from_millis(500);
    while !state.is_stopping() {
        let continuing = tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                _ = state.stopping() => false,
                _ = tokio::time::sleep(delay) => true,
            }
        });
        if !continuing {
            break;
        }
        if let Some(app) = connect() {
            return Some(app);
        }
        delay = (delay * 2).min(Duration::from_secs(30));
    }
    None
}

fn watch_codex(state: &AppState, provider: &str, app: CodexAppServer) {
    let updates = app.subscribe_allowance_updates();
    let mut snapshot = app.read_account_readings();
    let mut last_read = Instant::now();
    record_codex(state, provider, &snapshot);
    while !state.is_stopping() {
        let event = match updates.events.recv_timeout(Duration::from_secs(1)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if updates.take_loss()
            || (event.sequence > snapshot.subscription.sequence
                && event.kind == CodexAllowanceEventKind::AccountChanged)
        {
            record_with_activity(
                state,
                provider,
                UsageAvailability::Unavailable,
                SubscriptionAllowance::default(),
                Some(AccountTokenActivity::empty(UsageAvailability::Unavailable)),
            );
            snapshot = app.read_account_readings();
            last_read = Instant::now();
            record_codex(state, provider, &snapshot);
            continue;
        }
        if event.sequence <= snapshot.subscription.sequence
            || !snapshot.subscription.chatgpt_authenticated
        {
            continue;
        }
        let CodexAllowanceEventKind::Updated(update) = event.kind else {
            continue;
        };
        let allowance_changed =
            merge_codex_allowance_update(&mut snapshot.subscription.allowance, update);
        snapshot.subscription.sequence = event.sequence;
        snapshot.subscription.availability =
            snapshot.subscription.allowance.availability_at(now_ms());
        if allowance_changed {
            record_codex(state, provider, &snapshot);
        }
        if snapshot.activity.availability != UsageAvailability::Unsupported
            && last_read.elapsed() >= ACTIVITY_REFRESH_INTERVAL
        {
            if let Some(activity) = app.refresh_account_token_activity(event.sequence) {
                snapshot.activity = activity;
                record_codex(state, provider, &snapshot);
            }
            last_read = Instant::now();
        }
    }
    if !snapshot.subscription.allowance.is_empty() {
        snapshot.subscription.availability = UsageAvailability::Stale;
    }
    if snapshot.activity.availability == UsageAvailability::Available {
        snapshot.activity.availability = UsageAvailability::Stale;
    }
    record_codex(state, provider, &snapshot);
}

fn record_codex(state: &AppState, provider: &str, snapshot: &CodexAccountReadings) {
    record_with_activity(
        state,
        provider,
        snapshot.subscription.availability,
        snapshot.subscription.allowance.clone(),
        Some(snapshot.activity.clone()),
    );
}

fn record(
    state: &AppState,
    provider: &str,
    availability: UsageAvailability,
    subscription: SubscriptionAllowance,
) {
    record_with_activity(state, provider, availability, subscription, None);
}

fn record_with_activity(
    state: &AppState,
    provider: &str,
    availability: UsageAvailability,
    subscription: SubscriptionAllowance,
    token_activity: Option<AccountTokenActivity>,
) {
    let reading = ProviderAccountUsage {
        provider: provider.to_owned(),
        account: DEFAULT_ACCOUNT.into(),
        availability,
        subscription,
        token_activity,
    };
    {
        let mut accounts = state.provider_usage.accounts.lock_or_recover();
        if accounts.get(provider) == Some(&reading) {
            return;
        }
        accounts.insert(provider.to_owned(), reading);
    }
    state.emit(ChangeEvent {
        cursor: None,
        store: String::new(),
        kind: "provider_usage".into(),
        id: provider.to_owned(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    });
}

fn now_ms() -> u64 {
    u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use hotsheet_ticketing::provider_usage::account_activity::AccountTokenSummary;
    use hotsheet_ticketing::provider_usage::{AllowanceBucket, AllowanceWindow};
    use hotsheet_ticketing::{FsStore, StoreMetadata};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;
    use hotsheet_aitools::codex::CodexAllowanceReading;

    fn fixture() -> (tempfile::TempDir, AppState) {
        let directory = tempfile::tempdir().unwrap();
        let store =
            FsStore::init(directory.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
        let state = AppState::new(store, "synthetic-secret".into())
            .unwrap()
            .with_machine_home(directory.path().join("machine"))
            .with_machine_remote_auth()
            .unwrap();
        (directory, state)
    }

    fn allowance(at: u64, left: f64) -> SubscriptionAllowance {
        SubscriptionAllowance {
            buckets: [(
                "synthetic".into(),
                AllowanceBucket {
                    windows: [(
                        "primary".into(),
                        AllowanceWindow {
                            availability: UsageAvailability::Available,
                            percent_remaining: Some(left),
                            duration_minutes: Some(300),
                            resets_at_ms: None,
                            observed_at_ms: at,
                        },
                    )]
                    .into(),
                    credits: None,
                },
            )]
            .into(),
            reset_credits: None,
        }
    }

    #[tokio::test]
    async fn hs2_81bstr_codex_observes_a_daemon_that_starts_after_the_host() {
        let (_directory, state) = fixture();
        let attempts = Arc::new(AtomicUsize::new(0));
        let daemon_ready = Arc::new(AtomicBool::new(false));
        let first_probe_at = now_ms();
        let connect = {
            let attempts = attempts.clone();
            let daemon_ready = daemon_ready.clone();
            move || {
                attempts.fetch_add(1, Ordering::AcqRel);
                daemon_ready.load(Ordering::Acquire).then_some(())
            }
        };
        let watcher = observe_codex(
            &state,
            "codex",
            connect,
            || {
                Some(CodexAccountReadings {
                    subscription: CodexAllowanceReading {
                        availability: UsageAvailability::Available,
                        allowance: allowance(first_probe_at, 90.0),
                        chatgpt_authenticated: true,
                        sequence: 1,
                    },
                    activity: activity(first_probe_at, 100),
                })
            },
            |state, provider, ()| {
                record_with_activity(
                    state,
                    provider,
                    UsageAvailability::Available,
                    allowance(now_ms(), 40.0),
                    Some(activity(now_ms(), 101)),
                );
                state.begin_stopping();
            },
        );
        let read = || {
            let accounts = state.provider_usage.accounts.lock_or_recover();
            let current = &accounts["codex"];
            (
                current.subscription.buckets["synthetic"].windows["primary"].percent_remaining,
                current
                    .token_activity
                    .as_ref()
                    .unwrap()
                    .summary
                    .lifetime_tokens,
            )
        };
        assert_eq!(read(), (Some(90.0), Some(100)));
        daemon_ready.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(3), watcher)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read(), (Some(40.0), Some(101)));
        assert!(attempts.load(Ordering::Acquire) >= 2);
    }

    fn activity(observed_at_ms: u64, lifetime_tokens: u64) -> AccountTokenActivity {
        AccountTokenActivity {
            availability: UsageAvailability::Available,
            observed_at_ms: Some(observed_at_ms),
            summary: AccountTokenSummary {
                lifetime_tokens: Some(lifetime_tokens),
                ..AccountTokenSummary::default()
            },
            daily_usage_buckets: None,
        }
    }

    #[tokio::test]
    async fn hs2_81bstr_provider_usage_is_an_authenticated_host_snapshot_with_live_invalidation() {
        let (_directory, state) = fixture();
        let mut events = state.events.subscribe();
        let at = now_ms();
        for _ in 0..2 {
            record_with_activity(
                &state,
                "codex",
                UsageAvailability::Available,
                allowance(at, 0.0),
                Some(activity(1, 1_000)),
            );
        }
        let event = events.try_recv().unwrap();
        assert_eq!(
            (event.kind.as_str(), event.id.as_str()),
            ("provider_usage", "codex")
        );
        assert!(event.message.is_none());
        assert!(events.try_recv().is_err(), "identical snapshot is quiet");
        record(
            &state,
            "antigravity",
            UsageAvailability::Available,
            allowance(1, 100.0),
        );
        record(
            &state,
            "claude",
            UsageAvailability::Unsupported,
            SubscriptionAllowance::default(),
        );

        let router = crate::app(state);
        let url = "/host-health/provider-usage";
        let unauthorized = router
            .clone()
            .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        let response = router
            .oneshot(
                Request::builder()
                    .uri(url)
                    .header("x-hotsheet-secret", "synthetic-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let snapshot: ProviderUsageSnapshot = serde_json::from_slice(&bytes).unwrap();
        assert!(snapshot.host_id.is_some());
        assert_eq!(snapshot.accounts.len(), 3);
        assert_eq!(snapshot.accounts[0].availability, UsageAvailability::Stale);
        assert_eq!(
            snapshot.accounts[1].availability,
            UsageAvailability::Unsupported
        );
        let codex = &snapshot.accounts[2];
        assert_eq!(codex.account, DEFAULT_ACCOUNT);
        let activity = codex.token_activity.as_ref().unwrap();
        assert_eq!(activity.availability, UsageAvailability::Stale);
        assert_eq!(activity.summary.lifetime_tokens, Some(1_000));
        assert_eq!(codex.availability, UsageAvailability::Available);
        assert_eq!(
            codex.subscription.buckets["synthetic"].windows["primary"].percent_remaining,
            Some(0.0)
        );
    }
}
