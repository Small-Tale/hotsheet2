//! HS2-CAJY7Q: automatic API billing for the machine's configured billing shares.
//!
//! The host reads every share once at startup when AI tool probes are on, and again only
//! when a local caller asks (`POST /host-health/provider-usage/refresh`). There is no
//! timer and a snapshot read never starts a provider request. One owned blocking task
//! runs a pass; requests that arrive meanwhile coalesce into at most one further pass.
//! The registry lock is never held over provider I/O: a result is published only when
//! its share is still registered with the same generation afterwards, so a share removed
//! or replaced during a read never receives the old read's report.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};

use axum::{Extension, Json, extract::State, http::StatusCode};
use hotsheet_ai_drive::billing_share::{self, BillingShare, BillingShareEntry};
use hotsheet_aitools::api_throughput::ApiProvider;
use hotsheet_sync::LockExt;
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::provider_usage::UsageAvailability;
use hotsheet_ticketing::provider_usage::billing::{
    ApiBillingAccountUsage, ApiBillingReport, BillingUnavailable,
};
use hotsheet_ticketing::{OsKeychain, SecretStore};
use serde::Serialize;

use crate::{AppState, api_error::ApiError, provider_usage::emit, routes::auth::Caller};

type Resolve = dyn Fn(&Path, ApiProvider, &str) -> Option<SecretString> + Send + Sync;
type Read = dyn Fn(&BillingShare, &SecretString, u64) -> Option<ApiBillingReport> + Send + Sync;

/// Where a pass gets its gate, credentials and reports. Tests substitute all three.
#[derive(Clone)]
pub(crate) struct BillingSources {
    pub(crate) probes_enabled: Arc<dyn Fn() -> bool + Send + Sync>,
    pub(crate) resolve: Arc<Resolve>,
    pub(crate) read: Arc<Read>,
}

impl Default for BillingSources {
    fn default() -> Self {
        Self {
            probes_enabled: Arc::new(hotsheet_aitools::ai_tool_probes_enabled),
            resolve: Arc::new(|home, provider, reference| {
                let account = billing_share::admin_key_account(provider, reference)?;
                OsKeychain::at(home)
                    .get(&account)
                    .ok()
                    .flatten()
                    .map(SecretString::from)
            }),
            read: Arc::new(billing_share::collect_share),
        }
    }
}

struct Published {
    generation: String,
    usage: ApiBillingAccountUsage,
}

#[derive(Default)]
struct RefreshState {
    running: bool,
    pending: bool,
    passes: u64,
}

#[derive(Default)]
pub(crate) struct ProviderBilling {
    accounts: Mutex<BTreeMap<(ApiProvider, String), Published>>,
    refresh: Mutex<RefreshState>,
    idle: Condvar,
    sources: Mutex<BillingSources>,
}

