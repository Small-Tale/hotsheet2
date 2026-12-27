//! HS2-62M866: observations for explicitly bound native credential directories.
//! Only aliases and sanitized measurements leave this module. The registry generation
//! fences every observation, including delayed replies and a disconnected observer.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use hotsheet_aitools::account_readings::{AccountConnection, AccountReadings};
use hotsheet_jobs::watch::{BackgroundWatcher, RecursiveMode};
use hotsheet_model::Ulid;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::provider_auth_profiles::{NativeAuthProvider, ResolvedNativeAuthProfile};
use hotsheet_ticketing::provider_usage::account_activity::AccountTokenActivity;
use hotsheet_ticketing::provider_usage::session::SessionUsageObservation;
use hotsheet_ticketing::provider_usage::{
    ProviderAccountUsage, SubscriptionAllowance, UsageAvailability, UsageScope,
};

use super::{app_server_accounts, emit, reconnect_codex, watch_codex_readings};
use crate::AppState;

type ProfileKey = (NativeAuthProvider, String);

struct ObservationContext {
    key: ProfileKey,
    profile: ResolvedNativeAuthProfile,
    epoch: Ulid,
}

#[derive(Clone)]
pub(super) struct CodexProbe {
    pub(super) program: String,
    pub(super) identity: Option<String>,
}

struct Entry {
    profile: Option<ResolvedNativeAuthProfile>,
    observer: Option<Ulid>,
    reading: ProviderAccountUsage,
}

#[derive(Default)]
pub(super) struct NamedProfiles {
    entries: Mutex<BTreeMap<ProfileKey, Entry>>,
}

fn provider_name(provider: NativeAuthProvider) -> &'static str {
    match provider {
        NativeAuthProvider::Codex => "codex",
        NativeAuthProvider::Claude => "claude",
    }
}

fn unavailable(key: &ProfileKey) -> ProviderAccountUsage {
    ProviderAccountUsage {
        provider: provider_name(key.0).into(),
        account: key.1.clone(),
        availability: UsageAvailability::Unavailable,
        subscription: SubscriptionAllowance::default(),
        token_activity: (key.0 == NativeAuthProvider::Codex)
            .then(|| AccountTokenActivity::empty(UsageAvailability::Unavailable)),
        scope: UsageScope::Account,
    }
}

impl NamedProfiles {
    /// A read performs only local registry validation. Never return a stale sample from a
    /// revoked or replaced binding, even if the registry monitor has not yet noticed it.
    pub(super) fn snapshot(
        &self,
        state: &AppState,
        claude: &BTreeMap<(String, String), SessionUsageObservation>,
    ) -> Vec<ProviderAccountUsage> {
        let bindings = state
            .native_auth_profile_registry()
            .resolved_bindings()
            .unwrap_or_default();
        let entries = self.entries.lock_or_recover();
        bindings
            .into_iter()
            .map(|(key, profile)| {
                if key.0 == NativeAuthProvider::Claude {
                    if let Some(profile) = &profile
                        && let Some(observation) =
                            claude.get(&(key.1.clone(), profile.generation.to_string()))
                    {
                        let mut reading = unavailable(&key);
                        reading.availability = UsageAvailability::Available;
                        reading.subscription = observation.subscription.clone();
                        return reading;
                    }
                    return unavailable(&key);
                }
                entries
                    .get(&key)
                    .filter(|entry| profile.is_some() && entry.profile == profile)
                    .map_or_else(|| unavailable(&key), |entry| entry.reading.clone())
            })
            .collect()
    }

    /// Reconcile the current registry, immediately retire old samples, and return only
    /// new live contexts. The monitor starts one observer per generation.
    fn reconcile(&self, state: &AppState, observe_codex: bool) -> Vec<ObservationContext> {
        let bindings = state
            .native_auth_profile_registry()
            .resolved_bindings()
            .unwrap_or_default();
        let mut changed = BTreeSet::new();
        let mut start = Vec::new();
        {
            let mut entries = self.entries.lock_or_recover();
            entries.retain(|key, _| {
                let keep = bindings.contains_key(key);
                if !keep {
                    changed.insert(key.0);
                }
                keep
            });
            for (key, profile) in bindings {
                let entry = entries.entry(key.clone()).or_insert_with(|| {
                    changed.insert(key.0);
                    Entry {
                        profile: None,
                        observer: None,
                        reading: unavailable(&key),
                    }
                });
                if entry.profile != profile {
                    changed.insert(key.0);
                    entry.profile = profile;
                    entry.observer = None;
                    entry.reading = unavailable(&key);
                }
                if observe_codex
                    && key.0 == NativeAuthProvider::Codex
                    && entry.observer.is_none()
                    && let Some(profile) = &entry.profile
                {
                    let epoch = Ulid::new();
                    entry.observer = Some(epoch);
                    start.push(ObservationContext {
                        key,
                        profile: profile.clone(),
                        epoch,
                    });
                }
            }
        }
        for provider in changed {
            emit(state, provider_name(provider));
        }
        start
    }

