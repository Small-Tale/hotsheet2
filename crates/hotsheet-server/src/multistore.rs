//! Multi-store serving (`docs/04` §4.3.1, HS2-87) — one machine server hosting **several**
//! local projects. Each served store keeps its **own** file-/memory-backed index; a stable
//! URL id (a short hash of the canonical root, matching the index db-file id) keys them so
//! a slash-laden path never lands in a URL segment.
//!
//! This is the **first increment**: the `StoreHost` registry + a stable id + the served-
//! store listing DTO, plus a store-scoped read path (`GET /stores/{id}/tickets`). The
//! per-store fs-watcher, the scoped write routes, and reconciling the machine-server
//! instance registry (HS2-59) with N hosted projects are the next increments.

use hotsheet_sync::LockExt;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hotsheet_index::Index;
use hotsheet_model::{Ticket, Ulid};
use hotsheet_ticketing::{FsStore, StoreError, StoreRegistry};
use serde::Serialize;

/// One served store: its file store + its own index.
#[derive(Clone)]
pub struct StoreEntry {
    pub store: FsStore,
    /// Identity observed when this path was hosted; a path replacement must not reuse
    /// its index or routes before an explicit source change.
    pub instance_id: Option<String>,
    pub index: Arc<Mutex<Index>>,
    /// Stat-validated memo of the store's corrupt ticket files (HS2-KYSBT2).
    pub corrupt: Arc<Mutex<hotsheet_ticketing::CorruptTicketCache>>,
    /// Stat-validated memo of the store's claim-attribution candidates (HS2-J5AG96).
    pub claims: Arc<Mutex<hotsheet_ticketing::ClaimCandidateCache>>,
    /// Whether the index reflects every ticket file right now, maintained by the store's
    /// watcher and index-repair queue; while it does, a slug miss skips the store walk
    /// (HS2-3R0C6G). Shared by every clone of this entry.
    pub freshness: Arc<hotsheet_index::IndexFreshness>,
}

impl StoreEntry {
    /// HS2-TD8V3Y: run a read against this store's index, recovering from a damaged file
    /// instead of failing the request:
    ///
    /// - a backing file another process replaced (deleted to rebuild it) is reopened first,
    ///   so this handle never serves an orphaned inode;
    /// - a read that hits SQLite corruption rebuilds the index from the ticket files, as
    ///   opening a corrupt file does (HS2-WBSZKQ, `docs/03` §3.8), and is retried once.
    ///
    /// A rebuild that fails returns the read's original error.
    pub fn read_index<T>(
        &self,
        mut read: impl FnMut(&Index) -> Result<T, hotsheet_index::IndexError>,
    ) -> Result<T, hotsheet_index::IndexError> {
        let mut index = self.index.lock_or_recover();
        match index.reopen_if_replaced() {
            Ok(true) => {
                if let Err(error) = index.reconcile(&self.store) {
                    tracing::warn!(store = %self.store.root().display(), %error, "reopened index could not be reconciled");
                }
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(store = %self.store.root().display(), %error, "replaced index could not be reopened");
            }
        }
        match read(&index) {
            Err(error) if Index::is_corruption(&error) => {
                tracing::warn!(store = %self.store.root().display(), %error, "store index is corrupt; deleting and rebuilding it from the ticket files before retrying the read (HS2-TD8V3Y)");
                match index.rebuild_after_corruption(&self.store) {
                    Ok(_) => read(&index),
                    Err(rebuild) => {
                        tracing::warn!(store = %self.store.root().display(), error = %rebuild, "corrupt store index could not be rebuilt");
                        Err(error)
                    }
                }
            }
            result => result,
        }
    }

