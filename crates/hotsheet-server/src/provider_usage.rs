//! Host-local provider allowances (HS2-81BSTR). Observation events invalidate the
//! authorized snapshot read; the event carries only the configured provider id.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use axum::{Extension, Json, extract::State, http::StatusCode};
use hotsheet_aitools::api_throughput::{self, ApiProvider};
use hotsheet_aitools::codex::{
    CodexAccountReadings, CodexAllowanceEventKind, CodexAllowanceReading, CodexAppServer,
};
use hotsheet_aitools::provider_usage::{antigravity_allowance, merge_codex_allowance_update};
use hotsheet_plugins::{Plugin, SubscriptionAllowanceSource};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_usage::account_activity::AccountTokenActivity;
use hotsheet_ticketing::provider_usage::api::{
    ApiAccountUsage, ApiThroughput, ApiThroughputReport, valid_api_binding,
};
use hotsheet_ticketing::provider_usage::session::SessionUsageObservation;
use hotsheet_ticketing::provider_usage::{
    ProviderAccountUsage, ProviderUsageSnapshot, SESSION_ACCOUNT, SubscriptionAllowance,
    UsageAvailability, UsageScope,
};

use crate::{AppState, ChangeEvent, api_error::ApiError, routes::auth::Caller};

// Ambient observations use the default account. Named profiles come from the separate
// machine registry, never from orchestration's scheduler account labels.
const DEFAULT_ACCOUNT: &str = "default";

mod named_profiles;
const MAX_API_ACCOUNTS: usize = 64;
// A native allowance event can refresh account totals, at most once in this window.
// An idle daemon sends no event and triggers no activity request.
const ACTIVITY_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(crate) struct ProviderUsage {
    accounts: Mutex<BTreeMap<String, ProviderAccountUsage>>,
    named_profiles: named_profiles::NamedProfiles,
    api_accounts: Mutex<BTreeMap<(ApiProvider, String), ApiThroughput>>,
    /// HS2-CAJY7Q: billing for configured shares, refreshed only at startup or on request.
    pub(crate) billing: crate::provider_billing::ProviderBilling,
}

pub(crate) async fn snapshot(State(state): State<AppState>) -> Json<ProviderUsageSnapshot> {
    let now = now_ms();
    let mut accounts = state.provider_usage.accounts.lock_or_recover().clone();
    let session_allowances = state.terminal_provider_usage.host_allowances();
    fold_session_allowances(&mut accounts, session_allowances.session);
    let named_state = state.clone();
    let named = tokio::task::spawn_blocking(move || {
        named_state
            .provider_usage
            .named_profiles
            .snapshot(&named_state, &session_allowances.native_claude)
    })
    .await
    .unwrap_or_default();
    let mut accounts: Vec<_> = accounts
        .into_values()
        .chain(named)
        .map(|mut reading| {
            reading.refresh_availability(now);
            reading
        })
        .collect();
    accounts.sort_by(|a, b| {
        (&a.provider, a.account != DEFAULT_ACCOUNT, &a.account).cmp(&(
            &b.provider,
            b.account != DEFAULT_ACCOUNT,
            &b.account,
        ))
    });
    let api_accounts = state
        .provider_usage
        .api_accounts
        .lock_or_recover()
        .iter()
        .map(|((provider, account), original)| {
            let mut throughput = original.clone();
            throughput.availability = throughput.availability_at(now);
            ApiAccountUsage {
                provider: provider.account_provider().to_owned(),
                account: account.clone(),
                throughput,
            }
        })
        .collect();
    Json(ProviderUsageSnapshot {
        host_id: state
            .remote_auth
            .as_ref()
            .map(crate::remote_auth::RemoteAuth::server_id),
        as_of_ms: now,
        accounts,
        api_accounts,
        api_billing_accounts: state.provider_usage.billing.snapshot(now),
    })
}

/// HS2-6Q98HJ: a provider's newest bound session allowance stands in for its session-scoped
/// reading, or for no reading at all. It never replaces an account reading, and it keeps the
/// session scope and label: no verified binding names the account (HS2-YF1NRT, HS2-62M866).
/// Only the allowance windows are carried; context, spend and native identifiers stay with
/// the terminal.
fn fold_session_allowances(
    accounts: &mut BTreeMap<String, ProviderAccountUsage>,
    sessions: BTreeMap<String, SessionUsageObservation>,
) {
    for (provider, observation) in sessions {
        if accounts
            .get(&provider)
            .is_some_and(|current| current.scope != UsageScope::Session)
        {
            continue;
        }
        let reading = session_reading(&provider, observation.subscription);
        accounts.insert(provider, reading);
    }
}