impl ProviderBilling {
    /// Every published billing entry, with freshness evaluated at `now_ms`.
    pub(crate) fn snapshot(&self, now_ms: u64) -> Vec<ApiBillingAccountUsage> {
        self.accounts
            .lock_or_recover()
            .values()
            .map(|published| {
                let mut usage = published.usage.clone();
                usage.availability = usage.availability_at(now_ms);
                usage
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn set_sources(&self, sources: BillingSources) {
        *self.sources.lock_or_recover() = sources;
    }

    /// Block until no pass is running; returns the number of completed passes.
    #[cfg(test)]
    pub(crate) fn wait_idle(&self) -> u64 {
        let mut refresh = self.refresh.lock_or_recover();
        while refresh.running {
            refresh = self
                .idle
                .wait(refresh)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        refresh.passes
    }
}

/// What an explicit refresh request did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RefreshStatus {
    /// A new pass started.
    Started,
    /// A pass is running; one more pass follows it.
    Coalesced,
    /// AI tool probes are off on this host, so no credential is read.
    ProbesOff,
}

#[derive(Serialize)]
pub(crate) struct RefreshAccepted {
    status: RefreshStatus,
}

impl AppState {
    /// Read the configured billing shares once in the background (HS2-CAJY7Q). Idle when
    /// probes are off or no share is configured.
    pub fn spawn_provider_billing(&self) {
        request_refresh(self);
    }
}

pub(crate) fn request_refresh(state: &AppState) -> RefreshStatus {
    let billing = &state.provider_usage.billing;
    let sources = billing.sources.lock_or_recover().clone();
    if !(sources.probes_enabled)() {
        return RefreshStatus::ProbesOff;
    }
    {
        let mut refresh = billing.refresh.lock_or_recover();
        if refresh.running {
            refresh.pending = true;
            return RefreshStatus::Coalesced;
        }
        refresh.running = true;
    }
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        loop {
            refresh_once(&state, &sources);
            let billing = &state.provider_usage.billing;
            let mut refresh = billing.refresh.lock_or_recover();
            refresh.passes += 1;
            if !refresh.pending || state.is_stopping() {
                refresh.running = false;
                refresh.pending = false;
                billing.idle.notify_all();
                return;
            }
            refresh.pending = false;
        }
    });
    RefreshStatus::Started
}

fn refresh_once(state: &AppState, sources: &BillingSources) {
    let home = state.machine_home();
    // An unreadable registry keeps the previous results rather than appearing empty.
    let Ok(shares) = billing_share::load_shares(home) else {
        return;
    };
    retire(state, &shares);
    for entry in shares {
        if state.is_stopping() {
            return;
        }
        let Some(provider) = ApiProvider::parse(&entry.share.provider) else {
            continue;
        };
        let (reason, report) = match (sources.resolve)(home, provider, &entry.share.key_ref) {
            None => (Some(BillingUnavailable::CredentialUnresolved), None),
            Some(key) => match (sources.read)(&entry.share, &key, now_seconds()) {
                Some(report) => (None, Some(report)),
                None => continue,
            },
        };
        let usage = ApiBillingAccountUsage {
            provider: provider.account_provider().to_owned(),
            account: entry.share.binding.clone(),
            availability: if report.is_some() {
                UsageAvailability::Available
            } else {
                UsageAvailability::Unavailable
            },
            reason,
            report,
        };
        publish(state, provider, &entry, usage);
    }
}

/// Drop results whose share was removed or replaced. Throughput is a separate collection.
fn retire(state: &AppState, shares: &[BillingShareEntry]) {
    let mut retired = Vec::new();
    state
        .provider_usage
        .billing
        .accounts
        .lock_or_recover()
        .retain(|(provider, binding), published| {
            let kept = shares.iter().any(|entry| {
                entry.generation == published.generation
                    && entry.share.binding == *binding
                    && entry.share.provider == provider.as_str()
            });
            if !kept {
                retired.push(*provider);
            }
            kept
        });
    retired.dedup();
    for provider in retired {
        emit(state, provider.account_provider());
    }
}

fn publish(
    state: &AppState,
    provider: ApiProvider,
    entry: &BillingShareEntry,
    usage: ApiBillingAccountUsage,
) {
    // Revalidate after the provider read: the share must still carry this generation.
    let current = billing_share::load_shares(state.machine_home()).is_ok_and(|shares| {
        shares
            .iter()
            .any(|current| current.generation == entry.generation)
    });
    if !current {
        return;
    }
    let mut accounts = state.provider_usage.billing.accounts.lock_or_recover();
    let key = (provider, entry.share.binding.clone());
    if accounts.get(&key).is_some_and(|published| {
        published.generation == entry.generation && published.usage == usage
    }) {
        return;
    }
    accounts.insert(
        key,
        Published {
            generation: entry.generation.clone(),
            usage,
        },
    );
    drop(accounts);
    emit(state, provider.account_provider());
}

/// `POST /host-health/provider-usage/refresh`: start or coalesce a background pass.
pub(crate) async fn refresh(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
) -> Result<(StatusCode, Json<RefreshAccepted>), ApiError> {
    if caller != Caller::LocalBearer {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "API billing refresh needs the local host bearer",
        ));
    }
    let status = request_refresh(&state);
    Ok((StatusCode::ACCEPTED, Json(RefreshAccepted { status })))
}

fn now_seconds() -> u64 {
    u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp()).unwrap_or(0)
}

#[cfg(test)]
#[path = "provider_billing_tests.rs"]
mod tests;
