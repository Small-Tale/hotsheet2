//! Store hosting: index + watcher setup, project unhost sweeps, instance discovery
//! registration, and configured-store startup (HS2-YMG48C split from lib.rs).

use crate::api_error::ApiError;
use crate::multistore::StoreEntry;
use crate::routes::checkouts::prewarm_corrupt_tickets;
use crate::routes::store_scoped::run_unhost_sweeper;
use crate::watcher::{
    WatchTarget, registered_watcher_backend, same_path, spawn_repository_watcher, spawn_watcher_for,
};
use crate::{AppState, InstanceMeta, lifecycle, multistore, presence};
use axum::http::StatusCode;
use hotsheet_index::Index;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::ProviderIdentity;
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Preserve hosting's metadata-conflict response when validation happens during open.
pub(crate) fn store_open_error(error: hotsheet_ticketing::StoreError) -> ApiError {
    // HS2-3XH76F: missing stores are bad requests; unsupported or invalid metadata
    // previously reached host_store's 409 guard and must keep that contract.
    let status = if matches!(error, hotsheet_ticketing::StoreError::NotAStore(_)) {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::CONFLICT
    };
    ApiError::new(status, error.to_string())
}

impl AppState {
    /// Attach an authenticated rule vault only to a registered checkout identity.
    /// A ticket store may be shared by several checkouts, so store paths must never
    /// select this vault or inherit its grants.
    pub(crate) fn register_checkout_permission_rules(&self, identity: &str) -> bool {
        let Some(id) = identity.strip_prefix("checkout:") else {
            return false;
        };
        let Ok(checkout) = self.checkout_registry.describe(id) else {
            return false;
        };
        if checkout.permission_identity() != identity {
            return false;
        }
        let legacy = self
            .permission_rule_paths
            .lock_or_recover()
            .get("")
            .cloned();
        let Some(legacy) = legacy else {
            return false;
        };
        // Checkout registration must not create the legacy vault. If that vault
        // was lost after its rules were loaded, only restoring its original
        // authenticated file may unlock those rules (HS2-6HEH2K).
        let path = legacy.with_file_name(format!("checkout-{id}.json"));
        let existing = checkout.permission_vault_registered || path.is_file();
        if checkout.permission_vault_registered && !path.is_file() {
            tracing::warn!(checkout = %id, "registered checkout permission vault missing; restore its original file to recover permissions");
            self.permissions.drop_durable_rules_for_project(identity);
            return false;
        }
        if self
            .checkout_registry
            .mark_permission_vault_registered(id)
            .is_err()
        {
            self.permissions.drop_durable_rules_for_project(identity);
            return false;
        }
        if !existing && hotsheet_aitools::ensure_permission_rules_file(&path).is_err() {
            self.permissions.drop_durable_rules_for_project(identity);
            return false;
        }
        let loaded = if existing {
            hotsheet_aitools::load_existing_permission_rules_with_key(&path)
        } else {
            hotsheet_aitools::load_permission_rules_with_key(&path)
        };
        let Ok((key, rules)) = loaded else {
            tracing::warn!(checkout = %id, "checkout permission vault unavailable");
            self.permissions.drop_durable_rules_for_project(identity);
            return false;
        };
        let rules = rules
            .into_iter()
            .filter(|rule| rule.project == identity)
            .collect();
        self.permissions.add_project_rules(identity, key, rules);
        self.permission_rule_paths
            .lock_or_recover()
            .insert(identity.to_owned(), path);
        true
    }

    /// Host a store: build its index (file-backed when persisting, else in-memory),
    /// register it, and spawn its fs-watcher. Idempotent by store id — returns whether it
    /// was newly added. Shared by `POST /stores` and startup discovery.
    pub(crate) fn host_store(&self, store: FsStore) -> Result<bool, ApiError> {
        self.host_store_with_permission_loading(store, false)
    }

