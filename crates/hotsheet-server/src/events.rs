//! Change-event publication: the long-poll ring, live bus, and index-maintaining
//! write notifications (`emit`, `changed_many_in`, `removed_in`).

use crate::multistore::StoreEntry;
use crate::routes::checkouts::regenerate_checkout_worklist_indexed;
use crate::watcher::{ObservedRegistry, same_path};
use crate::{AppState, client_drive, multistore, turn_stream};
use hotsheet_index::{Index, IndexError, hash_bytes};
use hotsheet_model::{Ticket, Ulid, parse_file, to_file_string};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::groups::git_sync::{self, RegistryKind, RegistrySyncState};
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path as FsPath;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// The queue of tickets whose index write failed (HS2-JD7TK0), shared by the server's
/// write path and every store watcher so either can retry it (HS2-5BAEX9).
#[derive(Clone, Default)]
pub(crate) struct IndexRepairs {
    pending: Arc<Mutex<HashSet<(String, Ulid)>>>,
    /// Test-only fault injection: the next N index writes fail.
    #[cfg(test)]
    faults: Arc<AtomicUsize>,
}

impl IndexRepairs {
    #[cfg(test)]
    fn take_fault(&self) -> bool {
        let mut remaining = self.faults.load(Ordering::SeqCst);
        while let Some(next) = remaining.checked_sub(1) {
            match self.faults.compare_exchange_weak(
                remaining,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return true,
                Err(actual) => remaining = actual,
            }
        }
        false
    }

    /// Run one index write, mapping a SQLite failure to its message.
    fn write(
        &self,
        entry: &StoreEntry,
        write: impl FnOnce(&Index) -> Result<(), IndexError>,
    ) -> Result<(), String> {
        #[cfg(test)]
        if self.take_fault() {
            return Err("injected index write fault".into());
        }
        let index = entry.index.lock_or_recover();
        write(&index).map_err(|error| error.to_string())
    }

    /// Publish the transition under the same index lock that observes and updates it.
    /// The watcher and server cannot both claim a move or see its new row before it is queued.
    pub(crate) fn upsert_and_publish(
        &self,
        entry: &StoreEntry,
        store_id: &str,
        ticket: &Ticket,
        path: &str,
        hash: &str,
        publish: impl FnOnce(Option<MilestoneChange>, bool),
    ) {
        let mut publish = Some(publish);
        let mut transition = None;
        let result = self.write(entry, |index| {
            let previous = index.milestone_id(&ticket.id).ok().flatten();
            transition = MilestoneChange::between(previous, ticket.milestone.clone());
            index.upsert(ticket, path, hash)?;
            publish.take().expect("publish this write once")(transition.take(), true);
            Ok(())
        });
        if let Err(error) = result {
            self.schedule(store_id, ticket.id, &error);
            entry.freshness.set_repairs_pending(true);
            publish.expect("publish the unreconciled write")(transition, false);
        }
    }

    /// Log a failed index write and queue that ticket for re-indexing from its file.
    fn schedule(&self, store_id: &str, id: Ulid, error: &str) {
        tracing::warn!(ticket = %id, store = store_id, error, "index write failed; scheduled repair");
        self.pending
            .lock_or_recover()
            .insert((store_id.to_string(), id));
    }

    /// Run an index write; a failure is logged and queued for repair.
    pub(crate) fn write_or_schedule(
        &self,
        entry: &StoreEntry,
        store_id: &str,
        id: Ulid,
        write: impl FnOnce(&Index) -> Result<(), IndexError>,
    ) -> bool {
        match self.write(entry, write) {
            Ok(()) => true,
            Err(error) => {
                self.schedule(store_id, id, &error);
                // The index no longer reflects this ticket: a slug miss must walk until
                // the repair lands (HS2-3R0C6G).
                entry.freshness.set_repairs_pending(true);
                false
            }
        }
    }

    /// Whether any repair is queued for `store_id`.
    pub(crate) fn has_pending(&self, store_id: &str) -> bool {
        self.pending
            .with_lock(|pending| pending.iter().any(|(store, _)| store == store_id))
    }

    #[cfg(test)]
    fn contains(&self, store_id: &str, id: Ulid) -> bool {
        self.pending
            .lock_or_recover()
            .contains(&(store_id.to_string(), id))
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.pending.lock_or_recover().is_empty()
    }

    /// Re-index every queued ticket of `entry` from its current file (or drop its row
    /// when the file is gone). A still-failing repair stays queued. Returns whether any
    /// repair for this store remains queued.
    pub(crate) fn repair(&self, entry: &StoreEntry, store_id: &str) -> bool {
        let queued: Vec<Ulid> = self.pending.with_lock(|pending| {
            let ids = pending
                .iter()
                .filter(|(store, _)| store == store_id)
                .map(|(_, id)| *id)
                .collect::<Vec<_>>();
            for id in &ids {
                pending.remove(&(store_id.to_string(), *id));
            }
            ids
        });
        for id in queued {
            let path = entry.store.ticket_path(&id);
            let result = match std::fs::read(&path) {
                Ok(bytes) => match parse_file(&String::from_utf8_lossy(&bytes)) {
                    Ok(ticket) => {
                        let hash = hash_bytes(&bytes);
                        let path = path.display().to_string();
                        self.write(entry, |index| index.upsert(&ticket, &path, &hash))
                    }
                    // A corrupt file is the watcher's recovery path, not an index fault.
                    Err(_) => Ok(()),
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    self.write(entry, |index| index.delete(&id))
                }
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = result {
                self.schedule(store_id, id, &error);
            }
        }
        let still = self.has_pending(store_id);
        entry.freshness.set_repairs_pending(still);
        still
    }
}

/// Regenerate every checkout worklist that links `store_root`, logging failures.
pub(crate) fn regenerate_store_worklists(
    registry: &hotsheet_ticketing::checkouts::CheckoutRegistry,
    host: &multistore::StoreHost,
    store_root: &FsPath,
) {
    let Ok(checkouts) = registry.list() else {
        return;
    };
    for checkout in checkouts.into_iter().filter(|checkout| {
        checkout
            .stores
            .iter()
            .any(|root| same_path(FsPath::new(root), store_root))
    }) {
        if let Err(error) = regenerate_checkout_worklist_indexed(host, &checkout) {
            tracing::warn!(checkout_root = %checkout.root, %error, "worklist regenerate failed");
        }
    }
}

/// Bounded backoff for the watcher's background index-repair retry (HS2-5BAEX9).
pub(crate) const INDEX_REPAIR_RETRY_MIN: Duration = Duration::from_secs(1);
const INDEX_REPAIR_RETRY_MAX: Duration = Duration::from_secs(60);

/// The next retry delay after a background repair attempt: reset once the queue drains,
/// otherwise double up to [`INDEX_REPAIR_RETRY_MAX`].
pub(crate) fn next_index_repair_delay(current: Duration, still_pending: bool) -> Duration {
    if still_pending {
        (current * 2).min(INDEX_REPAIR_RETRY_MAX)
    } else {
        INDEX_REPAIR_RETRY_MIN
    }
}

/// A position in the change ring: the server run (`epoch`) and the last recorded event's cursor.
/// A checkout-scoped tickets channel names the position its `welcome` and poll replies were served
/// at, so a ticket read stamped below it can be reconciled from the channel (HS2-X5ARXN).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ChangeRingPosition {
    pub(crate) epoch: String,
    pub(crate) cursor: u64,
}