    /// Resolve a ULID or slug in this store through its index, verifying the candidate
    /// file and falling back to the store walk on a miss or stale entry (HS2-ZXFNE6).
    /// The index lock is held only for the candidate query, never across file reads.
    /// A miss is final while the watcher reports the index in sync (HS2-3R0C6G).
    ///
    /// A corrupt ticket file is never indexed, so an in-sync miss on the slug it declares
    /// would 404. Before trusting such a miss, the stat-validated corrupt-file cache is
    /// consulted (it re-reads only changed files); when a corrupt file still declares the
    /// slug, the walk runs and reports that file's parse error so the user is pointed at
    /// recovery (HS2-SGNK11).
    pub fn resolve(&self, needle: &str) -> Result<Option<Ticket>, StoreError> {
        let in_sync = self.freshness.in_sync();
        let found = hotsheet_index::resolve_ticket_with_freshness(
            &self.store,
            needle,
            |slug| self.read_index(|index| index.slug_candidates(slug)),
            &self.freshness,
        )?;
        if found.is_some() || !in_sync || Ulid::from_string(needle).is_ok() {
            // A walked miss already failed on any corrupt file declaring the slug.
            return Ok(found);
        }
        let corrupt_declares_slug = self
            .corrupt
            .lock_or_recover()
            .corrupt_tickets(&self.store)?
            .iter()
            .any(|file| {
                file.slug
                    .as_deref()
                    .is_some_and(|slug| slug.eq_ignore_ascii_case(needle))
            });
        if corrupt_declares_slug {
            hotsheet_ticketing::ops::resolve(&self.store, needle)
        } else {
            Ok(None)
        }
    }

    /// [`StoreEntry::resolve`] as a shareable resolver, for a `GitProvider` over this
    /// store and other ticketing calls that would otherwise walk it (HS2-HEKMKH).
    pub fn resolver(&self) -> hotsheet_ticketing::ops::TicketResolver {
        let entry = self.clone();
        hotsheet_ticketing::ops::TicketResolver::new(move |needle| entry.resolve(needle))
    }
}

/// The stable, URL-safe id for a store: the first 16 hex of the canonical-root hash — the
/// same id the index uses for its db file, so a store's URL id and its index file agree.
pub fn store_url_id(store: &FsStore) -> String {
    hotsheet_ticketing::git_connection_id(store)
}

/// The store paths a machine server should auto-host at startup, read from
/// `<home>/stores.json` (normally `${HOTSHEET_HOME}`, injected so tests never mutate the
/// environment — HS2-NYZ3PS) — `{ "stores": ["/path/a", "/path/b"] }` (HS2-87). A
/// missing or malformed file yields an empty list (nothing extra hosted; the primary
/// store is always served regardless).
pub fn configured_store_paths(home: &std::path::Path) -> Vec<std::path::PathBuf> {
    #[derive(serde::Deserialize, Default)]
    struct Config {
        #[serde(default)]
        stores: Vec<String>,
    }
    let path = home.join("stores.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Config>(&text)
        .unwrap_or_default()
        .stores
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect()
}

/// The file-backed index path for a hosted store — `<home>/index/<id>.v<schema>.sqlite`,
/// the same convention the server binary uses for the primary store, so a store's index
/// file is shared whether it's served as the primary or a registered store.
pub fn index_path_for(
    home: &std::path::Path,
    store: &FsStore,
) -> std::io::Result<std::path::PathBuf> {
    let dir = home.join("index");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(hotsheet_index::index_file_name(&store_url_id(store))))
}

/// Machine-local durable permission rules for a server's primary store. Keeping these
/// under `HOTSHEET_HOME` avoids committing personal approvals to the ticket repository;
/// keying by store identity also prevents an approval in one project from silently
/// becoming an approval in another independently served project.
pub fn permission_rules_path_for(store: &FsStore) -> std::io::Result<std::path::PathBuf> {
    permission_rules_path_in(&hotsheet_plugins::hotsheet_home(), store)
}

fn permission_rules_path_in(
    home: &std::path::Path,
    store: &FsStore,
) -> std::io::Result<std::path::PathBuf> {
    let dir = home.join("permissions");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("{}.json", store_url_id(store))))
}