/// HS2-6Q98HJ: a provider whose bound sessions report their own windows. The host reads
/// nothing; until a session reports, the provider's reading is session-scoped and unavailable.
pub(crate) fn record_session_base(state: &AppState, provider: &str) {
    insert_reading(
        state,
        session_reading(provider, SubscriptionAllowance::default()),
    );
}

fn session_reading(provider: &str, subscription: SubscriptionAllowance) -> ProviderAccountUsage {
    ProviderAccountUsage {
        provider: provider.to_owned(),
        account: SESSION_ACCOUNT.into(),
        // A session reading is unavailable until a bound session reports its windows; the
        // snapshot then evaluates their freshness.
        availability: if subscription.is_empty() {
            UsageAvailability::Unavailable
        } else {
            UsageAvailability::Available
        },
        subscription,
        token_activity: None,
        scope: UsageScope::Session,
    }
}

pub(crate) async fn report_throughput(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(report): Json<ApiThroughputReport>,
) -> Result<Json<ApiThroughput>, ApiError> {
    if caller != Caller::LocalBearer {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "API throughput reports need the local host bearer",
        ));
    }
    let provider = ApiProvider::parse(&report.provider).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "provider must be anthropic or openai",
        )
    })?;
    if !valid_api_binding(&report.binding) || report.headers.len() > api_throughput::MAX_HEADERS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "use a 1 to 64 character opaque binding and at most 64 headers",
        ));
    }
    let observed = api_throughput::observe(
        provider,
        report
            .headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str())),
        now_ms(),
    )
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "no valid rate-limit header",
        )
    })?;
    if record_throughput(&state.provider_usage, provider, report.binding, &observed)? {
        emit(&state, provider.account_provider());
    }
    Ok(Json(observed))
}

fn record_throughput(
    usage: &ProviderUsage,
    provider: ApiProvider,
    binding: String,
    observed: &ApiThroughput,
) -> Result<bool, ApiError> {
    let mut accounts = usage.api_accounts.lock_or_recover();
    let key = (provider, binding);
    if let Some(prior) = accounts.get(&key) {
        if prior.observed_at_ms > observed.observed_at_ms || prior == observed {
            return Ok(false);
        }
    } else if accounts.len() >= MAX_API_ACCOUNTS {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "at most 64 API bindings can be observed",
        ));
    }
    accounts.insert(key, observed.clone());
    Ok(true)
}

impl AppState {
    /// Discover the configured local tools and read the supported ones once. An existing
    /// Codex daemon can send further changes. Merely reading the HTTP snapshot never starts
    /// a probe or makes a provider request.
    pub fn spawn_provider_usage(&self) {
        let state = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut named_codex = None;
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
                if source == SubscriptionAllowanceSource::SessionStatusLine {
                    record_session_base(&state, plugin.id());
                    continue;
                }
                record_with_activity(
                    &state,
                    plugin.id(),
                    UsageAvailability::Unavailable,
                    SubscriptionAllowance::default(),
                    matches!(source, SubscriptionAllowanceSource::CodexAppServer)
                        .then(|| AccountTokenActivity::empty(UsageAvailability::Unavailable)),
                );
                if hotsheet_aitools::ai_tool_probes_enabled() {
                    if source == SubscriptionAllowanceSource::CodexAppServer {
                        named_codex = plugin.manifest.drive.as_ref().map(|drive| {
                            named_profiles::CodexProbe {
                                program: drive.program.clone(),
                                identity: drive.model_catalog_identity.clone(),
                            }
                        });
                    }
                    observe(&state, &plugin, source);
                }
            }
            named_profiles::monitor(&state, named_codex);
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
        SubscriptionAllowanceSource::SessionStatusLine => {}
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
            let Some(app) = next
                .take()
                .or_else(|| reconnect_codex(&state, &connect, || !state.is_stopping()))
            else {
                return;
            };
            watch(&state, &provider, app);
        }
    })
}