    fn host_store_with_permission_loading(
        &self,
        store: FsStore,
        defer_permission_rules: bool,
    ) -> Result<bool, ApiError> {
        let store = store.with_deferred_push().with_background_autocommit();
        // Validate the store boundary before registering an index, watcher, or discovery
        // file. Otherwise an older server can appear to accept a newer store and fail only
        // when its first ticket mutation reaches the writer.
        store
            .metadata()
            .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
        let id = multistore::store_url_id(&store);
        let initialization = self.host.initialization_lock(&id);
        let _initializing = initialization.lock_or_recover();
        if self.host.contains(&id) {
            // HS2-7CS248: registration can survive a failed startup while the store is gone.
            // Reuse the validated entry after it returns. The server owns the primary watcher.
            if !self
                .watchers
                .with_lock(|watchers| watchers.contains_key(&id))
                && let Some(entry) = self.host.get(&id)
                && !Arc::ptr_eq(&entry.index, &self.index)
            {
                self.start_registered_store_watcher(&id, entry);
            }
            return Ok(false);
        }
        // HS2-726EXJ: every hosted store is a ticket source and must be an owned or
        // designated Git store. Checked once when hosting begins, not per request.
        hotsheet_ticketing::store_git::admit_store(
            store.root(),
            hotsheet_ticketing::store_git::StoreRole::TicketSource,
        )
        .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.to_string()))?;
        // HS2-9TV6A2: a store opened here (cloned elsewhere, linked, or never set up by
        // `init`) gets the semantic merge driver in this checkout's local Git state.
        let driver = hotsheet_ticketing::merge_driver::ensure_registered(store.root(), None);
        if driver == hotsheet_ticketing::merge_driver::MergeDriverStatus::Repaired {
            tracing::info!(store = %store.root().display(), "registered the semantic ticket merge driver");
        }
        // HS2-WNPX98: Git carries this checkout's store files byte for byte.
        if let hotsheet_ticketing::line_endings::LineEndingStatus::Repaired { repaired } =
            hotsheet_ticketing::line_endings::ensure_pinned(store.root())
        {
            tracing::info!(store = %store.root().display(), repaired, "pinned the store's line endings");
        }
        let index = if self.persist_indexes {
            let path = multistore::index_path_for(&self.machine_home, &store)
                .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            Index::open_reconciled(&path, &store)?
        } else {
            let ix = Index::open_in_memory(store.root().display().to_string())?;
            ix.rebuild_from_store(&store)?;
            ix
        };
        let entry = StoreEntry {
            instance_id: store
                .metadata()
                .ok()
                .and_then(|metadata| metadata.instance_id),
            store: store.clone(),
            index: Arc::new(Mutex::new(index)),
            corrupt: Arc::default(),
            claims: Arc::default(),
            freshness: Arc::default(),
        };
        self.host.register(entry.clone());
        prewarm_corrupt_tickets(entry.clone());
        // HS2-5TE2TG: a delivery journaled before a restart is recorded once its store is hosted.
        {
            let state = self.clone();
            let hosted = entry.clone();
            let spawned = std::thread::Builder::new()
                .name("feedback-journal-reconcile".into())
                .spawn(move || {
                    crate::routes::feedback_session::reconcile_hosted_store(&state, &hosted);
                });
            // HS2-536K1P: the journal stays on disk for the next hosting; say why it waits.
            if let Err(error) = spawned {
                tracing::warn!(%error, "feedback journal reconcile thread did not start");
            }
        }
        let project = store.root().display().to_string();
        let rule_path = {
            let paths = self.permission_rule_paths.lock_or_recover();
            (!paths.is_empty() && !paths.contains_key(&project))
                .then(|| {
                    paths
                        .values()
                        .next()
                        .and_then(|path| path.parent().map(FsPath::to_path_buf))
                })
                .flatten()
                .map(|directory| directory.join(format!("{id}.json")))
        };
        if let Some(path) = rule_path {
            if !defer_permission_rules
                && let Ok((key, rules)) = hotsheet_aitools::load_permission_rules_with_key(&path)
            {
                let rules = rules
                    .into_iter()
                    .map(|mut rule| {
                        rule.project = project.clone();
                        rule
                    })
                    .collect();
                self.permissions.add_project_rules(&project, key, rules);
            }
            self.permission_rule_paths
                .lock_or_recover()
                .insert(project, path);
        }
        self.start_registered_store_watcher(&id, entry);
        // Advertise the newly-hosted store for discovery (real run only; a no-op in tests).
        self.register_store_instance(store.root());
        Ok(true)
    }

    /// Start a watcher while holding the source's initialization lock.
    fn start_registered_store_watcher(&self, id: &str, entry: StoreEntry) {
        let store_root = entry.store.root().to_path_buf();
        match spawn_watcher_for(
            WatchTarget {
                entry,
                store_id: id.to_owned(),
                host: self.host.clone(),
                local_write_hashes: self.local_write_hashes.clone(),
                external_announcements: self.external_announcements.clone(),
                events: self.events.clone(),
                event_log: self.event_log.clone(),
                checkout_registry: self.checkout_registry.clone(),
                index_repairs: self.index_repairs.clone(),
                worklist_refresher: self.worklist_refresher.clone(),
            },
            registered_watcher_backend(),
        ) {
            Ok(handle) => {
                let mut watchers = self.watchers.lock_or_recover();
                // Unhosting removes the entry before taking this lock to drop its watcher.
                if self.host.contains(id) {
                    watchers.insert(id.to_owned(), handle);
                }
            }
            Err(e) => {
                tracing::warn!(store = %store_root.display(), error = %e, "store watcher failed to start")
            }
        }
    }

    /// HS2-GMYHNT: ask the checkout's repository monitor, if one runs, to compare once more,
    /// because a client just asked about the checkout. Never blocks on the monitor.
    pub(crate) fn catch_up_checkout_repository(&self, checkout_id: &str) {
        if let Some(watch) = self.repository_watchers.lock_or_recover().get(checkout_id) {
            watch.request_catch_up();
        }
    }

    pub(crate) fn watch_checkout_repository(
        &self,
        checkout: &hotsheet_ticketing::checkouts::Checkout,
    ) {
        let mut watchers = self.repository_watchers.lock_or_recover();
        let current = watchers.get(&checkout.id);
        if current.is_some_and(|watch| watch.watches_git) {
            return;
        }
        let root = std::path::PathBuf::from(&checkout.root);
        use hotsheet_ticketing::repository_status::{RepositoryStatusError, snapshot};
        let has_repository = match snapshot(&root) {
            Ok(_) => true,
            Err(RepositoryStatusError::NotRepository) => false,
            Err(_) => return,
        };
        if !has_repository && current.is_some() {
            return;
        }
        // A checkout can acquire Git between opens. Both monitors share the effective
        // settings snapshot until the old folder monitor stops (HS2-ZAF8AV).
        let milestone_settings = current.and_then(|watch| watch.milestone_settings.clone());
        // HS2-D4QM8V: and the registry listings already observed, so neither a hosted write
        // nor the new monitor announces a state the other already did.
        let registries = current.map(|watch| watch.registries.clone());
        match spawn_repository_watcher(
            checkout,
            self.events.clone(),
            self.event_log.clone(),
            has_repository,
            milestone_settings,
            registries.unwrap_or_default(),
        ) {
            Ok(handle) => {
                watchers.insert(checkout.id.clone(), handle);
            }
            Err(error) => tracing::warn!(
                checkout_root = %root.display(),
                %error,
                "repository watcher failed to start"
            ),
        }
    }

    /// The hosted entry for a checkout's git source, hosting it again when an earlier sweep
    /// unhosted it (HS2-ARJ9J1): a client that kept a project open across a long sleep keeps
    /// working without reopening it.
    pub(crate) fn hosted_source(
        &self,
        source: &hotsheet_ticketing::checkouts::TicketSource,
    ) -> Option<StoreEntry> {
        if let Some(entry) = self.host.get(&source.connection_id) {
            return Some(entry);
        }
        if source.is_external_provider() {
            return None;
        }
        let store = FsStore::open(&source.locator).ok()?;
        self.host_project_store(store).ok()?;
        self.host.get(&source.connection_id)
    }

    /// Host a store for an open project, making it eligible to be unhosted once no open
    /// checkout references it (HS2-ARJ9J1).
    pub(crate) fn host_project_store(&self, store: FsStore) -> Result<bool, ApiError> {
        let id = multistore::store_url_id(&store);
        let pinned = self.host.contains(&id) && !self.is_project_hosted(&id);
        let added = self.host_store(store)?;
        if !pinned {
            self.project_hosted.lock_or_recover().insert(id);
        }
        self.request_unhost_sweep(presence::POLL_RECONNECT_GAP + presence::UNHOST_GRACE);
        Ok(added)
    }

    fn is_project_hosted(&self, id: &str) -> bool {
        self.project_hosted.with_lock(|hosted| hosted.contains(id))
    }

    /// Stop hosting a project store: its index, watcher, discovery file and writer lock go,
    /// and the next open or checkout request hosts it again (HS2-ARJ9J1).
    pub(crate) fn unhost_store(&self, id: &str) {
        if !self.project_hosted.lock_or_recover().remove(id) {
            return;
        }
        let Some(entry) = self.host.unregister(id) else {
            return;
        };
        let root = entry.store.root().display().to_string();
        let watcher = self.watchers.with_lock(|w| w.remove(id));
        let guard = self.instance_guards.with_lock(|g| g.remove(&root));
        let lock = self.writer_locks.with_lock(|w| w.remove(&root));
        // Stop the watcher and release the files outside every lock.
        drop((watcher, guard, lock));
        tracing::info!(store = %root, "unhosted store: no open project references it");
    }

    /// Ask for an unhost sweep `delay` from now; an earlier pending request wins.
    pub(crate) fn request_unhost_sweep(&self, delay: Duration) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let at = tokio::time::Instant::now() + delay;
        {
            let mut due = self.unhost_sweep.due.lock_or_recover();
            if due.is_some_and(|current| current <= at) {
                return;
            }
            *due = Some(at);
        }
        self.unhost_sweep.wake.notify_one();
        if !self
            .unhost_sweep
            .started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let state = self.clone();
            runtime.spawn(async move { run_unhost_sweeper(state).await });
        }
    }

    /// Record the machine server's coordinates (URL + start time; a real run, after bind)
    /// and register a discovery instance file for **every** already-hosted store, so a
    /// client asking "who serves project X?" finds this one machine server for each project
    /// it hosts (HS2-87 topology A). Runtime `POST /stores` additions register via
    /// [`Self::host_store`]. No-op'd in tests (they never call this).
    pub fn publish_instances(&self, url: String, started_at: String) {
        {
            let mut m = self.instance.lock_or_recover();
            *m = Some(InstanceMeta {
                url,
                secret: self.secret.clone(),
                started_at,
                // Only the embedded revision: `status()` would hash the whole source tree of
                // a local build between bind and the instance record, which held back
                // discovery by seconds on loaded macOS runners (HS2-JP6ENC).
                build_revision: self.source_revision.build_revision().map(str::to_owned),
                executable: self.executable(),
                launcher: self.launcher(),
                remote_url: self.remote_listener_url(),
            });
        }
        for (_, root) in self.host.locations() {
            self.register_store_instance(&root);
        }
    }

    /// Write the discovery instance file for one hosted store (if instance publishing is
    /// on), retaining its guard so the file is removed on shutdown.
    fn register_store_instance(&self, store_path: &FsPath) {
        let Some(meta) = self.instance.with_lock(|m| m.clone()) else {
            return; // not a published (real) run — nothing to register
        };
        let index_path = if self.persist_indexes {
            FsStore::open(store_path)
                .ok()
                .and_then(|s| multistore::index_path_for(&self.machine_home, &s).ok())
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        } else {
            "(in-memory)".into()
        };
        let info = lifecycle::InstanceInfo {
            pid: std::process::id(),
            url: meta.url,
            secret: meta.secret,
            store_path: store_path.display().to_string(),
            index_path,
            started_at: meta.started_at,
            build_revision: meta.build_revision,
            executable: meta.executable,
            launcher: Some(meta.launcher),
            anchor: Some(self.store.root().display().to_string()),
            remote_url: meta.remote_url,
        };
        // Hold this store's index-writer lock too, so a second machine server can't
        // double-write its index (HS2-AYCA1W). The primary store's lock is already held by
        // the server binary (main.rs), so skip it here. A lock held by another *live* server
        // is logged, not fatal — the discovery instance file (above) already steers clients
        // to a single server; this is belt-and-suspenders against a stray duplicate.
        let is_primary = same_path(store_path, self.store.root());
        let instances = self.instance_registry();
        // HS2-JFE7JJ: a store another live server is anchored on stays that server's. Its
        // clients (and the terminals it launched) find it by this record; hosting the
        // store here as well must not redirect them, and this server's guard must not
        // own the file.
        if !is_primary
            && let Some(owner) = instances.find_instance(store_path)
            && owner.pid != std::process::id()
            && owner.anchored_on(store_path)
        {
            tracing::info!(
                store = %store_path.display(),
                owner_pid = owner.pid,
                "store is anchored on another live server; its instance record is left as is"
            );
            return;
        }
        if !is_primary {
            match instances.acquire_writer_lock(store_path) {
                Ok(lock) => {
                    let mut w = self.writer_locks.lock_or_recover();
                    w.insert(store_path.display().to_string(), lock);
                }
                Err(lifecycle::LockError::Held(pid)) => tracing::warn!(
                    "warning: store {} is also index-write-locked by live server pid {pid} \
                     — index writes may collide",
                    store_path.display()
                ),
                Err(e) => tracing::warn!("writer lock for {} failed: {e}", store_path.display()),
            }
        }
        match instances.register_instance(&info, store_path) {
            Ok(guard) => {
                let mut g = self.instance_guards.lock_or_recover();
                g.insert(store_path.display().to_string(), guard);
            }
            Err(e) => tracing::warn!(
                store = %store_path.display(),
                error = %e,
                "instance registration failed"
            ),
        }
    }

    /// Auto-host the stores listed in `${HOTSHEET_HOME}/stores.json` (HS2-87 startup
    /// discovery). A path that isn't a store is logged and skipped — one bad entry never
    /// stops the server. Returns how many were newly hosted.
    pub fn host_configured_stores(&self) -> usize {
        self.host_configured_stores_with_permission_loading(false)
    }

    /// Register configured stores before the server binds, leaving their vault
    /// reads to the post-bind loader (HS2-Q7R2RM).
    pub fn host_configured_stores_deferred(&self) -> usize {
        self.host_configured_stores_with_permission_loading(true)
    }

    fn host_configured_stores_with_permission_loading(
        &self,
        defer_permission_rules: bool,
    ) -> usize {
        let mut hosted = 0;
        for path in multistore::configured_store_paths(&self.machine_home) {
            match FsStore::open(&path) {
                Ok(store) => match self
                    .host_store_with_permission_loading(store, defer_permission_rules)
                {
                    Ok(true) => hosted += 1,
                    Ok(false) => {}
                    Err(e) => tracing::warn!("could not host {}: {}", path.display(), e.message),
                },
                Err(e) => tracing::warn!("configured store {} skipped: {e}", path.display()),
            }
        }
        hosted
    }
}