/// A served store as listed by `GET /stores`.
#[derive(Debug, Serialize)]
pub struct StoreInfo {
    pub id: String,
    pub root: String,
    pub prefix: String,
    pub tickets: usize,
}

impl StoreInfo {
    /// Count a store's healthy tickets. This parses **every** ticket file, so a caller on
    /// an async request path must run it off the runtime (`spawn_blocking`).
    fn counted(id: String, store: &FsStore) -> Self {
        let HostedStore { id, root, prefix } = HostedStore::of(id, store);
        Self {
            id,
            root,
            prefix,
            // Resilient count (HS2-PRVPCQ): a corrupt file used to zero the whole
            // store's ticket count; count the healthy tickets instead.
            tickets: store
                .list_tickets_resilient()
                .map(|l| l.tickets.len())
                .unwrap_or(0),
        }
    }
}

/// A hosted store's identity and metadata, read **without parsing any ticket file**. This
/// is everything `GET /providers` needs: one small metadata read per store instead of a
/// parse of every ticket (HS2-4XXRJP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedStore {
    pub id: String,
    pub root: String,
    pub prefix: String,
}

impl HostedStore {
    fn of(id: String, store: &FsStore) -> Self {
        Self {
            id,
            root: store.root().display().to_string(),
            prefix: store
                .metadata()
                .map(|m| m.ticket_prefix)
                .unwrap_or_default(),
        }
    }

    /// The built-in git provider descriptor for this store.
    pub fn provider_descriptor(&self, is_default: bool) -> hotsheet_ticketing::ProviderDescriptor {
        hotsheet_ticketing::ProviderDescriptor {
            color: None,
            ticket_prefix: (!self.prefix.is_empty()).then(|| self.prefix.clone()),
            unverified_recovery: false,
            identity_review_required: false,
            identity_mismatch: false,
            store_unavailable: false,
            connection_id: self.id.clone(),
            provider: "git".into(),
            display_name: if self.prefix.is_empty() {
                "Git tickets".into()
            } else {
                format!("{} git tickets", self.prefix)
            },
            locator: self.root.clone(),
            default: is_default,
            capabilities: hotsheet_ticketing::ProviderCapabilities::git(),
        }
    }
}