    fn current(&self, state: &AppState, context: &ObservationContext) -> bool {
        !state.is_stopping()
            && state
                .native_auth_profile_registry()
                .resolve(context.key.0, &context.key.1)
                .ok()
                .flatten()
                .as_ref()
                == Some(&context.profile)
            && self
                .entries
                .lock_or_recover()
                .get(&context.key)
                .is_some_and(|entry| {
                    entry.observer == Some(context.epoch)
                        && entry.profile.as_ref() == Some(&context.profile)
                })
    }

    fn publish_codex(
        &self,
        state: &AppState,
        context: &ObservationContext,
        snapshot: &AccountReadings,
    ) {
        if !self.current(state, context) {
            return;
        }
        let key = &context.key;
        let reading = ProviderAccountUsage {
            provider: provider_name(key.0).into(),
            account: key.1.clone(),
            availability: snapshot.subscription.availability,
            subscription: snapshot.subscription.allowance.clone(),
            token_activity: Some(snapshot.activity.clone()),
            scope: UsageScope::Account,
        };
        {
            let mut entries = self.entries.lock_or_recover();
            let Some(entry) = entries.get_mut(key) else {
                return;
            };
            if entry.observer != Some(context.epoch)
                || entry.profile.as_ref() != Some(&context.profile)
                || entry.reading == reading
            {
                return;
            }
            entry.reading = reading;
        }
        emit(state, provider_name(key.0));
    }

    fn finished(&self, state: &AppState, context: &ObservationContext) {
        // A context that temporarily vanished can reappear with the same registry
        // generation. Fence its replacement observer with an independent epoch.
        let key = &context.key;
        {
            let mut entries = self.entries.lock_or_recover();
            let Some(entry) = entries.get_mut(key) else {
                return;
            };
            if entry.observer != Some(context.epoch) {
                return;
            }
            entry.observer = None;
            entry.reading = unavailable(key);
        }
        emit(state, provider_name(key.0));
    }
}

/// Watch the machine registry's parent because the registry is replaced atomically.
/// Revalidate local directory identities periodically as they may reside elsewhere,
/// and retain the local-only fallback if native file events are unavailable. Provider
/// requests are event-driven or a bounded initial read/reconnection, independent of
/// this registry maintenance.
pub(super) fn monitor(state: &AppState, codex: Option<CodexProbe>) {
    let (wake, events) = mpsc::sync_channel(1);
    let notify_wake = wake.clone();
    let status_wake = wake.clone();
    // HS2-4Q7CMM: the shared watcher starts and stops the native stream off the
    // monitor thread, so slow platform calls cannot hold up server shutdown.
    let _watcher = BackgroundWatcher::start(
        &[(state.machine_home(), RecursiveMode::NonRecursive)],
        move |event| {
            if event.as_ref().map_or(true, |event| {
                event.paths.iter().any(|path| {
                    path.file_name()
                        .is_some_and(|name| name == "native-auth-profiles.json")
                })
            }) {
                let _ = notify_wake.try_send(()); // A pending wake already requests reconciliation.
            }
        },
        move |_| {
            // Reconcile on a live or refused registration to cover changes during startup.
            let _ = status_wake.try_send(()); // A pending wake already requests reconciliation.
        },
    );
    let mut next = Instant::now();
    while !state.is_stopping() {
        if Instant::now() >= next {
            for context in state
                .provider_usage
                .named_profiles
                .reconcile(state, codex.is_some())
            {
                if let Some(probe) = &codex {
                    let state = state.clone();
                    let probe = probe.clone();
                    tokio::task::spawn_blocking(move || {
                        observe_codex_profile(&state, &context, probe);
                        state
                            .provider_usage
                            .named_profiles
                            .finished(&state, &context);
                    });
                }
            }
            next = Instant::now() + Duration::from_secs(10);
        }
        if events.recv_timeout(Duration::from_secs(1)).is_ok() {
            next = Instant::now();
        }
    }
}

fn observe_codex_profile(state: &AppState, context: &ObservationContext, probe: CodexProbe) {
    let Some(accounts) = app_server_accounts() else {
        return;
    };
    observe_codex_profile_with(
        state,
        context,
        || accounts.connect_verified(&context.profile.directory),
        || {
            accounts.probe_verified(
                &probe.program,
                probe.identity.as_deref(),
                &context.profile.directory,
            )
        },
    );
}

fn observe_codex_profile_with(
    state: &AppState,
    context: &ObservationContext,
    connect: impl Fn() -> Option<Box<dyn AccountConnection>>,
    initial_probe: impl FnOnce() -> Option<AccountReadings>,
) {
    let profiles = &state.provider_usage.named_profiles;
    let active = || profiles.current(state, context);
    let publish = |snapshot: &AccountReadings| {
        profiles.publish_codex(state, context, snapshot);
    };
    if !active() {
        return;
    }
    let mut next = connect();
    if next.is_none()
        && active()
        && let Some(reading) = initial_probe()
    {
        publish(&reading);
    }
    while active() {
        let Some(app) = next
            .take()
            .or_else(|| reconnect_codex(state, &connect, active))
        else {
            return;
        };
        if !active() {
            return;
        }
        watch_codex_readings(app.as_ref(), active, publish);
    }
}

#[cfg(test)]
#[path = "named_profiles_tests.rs"]
mod tests;
