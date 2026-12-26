//! Host lifecycle and browser-safe status for the optional remote-change hub (HS2-6269XG).
//!
//! A hint or a recheck for a bound Git ticket store (`store:<instance id>`) wakes that store's
//! authoritative sync (HS2-HY8ZPG): the host asks its sync loop for a prompt pass over every
//! local clone of the store, exactly as a CLI write does. The loop's fetch, integration,
//! indexing and change stream stay authoritative; it coalesces the request with other kicks
//! and never shortens an offline backoff.
//!
//! A hint or a recheck for a bound code checkout (`checkout:<checkout id>`) runs that
//! checkout's read-only remote freshness check (HS2-1XZ36Z, built on HS2-QFCZFM): one
//! coalesced `git ls-remote` of the branch's upstream, announced as `repository_changed`
//! only when its result changes. A hint about a ref the checkout does not follow contacts
//! nothing, and the hint's advertised tip is never used. Nothing runs on a timer: the hub's
//! bounded reconnect backoff and its recheck after an unresumed connect cover missed events.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{Json, extract::State};
use hotsheet_jobs::watch::Delivery;
use hotsheet_notify::remote_change::{
    Backoff, ChangeAdapter, ChangeListener, Health, Hub, RecheckReason, Registry, RemoteChange,
    builtin_adapters, registry,
};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::remote_freshness::{UpstreamLookup, current_upstream, hint_concerns};
use hotsheet_ticketing::secrets::{OsKeychain, SecretStore};
use serde::Serialize;
use tokio::{sync::Notify, task::JoinHandle};

use crate::AppState;
use crate::realtime::{ChannelName, Realtime};

const HEALTH_TOPIC: &str = "remote-change-health";
const COALESCING_WINDOW: Duration = Duration::from_secs(1);

#[cfg(test)]
#[path = "remote_change_runtime_tests.rs"]
mod tests;

/// Public state deliberately omits the adapter's free-form error text.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum ConnectionHealth {
    Idle,
    Connecting,
    Connected { since_ms: u64 },
    Reconnecting { retry_in_ms: u64 },
    AuthFailed,
    Misconfigured,
}

impl From<Health> for ConnectionHealth {
    fn from(health: Health) -> Self {
        match health {
            Health::Idle => Self::Idle,
            Health::Connecting => Self::Connecting,
            Health::Connected { since_ms } => Self::Connected { since_ms },
            Health::Reconnecting { retry_in_ms, .. } => Self::Reconnecting { retry_in_ms },
            Health::AuthFailed { .. } => Self::AuthFailed,
            Health::Misconfigured { .. } => Self::Misconfigured,
        }
    }
}

#[derive(Clone, Default, Eq, PartialEq, Serialize)]
pub(crate) struct Snapshot {
    connections: BTreeMap<String, ConnectionHealth>,
    /// When each bound source last received a hint, for the settings page (HS2-9DHKTF).
    sources: BTreeMap<String, SourceActivity>,
}

/// What a bound source last heard. Only the time: never the hint's tip or event id.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub(crate) struct SourceActivity {
    pub(crate) last_event_ms: u64,
}

/// The adapters and credential store the settings routes and the hub use. Tests replace
/// them with fakes; the host always uses the built-in adapters and the OS credential store.
#[derive(Clone)]
pub(crate) struct WorkflowParts {
    pub(crate) adapters: Vec<Arc<dyn ChangeAdapter>>,
    pub(crate) secrets: Arc<dyn SecretStore + Send + Sync>,
}

#[derive(Clone, Default)]
pub(crate) struct RemoteChanges {
    registry_changed: Arc<Notify>,
    health: Arc<Mutex<Snapshot>>,
    #[cfg(test)]
    parts: Arc<Mutex<Option<WorkflowParts>>>,
    #[cfg(test)]
    invalid_registry: Arc<Notify>,
}

