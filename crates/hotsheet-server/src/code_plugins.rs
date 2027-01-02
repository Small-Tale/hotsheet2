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

/// The capabilities a packaged first-party manifest declares alone (docs/38 §38.7, §38.9).
const TICKET_SOURCE: &str = "ticket_source";
const AI_DRIVE: &str = "ai_drive";
pub(crate) const NOTIFIER: &str = "notifier";
pub(crate) const CLAIM_BACKEND: &str = "claim_backend";

pub(crate) struct ServerPluginHost {
    host: Arc<PluginHost>,
    local_root: PathBuf,
    packaged: Mutex<BTreeMap<String, Arc<Packaged>>>,
    /// The packaged `ai-drive` route, once registered (HS2-FDNC72).
    ai_drive: Mutex<Option<hotsheet_aitools::ai_drive_plugin::AiDriveRoute>>,
    /// The packaged `notifiers` route, once registered (HS2-4JVJEV).
    notifiers: Mutex<Option<hotsheet_notify::notifier_plugin::NotifierRoute>>,
    /// The packaged `claim-backends` route, once registered (HS2-EPAEFN).
    claim_backends: Mutex<Option<hotsheet_resource_claims::external::ClaimBackendRoute>>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

pub(crate) struct Packaged {
    dir: PathBuf,
    /// The one capability the packaged manifest declares (HS2-FDNC72).
    capability: &'static str,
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
            ai_drive: Mutex::default(),
            notifiers: Mutex::default(),
            claim_backends: Mutex::default(),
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
                    capability: TICKET_SOURCE,
                    admission: Mutex::new(()),
                }),
            );
        }
        Ok(())
    }

    /// HS2-FDNC72: register the packaged `ai-drive` plugin in `root` on the server's
    /// lifetime supervisor, and list it with the packaged first-party plugins. Registering
    /// grants nothing: a driven turn routes through it only while it matches an approval.
    pub(crate) fn register_ai_drive_bundle(&self, root: &Path) -> Result<(), String> {
        let route =
            hotsheet_aitools::ai_drive_plugin::AiDriveRoute::shared(Arc::clone(&self.host), root)?;
        let dir = hotsheet_plugin_host::manifest::packaged_ai_drive_dir(root)?;
        self.packaged.lock_or_recover().insert(
            route.plugin_id().to_owned(),
            Arc::new(Packaged {
                dir,
                capability: AI_DRIVE,
                admission: Mutex::new(()),
            }),
        );
        *self.ai_drive.lock_or_recover() = Some(route);
        Ok(())
    }

    /// The packaged `ai-drive` route for driven turns, once [`Self::register_ai_drive_bundle`]
    /// found one (HS2-FDNC72).
    pub(crate) fn ai_drive_route(&self) -> Option<hotsheet_aitools::ai_drive_plugin::AiDriveRoute> {
        self.ai_drive.lock_or_recover().clone()
    }

    /// HS2-4JVJEV: register the packaged `notifiers` plugin in `root` on the server's
    /// lifetime supervisor, and list it with the packaged first-party plugins. Registering
    /// grants nothing: a built-in notifier delivers through it only while it matches an
    /// approval.
    pub(crate) fn register_notifier_bundle(&self, root: &Path) -> Result<(), String> {
        let route =
            hotsheet_notify::notifier_plugin::NotifierRoute::shared(Arc::clone(&self.host), root)?;
        let dir = hotsheet_plugin_host::manifest::packaged_notifier_dir(root)?;
        self.packaged.lock_or_recover().insert(
            route.plugin_id().to_owned(),
            Arc::new(Packaged {
                dir,
                capability: NOTIFIER,
                admission: Mutex::new(()),
            }),
        );
        *self.notifiers.lock_or_recover() = Some(route);
        Ok(())
    }

    /// The packaged `notifiers` route for notification delivery, once
    /// [`Self::register_notifier_bundle`] found one (HS2-4JVJEV).
    pub(crate) fn notifier_route(&self) -> Option<hotsheet_notify::notifier_plugin::NotifierRoute> {
        self.notifiers.lock_or_recover().clone()
    }

    /// HS2-EPAEFN: register the packaged `claim-backends` bridge in `root` on the server's
    /// lifetime supervisor, list it with the packaged first-party plugins, and make it the
    /// route of every external claim backend this process builds for `home`. Registering
    /// grants nothing: an operation runs through the bridge only while it matches an
    /// approval, and in process otherwise.
    pub(crate) fn register_claim_backend_bundle(
        &self,
        root: &Path,
        home: &Path,
    ) -> Result<(), String> {
        let route = hotsheet_resource_claims::external::ClaimBackendRoute::shared(
            Arc::clone(&self.host),
            root,
        )?;
        let dir = hotsheet_plugin_host::manifest::packaged_claim_backend_dir(root)?;
        self.packaged.lock_or_recover().insert(
            route.plugin_id().to_owned(),
            Arc::new(Packaged {
                dir,
                capability: CLAIM_BACKEND,
                admission: Mutex::new(()),
            }),
        );
        hotsheet_resource_claims::external::install_lifetime_route(home, &route);
        *self.claim_backends.lock_or_recover() = Some(route);
        Ok(())
    }

    /// The packaged `claim-backends` route, once [`Self::register_claim_backend_bundle`]
    /// found one (HS2-EPAEFN).
    pub(crate) fn claim_backend_route(
        &self,
    ) -> Option<hotsheet_resource_claims::external::ClaimBackendRoute> {
        self.claim_backends.lock_or_recover().clone()
    }

    pub(crate) fn packaged(&self, id: &str) -> Option<Arc<Packaged>> {
        self.packaged.lock_or_recover().get(id).cloned()
    }

    pub(crate) fn admit_packaged(&self, id: &str, package: &Packaged) -> Option<String> {
        // HS2-FDNC72: only a packaged ticket source serves provider connections.
        if package.capability != TICKET_SOURCE {
            return None;
        }
        let approved = self
            .host
            .trust_store()
            .approval(id)
            .ok()
            .flatten()
            .filter(|approved| {
                self.read_package(id, &package.dir, Some(package.capability))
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
            return self.read_package(id, &packaged.dir, Some(packaged.capability));
        }
        let root = canonicalize(&self.local_root).ok()?;
        self.read_package(id, &root.join(id), None)
    }

    /// `packaged` is the capability a packaged first-party manifest must declare alone.
    fn read_package(&self, id: &str, dir: &Path, packaged: Option<&str>) -> Option<Package> {
        if !hotsheet_plugin_host::manifest::is_valid_plugin_id(id)
            || canonicalize(dir).ok().as_deref() != Some(dir)
        {
            return None;
        }
        hotsheet_plugin_host::code_plugin::validate_package_files(dir).ok()?;
        let manifest = CodePluginManifest::load(dir).ok()?;
        if manifest.id != id || packaged.is_some_and(|only| manifest.capabilities != [only]) {
            return None;
        }
        let executable = manifest.resolve_program(dir).ok()?;
        if canonicalize(&executable).ok().as_ref() != Some(&executable) {
            return None;
        }
        Some(Package {
            dir: dir.to_owned(),
            manifest,
            packaged: packaged.is_some(),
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

    /// `accept_new_signer` is the person's explicit re-consent to a signer other than the
    /// pinned one (HS2-A14SKY).
    pub(crate) fn trust(
        &self,
        package: &Package,
        digest: &str,
        accept_new_signer: bool,
    ) -> Result<(), TrustError> {
        let id = &package.manifest.id;
        let packaged = self.packaged(id);
        let _admission = packaged.as_ref().map(|package| package.admission());
        let store = self.host.trust_store();
        let same_revision = store
            .approval(id)?
            .is_some_and(|entry| entry.digest == digest);
        store.approve_consented(id, &package.dir, digest, accept_new_signer)?;
        let packaged_ticket_source = packaged
            .as_ref()
            .is_some_and(|packaged| packaged.capability == TICKET_SOURCE);
        if package.packaged && packaged_ticket_source {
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
        // HS2-A14SKY: the isolated home below knows no revocations, so the machine's
        // signer checks run first.
        self.host.trust_store().check(id, &package.dir)?;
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