/// Response header carrying the change cursor a request was served at (HS2-SQKJYG).
pub(crate) const CHANGE_CURSOR_HEADER: &str = "x-hotsheet-change-cursor";

/// Stamp each authenticated response with the long-poll cursor read before its handler ran
/// (HS2-SQKJYG). A change after that cursor may be missing from the response, so a client that
/// read tickets at cursor `n` and handshook its change stream at a later cursor replays
/// `since=n` for exactly the changes its read may not include, instead of reading again.
///
/// The header is also named in `Access-Control-Expose-Headers` (HS2-M0EWHK), so a browser
/// client that reaches the server cross-origin, where some layer grants that origin access,
/// can read the stamp. Exposing a header grants no access by itself: without an
/// `Access-Control-Allow-Origin` grant the browser still refuses the whole response. The
/// value is appended so any exposure a route or later CORS layer sets is kept.
pub(crate) async fn stamp_change_cursor(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let cursor = state.event_cursor();
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(CHANGE_CURSOR_HEADER, axum::http::HeaderValue::from(cursor));
    headers.append(
        axum::http::header::ACCESS_CONTROL_EXPOSE_HEADERS,
        axum::http::HeaderValue::from_static(CHANGE_CURSOR_HEADER),
    );
    response
}

impl AppState {
    pub(crate) fn emit(&self, event: ChangeEvent) {
        emit_change(&self.event_log, &self.events, event);
    }

    /// The current long-poll cursor (the last emitted event's seq; 0 if none).
    pub(crate) fn event_cursor(&self) -> u64 {
        self.event_log.with_lock(|l| l.seq)
    }

    /// Run `read` while no change can be recorded, and name the change ring's position at that
    /// moment (HS2-X5ARXN). The ring mirrors each event onto its real-time channel inside this same
    /// lock, so a channel read made by `read` holds every recorded event up to the position and none
    /// after it. Lock order: the change ring, then a channel hub, as `EventLog::push` takes them.
    pub(crate) fn at_change_ring<R>(&self, read: impl FnOnce() -> R) -> (ChangeRingPosition, R) {
        self.event_log.with_lock(|log| {
            (
                ChangeRingPosition {
                    epoch: self.change_epoch.to_string(),
                    cursor: log.seq,
                },
                read(),
            )
        })
    }

    /// The change ring's epoch, which mirrored channel events and ring replays name.
    pub(crate) fn change_ring_epoch(&self) -> String {
        self.change_epoch.to_string()
    }

    /// Re-index every queued ticket of `entry` from its current file.
    fn repair_pending_index_rows(&self, entry: &StoreEntry, store_id: &str) {
        self.index_repairs.repair(entry, store_id);
    }

    /// Reindex a ticket the server just wrote into `entry`'s index, then broadcast a
    /// change tagged with the store it happened in. The index now carries the file's
    /// hash, so the watcher sees "no change" and won't re-emit.
    pub(crate) fn changed_in(&self, entry: &StoreEntry, kind: &str, t: &Ticket) {
        // The phase timings only feed request-performance reporting for batches.
        let _ = self.changed_many_in(entry, kind, std::slice::from_ref(t));
    }

    /// Publish a batch after every file has been written. Rebuild each affected checkout
    /// worklist once instead of once per ticket.
    pub(crate) fn changed_many_in(
        &self,
        entry: &StoreEntry,
        kind: &str,
        tickets: &[Ticket],
    ) -> [Duration; 3] {
        let store_id = multistore::store_url_id(&entry.store);
        self.repair_pending_index_rows(entry, &store_id);
        let mut index_time = Duration::ZERO;
        let mut event_time = Duration::ZERO;
        for t in tickets {
            let text = to_file_string(t);
            let path = entry.store.ticket_path(&t.id).display().to_string();
            let hash = hash_bytes(text.as_bytes());
            let index_started = Instant::now();
            self.index_repairs.upsert_and_publish(
                entry,
                &store_id,
                t,
                &path,
                &hash,
                |milestone, indexed| {
                    index_time += index_started.elapsed();
                    // A failed index write leaves its echo free to re-index the file (HS2-JD7TK0).
                    if indexed {
                        let mut writes = self.local_write_hashes.lock_or_recover();
                        writes.insert(
                            (store_id.clone(), t.id.to_string(), hash.clone()),
                            std::time::Instant::now(),
                        );
                    }
                    let event_started = Instant::now();
                    self.emit(ChangeEvent {
                        live: None,
                        cursor: None,
                        store: store_id.clone(),
                        kind: kind.to_string(),
                        id: t.id.to_string(),
                        slug: t.slug.clone(),
                        message: None,
                        activity: None,
                        assignment: None,
                        turn: None,
                        milestone,
                    });
                    event_time += event_started.elapsed();
                },
            );
        }
        // The stream owes this write an echo: prove it current, or bridge the store while
        // it lags, so external writes stay visible too (HS2-P702Y8). Never blocks.
        entry.freshness.request_verification_if_stale();
        let worklist_started = Instant::now();
        self.schedule_store_worklists(entry);
        let worklist_time = worklist_started.elapsed();
        // A write is worth pushing promptly — wake the background sync loop (HS2-731C2X).
        self.kick_sync();
        [index_time, event_time, worklist_time]
    }