fn reconnect_codex<C>(
    state: &AppState,
    connect: &impl Fn() -> Option<C>,
    active: impl Fn() -> bool,
) -> Option<C> {
    let mut delay = Duration::from_millis(500);
    while active() {
        let continuing = tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                _ = state.stopping() => false,
                _ = tokio::time::sleep(delay) => true,
            }
        });
        if !continuing || !active() {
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
    watch_codex_readings(
        &app,
        || !state.is_stopping(),
        |snapshot| {
            record_codex(state, provider, snapshot);
        },
    );
}

fn watch_codex_readings(
    app: &CodexAppServer,
    active: impl Fn() -> bool,
    mut publish: impl FnMut(&CodexAccountReadings),
) {
    let updates = app.subscribe_allowance_updates();
    let mut snapshot = app.read_account_readings();
    let mut last_read = Instant::now();
    publish(&snapshot);
    while active() {
        let event = match updates.events.recv_timeout(Duration::from_secs(1)) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if !active() {
            break;
        }
        if updates.take_loss()
            || (event.sequence > snapshot.subscription.sequence
                && event.kind == CodexAllowanceEventKind::AccountChanged)
        {
            publish(&unavailable_codex(event.sequence));
            if !active() {
                break;
            }
            snapshot = app.read_account_readings();
            last_read = Instant::now();
            publish(&snapshot);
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
            publish(&snapshot);
        }
        if snapshot.activity.availability != UsageAvailability::Unsupported
            && last_read.elapsed() >= ACTIVITY_REFRESH_INTERVAL
        {
            if let Some(activity) = app.refresh_account_token_activity(event.sequence) {
                snapshot.activity = activity;
                publish(&snapshot);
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
    publish(&snapshot);
}

fn unavailable_codex(sequence: u64) -> CodexAccountReadings {
    CodexAccountReadings {
        subscription: CodexAllowanceReading {
            availability: UsageAvailability::Unavailable,
            allowance: SubscriptionAllowance::default(),
            chatgpt_authenticated: false,
            sequence,
        },
        activity: AccountTokenActivity::empty(UsageAvailability::Unavailable),
    }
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
    insert_reading(
        state,
        ProviderAccountUsage {
            provider: provider.to_owned(),
            account: DEFAULT_ACCOUNT.into(),
            availability,
            subscription,
            token_activity,
            scope: UsageScope::Account,
        },
    );
}

fn insert_reading(state: &AppState, reading: ProviderAccountUsage) {
    let provider = reading.provider.clone();
    {
        let mut accounts = state.provider_usage.accounts.lock_or_recover();
        if accounts.get(&provider) == Some(&reading) {
            return;
        }
        accounts.insert(provider.clone(), reading);
    }
    emit(state, &provider);
}

/// The host snapshot changed for `provider`: readers reread it once.
pub(crate) fn emit(state: &AppState, provider: &str) {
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

    /// HS2-6Q98HJ: a session allowance fills a provider's session-scoped or missing reading,
    /// never an account reading, and it keeps the session scope and label.
    #[test]
    fn hs2_6q98hj_session_allowances_never_replace_an_account_reading() {
        let at = now_ms();
        let base = |provider: &str| session_reading(provider, SubscriptionAllowance::default());
        let account = ProviderAccountUsage {
            provider: "codex".into(),
            account: DEFAULT_ACCOUNT.into(),
            availability: UsageAvailability::Available,
            subscription: allowance(at, 50.0),
            token_activity: None,
            scope: UsageScope::Account,
        };
        let mut accounts = BTreeMap::from([
            ("claude".to_owned(), base("claude")),
            ("codex".to_owned(), account.clone()),
            ("gemini".to_owned(), base("gemini")),
        ]);
        let session = |left| SessionUsageObservation {
            observed_at_ms: at,
            subscription: allowance(at, left),
            ..SessionUsageObservation::default()
        };
        fold_session_allowances(
            &mut accounts,
            BTreeMap::from([
                ("claude".to_owned(), session(70.0)),
                ("codex".to_owned(), session(10.0)),
                ("opencode".to_owned(), session(20.0)),
            ]),
        );
        assert_eq!(accounts["codex"], account);
        for (provider, left) in [("claude", 70.0), ("opencode", 20.0)] {
            let reading = &accounts[provider];
            assert_eq!(
                (
                    reading.account.as_str(),
                    reading.scope,
                    reading.availability
                ),
                (
                    SESSION_ACCOUNT,
                    UsageScope::Session,
                    UsageAvailability::Available
                )
            );
            assert_eq!(
                reading.subscription.buckets["synthetic"].windows["primary"].percent_remaining,
                Some(left)
            );
        }
        // No session reported: the session-scoped base stays unavailable, never zero.
        let gemini = &accounts["gemini"];
        assert_eq!(gemini.availability, UsageAvailability::Unavailable);
        assert!(gemini.subscription.is_empty());
        // The account scope is omitted on the wire; the session scope is named.
        let encoded = serde_json::to_value(&accounts["codex"]).unwrap();
        assert!(encoded.get("scope").is_none());
        let encoded = serde_json::to_value(gemini).unwrap();
        assert_eq!(encoded["scope"], "session");
        assert_eq!(encoded["account"], "session");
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
    async fn hs2_cajy7q_records_only_local_authorized_api_bindings_and_nudges_cache() {
        let (_directory, state) = fixture();
        record(
            &state,
            "codex",
            UsageAvailability::Available,
            allowance(now_ms(), 90.0),
        );
        let mut events = state.events.subscribe();
        let router = crate::app(state.clone());
        let post = |body: serde_json::Value, secret: Option<&str>| {
            let mut request = Request::post("/host-health/provider-usage/api-throughput")
                .header("content-type", "application/json");
            if let Some(secret) = secret {
                request = request.header("x-hotsheet-secret", secret);
            }
            request.body(Body::from(body.to_string())).unwrap()
        };
        let report = |binding: &str, remaining: &str| {
            serde_json::json!({
                "provider": "openai",
                "binding": binding,
                "headers": [
                    ["x-ratelimit-remaining-project-tokens", remaining],
                    ["x-ratelimit-limit-synthetic-account-id", "41"],
                    ["openai-project", "synthetic-private-project"]
                ]
            })
        };
        for (body, secret, status) in [
            (report("alpha", "6"), None, StatusCode::UNAUTHORIZED),
            (
                report("alpha", "invalid"),
                Some("synthetic-secret"),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (
                report("invalid binding", "6"),
                Some("synthetic-secret"),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let response = router.clone().oneshot(post(body, secret)).await.unwrap();
            assert_eq!(response.status(), status);
        }
        assert!(events.try_recv().is_err());
        assert!(
            state
                .provider_usage
                .api_accounts
                .lock_or_recover()
                .is_empty()
        );
        for (binding, remaining) in [("alpha", "6"), ("beta", "10"), ("alpha", "4")] {
            let response = router
                .clone()
                .oneshot(post(report(binding, remaining), Some("synthetic-secret")))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let event = events.try_recv().unwrap();
            assert_eq!(
                (event.kind.as_str(), event.id.as_str()),
                ("provider_usage", "openai_api")
            );
            assert!(event.message.is_none());
        }
        let Json(snapshot) = snapshot(State(state.clone())).await;
        assert_eq!(snapshot.accounts.len(), 1);
        assert_eq!(snapshot.accounts[0].provider, "codex");
        assert_eq!(snapshot.api_accounts.len(), 2);
        for (account, name, remaining) in [
            (&snapshot.api_accounts[0], "alpha", 4),
            (&snapshot.api_accounts[1], "beta", 10),
        ] {
            assert_eq!(
                (account.provider.as_str(), account.account.as_str()),
                ("openai_api", name)
            );
            assert_eq!(account.throughput.buckets.len(), 1);
            assert_eq!(
                account.throughput.buckets["project_tokens"].remaining,
                Some(remaining)
            );
        }
        assert!(
            events.try_recv().is_err(),
            "reading a snapshot emits no event"
        );
        let encoded = serde_json::to_string(&snapshot).unwrap();
        assert!(!encoded.contains("synthetic-private-project"));
        assert!(!encoded.contains("synthetic-account-id"));
        for caller in [
            Caller::BrowserSession { local: true },
            Caller::BrowserSession { local: false },
            Caller::Certificate,
        ] {
            let refused = report_throughput(
                State(state.clone()),
                Extension(caller),
                Json(serde_json::from_value(report("beta", "1")).unwrap()),
            )
            .await;
            assert!(refused.is_err());
        }
        assert!(events.try_recv().is_err());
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
