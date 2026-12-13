//! Server-owned supervisor for first-party ticket sources and local management.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use hotsheet_plugin_host::{CodePluginManifest, HostConfig, PluginHost, TrustError, TrustStore};
use hotsheet_sync::LockExt;
use hotsheet_sync::paths::canonicalize;
use tokio::sync::broadcast::Sender;

use crate::events::{ChangeEvent, EventLog, emit_change};

pub(crate) const STATUS_EVENT: &str = "code_plugins_changed";

pub(crate) struct ServerPluginHost {
    host: Arc<PluginHost>,
    local_root: PathBuf,
    packaged: Mutex<BTreeMap<String, Arc<Packaged>>>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

pub(crate) struct Packaged {
    dir: PathBuf,
    admission: Mutex<()>,
}

impl Packaged {
    pub(crate) fn admission(&self) -> MutexGuard<'_, ()> {
        self.admission.lock_or_recover()
    }
}

pub(crate) struct Package {
    pub(crate) dir: PathBuf,
    pub(crate) manifest: CodePluginManifest,
    pub(crate) packaged: bool,
}

impl ServerPluginHost {
    pub(crate) fn new(home: &Path, log: Arc<Mutex<EventLog>>, events: Sender<ChangeEvent>) -> Self {
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            emit_change(
                &log,
                &events,
                ChangeEvent {
                    cursor: None,
                    store: String::new(),
                    kind: STATUS_EVENT.into(),
                    id: String::new(),
                    slug: String::new(),
                    message: None,
                    activity: None,
                    assignment: None,
                    turn: None,
                    live: None,
                    milestone: None,
                },
            );
        });
        Self {
            host: PluginHost::with_status_changes(
                HostConfig::new(
                    home.to_owned(),
                    "hotsheet-server",
                    env!("CARGO_PKG_VERSION"),
                ),
                {
                    let notify = notify.clone();
                    move || notify()
                },
            ),
            local_root: home.join("plugins"),
            packaged: Mutex::default(),
            notify,
        }
    }

    pub(crate) fn host(&self) -> &Arc<PluginHost> {
        &self.host
    }

    pub(crate) fn register_bundle(&self, root: &Path) -> Result<(), String> {
        let discovery = crate::bundled_ticket_sources::discover(root)?;
        let mut packaged = self.packaged.lock_or_recover();
        for (id, dir) in discovery {
            self.host.register(&dir)?;
            packaged.insert(
                id,
                Arc::new(Packaged {
                    dir,
                    admission: Mutex::new(()),
                }),
            );
        }
        Ok(())
    }

    pub(crate) fn packaged(&self, id: &str) -> Option<Arc<Packaged>> {
        self.packaged.lock_or_recover().get(id).cloned()
    }

    pub(crate) fn admit_packaged(&self, id: &str, package: &Packaged) -> Option<String> {
        let approved = self
            .host
            .trust_store()
            .approval(id)
            .ok()
            .flatten()
            .filter(|approved| {
                self.read_package(id, &package.dir, true)
                    .is_some_and(|package| {
                        self.host
                            .register_bound_ticket_source(&package.dir, &approved.digest)
                            .is_ok()
                    })
                    && self.host.check_trust(id).is_ok()
            });
        if approved.is_none() {
            self.host.stop(id);
        }
        approved.map(|approved| approved.digest)
    }

    pub(crate) fn package(&self, id: &str) -> Option<Package> {
        if let Some(packaged) = self.packaged(id) {
            return self.read_package(id, &packaged.dir, true);
        }
        let root = canonicalize(&self.local_root).ok()?;
        self.read_package(id, &root.join(id), false)
    }

    fn read_package(&self, id: &str, dir: &Path, packaged: bool) -> Option<Package> {
        if !hotsheet_plugin_host::manifest::is_valid_plugin_id(id)
            || canonicalize(dir).ok().as_deref() != Some(dir)
        {
            return None;
        }
        hotsheet_plugin_host::code_plugin::validate_package_files(dir).ok()?;
        let manifest = CodePluginManifest::load(dir).ok()?;
        if manifest.id != id || (packaged && manifest.capabilities != ["ticket_source"]) {
            return None;
        }
        let executable = manifest.resolve_program(dir).ok()?;
        if canonicalize(&executable).ok().as_ref() != Some(&executable) {
            return None;
        }
        Some(Package {
            dir: dir.to_owned(),
            manifest,
            packaged,
        })
    }

    pub(crate) fn list(&self) -> Vec<Package> {
        let mut ids = self
            .packaged
            .lock_or_recover()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        ids.extend(
            hotsheet_plugin_host::code_plugin::installed(&self.local_root)
                .into_iter()
                .filter_map(|entry| entry.manifest.ok().map(|manifest| manifest.id)),
        );
        ids.sort_unstable();
        ids.dedup();
        ids.iter().filter_map(|id| self.package(id)).collect()
    }

    pub(crate) fn trust(&self, package: &Package, digest: &str) -> Result<(), TrustError> {
        let id = &package.manifest.id;
        let packaged = self.packaged(id);
        let _admission = packaged.as_ref().map(|package| package.admission());
        let store = self.host.trust_store();
        let same_revision = store
            .approval(id)?
            .is_some_and(|entry| entry.digest == digest);
        store.approve_reviewed(id, &package.dir, digest)?;
        if package.packaged {
            self.host
                .register_bound_ticket_source(&package.dir, digest)
                .map_err(TrustError::Unreadable)?;
        } else {
            if !same_revision {
                self.host.stop(id);
            }
            self.host
                .register(&package.dir)
                .map_err(TrustError::Unreadable)?;
        }
        if !same_revision {
            (self.notify)();
        }
        Ok(())
    }

    pub(crate) fn verify(
        &self,
        package: &Package,
    ) -> Result<hotsheet_plugin_host::code_plugin::Verification, TrustError> {
        let id = &package.manifest.id;
        let digest = self
            .host
            .trust_store()
            .approval(id)?
            .ok_or_else(|| TrustError::NotApproved {
                id: id.clone(),
                digest: String::new(),
            })?
            .digest;
        // Conformance probes share no provider binding, trust record or plugin data
        // with ordinary server dispatch. Each forced transport is disposable.
        let home = tempfile::tempdir().map_err(|_| {
            TrustError::Unreadable("could not create isolated verification directory".into())
        })?;
        TrustStore::new(home.path()).approve_reviewed(id, &package.dir, &digest)?;
        Ok(hotsheet_plugin_host::code_plugin::verify_live(
            home.path(),
            &package.dir,
            &package.manifest,
        ))
    }
}