    /// Remove a hard-purged ticket from the live index and publish one deletion event.
    /// The empty hash marker suppresses the filesystem watcher's echo of this local write.
    pub(crate) fn removed_in(&self, entry: &StoreEntry, ticket: &Ticket) {
        let store_id = multistore::store_url_id(&entry.store);
        self.repair_pending_index_rows(entry, &store_id);
        // HS2-5WD1NP: a failed delete is queued for repair and marks repairs pending, as
        // a failed upsert does, so the index does not report itself in sync while the
        // purged ticket's row is still there.
        if self
            .index_repairs
            .write_or_schedule(entry, &store_id, ticket.id, |index| {
                index.delete(&ticket.id)
            })
        {
            let mut writes = self.local_write_hashes.lock_or_recover();
            writes.insert(
                (store_id.clone(), ticket.id.to_string(), String::new()),
                std::time::Instant::now(),
            );
        }
        self.emit(ChangeEvent {
            live: None,
            cursor: None,
            store: store_id,
            kind: "deleted".into(),
            id: ticket.id.to_string(),
            slug: ticket.slug.clone(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        });
        entry.freshness.request_verification_if_stale();
        self.schedule_store_worklists(entry);
        self.kick_sync();
    }

    /// Queue a refresh of every checkout worklist that consumes `entry`'s store. The
    /// refresher runs it on its background worker after a short debounce, coalescing a
    /// burst of writes into one regeneration per store (HS2-Z99TJN); the write request
    /// never waits for it.
    fn schedule_store_worklists(&self, entry: &StoreEntry) {
        let registry = self.checkout_registry.clone();
        let host = self.host.clone();
        let store_root = entry.store.root().to_path_buf();
        self.worklist_refresher
            .request(store_root.clone(), move || {
                regenerate_store_worklists(&registry, &host, &store_root);
            });
    }

    /// Wait for queued worklist refreshes to finish (tests and orderly shutdown).
    pub fn wait_for_worklists(&self, timeout: Duration) -> bool {
        self.worklist_refresher.wait_idle(timeout)
    }

    /// Tell clients that the sync health of the ticket store at `store_root` changed state
    /// (HS2-ADHFKZ): one replayable `ticket_store_sync` event per checkout that links the
    /// store (`id` = checkout id, `slug` = the new state), so an open client reloads that
    /// project's sync health without polling. Carries no reason text or paths.
    pub fn announce_ticket_store_sync(
        &self,
        store_id: &str,
        store_root: &FsPath,
        state: hotsheet_ticketing::sync_health::SyncState,
    ) {
        let Ok(checkouts) = self.checkout_registry.list() else {
            return;
        };
        for checkout in checkouts.into_iter().filter(|checkout| {
            checkout
                .stores
                .iter()
                .any(|root| same_path(FsPath::new(root), store_root))
        }) {
            self.emit(ChangeEvent {
                live: None,
                cursor: None,
                store: store_id.into(),
                kind: "ticket_store_sync".into(),
                id: checkout.id,
                slug: state.as_str().into(),
                message: None,
                activity: None,
                assignment: None,
                turn: None,
                milestone: None,
            });
        }
    }

    /// Tell clients that the publication state of the group registry in the code checkout at
    /// `checkout_root` changed (HS2-1CWD0H): one replayable `group_registry_sync` event per
    /// checkout registered at that root (`store` and `id` = checkout id, `slug` = the new
    /// state, or `none` once there is no status), so an open client rereads that project's
    /// group list and its `registry_sync` without polling. Carries no detail text or paths.
    pub fn announce_group_registry_sync(
        &self,
        checkout_root: &FsPath,
        state: Option<RegistrySyncState>,
    ) {
        self.announce_registry_sync(RegistryKind::Groups, checkout_root, state);
    }

    fn announce_registry_sync(
        &self,
        registry: RegistryKind,
        checkout_root: &FsPath,
        state: Option<RegistrySyncState>,
    ) {
        let kind = match registry {
            RegistryKind::Groups => "group_registry_sync",
            RegistryKind::Milestones => "milestone_registry_sync",
        };
        let Ok(checkouts) = self.checkout_registry.list() else {
            return;
        };
        let slug = state.map_or("none", |state| state.as_str());
        for checkout in checkouts
            .into_iter()
            .filter(|checkout| same_path(FsPath::new(&checkout.root), checkout_root))
        {
            self.emit(ChangeEvent {
                live: None,
                cursor: None,
                store: checkout.id.clone(),
                kind: kind.into(),
                id: checkout.id,
                slug: slug.into(),
                message: None,
                activity: None,
                assignment: None,
                turn: None,
                milestone: None,
            });
        }
    }

    /// Tell clients that the group registry of the code checkout at `checkout_root` changed
    /// through this server (HS2-70JS8B): a group created, renamed, merged, ungrouped, or
    /// migrated. One replayable `group_registry_changed` event per checkout registered at that
    /// root, so every open client rereads the group list; a rename changes no ticket and fired
    /// nothing before. Edits from other processes and pulls reach clients through the checkout's
    /// repository watcher, which shares the registry observation, so this write's own file
    /// event is not announced a second time (HS2-D4QM8V). Carries no names or paths.
    pub fn announce_group_registry_changed(&self, checkout_root: &FsPath) {
        self.announce_registry_write(ObservedRegistry::Groups, checkout_root);
    }

    /// Tell clients that the milestone registry of the code checkout at `checkout_root`
    /// changed through this server (HS2-9PYNCN, docs/38 §38.6): a milestone created, edited,
    /// closed, or reopened. One replayable `milestones_changed` event per checkout registered
    /// at that root, so a client holding milestones refetches them once. Edits from other
    /// processes and pulls reach clients through the checkout's repository watcher, which
    /// shares the registry observation (HS2-D4QM8V). Carries no titles or paths.
    pub fn announce_milestones_changed(&self, checkout_root: &FsPath) {
        self.announce_registry_write(ObservedRegistry::Milestones, checkout_root);
    }

    /// The checkouts registered at `checkout_root` (none when the registry is unreadable).
    fn checkouts_at(&self, checkout_root: &FsPath) -> Vec<hotsheet_ticketing::checkouts::Checkout> {
        self.checkout_registry
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|checkout| same_path(FsPath::new(&checkout.root), checkout_root))
            .collect()
    }