impl RemoteChanges {
    pub(crate) fn register(&self, home: &Path) -> std::io::Result<RegistryWatch> {
        let configured_directory = home.join(registry::REGISTRY_DIR);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&configured_directory)?;
        let directory = hotsheet_sync::paths::canonicalize(&configured_directory)?;
        Ok(RegistryWatch {
            configured_directory,
            directory,
            wake: Arc::clone(&self.registry_changed),
        })
    }

    /// The adapters and credential store for `home` (HS2-9DHKTF).
    pub(crate) fn parts(&self, home: &Path) -> WorkflowParts {
        #[cfg(test)]
        if let Some(parts) = self.parts.lock_or_recover().clone() {
            return parts;
        }
        WorkflowParts {
            adapters: builtin_adapters(),
            secrets: Arc::new(OsKeychain::at(home)),
        }
    }

    #[cfg(test)]
    pub(crate) fn use_parts(&self, parts: WorkflowParts) {
        *self.parts.lock_or_recover() = Some(parts);
    }

    /// The latest published health, for the settings page's first read.
    pub(crate) fn snapshot(&self) -> Snapshot {
        self.health.lock_or_recover().clone()
    }

    pub(crate) fn start(&self, state: AppState) -> JoinHandle<()> {
        let home = state.machine_home().to_path_buf();
        let WorkflowParts { adapters, secrets } = self.parts(&home);
        let listener = Arc::new(Listener::waking(state.clone()));
        self.start_with(state, home, adapters, secrets, listener)
    }

    fn start_with(
        &self,
        state: AppState,
        home: PathBuf,
        adapters: Vec<Arc<dyn ChangeAdapter>>,
        secrets: Arc<dyn SecretStore + Send + Sync>,
        listener: Arc<Listener>,
    ) -> JoinHandle<()> {
        let status = self.clone();
        tokio::spawn(async move {
            let mut owner = Owner {
                home,
                hub: None,
                connections: Vec::new(),
                adapters,
                secrets,
                listener: Arc::clone(&listener),
            };
            // Read the initial file after watch registration is requested. Stream readiness
            // also wakes this task, covering edits made while the native watch was starting.
            status.registry_changed.notify_one();
            loop {
                tokio::select! {
                    biased;
                    () = state.stopping() => break,
                    () = status.registry_changed.notified() => {
                        let registry = match Registry::load(&owner.home) {
                            Ok(registry) => registry,
                            Err(error) => {
                                tracing::warn!(code = error.code(), "remote-change registry could not be loaded");
                                #[cfg(test)]
                                status.invalid_registry.notify_one();
                                continue;
                            }
                        };
                        if owner.hub.is_some() || !registry.bindings.is_empty() {
                            let result = tokio::task::spawn_blocking(move || {
                                owner.reconcile(registry);
                                owner
                            }).await;
                            let Ok(updated) = result else {
                                tracing::warn!(code = "remote_change_worker_failed", "remote-change hub stopped");
                                return;
                            };
                            owner = updated;
                        } else {
                            owner.reconcile(registry);
                        }
                    }
                    () = listener.health_changed.notified() => {}
                }
                status.publish(state.realtime(), owner.snapshot());
            }
            if let Some(hub) = owner.hub.take() {
                // Drop runs Hub::shutdown and waits for every worker and the dispatcher.
                if tokio::task::spawn_blocking(move || drop(hub))
                    .await
                    .is_err()
                {
                    tracing::warn!(
                        code = "remote_change_shutdown_failed",
                        "remote-change hub shutdown failed"
                    );
                }
            }
        })
    }

    fn publish(&self, realtime: &Realtime, snapshot: Snapshot) {
        let mut current = self.health.lock_or_recover();
        if *current != snapshot {
            realtime.publish_latest(
                ChannelName::Host,
                HEALTH_TOPIC,
                serde_json::json!(&snapshot),
            );
            *current = snapshot;
        }
    }
}

/// A second path on the server's existing native machine watch, not a new watcher.
pub(crate) struct RegistryWatch {
    configured_directory: PathBuf,
    directory: PathBuf,
    wake: Arc<Notify>,
}

impl RegistryWatch {
    pub(crate) fn directory(&self) -> &Path {
        &self.directory
    }

    pub(crate) fn request_reload(&self) {
        self.wake.notify_one();
    }

    pub(crate) fn observes(&self, delivery: &Delivery) -> bool {
        delivery.as_ref().map_or(true, |event| {
            event.need_rescan()
                || event.paths.iter().any(|path| {
                    path == &self.directory
                        || path == &self.configured_directory
                        || (matches!(
                            path.file_name().and_then(|name| name.to_str()),
                            Some(registry::REGISTRY_FILE | registry::CREDENTIAL_WAKE_FILE)
                        ) && path.parent().is_some_and(|parent| {
                            parent == self.directory.as_path()
                                || parent == self.configured_directory.as_path()
                        }))
                })
        })
    }

    pub(crate) fn only_registry_paths(&self, delivery: &Delivery) -> bool {
        delivery.as_ref().is_ok_and(|event| {
            !event.need_rescan()
                && !event.paths.is_empty()
                && event.paths.iter().all(|path| {
                    path.starts_with(&self.directory)
                        || path.starts_with(&self.configured_directory)
                })
        })
    }
}

#[derive(Default)]
struct Listener {
    health_changed: Notify,
    /// When each source last received a hint (HS2-9DHKTF).
    activity: Mutex<BTreeMap<String, SourceActivity>>,
    /// Wakes a bound ticket store's sync (HS2-HY8ZPG) or a bound checkout's freshness
    /// check (HS2-1XZ36Z); absent where no host state is wired.
    host: Option<HostWaker>,
    #[cfg(test)]
    rechecks: Mutex<Vec<String>>,
    #[cfg(test)]
    recheck_observed: Notify,
}