/// The registry of stores this machine server hosts, keyed by [`store_url_id`].
#[derive(Clone, Default)]
pub struct StoreHost {
    stores: Arc<Mutex<HashMap<String, StoreEntry>>>,
    initializing: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl StoreHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Serialize cold initialization of one source without locking unrelated stores.
    pub fn initialization_lock(&self, id: &str) -> Arc<Mutex<()>> {
        self.initializing
            .lock_or_recover()
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    /// Register (or replace) a served store, returning its URL id.
    pub fn register(&self, entry: StoreEntry) -> String {
        let id = store_url_id(&entry.store);
        {
            let mut map = self.stores.lock_or_recover();
            map.insert(id.clone(), entry);
        }
        id
    }

    /// Stop serving a store, returning its entry (HS2-ARJ9J1).
    pub fn unregister(&self, id: &str) -> Option<StoreEntry> {
        self.stores.lock_or_recover().remove(id)
    }

    /// The entry for a URL id, if hosted.
    pub fn get(&self, id: &str) -> Option<StoreEntry> {
        let entry = self.stores.lock_or_recover().get(id).cloned()?;
        let current_id = entry.store.metadata().ok()?.instance_id;
        if entry
            .instance_id
            .as_ref()
            .is_some_and(|expected| Some(expected) != current_id.as_ref())
        {
            return None;
        }
        Some(entry)
    }

    /// Whether a store with this canonical root is already hosted.
    pub fn contains(&self, id: &str) -> bool {
        self.stores.with_lock(|m| m.contains_key(id))
    }

    /// Lightweight `(id, root)` pairs for every hosted store, read without opening or
    /// parsing any ticket files. Hot request paths that only need to map a source locator
    /// to a store id use this so they neither scan the stores nor hold the `stores` lock
    /// during disk I/O — which otherwise serialized a single-ticket detail read behind an
    /// unrelated all-stores scan (HS2-P6N7FR).
    pub fn locations(&self) -> Vec<(String, PathBuf)> {
        let map = self.stores.lock_or_recover();
        map.iter()
            .map(|(id, e)| (id.clone(), e.store.root().to_path_buf()))
            .collect()
    }

    /// `(id, store)` clones sorted by id. Stores are cheap to clone, so later disk I/O
    /// never holds the `stores` lock (HS2-P6N7FR).
    fn snapshot(&self) -> Vec<(String, FsStore)> {
        let map = self.stores.lock_or_recover();
        let mut entries: Vec<(String, FsStore)> = map
            .iter()
            .map(|(id, e)| (id.clone(), e.store.clone()))
            .collect();
        drop(map);
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries
    }

    /// Every hosted store's id, root, and prefix, sorted by id, with **no ticket parsing**.
    /// `GET /providers` builds its descriptors from this, so its cost scales with the
    /// number of stores rather than tickets and it cannot stall the request threads
    /// (HS2-4XXRJP).
    pub fn summaries(&self) -> Vec<HostedStore> {
        self.snapshot()
            .into_iter()
            .map(|(id, store)| HostedStore::of(id, &store))
            .collect()
    }

    /// A listing of the hosted stores (id, root, prefix, ticket count), sorted by id for
    /// a deterministic response. This parses every ticket in every store, so it exists
    /// only for `GET /stores`, which runs it on a blocking thread (HS2-4XXRJP). The parse
    /// runs **after** the `stores` lock is released so it never blocks concurrent detail
    /// reads (HS2-P6N7FR).
    pub fn list(&self) -> Vec<StoreInfo> {
        self.snapshot()
            .into_iter()
            .map(|(id, store)| StoreInfo::counted(id, &store))
            .collect()
    }

    /// One hosted store's listing entry with its ticket count, parsing only that store.
    pub fn info(&self, id: &str) -> Option<StoreInfo> {
        let store = self.get(id)?.store;
        Some(StoreInfo::counted(id.to_string(), &store))
    }

    /// How many stores are hosted.
    pub fn count(&self) -> usize {
        self.stores.with_lock(|m| m.len())
    }

    /// Resolve a ULID to its single **live** instance across every hosted store,
    /// following `moved_to_store` tombstones (`StoreRegistry`, HS2-79RXD1). Returns the
    /// hosting store's URL id + the ticket, or `None` if no hosted store has it. This is
    /// how a cross-store `blocked_by` / `duplicate_of` / mention resolves (HS2-S4H2AM).
    pub fn resolve(&self, id: &Ulid) -> Result<Option<(String, Ticket)>, StoreError> {
        let mut reg = StoreRegistry::new();
        {
            let map = self.stores.lock_or_recover();
            for e in map.values() {
                reg.add(e.store.clone());
            }
        }
        match reg.resolve(id)? {
            Some((store, ticket)) => Ok(Some((store_url_id(store), ticket))),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_ticketing::StoreMetadata;

    /// HS2-HEKMKH: a git provider built over a hosted entry, and `blocked_by` resolution,
    /// go through the entry's index-backed resolver: an indexed slug reads only its
    /// verified candidate, and a stale row or a miss falls back to the walk.
    #[test]
    fn the_entry_resolver_backs_git_provider_and_blocker_lookups() {
        use hotsheet_model::Timestamp;
        use hotsheet_ticketing::{GitProvider, TicketProvider, ops};

        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let create = |title: &str| {
            ops::create(
                &store,
                Ulid::new(),
                "HS",
                Timestamp::new("2026-10-16T00:00:00Z"),
                ops::NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let indexed = create("indexed");
        let entry = entry_for(store.clone());
        entry
            .index
            .lock_or_recover()
            .rebuild_from_store(&store)
            .unwrap();
        // An unparseable file declaring the same slug fails the store walk, so success
        // proves the lookup read only the indexed candidate.
        let decoy = store.ticket_path(&Ulid::new());
        std::fs::create_dir_all(decoy.parent().unwrap()).unwrap();
        std::fs::write(&decoy, format!("---\nslug: {}\n---\nbroken", indexed.slug)).unwrap();
        let walking = GitProvider::new("local", store.clone());
        assert!(walking.get(&indexed.slug).is_err());

        let provider = GitProvider::new("local", store.clone()).with_resolver(entry.resolver());
        assert_eq!(
            provider.get(&indexed.slug.to_lowercase()).unwrap().id,
            indexed.id.to_string()
        );
        let target = create("target");
        assert!(
            ops::resolve_blockers(
                &store,
                Some(&target.id),
                std::slice::from_ref(&indexed.slug)
            )
            .is_err()
        );
        assert_eq!(
            ops::resolve_blockers_with(
                Some(&target.id),
                std::slice::from_ref(&indexed.slug),
                |n| { entry.resolve(n) }
            )
            .unwrap(),
            vec![indexed.id]
        );

        // Stale row: renamed outside the index → the walk decides (finds it by its new
        // slug; the old slug now names only the corrupt decoy, so it fails as the walk
        // would).
        std::fs::remove_file(&decoy).unwrap();
        let mut renamed = store.read_ticket(&indexed.id).unwrap();
        renamed.slug = "HS-RENAMD".into();
        store.write_ticket(&renamed).unwrap();
        assert!(matches!(
            provider.get(&indexed.slug),
            Err(hotsheet_ticketing::ProviderError::NotFound { .. })
        ));
        assert_eq!(
            provider.get("hs-renamd").unwrap().id,
            indexed.id.to_string()
        );
        // A miss on an unwatched entry walks, so an unindexed ticket is still found.
        let late = create("written after the index was built");
        assert_eq!(provider.get(&late.slug).unwrap().id, late.id.to_string());
        assert_eq!(
            ops::resolve_blockers_with(None, std::slice::from_ref(&late.slug), |n| entry
                .resolve(n))
            .unwrap(),
            vec![late.id]
        );
    }

    /// HS2-SGNK11: a slug held only by a never-parseable ticket file reports that file's
    /// parse error in both freshness states, instead of an in-sync 404; a genuine miss
    /// stays a miss, and repairing the file makes the slug resolve again.
    #[test]
    fn a_corrupt_files_slug_reports_its_parse_error_in_sync_and_walking() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let entry = entry_for(store.clone());
        entry
            .index
            .lock_or_recover()
            .rebuild_from_store(&store)
            .unwrap();
        let id = Ulid::new();
        let path = store.ticket_path(&id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "---\nslug: HS-BROKEN\n---\nbroken").unwrap();

        for live in [true, false, true] {
            entry.freshness.set_live(live);
            assert_eq!(entry.freshness.in_sync(), live);
            let error = entry.resolve("hs-broken").unwrap_err().to_string();
            assert!(
                error.contains(&path.display().to_string()),
                "the walk's parse error names the corrupt file: {error}"
            );
            assert!(entry.resolve("HS-NOPE").unwrap().is_none());
        }

        // Repaired and reindexed: the old slug is a plain miss and the repair resolves.
        std::fs::remove_file(&path).unwrap();
        let repaired = hotsheet_ticketing::ops::create(
            &store,
            id,
            "HS",
            hotsheet_model::Timestamp::new("2026-10-16T00:00:00Z"),
            hotsheet_ticketing::ops::NewTicket {
                title: "repaired".into(),
                ..Default::default()
            },
        )
        .unwrap();
        entry
            .index
            .lock_or_recover()
            .rebuild_from_store(&store)
            .unwrap();
        assert!(entry.freshness.in_sync());
        assert!(entry.resolve("hs-broken").unwrap().is_none());
        assert_eq!(
            entry
                .resolve(&repaired.slug)
                .unwrap()
                .map(|ticket| ticket.id),
            Some(id)
        );
    }

    #[test]
    fn permission_rules_are_machine_local_and_store_scoped() {
        let home = tempfile::tempdir().unwrap();
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let first = FsStore::init(first_dir.path(), &StoreMetadata::new("ONE")).unwrap();
        let second = FsStore::init(second_dir.path(), &StoreMetadata::new("TWO")).unwrap();

        let first_path = permission_rules_path_in(home.path(), &first).unwrap();
        let second_path = permission_rules_path_in(home.path(), &second).unwrap();

        assert_eq!(
            first_path.parent(),
            Some(home.path().join("permissions").as_path())
        );
        assert_ne!(first_path, second_path);
        assert_eq!(
            first_path.extension().and_then(|value| value.to_str()),
            Some("json")
        );
        assert!(home.path().join("permissions").is_dir());
    }

    /// HS2-TD8V3Y: a store with two synthetic tickets and a file-backed entry over it.
    fn file_backed_entry(dir: &std::path::Path) -> (StoreEntry, PathBuf) {
        use hotsheet_model::Timestamp;
        let store = FsStore::init(dir.join("store"), &StoreMetadata::new("HS")).unwrap();
        for title in ["first survivor", "second survivor"] {
            hotsheet_ticketing::ops::create(
                &store,
                Ulid::new(),
                "HS",
                Timestamp::new("2026-10-16T00:00:00Z"),
                hotsheet_ticketing::ops::NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let db = dir.join("index.sqlite");
        let index = Index::open_reconciled(&db, &store).unwrap();
        let entry = StoreEntry {
            instance_id: None,
            store,
            index: Arc::new(Mutex::new(index)),
            corrupt: Arc::default(),
            claims: Arc::default(),
            freshness: Arc::default(),
        };
        (entry, db)
    }

    /// Overwrite the `tickets` table's root page after a checkpoint (the index stays open).
    fn damage_tickets_page(db: &std::path::Path) {
        use std::io::{Seek, SeekFrom, Write as _};
        let (page_size, root): (u64, u64) = {
            let conn = rusqlite::Connection::open(db).unwrap();
            conn.pragma_update(None, "wal_checkpoint", "TRUNCATE")
                .unwrap();
            (
                conn.query_row("PRAGMA page_size", [], |row| row.get(0))
                    .unwrap(),
                conn.query_row(
                    "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'tickets'",
                    [],
                    |row| row.get(0),
                )
                .unwrap(),
            )
        };
        let mut file = std::fs::OpenOptions::new().write(true).open(db).unwrap();
        file.seek(SeekFrom::Start((root - 1) * page_size)).unwrap();
        file.write_all(&vec![0xA5; usize::try_from(page_size).unwrap()])
            .unwrap();
        file.sync_all().unwrap();
    }

    /// HS2-TD8V3Y: a query route's read that hits a damaged index page rebuilds the index
    /// from the ticket files and retries once, returning the right rows instead of an error.
    #[test]
    fn hs2_td8v3y_a_read_that_hits_corruption_rebuilds_and_retries() {
        let dir = tempfile::tempdir().unwrap();
        let (entry, db) = file_backed_entry(dir.path());
        // Drop the open handle's page cache by reopening it over the damaged file.
        damage_tickets_page(&db);
        {
            let mut index = entry.index.lock_or_recover();
            let store_id = hotsheet_sync::paths::canonicalize(entry.store.root())
                .unwrap()
                .display()
                .to_string();
            *index = Index::open(&db, store_id).unwrap();
        }
        let raw = entry
            .index
            .lock_or_recover()
            .query(&hotsheet_ticketing::TicketQuery::default())
            .expect_err("the damaged page is read");
        assert!(Index::is_corruption(&raw), "{raw}");
        let mut attempts = 0;
        let titles = entry
            .read_index(|index| {
                attempts += 1;
                index.query(&hotsheet_ticketing::TicketQuery::default())
            })
            .unwrap()
            .into_iter()
            .map(|row| row.title)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(attempts, 2, "one failed read, one retry after the rebuild");
        assert_eq!(
            titles,
            ["first survivor", "second survivor"]
                .map(String::from)
                .into_iter()
                .collect()
        );
        // A read error that is not corruption is returned as it is, without a rebuild.
        let other = entry.read_index(|_| -> Result<(), hotsheet_index::IndexError> {
            Err(std::io::Error::other("synthetic").into())
        });
        assert!(other.is_err());
    }

    /// HS2-TD8V3Y: when another process deletes and rebuilds the index file, a long-running
    /// handle notices on its next read, reopens the new file, and reads what it holds.
    #[cfg(unix)]
    #[test]
    fn hs2_td8v3y_a_replaced_index_file_is_reopened() {
        let dir = tempfile::tempdir().unwrap();
        let (entry, db) = file_backed_entry(dir.path());
        assert!(!entry.index.lock_or_recover().file_replaced());
        // Another process: a third ticket, then delete and rebuild the file.
        hotsheet_ticketing::ops::create(
            &entry.store,
            Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::new("2026-10-16T00:00:01Z"),
            hotsheet_ticketing::ops::NewTicket {
                title: "third".into(),
                ..Default::default()
            },
        )
        .unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let mut path = db.as_os_str().to_owned();
            path.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(path)); // best-effort: sidecars may be absent
        }
        let other = Index::open_reconciled(&db, &entry.store).unwrap();
        assert_eq!(other.ticket_count().unwrap(), 3);
        drop(other);
        assert!(entry.index.lock_or_recover().file_replaced());
        assert_eq!(
            entry.read_index(Index::ticket_count).unwrap(),
            3,
            "the handle reopened the rebuilt file"
        );
        assert!(!entry.index.lock_or_recover().file_replaced());
    }

    fn entry_for(store: FsStore) -> StoreEntry {
        let index = Index::open_in_memory(store.root().display().to_string()).unwrap();
        StoreEntry {
            instance_id: store
                .metadata()
                .ok()
                .and_then(|metadata| metadata.instance_id),
            store,
            index: Arc::new(Mutex::new(index)),
            corrupt: Arc::default(),
            claims: Arc::default(),
            freshness: Arc::default(),
        }
    }

    // The cheap `locations()` mapping the hot request path uses must agree exactly with the
    // full `list()` — same store ids and roots — without parsing tickets (HS2-P6N7FR).
    #[test]
    fn locations_matches_list_ids_and_roots_without_parsing_tickets() {
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let first = FsStore::init(first_dir.path(), &StoreMetadata::new("ONE")).unwrap();
        let second = FsStore::init(second_dir.path(), &StoreMetadata::new("TWO")).unwrap();
        let first_id = store_url_id(&first);
        let second_id = store_url_id(&second);
        let first_root = first.root().to_path_buf();
        let second_root = second.root().to_path_buf();

        let host = StoreHost::new();
        host.register(entry_for(first));
        host.register(entry_for(second));

        // `locations()` returns every hosted store as an (id, root) pair.
        let mut locations = host.locations();
        locations.sort_by(|a, b| a.0.cmp(&b.0));
        let mut expected = vec![
            (first_id.clone(), first_root),
            (second_id.clone(), second_root),
        ];
        expected.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(locations, expected);

        // The id set (which `checkout_entries` resolves against) equals `list()`'s id set,
        // and each store maps to a real hosted entry.
        let list_ids: std::collections::BTreeSet<String> =
            host.list().into_iter().map(|info| info.id).collect();
        let location_ids: std::collections::BTreeSet<String> =
            host.locations().into_iter().map(|(id, _)| id).collect();
        assert_eq!(list_ids, location_ids);
        assert!(host.get(&first_id).is_some());
        assert!(host.get(&second_id).is_some());
    }

    /// Plant a named pipe where a ticket file belongs. Opening it for reading blocks until
    /// a writer appears, so any code path that tries to parse it hangs — a deterministic
    /// "was a ticket file touched?" probe that no timing threshold can flake on.
    #[cfg(unix)]
    fn plant_ticket_fifo(store: &FsStore) -> PathBuf {
        use std::os::unix::ffi::OsStrExt;
        let path = store.ticket_path(&Ulid::new());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is a valid NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        path
    }

    fn create_ticket(store: &FsStore, prefix: &str) {
        hotsheet_ticketing::ops::create(
            store,
            Ulid::new(),
            prefix,
            hotsheet_model::Timestamp::new("2026-09-26T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: "counted".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }

    // `summaries()` (what `GET /providers` uses) must never open a ticket file: with a
    // pipe planted in the ticket tree it still answers, while the counting `list()` would
    // block on it (HS2-4XXRJP).
    #[cfg(unix)]
    #[test]
    fn summaries_never_touch_ticket_files() {
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let first = FsStore::init(first_dir.path(), &StoreMetadata::new("ONE")).unwrap();
        let second = FsStore::init(second_dir.path(), &StoreMetadata::new("TWO")).unwrap();
        create_ticket(&first, "ONE");
        plant_ticket_fifo(&second);
        let host = StoreHost::new();
        let first_id = host.register(entry_for(first.clone()));
        let second_id = host.register(entry_for(second.clone()));

        let (tx, rx) = std::sync::mpsc::channel();
        let probe = host.clone();
        std::thread::spawn(move || tx.send(probe.summaries()).unwrap());
        let summaries = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("summaries() opened a ticket file and blocked on the planted pipe");

        let mut expected = vec![
            HostedStore {
                id: first_id.clone(),
                root: first.root().display().to_string(),
                prefix: "ONE".into(),
            },
            HostedStore {
                id: second_id,
                root: second.root().display().to_string(),
                prefix: "TWO".into(),
            },
        ];
        expected.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(summaries, expected);
        let descriptor = summaries
            .iter()
            .find(|s| s.id == first_id)
            .unwrap()
            .provider_descriptor(true);
        assert_eq!(descriptor.display_name, "ONE git tickets");
        assert_eq!(descriptor.locator, first.root().display().to_string());
        assert!(descriptor.default);
    }

    // The counting paths still count: `list()` covers every store, `info()` only one.
    #[test]
    fn list_and_info_count_healthy_tickets() {
        let first_dir = tempfile::tempdir().unwrap();
        let second_dir = tempfile::tempdir().unwrap();
        let first = FsStore::init(first_dir.path(), &StoreMetadata::new("ONE")).unwrap();
        let second = FsStore::init(second_dir.path(), &StoreMetadata::new("")).unwrap();
        create_ticket(&first, "ONE");
        create_ticket(&first, "ONE");
        let host = StoreHost::new();
        let first_id = host.register(entry_for(first));
        let second_id = host.register(entry_for(second));

        let listed = host.list();
        assert_eq!(listed.len(), 2);
        assert!(listed.windows(2).all(|pair| pair[0].id < pair[1].id));
        let first_info = host.info(&first_id).unwrap();
        assert_eq!((first_info.prefix.as_str(), first_info.tickets), ("ONE", 2));
        assert_eq!(host.info(&second_id).unwrap().tickets, 0);
        assert!(host.info("missing").is_none());
        let unnamed = host
            .summaries()
            .into_iter()
            .find(|s| s.id == second_id)
            .unwrap();
        assert_eq!(
            unnamed.provider_descriptor(false).display_name,
            "Git tickets"
        );
    }
}