    /// HS2-D4QM8V: announce a registry write once per checkout at `checkout_root`. A checkout
    /// with a repository monitor compares the listing with the observation it shares with the
    /// monitor, which stays silent for this write's file event (or already announced it, in
    /// which case this stays silent). Without a monitor the event goes out directly.
    fn announce_registry_write(&self, registry: ObservedRegistry, checkout_root: &FsPath) {
        for checkout in self.checkouts_at(checkout_root) {
            let observed = self.repository_watchers.with_lock(|watchers| {
                watchers
                    .get(&checkout.id)
                    .map(|watch| watch.registries.clone())
            });
            if let Some(observed) = observed {
                observed.announce_hosted_write(
                    registry,
                    checkout_root,
                    &checkout.id,
                    &self.events,
                    &self.event_log,
                );
            } else {
                self.emit(match registry {
                    ObservedRegistry::Groups => {
                        crate::watcher::group_registry_change_event(&checkout.id)
                    }
                    ObservedRegistry::Milestones => {
                        crate::watcher::milestones_change_event(&checkout.id)
                    }
                });
            }
        }
    }

    /// Share the effective settings observation with the checkout monitor, so a hosted
    /// write announces promptly and its filesystem echo stays silent (HS2-WSZ6HY, HS2-ZAF8AV).
    pub(crate) fn announce_milestone_settings_changed(
        &self,
        checkout: &hotsheet_ticketing::checkouts::Checkout,
    ) {
        let watch = self.repository_watchers.with_lock(|watchers| {
            watchers
                .get(&checkout.id)
                .and_then(|watch| watch.milestone_settings.clone())
        });
        if let Some(watch) = watch {
            watch.refresh();
        } else {
            // A settings change leaves the registry listing alone, so it is announced as is.
            for checkout in self.checkouts_at(FsPath::new(&checkout.root)) {
                self.emit(crate::watcher::milestones_change_event(&checkout.id));
            }
        }
    }

    /// Tell clients that a checkout's automation rules or Group new tickets switch may have
    /// changed through this server (HS2-PV2F9H): the checkout's settings watch compares the
    /// effective values and announces `automation_changed` only when they moved. Without a watch,
    /// the event goes out directly.
    pub(crate) fn announce_automation_settings_changed(
        &self,
        checkout: &hotsheet_ticketing::checkouts::Checkout,
    ) {
        let watch = self.repository_watchers.with_lock(|watchers| {
            watchers
                .get(&checkout.id)
                .and_then(|watch| watch.milestone_settings.clone())
        });
        if let Some(watch) = watch {
            watch.refresh();
        } else {
            self.emit(crate::watcher::automation_change_event(&checkout.id));
        }
    }

    /// Announce every group registry publication state change in this process
    /// ([`Self::announce_group_registry_sync`]) until the returned guard drops (HS2-1CWD0H).
    /// The server holds it for its run; the changes come from the background committer about
    /// 400 ms after a group write, from an inline publish, and from sync-loop passes.
    pub fn watch_group_registry_sync(&self) -> git_sync::StatusListener {
        let state = self.clone();
        git_sync::on_status_change(move |root, sync| {
            state.announce_group_registry_sync(root, sync);
        })
    }

    /// Keep a replayable milestone-publication listener during the server run (HS2-BXKWB4).
    /// The event carries the checkout and publication state so the listing can be read again.
    pub fn watch_milestone_registry_sync(&self) -> git_sync::StatusListener {
        let state = self.clone();
        git_sync::on_registry_status_change(RegistryKind::Milestones, move |root, sync| {
            state.announce_registry_sync(RegistryKind::Milestones, root, sync);
        })
    }

    /// Tell clients that a sync raised the ticket store at `store_root` across a GitHub size
    /// limit (HS2-KKFEY5): one replayable `repository_size` event per checkout that links the
    /// store (`id` = checkout id, `slug` = the new level, `message` = the warning), so an
    /// open client reloads that project's size report without polling.
    pub fn announce_repository_size(
        &self,
        store_id: &str,
        store_root: &FsPath,
        level: hotsheet_ticketing::repository_size::SizeLevel,
        message: &str,
    ) {
        let level = match level {
            hotsheet_ticketing::repository_size::SizeLevel::Ok => "ok",
            hotsheet_ticketing::repository_size::SizeLevel::Warning => "warning",
            hotsheet_ticketing::repository_size::SizeLevel::Critical => "critical",
        };
        let Ok(checkouts) = self.checkout_registry.list() else {
            return;
        };
        for checkout in checkouts.into_iter().filter(|checkout| {
            checkout
                .stores
                .iter()
                .any(|root| same_path(FsPath::new(root), store_root))
        }) {
            self.emit(ChangeEvent {
                live: None,
                cursor: None,
                store: store_id.into(),
                kind: "repository_size".into(),
                id: checkout.id,
                slug: level.into(),
                message: Some(message.into()),
                activity: None,
                assignment: None,
                turn: None,
                milestone: None,
            });
        }
    }

    /// Broadcast an **ephemeral announcement** to live channel subscribers (HS2-HHDNTH):
    /// a store-level message that is **not** persisted — it rides the live bus only, so it is
    /// NOT recorded in the change ring and never replayed from it. A client not connected when it
    /// fires simply misses it. `store` is the target store's URL id (empty = the default).
    pub fn announce(&self, store: String, message: String) {
        // WS-only: intentionally skip the EventLog ring (ephemeral, unlike `emit`).
        let event = ChangeEvent {
            live: None,
            cursor: None,
            store,
            kind: "announce".to_string(),
            id: String::new(),
            slug: String::new(),
            message: Some(message),
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        };
        // The host channel carries it too (HS2-MA5VQA); its resend ring makes it reach a client
        // that reconnects soon after, where the WS bus would have lost it.
        crate::realtime::mirror::publish(&self.realtime, &event);
        let _ = self.events.send(event); // no live subscriber is fine for an announcement
    }