impl Listener {
    fn waking(state: AppState) -> Self {
        Self {
            host: Some(HostWaker {
                state,
                runtime: tokio::runtime::Handle::current(),
            }),
            ..Self::default()
        }
    }

    /// `hinted_ref` is the hint's ref; a recheck has none and checks whatever is followed.
    fn wake(&self, source: &str, hinted_ref: Option<&str>) {
        if let Some(host) = &self.host {
            host.wake(source, hinted_ref);
        }
    }
}

impl ChangeListener for Listener {
    // The hint's advertised tip is never used: the woken sync fetches the real remote, and
    // a checkout's freshness check asks the remote itself.
    fn changed(&self, change: &RemoteChange) {
        self.wake(&change.source, Some(&change.ref_name));
        self.activity.lock_or_recover().insert(
            change.source.clone(),
            SourceActivity {
                last_event_ms: crate::routes::permissions::now_ms(),
            },
        );
        self.health_changed.notify_one();
    }

    // A connection that came up, or back after a gap, may have missed events.
    fn recheck(&self, source: &str, _reason: RecheckReason) {
        self.wake(source, None);
        #[cfg(test)]
        {
            self.rechecks.lock_or_recover().push(source.to_owned());
            self.recheck_observed.notify_one();
        }
    }

    fn health(&self, _connection: &str, _health: &Health) {
        self.health_changed.notify_one();
    }
}

/// The prefix of a Git ticket store's binding source (`docs/37` §37.3).
const STORE_SOURCE: &str = "store:";

/// What waking one local clone of a bound store did (HS2-HY8ZPG).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum StoreWake {
    /// The sync loop will sync the clone promptly, coalesced with its other work.
    Requested,
    /// The clone has no remote of its own, or is a designated root whose enclosing code
    /// repository owns its Git (HS2-V6JEBR): ticket-store sync never runs Git there.
    NotPublishing,
    /// The clone stopped being hosted or registered before the request.
    NotRegistered,
    /// This host runs no sync loop.
    NotRunning,
}

/// The prefix of a project code checkout's binding source (`docs/37` §37.3).
const CHECKOUT_SOURCE: &str = "checkout:";

/// What a hint or recheck for a bound code checkout did (HS2-1XZ36Z).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CheckoutWake {
    /// The remote was checked (or a check that started after the wake answered it);
    /// `announced` when the result changed and `repository_changed` went out.
    Checked { announced: bool },
    /// The hint names a ref other than the branch the checkout follows: nothing contacted.
    OtherRef,
    /// The checkout follows no remote branch (detached, no or local upstream).
    NoUpstream,
    /// No registered checkout has this id.
    NotRegistered,
    /// Reading the checkout failed; a failed remote read is kept in its freshness instead.
    Failed,
}

/// Hands hints for bound Git ticket stores to the host's sync loop, and hints for bound
/// code checkouts to their freshness check, off the hub's threads.
struct HostWaker {
    state: AppState,
    runtime: tokio::runtime::Handle,
}

impl HostWaker {
    fn wake(&self, source: &str, hinted_ref: Option<&str>) {
        if let Some(checkout) = source.strip_prefix(CHECKOUT_SOURCE) {
            let (state, checkout) = (self.state.clone(), checkout.to_owned());
            let hinted_ref = hinted_ref.map(str::to_owned);
            drop(self.runtime.spawn(async move {
                let outcome = wake_checkout(&state, &checkout, hinted_ref.as_deref()).await;
                tracing::debug!(
                    ?outcome,
                    "remote-change hint woke a code checkout's freshness check"
                );
            }));
            return;
        }
        let Some(instance) = source.strip_prefix(STORE_SOURCE) else {
            return;
        };
        let (state, instance) = (self.state.clone(), instance.to_owned());
        // Reading store metadata and asking Git whether a clone publishes may block; the
        // hub's threads must not.
        drop(self.runtime.spawn_blocking(move || {
            let woken = wake_store(&state, &instance);
            let requested = woken
                .iter()
                .filter(|(_, outcome)| *outcome == StoreWake::Requested)
                .count();
            tracing::debug!(
                clones = woken.len(),
                requested,
                "remote-change hint woke a ticket store's sync"
            );
        }));
    }
}

