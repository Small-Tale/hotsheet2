//! Host lifecycle and browser-safe status for the optional remote-change hub (HS2-6269XG).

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
}

#[derive(Clone, Default)]
pub(crate) struct RemoteChanges {
    registry_changed: Arc<Notify>,
    health: Arc<Mutex<Snapshot>>,
    #[cfg(test)]
    invalid_registry: Arc<Notify>,
}

impl RemoteChanges {
    pub(crate) fn register(&self, home: &Path) -> std::io::Result<RegistryWatch> {
        let path = registry::registry_path(home);
        let directory = home.join(registry::REGISTRY_DIR);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        let directory = hotsheet_sync::paths::canonicalize(&directory)?;
        Ok(RegistryWatch {
            path,
            canonical_path: directory.join(registry::REGISTRY_FILE),
            directory,
            wake: Arc::clone(&self.registry_changed),
        })
    }

    pub(crate) fn start(&self, state: AppState) -> JoinHandle<()> {
        let home = state.machine_home().to_path_buf();
        let secrets = Arc::new(OsKeychain::at(&home));
        self.start_with(state, home, builtin_adapters(), secrets, Arc::default())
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
                    () = listener.health_changed.notified() => {
                        // HS2-N16R1M: a credential wake can precede terminal refusal.
                        // Reconcile on the terminal event too, without polling or retrying
                        // unchanged credentials. Hub::reload preserves healthy workers.
                        if owner.hub.as_ref().is_some_and(|hub| hub.health().values().any(|health| {
                            matches!(health, Health::AuthFailed { .. } | Health::Misconfigured { .. })
                        })) {
                            status.registry_changed.notify_one();
                        }
                    }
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
    path: PathBuf,
    canonical_path: PathBuf,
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
                    path == &self.path
                        || path == &self.canonical_path
                        || path == &self.directory
                        || path == &self.directory.join(registry::CREDENTIAL_WAKE_FILE)
                        || self.path.parent().is_some_and(|parent| {
                            path == &parent.join(registry::CREDENTIAL_WAKE_FILE)
                        })
                })
        })
    }

    pub(crate) fn only_registry_paths(&self, delivery: &Delivery) -> bool {
        delivery.as_ref().is_ok_and(|event| {
            !event.need_rescan()
                && !event.paths.is_empty()
                && event.paths.iter().all(|path| {
                    path.starts_with(&self.directory)
                        || self
                            .path
                            .parent()
                            .is_some_and(|parent| path.starts_with(parent))
                })
        })
    }
}

#[derive(Default)]
struct Listener {
    health_changed: Notify,
    #[cfg(test)]
    rechecks: Mutex<Vec<String>>,
    #[cfg(test)]
    recheck_observed: Notify,
}

impl ChangeListener for Listener {
    // HS2-HY8ZPG owns delivery to the authoritative Git sync, including rechecks.
    fn changed(&self, _change: &RemoteChange) {}

    fn recheck(&self, _source: &str, _reason: RecheckReason) {
        #[cfg(test)]
        {
            self.rechecks.lock_or_recover().push(_source.to_owned());
            self.recheck_observed.notify_one();
        }
    }

    fn health(&self, _connection: &str, _health: &Health) {
        self.health_changed.notify_one();
    }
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
        Snapshot { connections }
    }
}

pub(crate) async fn health(State(state): State<AppState>) -> Json<Snapshot> {
    Json(state.remote_changes.health.lock_or_recover().clone())
}