    pub(crate) fn emit_drive_updated(&self, info: &client_drive::ClientConnectionInfo) {
        self.emit(ChangeEvent {
            live: None,
            cursor: None,
            store: info.source.clone(),
            kind: "drive_updated".into(),
            id: info.id.clone(),
            slug: info.tool.clone(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        });
    }

    /// Emit one turn event stamped with the current server time (HS2-XV1VCR) and no tool
    /// tracking, as for dist-loop worker turns.
    pub fn emit_turn_event(
        &self,
        store: &FsStore,
        connection_id: &str,
        ticket: Option<String>,
        turn_id: Option<&str>,
        tool: &str,
        event: turn_stream::ClientTurnEvent,
    ) {
        self.emit_turn_envelope(
            store,
            tool,
            turn_stream::TurnStreamEnvelope {
                connection_id: connection_id.into(),
                ticket,
                turn_id: turn_id.map(str::to_owned),
                at_ms: Some(client_drive::now_ms()),
                in_flight_tool: None,
                event,
            },
        );
    }

    /// Emit one client-drive turn event with the timing its job observed (HS2-XV1VCR).
    pub fn emit_timed_turn_event(
        &self,
        store: &FsStore,
        connection_id: &str,
        turn_id: &str,
        tool: &str,
        event: turn_stream::ClientTurnEvent,
        timing: &client_drive::TurnEventTiming,
    ) {
        self.emit_turn_envelope(
            store,
            tool,
            turn_stream::TurnStreamEnvelope {
                connection_id: connection_id.into(),
                ticket: None,
                turn_id: Some(turn_id.to_owned()),
                at_ms: Some(timing.at_ms),
                in_flight_tool: timing.in_flight_tool.clone(),
                event,
            },
        );
    }

    fn emit_turn_envelope(
        &self,
        store: &FsStore,
        tool: &str,
        envelope: turn_stream::TurnStreamEnvelope,
    ) {
        self.emit(ChangeEvent {
            live: None,
            cursor: None,
            store: multistore::store_url_id(store),
            kind: "turn_event".into(),
            id: envelope.connection_id.clone(),
            slug: tool.into(),
            message: None,
            activity: None,
            assignment: None,
            turn: Some(envelope),
            milestone: None,
        });
    }
}

/// A live-change event, mirrored as the `data` of a real-time channel event (docs/40 §40.9).
#[derive(Clone, Debug, Serialize)]
pub struct ChangeEvent {
    /// Monotonic replay cursor. Present for durable/replayable events; absent for ephemeral
    /// WS-only announcements.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<u64>,
    /// The URL id of the store the change happened in (multi-store, HS2-87).
    pub store: String,
    pub kind: String,
    pub id: String,
    pub slug: String,
    /// For `kind == "announce"` (HS2-HHDNTH): the broadcast message text. `None` for
    /// ticket-change events (omitted on the wire).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// For `kind == "activity"`: the complete event persisted to the rolling timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<hotsheet_ticketing::ActivityEvent>,
    /// For `kind == "assignment"`: newly assigned/requested recipients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignment: Option<AssignmentEvent>,
    /// For `kind == "turn_event"`: bounded raw tool output/usage/activity/done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<turn_stream::TurnStreamEnvelope>,
    /// For `kind == "live_state"` (HS2-JTTQMY): the store's complete live snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<Box<crate::live_state::LiveStoreState>>,
    /// For a ticket change that moved it between milestones (HS2-A820C1, docs/38 §38.6
    /// "Live updates"): the old and new milestone id, so a client holding either roll-up
    /// refetches it once. Absent when the link did not change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneChange>,
}

#[cfg(test)]
impl ChangeEvent {
    /// A bare event of the `withheld` kind the removed legacy socket sent; tests use it as a
    /// template (HS2-WFNQKA).
    pub(crate) fn withheld(cursor: u64) -> Self {
        Self {
            cursor: Some(cursor),
            store: String::new(),
            kind: "withheld".into(),
            id: String::new(),
            slug: String::new(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            live: None,
            milestone: None,
        }
    }
}

/// A ticket's milestone link before and after one change; `null` is no milestone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MilestoneChange {
    pub from: Option<String>,
    pub to: Option<String>,
}

impl MilestoneChange {
    /// The change from `from` to `to`, or `None` when the link is the same.
    pub fn between(from: Option<String>, to: Option<String>) -> Option<Self> {
        (from != to).then_some(Self { from, to })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AssignmentEvent {
    pub newly_assigned: Vec<String>,
    pub review_requested: Vec<String>,
    pub requested_by: Option<String>,
}

/// How many recent events the long-poll ring retains. A poller whose cursor falls behind
/// this many events gets an `overflow` signal and should re-sync via a full list.
const EVENT_LOG_CAP: usize = 512;

/// A bounded, monotonically-sequenced ring of recent [`ChangeEvent`]s, so a long-poll
/// client can ask "everything since cursor N" without holding a socket (HS2-P3P3CC). Each
/// event gets a `seq`; the ring keeps the newest [`EVENT_LOG_CAP`].
#[derive(Default)]
pub(crate) struct EventLog {
    /// The last sequence number assigned (0 = nothing emitted yet).
    pub(crate) seq: u64,
    /// `(seq, event)`, oldest first, capped at [`EVENT_LOG_CAP`].
    ring: std::collections::VecDeque<(u64, ChangeEvent)>,
    /// The real-time channels each recorded event is also published on (HS2-MA5VQA). Publishing
    /// inside this log's lock keeps every channel's order the same as the ring's.
    pub(crate) mirror: Option<Arc<crate::realtime::Realtime>>,
    /// The change ring's epoch (`AppState::change_epoch`), which mirrored conversation events name
    /// (HS2-5Z8HY5).
    epoch: Option<String>,
}

pub(crate) fn emit_change(
    event_log: &Arc<Mutex<EventLog>>,
    events: &broadcast::Sender<ChangeEvent>,
    event: ChangeEvent,
) {
    // Record first so a long poll racing the broadcast can always replay by cursor.
    let event = event_log.with_lock(|log| log.push(event.clone()));
    let _ = events.send(event); // Err just means no live subscribers.
}

impl EventLog {
    /// An empty log whose events are also published on `realtime`'s channels (HS2-MA5VQA).
    pub(crate) fn mirrored(realtime: Arc<crate::realtime::Realtime>, epoch: String) -> Self {
        Self {
            mirror: Some(realtime),
            epoch: Some(epoch),
            ..Self::default()
        }
    }

    /// Record an event, assigning it the next seq.
    fn push(&mut self, mut event: ChangeEvent) -> ChangeEvent {
        // HS2-BMG3CP: every kind the test suite emits, including ones passed through
        // variables, must be named by the change-event contract.
        #[cfg(test)]
        assert!(
            crate::change_contract::is_known_kind(&event.kind),
            "change-event kind {:?} is missing from change_contract::KNOWN_KINDS and \
             docs/contracts/v1/change-event.schema.json",
            event.kind
        );
        self.seq += 1;
        event.cursor = Some(self.seq);
        if let Some(realtime) = &self.mirror {
            crate::realtime::mirror::publish_from_ring(realtime, &event, self.epoch.as_deref());
        }
        self.ring.push_back((self.seq, event.clone()));
        while self.ring.len() > EVENT_LOG_CAP {
            self.ring.pop_front();
        }
        event
    }

    #[cfg(test)]
    pub(crate) fn recent_job_change_cursors(&self, checkout: &str) -> Vec<u64> {
        self.ring
            .iter()
            .rev()
            .filter_map(|(cursor, event)| {
                (event.kind == crate::job_watch::CHANGE_KIND && event.store == checkout)
                    .then_some(*cursor)
            })
            .take(8)
            .collect()
    }

    /// Events with `seq > since`, plus whether `since` fell off the back of the ring
    /// (the caller lost events and should re-sync). `since >= seq` (caught up / future) is
    /// not an overflow — it just yields no events.
    pub(crate) fn since(&self, since: u64) -> (Vec<ChangeEvent>, bool) {
        let oldest = self.ring.front().map(|(s, _)| *s);
        // Overflow only when we've dropped events the caller hadn't seen: they ask for
        // `since` strictly before our oldest retained event, and we have emitted past it.
        let overflow = matches!(oldest, Some(o) if since.saturating_add(1) < o);
        let events = self
            .ring
            .iter()
            .filter(|(s, _)| *s > since)
            .map(|(_, e)| e.clone())
            .collect();
        (events, overflow)
    }
}

#[cfg(test)]
mod event_log_tests {
    use super::{ChangeEvent, EVENT_LOG_CAP, EventLog};

    fn ev(n: usize) -> ChangeEvent {
        ChangeEvent {
            live: None,
            cursor: None,
            store: "s".into(),
            kind: "created".into(),
            id: format!("id-{n}"),
            slug: format!("HS-{n}"),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        }
    }

    #[test]
    fn since_returns_the_tail_and_advances_the_cursor() {
        let mut log = EventLog::default();
        for i in 0..3 {
            log.push(ev(i));
        }
        assert_eq!(log.seq, 3);
        // Everything since 0 = all three; since 2 = just the last; caught up = none.
        let (all, of) = log.since(0);
        assert_eq!(all.len(), 3);
        assert!(!of);
        assert_eq!(all[0].cursor, Some(1));
        assert_eq!(log.since(2).0.len(), 1);
        assert!(log.since(3).0.is_empty(), "caught up → none");
        // A future/equal cursor is not an overflow.
        assert!(!log.since(3).1);
        assert!(!log.since(99).1);
        assert!(
            log.since(u64::MAX).0.is_empty(),
            "the largest possible future cursor is safe and caught up"
        );
        assert!(!log.since(u64::MAX).1);
    }

    #[test]
    fn falling_behind_the_ring_signals_overflow() {
        let mut log = EventLog::default();
        // Emit more than the ring holds, so the oldest retained seq > 1.
        for i in 0..(EVENT_LOG_CAP + 10) {
            log.push(ev(i));
        }
        // A poller stuck at cursor 1 lost events that aged out → overflow.
        let (_, overflow) = log.since(1);
        assert!(
            overflow,
            "cursor before the oldest retained event overflows"
        );
        // A poller within the retained window does not overflow.
        let recent = log.seq - 5;
        assert!(!log.since(recent).1);
        assert_eq!(log.since(recent).0.len(), 5);
    }
}

#[cfg(test)]
mod index_repair_tests {
    use super::{AppState, multistore};
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_sync::LockExt;
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    use std::sync::atomic::Ordering;

    #[test]
    fn hs2_c800t6_index_fault_budget_consumes_each_token_once() {
        let repairs = super::IndexRepairs::default();
        assert!(!repairs.take_fault());
        repairs.faults.store(1, Ordering::SeqCst);
        assert!(repairs.take_fault());
        assert!(!repairs.take_fault());

        repairs.faults.store(17, Ordering::SeqCst);
        let start = std::sync::Barrier::new(4);
        let consumed: usize = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        (0..8).filter(|_| repairs.take_fault()).count()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .sum()
        });
        assert_eq!(consumed, 17);
        assert_eq!(repairs.faults.load(Ordering::SeqCst), 0);
        assert!(!repairs.take_fault());
    }