/// Wake the sync of every local clone of the Git ticket store `instance` (HS2-HY8ZPG): the
/// hosted stores and the Git stores linked to registered checkouts whose metadata carries
/// that instance id. Routing is by the store's own identity, never by a shared channel.
pub(crate) fn wake_store(state: &AppState, instance: &str) -> Vec<(PathBuf, StoreWake)> {
    let mut roots: Vec<PathBuf> = state
        .hosted_store_roots()
        .into_iter()
        .filter_map(|(_, root)| hotsheet_sync::paths::canonicalize(Path::new(&root)).ok())
        .chain(state.registered_git_store_roots())
        .collect();
    roots.sort();
    roots.dedup();
    roots
        .into_iter()
        .filter(|root| store_instance(root).as_deref() == Some(instance))
        .map(|root| {
            let outcome = if !hotsheet_ticketing::sync::publishes_to_remote(&root) {
                StoreWake::NotPublishing
            } else {
                match state.request_store_sync(&root) {
                    crate::sync_loop::StoreSyncRequest::Accepted => StoreWake::Requested,
                    crate::sync_loop::StoreSyncRequest::NotRegistered => StoreWake::NotRegistered,
                    crate::sync_loop::StoreSyncRequest::NotRunning => StoreWake::NotRunning,
                }
            };
            (root, outcome)
        })
        .collect()
}

/// Run the read-only freshness check of the registered checkout `checkout_id` for a hint
/// about `hinted_ref`, or for a recheck (`None`) after a connect or an unresumed reconnect
/// (HS2-1XZ36Z). The check is the one the explicit route runs, coalesced with it per
/// checkout, so repeated or concurrent wakes cost at most one more `git ls-remote`.
pub(crate) async fn wake_checkout(
    state: &AppState,
    checkout_id: &str,
    hinted_ref: Option<&str>,
) -> CheckoutWake {
    let registry = state.checkout_registry.clone();
    let id = checkout_id.to_owned();
    // The registry read and the local upstream lookup are file and Git reads.
    let found = tokio::task::spawn_blocking(move || {
        let checkout = registry
            .list()
            .ok()?
            .into_iter()
            .find(|checkout| checkout.id == id)?;
        let root = PathBuf::from(checkout.root);
        let lookup = current_upstream(&root);
        Some((root, lookup))
    })
    .await;
    let Ok(found) = found else {
        return CheckoutWake::Failed;
    };
    let Some((root, lookup)) = found else {
        return CheckoutWake::NotRegistered;
    };
    if !matches!(lookup, UpstreamLookup::Ready(_)) {
        return CheckoutWake::NoUpstream;
    }
    if hinted_ref.is_some_and(|hinted| !hint_concerns(&lookup, hinted)) {
        return CheckoutWake::OtherRef;
    }
    // A wake covers the project-open check too, so a first status read now starts none.
    state
        .repository_freshness
        .claim_first_check(checkout_id, &lookup);
    match state.repository_freshness.check(checkout_id, root).await {
        Ok(outcome) => {
            if outcome.changed {
                crate::routes::checkouts::announce_repository(state, checkout_id);
            }
            CheckoutWake::Checked {
                announced: outcome.changed,
            }
        }
        Err(error) => {
            tracing::debug!(%error, "hinted remote freshness check failed");
            CheckoutWake::Failed
        }
    }
}

/// The instance id a store's metadata records; `None` for a legacy store without one or a
/// root that is not a store.
fn store_instance(root: &Path) -> Option<String> {
    hotsheet_ticketing::FsStore::open_without_maintenance(root)
        .ok()?
        .metadata()
        .ok()?
        .instance_id
}

struct Owner {
    home: PathBuf,
    hub: Option<Hub>,
    connections: Vec<String>,
    adapters: Vec<Arc<dyn ChangeAdapter>>,
    secrets: Arc<dyn SecretStore + Send + Sync>,
    listener: Arc<Listener>,
}

impl Owner {
    fn reconcile(&mut self, registry: Registry) {
        if registry.bindings.is_empty() {
            drop(self.hub.take());
        } else {
            let first = self.hub.is_none();
            let hub = self.hub.get_or_insert_with(|| {
                Hub::start(
                    self.home.clone(),
                    self.adapters.clone(),
                    Arc::clone(&self.secrets),
                    self.listener.clone(),
                    Backoff::DEFAULT,
                    COALESCING_WINDOW,
                    Arc::new(crate::routes::permissions::now_ms),
                )
            });
            if let Err(error) = hub.reload() {
                tracing::warn!(
                    code = error.code(),
                    "remote-change registry could not be reloaded"
                );
                if first {
                    drop(self.hub.take());
                }
                return;
            }
        }
        self.connections = registry
            .connections
            .into_iter()
            .map(|entry| entry.id)
            .collect();
    }

    fn snapshot(&self) -> Snapshot {
        let mut active = self.hub.as_ref().map(Hub::health).unwrap_or_default();
        let connections = self
            .connections
            .iter()
            .map(|id| (id.clone(), active.remove(id).unwrap_or(Health::Idle).into()))
            .collect();
        let sources = self.listener.activity.lock_or_recover().clone();
        Snapshot {
            connections,
            sources,
        }
    }
}

pub(crate) async fn health(State(state): State<AppState>) -> Json<Snapshot> {
    Json(state.remote_changes.health.lock_or_recover().clone())
}