    fn indexed_hash(entry: &super::StoreEntry, id: &Ulid) -> Option<String> {
        let index = entry.index.lock_or_recover();
        index.content_hash(id).unwrap()
    }

    /// HS2-JD7TK0: a failed server index write is logged, does not suppress the
    /// watcher echo, and is repaired from the file on the store's next write.
    #[test]
    fn failed_index_writes_are_repaired_on_the_next_store_write() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        let first = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let second = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAB").unwrap();
        let state = AppState::new(store.clone(), "secret".into()).unwrap();
        let store_id = multistore::store_url_id(&store);
        let entry = state.host.get(&store_id).expect("primary entry");

        let created = ops::create(
            &store,
            first,
            "HS",
            Timestamp::new("2026-09-02T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        state.changed_in(&entry, "created", &created);
        assert_eq!(indexed_hash(&entry, &first), None);
        assert!(state.index_repairs.contains(&store_id, first));
        // The failed write must not mark its watcher echo as a local no-op.
        assert!(state.local_write_hashes.lock_or_recover().is_empty());

        // A later write to the same store repairs the queued row from disk.
        let other = ops::create(
            &store,
            second,
            "HS",
            Timestamp::new("2026-09-02T00:00:01Z"),
            NewTicket::default(),
        )
        .unwrap();
        state.changed_in(&entry, "created", &other);
        assert!(indexed_hash(&entry, &first).is_some());
        assert!(indexed_hash(&entry, &second).is_some());
        assert!(state.index_repairs.is_empty());

        // A failed delete is queued too; once the file is gone the repair drops the row.
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        state.removed_in(&entry, &created);
        std::fs::remove_file(store.ticket_path(&first)).unwrap();
        assert!(indexed_hash(&entry, &first).is_some());
        state.changed_in(&entry, "changed", &other);
        assert_eq!(indexed_hash(&entry, &first), None);
        assert!(state.index_repairs.is_empty());
    }

    /// HS2-PD8NJ6: the failure is a structured `tracing` warning naming the ticket.
    #[test]
    fn a_failed_index_write_emits_a_structured_warning() {
        #[derive(Clone, Default)]
        struct Buffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Buffer {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock_or_recover().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let state = AppState::new(store.clone(), "secret".into()).unwrap();
        let entry = state.host.get(&multistore::store_url_id(&store)).unwrap();
        let ticket = ops::create(
            &store,
            id,
            "HS",
            Timestamp::new("2026-09-02T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        tracing::subscriber::with_default(subscriber, || {
            state.changed_in(&entry, "created", &ticket);
        });
        let logged = String::from_utf8(buffer.0.lock_or_recover().clone()).unwrap();
        assert!(logged.contains("WARN"), "{logged}");
        assert!(
            logged.contains("index write failed; scheduled repair"),
            "{logged}"
        );
        assert!(logged.contains(&format!("ticket={id}")), "{logged}");
        assert!(logged.contains("injected index write fault"), "{logged}");
    }

    /// HS2-ZGQJZP: a panic while holding a server lock must not wedge later writes.
    #[test]
    fn poisoned_server_locks_are_recovered_by_later_writes() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let state = AppState::new(store.clone(), "secret".into()).unwrap();
        let entry = state.host.get(&multistore::store_url_id(&store)).unwrap();
        let ticket = ops::create(
            &store,
            id,
            "HS",
            Timestamp::new("2026-09-02T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        let index = entry.index.clone();
        let writes = state.local_write_hashes.clone();
        let log = state.event_log.clone();
        let _ = std::thread::spawn(move || {
            let _a = index.lock().unwrap();
            let _b = writes.lock().unwrap();
            let _c = log.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(entry.index.is_poisoned());
        state.changed_in(&entry, "created", &ticket);
        assert!(indexed_hash(&entry, &id).is_some());
        assert_eq!(state.local_write_hashes.lock_or_recover().len(), 1);
        assert!(state.event_cursor() > 0);
    }

    #[test]
    fn a_repair_that_fails_again_stays_queued() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let state = AppState::new(store.clone(), "secret".into()).unwrap();
        let store_id = multistore::store_url_id(&store);
        let entry = state.host.get(&store_id).unwrap();
        let ticket = ops::create(
            &store,
            id,
            "HS",
            Timestamp::new("2026-09-02T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap();
        // The write fails, its repair fails, and the write itself fails again.
        state.index_repairs.faults.store(3, Ordering::SeqCst);
        state.changed_in(&entry, "created", &ticket);
        state.changed_in(&entry, "changed", &ticket);
        assert!(state.index_repairs.contains(&store_id, id));
        state.changed_in(&entry, "changed", &ticket);
        assert!(indexed_hash(&entry, &id).is_some());
        assert!(state.index_repairs.is_empty());
    }

    fn fixture() -> (
        tempfile::TempDir,
        FsStore,
        AppState,
        String,
        super::StoreEntry,
    ) {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        let state = AppState::new(store.clone(), "secret".into()).unwrap();
        let store_id = multistore::store_url_id(&store);
        let entry = state.host.get(&store_id).unwrap();
        (root, store, state, store_id, entry)
    }

    fn create(store: &FsStore, id: Ulid) -> hotsheet_model::Ticket {
        ops::create(
            store,
            id,
            "HS",
            Timestamp::new("2026-09-02T00:00:00Z"),
            NewTicket::default(),
        )
        .unwrap()
    }

    /// HS2-5WD1NP: a purge whose index delete fails marks repairs pending, so the index
    /// stops reporting itself in sync while the purged ticket's row lingers, and the repair
    /// drops the row and clears the flag.
    #[test]
    fn hs2_5wd1np_a_failed_delete_marks_repairs_pending() {
        let (_root, store, state, store_id, entry) = fixture();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let ticket = create(&store, id);
        state.changed_in(&entry, "created", &ticket);
        entry.freshness.set_live(true);
        assert!(entry.freshness.in_sync());
        std::fs::remove_file(store.ticket_path(&id)).unwrap();
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        state.removed_in(&entry, &ticket);
        assert!(indexed_hash(&entry, &id).is_some(), "the delete failed");
        assert!(state.index_repairs.contains(&store_id, id));
        assert!(
            !entry.freshness.in_sync(),
            "a lingering row is not reported in sync"
        );
        assert!(!state.index_repairs.repair(&entry, &store_id));
        assert_eq!(indexed_hash(&entry, &id), None);
        assert!(entry.freshness.in_sync());
    }

    /// HS2-5BAEX9: a failed watcher-path upsert is queued like a server write and a
    /// later repair re-indexes it without any further store write.
    #[test]
    fn a_failed_watcher_upsert_is_queued_and_repaired_without_a_store_write() {
        let (_root, store, state, store_id, entry) = fixture();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        create(&store, id);
        let target = crate::watcher::default_watch_target(&state);
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        assert!(crate::watcher::handle_path_change(
            &target,
            &store.ticket_path(&id)
        ));
        assert_eq!(indexed_hash(&entry, &id), None);
        assert!(state.index_repairs.contains(&store_id, id));
        assert!(!state.index_repairs.repair(&entry, &store_id));
        assert!(indexed_hash(&entry, &id).is_some());
        assert!(state.index_repairs.is_empty());
    }

    /// HS2-5BAEX9: a failed watcher-path delete is queued; the repair drops the row.
    #[test]
    fn a_failed_watcher_delete_is_queued_and_repaired() {
        let (_root, store, state, store_id, entry) = fixture();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let ticket = create(&store, id);
        state.changed_in(&entry, "created", &ticket);
        std::fs::remove_file(store.ticket_path(&id)).unwrap();
        let target = crate::watcher::default_watch_target(&state);
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        assert!(crate::watcher::handle_path_change(
            &target,
            &store.ticket_path(&id)
        ));
        assert!(indexed_hash(&entry, &id).is_some());
        assert!(state.index_repairs.contains(&store_id, id));
        // Repair fails once more (stays queued), then succeeds.
        state.index_repairs.faults.store(1, Ordering::SeqCst);
        assert!(state.index_repairs.repair(&entry, &store_id));
        assert!(!state.index_repairs.repair(&entry, &store_id));
        assert_eq!(indexed_hash(&entry, &id), None);
    }

    /// HS2-5BAEX9: the watcher loop retries a queued repair on its own timer, with no
    /// further store write and no watcher event, then idles once the queue drains.
    #[test]
    fn the_watch_loop_retries_queued_repairs_without_a_store_write() {
        let (_root, store, state, store_id, entry) = fixture();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let ticket = create(&store, id);
        // Fail the write and the first background retry; the second retry succeeds.
        state.index_repairs.faults.store(2, Ordering::SeqCst);
        state.changed_in(&entry, "created", &ticket);
        assert!(state.index_repairs.contains(&store_id, id));
        let (tx, rx) = std::sync::mpsc::channel();
        let target = crate::watcher::default_watch_target(&state);
        let worker = std::thread::spawn(move || crate::watcher::watch_loop(rx, target));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while indexed_hash(&entry, &id).is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "background repair never ran"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(state.index_repairs.is_empty());
        assert_eq!(state.index_repairs.faults.load(Ordering::SeqCst), 0);
        drop(tx);
        worker.join().unwrap();
    }

    /// HS2-A820C1: an external edit the store watcher picks up (a CLI write, a pull) names
    /// the ticket's old and new milestone, as a server write does; a content edit and a
    /// repeat name none.
    #[test]
    fn hs2_a820c1_watcher_events_name_milestone_moves() {
        let (_root, store, state, _store_id, entry) = fixture();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        let ticket = create(&store, id);
        state.changed_in(&entry, "created", &ticket);
        let target = crate::watcher::default_watch_target(&state);
        let mut cursor = state.event_log.lock_or_recover().seq;
        let mut external = |change: &dyn Fn(&mut hotsheet_model::Ticket)| {
            let mut current = store.read_ticket(&id).unwrap();
            change(&mut current);
            store.write_ticket(&current).unwrap();
            assert!(crate::watcher::handle_path_change(
                &target,
                &store.ticket_path(&id)
            ));
            let (events, _) = state.event_log.lock_or_recover().since(cursor);
            cursor = state.event_log.lock_or_recover().seq;
            assert_eq!(events.len(), 1, "{events:?}");
            events[0].milestone.clone()
        };
        let moved = |from: Option<&str>, to: Option<&str>| {
            Some(super::MilestoneChange {
                from: from.map(str::to_string),
                to: to.map(str::to_string),
            })
        };
        assert_eq!(
            external(&|t| t.milestone = Some("7K3M9P2QXA".into())),
            moved(None, Some("7K3M9P2QXA"))
        );
        assert_eq!(external(&|t| t.title = "renamed".into()), None);
        assert_eq!(
            external(&|t| t.milestone = Some("4N8R2T6VWX".into())),
            moved(Some("7K3M9P2QXA"), Some("4N8R2T6VWX"))
        );
        assert_eq!(
            external(&|t| t.milestone = None),
            moved(Some("4N8R2T6VWX"), None)
        );
        // A server write after an external one compares with the indexed link too.
        let mut relinked = store.read_ticket(&id).unwrap();
        relinked.milestone = Some("7K3M9P2QXA".into());
        state.changed_in(&entry, "updated", &relinked);
        let (events, _) = state.event_log.lock_or_recover().since(cursor);
        assert_eq!(
            events.last().unwrap().milestone,
            moved(None, Some("7K3M9P2QXA"))
        );
    }

    #[test]
    fn the_background_retry_backoff_is_bounded_and_resets_when_drained() {
        use super::{INDEX_REPAIR_RETRY_MAX, INDEX_REPAIR_RETRY_MIN, next_index_repair_delay};
        let mut delay = INDEX_REPAIR_RETRY_MIN;
        for _ in 0..20 {
            delay = next_index_repair_delay(delay, true);
            assert!(delay <= INDEX_REPAIR_RETRY_MAX);
        }
        assert_eq!(delay, INDEX_REPAIR_RETRY_MAX);
        assert_eq!(
            next_index_repair_delay(delay, false),
            INDEX_REPAIR_RETRY_MIN
        );
        assert_eq!(
            next_index_repair_delay(INDEX_REPAIR_RETRY_MIN, true),
            INDEX_REPAIR_RETRY_MIN * 2
        );
    }

    /// Repairs are per store: one store's queue never drains or reports another's.
    #[test]
    fn repairs_are_scoped_to_their_store() {
        let (_root, store, state, store_id, entry) = fixture();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAA").unwrap();
        create(&store, id);
        state.index_repairs.schedule("other-store", id, "boom");
        assert!(!state.index_repairs.has_pending(&store_id));
        assert!(!state.index_repairs.repair(&entry, &store_id));
        assert!(state.index_repairs.contains("other-store", id));
    }
}
