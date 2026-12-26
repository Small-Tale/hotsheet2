//! The disposable SQLite + FTS5 index over the git-backed store
//! (`docs/03-indexing-and-query.md`). Source of truth is the files; this is a cache
//! that can be dropped and rebuilt at any time. It powers fast structured queries +
//! full-text search so the UI never walks the store to draw a list.
//!
//! Indexes the queryable ticket fields + `tags`/`assignees`/`reviews` facet tables + an
//! FTS5 table over slug/title/tags/details/notes/attachment filenames, plus blocked/unblocked
//! from the user-facing blocked reason, created/updated date-range filters, and keyset
//! pagination through `TicketQuery::page_after` (HS2-89/HS2-T84F9F/HS2-TCDTCH).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use hotsheet_model::timestamp::TimestampSortKey;
use hotsheet_model::{StartedPhase, Ticket, Timestamp, Ulid, parse_file};
use hotsheet_ticketing::search_expression::{
    CheckoutSearchContext, CommitReferences, DueComparison, SearchDueBound,
};
use hotsheet_ticketing::store_git::StoreGitBaseline;
use hotsheet_ticketing::{FsStore, SortKey, TicketCollection, TicketLifecycle, TicketQuery};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use sha2::{Digest, Sha256};

/// Bump to force a full rebuild on open when the on-disk schema is stale. A change to
/// a derived column such as `feedback_needed` also bumps it: rows keyed by an unchanged
/// content hash are never re-derived, and an older process sharing the file would keep
/// writing the old projection (21: explicit note kinds, HS2-4ZFB8K; 22: the ticket
/// creator column, HS2-9FPHWY; 23: group columns, HS2-PDSHNN; 24: `group_key` holds a group
/// id or a legacy name key, HS2-9KZSD4; 25: the claim host column, HS2-DQJPW0; 26: notes
/// infer feedback only from a line-start marker, HS2-RG6Z9H; 27: the milestone link and own
/// due date columns, HS2-A820C1; 28: timestamp sort keys, HS2-6G4M4D; 31: all
/// Started-phase spans and report eligibility, HS2-9AP3M3).
const SCHEMA_VERSION: i64 = 31;
const COMPARE_TIMESTAMP_BOUND: &str = "hotsheet_compare_timestamp_bound";
const CREATED_ORDER_SQL: &str = "t.created_sort_key";
const UPDATED_ORDER_SQL: &str = "t.updated_sort_key";

/// Encode the Rust sort key into SQLite's bytewise BLOB order. The leading byte
/// separates legacy text from instants; the sign-bit flip puts signed instants
/// in chronological big-endian order, including dates before the Unix epoch.
fn timestamp_sort_blob(key: TimestampSortKey<'_>) -> Vec<u8> {
    match key {
        TimestampSortKey::Legacy(text) => {
            let mut bytes = Vec::with_capacity(1 + text.len());
            bytes.push(0);
            bytes.extend_from_slice(text.as_bytes());
            bytes
        }
        TimestampSortKey::Instant(nanos) => {
            let mut bytes = Vec::with_capacity(17);
            let mut instant = nanos.to_be_bytes();
            instant[0] ^= 0x80;
            bytes.push(1);
            bytes.extend_from_slice(&instant);
            bytes
        }
    }
}

/// HS2-TRY0RD: `index_meta` key prefix for a ticket the index wrote since the Git state
/// was last recorded (`written:<ULID>`). The fast-path reconcile re-checks each one, so a
/// watcher or server write that was later reverted or reset away (while the server was
/// down, say) cannot hide behind an unchanged `head` and dirty set.
const WRITTEN_META_PREFIX: &str = "written:";

/// `index_meta` key naming the repository that recorded `head` (HS2-ABV2J3).
const GIT_OWNER_META: &str = "git_owner";

/// How long an index connection waits for another process's write lock.
const INDEX_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether an open failure means the file itself is unusable (safe to delete and rebuild).
fn is_corruption(error: &IndexError) -> bool {
    matches!(
        error,
        IndexError::Sqlite(rusqlite::Error::SqliteFailure(failure, _))
            if matches!(
                failure.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            )
    )
}

/// The machine-local index file name for one store, scoped by [`SCHEMA_VERSION`].
///
/// `Index::open` rebuilds a file whose schema differs from its own, so binaries built
/// from different commits must never share one file: an older process would downgrade
/// the schema under a newer one still running (`no such column`), and the two would keep
/// rebuilding each other's index (HS2-8ZM4PT). The index is a disposable cache, so each
/// schema generation simply keeps its own file.
pub fn index_file_name(store_key: &str) -> String {
    format!("{store_key}.v{SCHEMA_VERSION}.sqlite")
}

/// Create the machine's index directory and return the schema-scoped cache path
/// for a store. CLI, server and serverless ticket notifications share this rule.
pub fn default_index_path(home: &Path, store_root: &Path) -> std::io::Result<PathBuf> {
    let root =
        hotsheet_sync::paths::canonicalize(store_root).unwrap_or_else(|_| store_root.to_path_buf());
    let id = &hash_bytes(root.to_string_lossy().as_bytes())[..16];
    let directory = home.join("index");
    std::fs::create_dir_all(&directory)?;
    Ok(directory.join(index_file_name(id)))
}

/// `checkout_order::confidence_rank` in SQL: scores ascend, unscored (NULL) sorts last.
const CONFIDENCE_RANK_SQL: &str = "coalesce(t.latest_confidence,255)";

const SCHEMA: &str = r#"
CREATE TABLE tickets (
  rowid           INTEGER PRIMARY KEY,
  store_id        TEXT NOT NULL,
  id              TEXT NOT NULL,
  slug            TEXT NOT NULL,
  title           TEXT NOT NULL,
  details         TEXT NOT NULL DEFAULT '',
  category        TEXT,
  priority        TEXT,
  priority_rank   INTEGER NOT NULL DEFAULT 2,
  status          TEXT,
  started_phase   TEXT,
  started_phase_since TEXT,
  status_rank     INTEGER NOT NULL DEFAULT 0,
  close_reason    TEXT,
  duplicate_of    TEXT,
  closed_at       TEXT,
  up_next         INTEGER NOT NULL DEFAULT 0,
  feedback_needed INTEGER NOT NULL DEFAULT 0,
  tags_json       TEXT NOT NULL DEFAULT '[]',
  blocked_by_json TEXT NOT NULL DEFAULT '[]',
  blocked_reason  TEXT,
  group_name      TEXT,
  group_key       TEXT,
  milestone_id    TEXT,
  due_on          TEXT,
  legacy_number   TEXT,
  created_by_json TEXT,
  attachment_names_json TEXT NOT NULL DEFAULT '[]',
  has_media_annotation INTEGER NOT NULL DEFAULT 0,
  created_at      TEXT, updated_at TEXT, completed_at TEXT, verified_at TEXT,
  phase_report_eligible INTEGER NOT NULL DEFAULT 0,
  created_sort_key BLOB NOT NULL, updated_sort_key BLOB NOT NULL,
  claimed_by      TEXT, claim_lease_expires_at TEXT, claim_eta_at TEXT, claim_started_at TEXT, worker_label TEXT, claim_host TEXT, claim_count INTEGER DEFAULT 0,
  latest_confidence INTEGER,
  file_path       TEXT NOT NULL,
  content_hash    TEXT NOT NULL,
  UNIQUE(store_id, id)
);
CREATE INDEX idx_tickets_status ON tickets(store_id, status);
CREATE INDEX idx_tickets_group ON tickets(store_id, group_key)
  WHERE group_key IS NOT NULL;
CREATE INDEX idx_tickets_milestone ON tickets(store_id, milestone_id)
  WHERE milestone_id IS NOT NULL;
CREATE INDEX idx_tickets_duplicate_target ON tickets(store_id, duplicate_of)
  WHERE close_reason = 'duplicate';
CREATE TABLE phase_spans (store_id TEXT NOT NULL, ticket_id TEXT NOT NULL, phase TEXT NOT NULL, duration_ms INTEGER NOT NULL);
CREATE INDEX idx_phase_spans ON phase_spans(store_id, phase, ticket_id);
CREATE INDEX idx_phase_spans_ticket ON phase_spans(store_id, ticket_id);
CREATE TABLE tags (store_id TEXT, ticket_id TEXT, tag TEXT);
CREATE INDEX idx_tags ON tags(store_id, tag);
CREATE TABLE assignees (store_id TEXT, ticket_id TEXT, assignee TEXT);
CREATE INDEX idx_assignees ON assignees(store_id, assignee);
CREATE TABLE reviews (store_id TEXT, ticket_id TEXT, who TEXT, requested_by TEXT);
CREATE INDEX idx_reviews ON reviews(store_id, who);
CREATE INDEX idx_reviews_requested_by ON reviews(store_id, requested_by);
CREATE VIRTUAL TABLE tickets_fts USING fts5(slug, title, tags, details, notes, attachments, legacy_number, tokenize='trigram case_sensitive 1');
CREATE TABLE index_meta (key TEXT PRIMARY KEY, value TEXT);
"#;

/// An index error.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("parsing {path}: {source}")]
    Parse {
        path: String,
        source: hotsheet_model::ParseError,
    },
    #[error("store: {0}")]
    Store(String),
}

/// A query result row. Defined once in `hotsheet_ticketing::wire` (the wire SSOT,
/// `docs/04` §4.2) and re-exported here: the index builds it from its SQL columns,
/// and a serverless scan builds the same struct via `TicketRow::from(&Ticket)`, so a
/// list is identical whichever path produced it.
pub use hotsheet_ticketing::TicketRow;

pub mod digest;

mod prune;
pub use prune::{PruneReport, prune_stale_index_files};

mod resolve;
pub use resolve::{
    FreshnessVerifier, IndexFreshness, MISS_VERIFY_WAIT, VERIFIED_WINDOW, read_listed_tickets,
    resolve_ticket, resolve_ticket_with_freshness,
};

/// The small projection needed to display a reverse duplicate link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateBacklinkRow {
    pub id: String,
    pub slug: String,
    pub title: String,
}

/// Constant-memory checkout summary computed directly by SQLite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketSummary {
    pub total: u64,
    pub queued: u64,
    pub backlog: u64,
    pub archive: u64,
    /// Soft-deleted tickets shown in the Trash view (HS2-MWDR19).
    pub trash: u64,
    pub open: u64,
    pub up_next: u64,
    pub active: u64,
    /// Live claims on another host, excluded from this host’s tab ring (HS2-J5HH6J).
    pub remote_active: u64,
    pub started: u64,
    pub verified: u64,
    pub completed_today: u64,
    pub completion_trend: Vec<u64>,
}

/// An index reconcile changed one ticket's milestone link (HS2-X1PCZ6).
pub struct ReconciledMilestoneMove {
    pub id: Ulid,
    pub slug: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// A watcher reconciliation's index changes and detailed milestone transitions.
pub struct WatchReconcile {
    pub index_changed: bool,
    pub milestone_moves: Vec<ReconciledMilestoneMove>,
}

#[derive(Default)]
struct ReconcileDetails {
    corrupt_source_changed: bool,
    milestone_moves: Option<Vec<ReconciledMilestoneMove>>,
}

impl ReconcileDetails {
    fn record_milestone(&mut self, index: &Index, ticket: &Ticket) -> Result<(), IndexError> {
        if let Some(moves) = &mut self.milestone_moves {
            let from = index.milestone_id(&ticket.id)?;
            if from != ticket.milestone {
                moves.push(ReconciledMilestoneMove {
                    id: ticket.id,
                    slug: ticket.slug.clone(),
                    from,
                    to: ticket.milestone.clone(),
                });
            }
        }
        Ok(())
    }
}

/// The index over one store.
pub struct Index {
    conn: Connection,
    store_id: String,
    /// The backing file, `None` in memory: what a corruption rebuild replaces (HS2-WBSZKQ).
    path: Option<PathBuf>,
    /// HS2-TD8V3Y: the backing file's identity when it was opened, so a handle notices
    /// another process deleting and recreating the file (a corruption rebuild) and
    /// reopens the new one instead of serving the orphaned inode.
    file_id: Option<FileId>,
    /// HS2-X4GZT7: set while a whole-store reconcile or rebuild runs its own write
    /// transaction. Those loops abort the whole transaction on any ticket's write error,
    /// so a per-ticket savepoint cannot change their outcome. Skipping it avoids an
    /// FTS5 flush per ticket, which dominated cold index builds.
    bulk_write: std::cell::Cell<bool>,
}

/// HS2-X4GZT7: page cache for a whole-store write, as SQLite's negative-KiB form
/// (64 MiB). The default 2 MiB cache rereads FTS5 segment and B-tree pages on every
/// ticket of a cold build; the cache returns to its previous size afterwards.
const BULK_WRITE_CACHE_KIB: i64 = -64 * 1024;

/// A file's identity (device, inode) on Unix; elsewhere identity is not tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileId(u64, u64);

fn file_id(path: &Path) -> Option<FileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path)
            .ok()
            .map(|meta| FileId(meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path; // only Unix reads a file identity
        None
    }
}

impl Index {
    /// Look up exact qualified references and historical bare-native references without
    /// loading unrelated tickets. Normal upsert/delete/reconcile maintains this index.
    pub fn duplicate_backlinks(
        &self,
        qualified_target: &str,
        native_target: &str,
    ) -> Result<Vec<DuplicateBacklinkRow>, IndexError> {
        let mut statement = self.conn.prepare(
            "SELECT id, slug, title FROM tickets
             WHERE store_id = ?1 AND close_reason = 'duplicate'
               AND duplicate_of IN (?2, ?3)
             ORDER BY slug, id",
        )?;
        Ok(statement
            .query_map(
                params![self.store_id, qualified_target, native_target],
                |row| {
                    Ok(DuplicateBacklinkRow {
                        id: row.get(0)?,
                        slug: row.get(1)?,
                        title: row.get(2)?,
                    })
                },
            )?
            .collect::<Result<_, _>>()?)
    }

    /// Aggregate the counts needed by checkout navigation without loading ticket rows.
    pub fn summary(&self, now: &str, day_starts: &[String]) -> Result<TicketSummary, IndexError> {
        let today = day_starts
            .get(day_starts.len().saturating_sub(2))
            .map(String::as_str)
            .unwrap_or(now);
        let tomorrow = day_starts.last().map(String::as_str).unwrap_or(now);
        let mut statement = self.conn.prepare(
            "SELECT COALESCE(SUM(status IS NOT 'moved'),0),
             COALESCE(SUM(status <> 'backlog' AND status NOT IN ('archive','deleted','moved')),0),
             COALESCE(SUM(status = 'backlog'),0),
             COALESCE(SUM(status IN ('archive','moved')),0),
             COALESCE(SUM(status IN ('not_started','started')),0),
             COALESCE(SUM(up_next = 1 AND status IN ('not_started','started')),0),
             COALESCE(SUM(claimed_by IS NOT NULL AND claim_lease_expires_at > ?2
                          AND status IN ('not_started','started')),0),
             COALESCE(SUM(status = 'started'),0),
             COALESCE(SUM(status = 'verified'),0),
             COALESCE(SUM(status IS NOT 'moved' AND completed_at >= ?3 AND completed_at < ?4),0),
             COALESCE(SUM(status = 'deleted'),0),
             COALESCE(SUM(claimed_by IS NOT NULL AND claim_lease_expires_at > ?2
                          AND status IN ('not_started','started') AND claim_host IS NOT NULL
                          AND claim_host IS NOT ?5),0)
             FROM tickets WHERE store_id = ?1",
        )?;
        let mut summary = statement
            .query_row(
                params![
                    self.store_id,
                    now,
                    today,
                    tomorrow,
                    hotsheet_ticketing::claim_host::local_host_id()
                ],
                |row| {
                    Ok(TicketSummary {
                        total: row.get(0)?,
                        queued: row.get(1)?,
                        backlog: row.get(2)?,
                        archive: row.get(3)?,
                        trash: row.get(10)?,
                        open: row.get(4)?,
                        up_next: row.get(5)?,
                        active: row.get(6)?,
                        remote_active: row.get(11)?,
                        started: row.get(7)?,
                        verified: row.get(8)?,
                        completed_today: row.get(9)?,
                        completion_trend: Vec::new(),
                    })
                },
            )
            .map_err(IndexError::from)?;
        drop(statement);
        if day_starts.len() >= 2 {
            let mut completed = self.conn.prepare(
                "SELECT COUNT(*) FROM tickets WHERE store_id = ?1 AND status IS NOT 'moved' AND completed_at >= ?2 AND completed_at < ?3",
            )?;
            summary.completion_trend = day_starts
                .windows(2)
                .map(|bounds| {
                    completed.query_row(params![self.store_id, bounds[0], bounds[1]], |row| {
                        row.get(0)
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
        }
        Ok(summary)
    }

    /// Open an in-memory index (for tests).
    pub fn open_in_memory(store_id: impl Into<String>) -> Result<Self, IndexError> {
        Self::init(Connection::open_in_memory()?, store_id.into())
    }

    /// Open (or create) a file-backed index. A schema-version mismatch drops + rebuilds.
    pub fn open(db_path: &Path, store_id: impl Into<String>) -> Result<Self, IndexError> {
        let _open_lock = OpenLock::acquire(db_path)?;
        Self::open_locked(db_path, store_id.into())
    }

    /// [`Index::open`] while the caller holds the file's [`OpenLock`].
    fn open_locked(db_path: &Path, store_id: String) -> Result<Self, IndexError> {
        let conn = Connection::open(db_path)?;
        // The server, the CLI, and the app's setup refresh open the same file at once;
        // wait for a concurrent writer instead of failing with SQLITE_BUSY (HS2-SY8T90).
        conn.busy_timeout(INDEX_BUSY_TIMEOUT)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let mut index = Self::init(conn, store_id)?;
        index.path = Some(db_path.to_path_buf());
        index.file_id = file_id(db_path);
        Ok(index)
    }

    /// HS2-TD8V3Y: whether another process replaced this handle's backing file (deleted it,
    /// for example to rebuild it after corruption, and created a new one). Unix only; a
    /// handle whose identity is unknown never reports a replacement.
    #[must_use]
    pub fn file_replaced(&self) -> bool {
        let (Some(path), Some(opened)) = (&self.path, self.file_id) else {
            return false;
        };
        file_id(path) != Some(opened)
    }

    /// HS2-TD8V3Y: reopen the backing file when another process replaced it, so this handle
    /// stops serving and writing an orphaned inode nobody else reads. The caller reconciles
    /// afterwards; a fresh file another process is still building is opened under the open
    /// lock, as any opener does. Returns whether it reopened.
    pub fn reopen_if_replaced(&mut self) -> Result<bool, IndexError> {
        if !self.file_replaced() {
            return Ok(false);
        }
        let Some(path) = self.path.clone() else {
            return Ok(false);
        };
        tracing::warn!(
            "index {} was replaced by another process; reopening it (HS2-TD8V3Y)",
            path.display()
        );
        let _open_lock = OpenLock::acquire(&path)?;
        self.conn = Connection::open_in_memory()?;
        *self = Self::open_locked_recovering(&path, self.store_id.clone())?;
        Ok(true)
    }

    /// [`Index::open_locked`], deleting and recreating a file that is genuinely corrupt
    /// (`SQLITE_CORRUPT`/`SQLITE_NOTADB`, `docs/03` §3.8). The caller holds the [`OpenLock`].
    fn open_locked_recovering(db_path: &Path, store_id: String) -> Result<Self, IndexError> {
        match Self::open_locked(db_path, store_id.clone()) {
            Ok(index) => Ok(index),
            // Only genuine corruption is disposable. Any other failure (a busy lock, a
            // concurrent opener) must not delete a file another process is using.
            Err(error) if is_corruption(&error) => {
                warn_corrupt(db_path, &error);
                discard_index_files(db_path);
                Self::open_locked(db_path, store_id)
            }
            Err(error) => Err(error),
        }
    }

    /// HS2-WBSZKQ: whether `error` is SQLite corruption of the index file, which
    /// [`Index::rebuild_after_corruption`] recovers from by rebuilding.
    #[must_use]
    pub fn is_corruption(error: &IndexError) -> bool {
        is_corruption(error)
    }

    /// HS2-WBSZKQ: recover from corruption found after the index was opened (a damaged
    /// b-tree page that only a reconcile or a query reaches): close the file, delete it and
    /// its `-wal`/`-shm` under the open lock, open a fresh one and rebuild it from the
    /// ticket files, as opening a corrupt file does (`docs/03` §3.8). An in-memory index is
    /// rebuilt in place.
    pub fn rebuild_after_corruption(&mut self, store: &FsStore) -> Result<usize, IndexError> {
        self.reopen_empty()?;
        self.rebuild_from_store(store)
    }

    /// Replace a corrupt backing file with a fresh, empty one.
    fn reopen_empty(&mut self) -> Result<(), IndexError> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let _open_lock = OpenLock::acquire(&path)?;
        // Close the corrupt file before deleting it.
        self.conn = Connection::open_in_memory()?;
        discard_index_files(&path);
        *self = Self::open_locked(&path, self.store_id.clone())?;
        Ok(())
    }

    /// HS2-WBSZKQ: `hotsheet-cli reindex`. Open (or create) the store's index file and
    /// rebuild every row from the ticket files. A file that is corrupt when opened, or that
    /// the rebuild finds corrupt, is deleted and rebuilt from scratch instead of failing.
    /// Returns the index and the number of tickets indexed.
    pub fn reindex(db_path: &Path, store: &FsStore) -> Result<(Self, usize), IndexError> {
        let store_id = store_id_of(store);
        let open_lock = OpenLock::acquire(db_path)?;
        let mut index = Self::open_locked_recovering(db_path, store_id)?;
        drop(open_lock);
        match index.rebuild_from_store(store) {
            Ok(count) => Ok((index, count)),
            Err(error) if is_corruption(&error) => {
                warn_corrupt(db_path, &error);
                let count = index.rebuild_after_corruption(store)?;
                Ok((index, count))
            }
            Err(error) => Err(error),
        }
    }

    /// Open a file-backed index for a store and reconcile it against the current
    /// files — the "restore from disk on launch" path. Reuses whatever the on-disk
    /// index still has and only re-reads the delta. If the file can't be opened
    /// (corrupt), it's deleted + rebuilt (corruption is a non-event, `docs/03` §3.8).
    /// `store_id` is derived from the store root.
    pub fn open_reconciled(db_path: &Path, store: &FsStore) -> Result<Self, IndexError> {
        let store_id = store_id_of(store);
        // Hold the open lock across the corruption check and any delete-and-recreate, so a
        // half-initialized fresh file another opener is still creating is never mistaken
        // for corruption and deleted under it (HS2-0ATCY8).
        let open_lock = OpenLock::acquire(db_path)?;
        let mut index = Self::open_locked_recovering(db_path, store_id)?;
        drop(open_lock);
        match index.reconcile(store) {
            Ok(_) => Ok(index),
            // HS2-WBSZKQ: a damaged page the open never touched (a `tickets` or
            // `tickets_fts` b-tree) surfaces here; it is as disposable as a bad header.
            Err(error) if is_corruption(&error) => {
                warn_corrupt(db_path, &error);
                index.rebuild_after_corruption(store)?;
                Ok(index)
            }
            Err(error) => Err(error),
        }
    }

    fn init(conn: Connection, store_id: String) -> Result<Self, IndexError> {
        // HS2-7T5YT7: SQLite's built-in date conversion loses precision for
        // sub-millisecond comparisons. This uses the same parser as file queries.
        conn.create_scalar_function(
            COMPARE_TIMESTAMP_BOUND,
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let value = context.get::<Option<String>>(0)?;
                let bound = context.get_or_create_aux(1, |raw| raw.as_str().map(Timestamp::new))?;
                Ok(value.map(|raw| Timestamp::new(raw).compare_bound(&bound) as i64))
            },
        )?;
        // HS2-CC8MBX: rules the file scan applies in Rust, so both paths agree. A blocked
        // reason counts once any whitespace is trimmed (SQLite's trim() strips spaces only);
        // a category key folds Unicode case and collapses runs of spaces or hyphens.
        conn.create_scalar_function(
            "hotsheet_has_text",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let value = context.get::<Option<String>>(0)?;
                Ok(i64::from(value.is_some_and(|text| !text.trim().is_empty())))
            },
        )?;
        conn.create_scalar_function(
            "hotsheet_category_key",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let value = context.get::<Option<String>>(0)?;
                Ok(value.map(|category| hotsheet_ticketing::saved_views::category_key(&category)))
            },
        )?;
        // HS2-QZCX05: attachment globs use the file scan's matcher (Unicode case folding,
        // `*` only), where SQLite `LIKE` folds ASCII only and treats `_` specially.
        conn.create_scalar_function(
            "hotsheet_filename_glob",
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let pattern = context.get::<String>(0)?;
                let name = context.get::<Option<String>>(1)?.unwrap_or_default();
                Ok(i64::from(hotsheet_ticketing::ops::filename_glob_matches(
                    &pattern, &name,
                )))
            },
        )?;
        // HS2-7TYHES: the file scan's text rule (`ops::matches_text`) for a search FTS
        // tokens cannot express. Arguments: the lowercased needle, then the FTS row's
        // slug, title, tags, details, notes, attachments, and legacy number; multi-valued columns keep
        // each value apart with FTS_VALUE_SEPARATOR, so a match never spans two values.
        conn.create_scalar_function(
            TEXT_CONTAINS,
            8,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let needle = context.get::<String>(0)?;
                for column in 1..8 {
                    let value = context.get::<Option<String>>(column)?.unwrap_or_default();
                    if value
                        .split(FTS_VALUE_SEPARATOR)
                        .any(|part| part.to_lowercase().contains(&needle))
                    {
                        return Ok(1_i64);
                    }
                }
                Ok(0_i64)
            },
        )?;
        // HS2-M9F08J: 1 only when both are valid instants and the first is later, so a
        // malformed lease never reads as live (the Rust predicate's rule).
        conn.create_scalar_function(
            "hotsheet_timestamp_after",
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let value = context.get::<Option<String>>(0)?;
                let bound = context.get::<String>(1)?;
                Ok(
                    value.is_some_and(|raw| Timestamp::new(raw).is_after(&Timestamp::new(bound)))
                        as i64,
                )
            },
        )?;
        conn.create_scalar_function(
            "hotsheet_effective_due_on",
            3,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let own: Option<String> = context.get(0)?;
                let milestone: Option<String> = context.get(1)?;
                let dates = context.get_or_create_aux(2, |raw| {
                    serde_json::from_str::<std::collections::BTreeMap<String, String>>(
                        raw.as_str()?,
                    )
                    .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
                })?;
                let lent = milestone
                    .as_ref()
                    .and_then(|id| dates.get(id))
                    .map(String::as_str);
                Ok(
                    hotsheet_ticketing::milestone_rollup::earlier_due_on(own.as_deref(), lent)
                        .map(str::to_owned),
                )
            },
        )?;
        conn.create_scalar_function(
            "hotsheet_due_deadline_ms",
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                use hotsheet_ticketing::project_time_zone::{ProjectTimeZone, resolve_time_zone};
                let date: Option<String> = context.get(0)?;
                let zone = context.get_or_create_aux(1, |raw| {
                    raw.as_str().map(|name| {
                        resolve_time_zone(name)
                            .map_or_else(|| ProjectTimeZone::utc().zone, |(_, zone)| zone)
                    })
                })?;
                Ok(hotsheet_ticketing::milestone_rollup::due_deadline_ms(
                    date.as_deref(),
                    &zone,
                ))
            },
        )?;
        conn.create_scalar_function(
            "hotsheet_commit_references",
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let slug: String = context.get(0)?;
                let references = context.get_or_create_aux(1, |raw| {
                    serde_json::from_str::<Vec<String>>(raw.as_str()?)
                        .map(CommitReferences::new)
                        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
                })?;
                Ok(references.contains(&slug))
            },
        )?;
        // Check and (re)create the schema in one write transaction: a concurrent opener of
        // the same fresh file waits here, then re-reads the version the winner committed
        // instead of dropping its tables or duplicating `schema_version` (HS2-SY8T90).
        let transaction =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)?;
        let has_meta: bool = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='index_meta'",
                [],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        let version: Option<i64> = if has_meta {
            conn.query_row(
                "SELECT value FROM index_meta WHERE key='schema_version'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| s.parse().ok())
        } else {
            None
        };

        if version != Some(SCHEMA_VERSION) {
            conn.execute_batch(
                "DROP TABLE IF EXISTS tickets; DROP TABLE IF EXISTS tags; \
                 DROP TABLE IF EXISTS assignees; DROP TABLE IF EXISTS reviews; DROP TABLE IF EXISTS phase_spans; \
                 DROP TABLE IF EXISTS tickets_fts; DROP TABLE IF EXISTS index_meta;",
            )?;
            conn.execute_batch(SCHEMA)?;
            conn.execute(
                "INSERT INTO index_meta(key, value) VALUES('schema_version', ?1)",
                params![SCHEMA_VERSION.to_string()],
            )?;
        }
        transaction.commit()?;
        Ok(Self {
            conn,
            store_id,
            path: None,
            file_id: None,
            bulk_write: std::cell::Cell::new(false),
        })
    }

    /// Read an `index_meta` value by key.
    fn get_meta(&self, key: &str) -> Result<Option<String>, IndexError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM index_meta WHERE key=?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Upsert an `index_meta` value.
    fn set_meta(&self, key: &str, value: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "INSERT INTO index_meta(key, value) VALUES(?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Every indexed ticket row of this store (all statuses, Trash included) — the same
    /// population a full store walk parses, answered without opening a ticket file. `GET
    /// /health` falls back to it while its bounded store scan is still running (HS2-9PPDR1).
    pub fn ticket_count(&self) -> Result<usize, IndexError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM tickets WHERE store_id=?1",
            params![self.store_id],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// The stored content hash for a ticket, or `None` if not indexed (change detection).
    pub fn content_hash(&self, id: &Ulid) -> Result<Option<String>, IndexError> {
        Ok(self
            .conn
            .query_row(
                "SELECT content_hash FROM tickets WHERE store_id=?1 AND id=?2",
                params![self.store_id, id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Every indexed ticket's content hash in one query, for a caller that compares a whole
    /// store walk against the index without holding the index lock per file (HS2-P867K1).
    /// Rows whose id is not a ULID are skipped.
    pub fn content_hashes(&self) -> Result<std::collections::HashMap<Ulid, String>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, content_hash FROM tickets WHERE store_id=?1")?;
        let rows = stmt.query_map(params![self.store_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut hashes = std::collections::HashMap::new();
        for row in rows {
            let (id, hash) = row?;
            if let Ok(id) = Ulid::from_string(&id) {
                hashes.insert(id, hash);
            }
        }
        Ok(hashes)
    }

    /// Resolve an exact ULID or case-insensitive slug from the indexed projection.
    /// This is the bounded lookup used before reading one source ticket file.
    pub fn resolve_id(&self, needle: &str) -> Result<Option<Ulid>, IndexError> {
        if let Ok(id) = Ulid::from_string(needle) {
            return Ok(self.content_hash(&id)?.is_some().then_some(id));
        }
        let value = self
            .conn
            .query_row(
                "SELECT id FROM tickets WHERE store_id=?1 AND slug=?2 COLLATE NOCASE LIMIT 1",
                params![self.store_id, needle],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if let Some(id) = value {
            return Ok(Ulid::from_string(&id).ok());
        }
        // Fall back to the retained HS1 ticket number so legacy references (e.g. `HS-1234`)
        // resolve to the imported ticket (HS2-4H2ZR1).
        let legacy = self
            .conn
            .query_row(
                "SELECT id FROM tickets WHERE store_id=?1 AND legacy_number=?2 COLLATE NOCASE LIMIT 1",
                params![self.store_id, needle],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(legacy.and_then(|id| Ulid::from_string(&id).ok()))
    }

    /// Every indexed ticket id whose slug equals `slug` (ASCII case-insensitive), lowest
    /// ULID first. A slug is normally unique, but a derived-code collision or a moved
    /// tombstone can share it; the caller verifies each candidate against its file
    /// (HS2-ZXFNE6).
    pub fn slug_candidates(&self, slug: &str) -> Result<Vec<Ulid>, IndexError> {
        let mut statement = self.conn.prepare(
            "SELECT id FROM tickets WHERE store_id=?1 AND slug=?2 COLLATE NOCASE ORDER BY id",
        )?;
        let ids = statement
            .query_map(params![self.store_id, slug], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids
            .into_iter()
            .filter_map(|id| Ulid::from_string(&id).ok())
            .collect())
    }

    /// Ids of every indexed open ticket (not started, started or backlog, with no close
    /// outcome), lowest ULID first. A store-wide read such as the note-doctor sweep
    /// (HS2-AYSFZ1) reads only these files instead of walking closed history.
    pub fn open_ticket_ids(&self) -> Result<Vec<Ulid>, IndexError> {
        let mut statement = self.conn.prepare(
            "SELECT id FROM tickets WHERE store_id=?1 AND close_reason IS NULL \
             AND status IN ('not_started','started','backlog') ORDER BY id",
        )?;
        let ids = statement
            .query_map(params![self.store_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids
            .into_iter()
            .filter_map(|id| Ulid::from_string(&id).ok())
            .collect())
    }

    /// Record the bytes currently present for an already-indexed ticket without
    /// replacing its last healthy searchable projection. The stale row remains
    /// searchable, but cannot supply a phase-report sample while the source is
    /// unparseable. Even a repair that restores the prior bytes triggers an upsert.
    pub fn record_source_hash(&self, id: &Ulid, content_hash: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "UPDATE tickets SET content_hash=?1,phase_report_eligible=0 WHERE store_id=?2 AND id=?3",
            params![content_hash, self.store_id, id.to_string()],
        )?;
        self.note_written(&id.to_string())
    }

    /// HS2-TRY0RD: remember that the index wrote this ticket since the Git state was last
    /// recorded, so the next fast-path reconcile re-reads its file.
    fn note_written(&self, id: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO index_meta(key, value) VALUES(?1, '')",
            params![format!("{WRITTEN_META_PREFIX}{id}")],
        )?;
        Ok(())
    }

    /// The tickets written since the Git state was last recorded (HS2-TRY0RD).
    fn written_ids(&self) -> Result<Vec<Ulid>, IndexError> {
        let mut statement = self
            .conn
            .prepare("SELECT key FROM index_meta WHERE substr(key, 1, ?1) = ?2")?;
        let keys = statement
            .query_map(
                params![WRITTEN_META_PREFIX.len() as i64, WRITTEN_META_PREFIX],
                |row| row.get::<_, String>(0),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(keys
            .iter()
            .filter_map(|key| key.strip_prefix(WRITTEN_META_PREFIX))
            .filter_map(|id| Ulid::from_string(id).ok())
            .collect())
    }

    /// Forget the written tickets once a reconcile or rebuild has read them all.
    fn clear_written(&self) -> Result<(), IndexError> {
        self.conn.execute(
            "DELETE FROM index_meta WHERE substr(key, 1, ?1) = ?2",
            params![WRITTEN_META_PREFIX.len() as i64, WRITTEN_META_PREFIX],
        )?;
        Ok(())
    }

    /// Insert or update a ticket's index rows + FTS entry.
    ///
    /// HS2-GSF7AH: every statement runs in one transaction (a savepoint inside a caller's
    /// transaction; a whole-store reconcile or rebuild runs it bare, HS2-X4GZT7), so a
    /// failure or a crash part-way leaves the previous projection whole; and the content hash is written last, so no partial
    /// projection can ever carry the hash that tells reconcile the row is current.
    pub fn upsert(
        &self,
        t: &Ticket,
        file_path: &str,
        content_hash: &str,
    ) -> Result<(), IndexError> {
        self.atomically(|| self.upsert_rows(t, file_path, content_hash))
    }

    fn upsert_rows(
        &self,
        t: &Ticket,
        file_path: &str,
        content_hash: &str,
    ) -> Result<(), IndexError> {
        let id = t.id.to_string();
        let feedback_needed = t.feedback_needed() as i64;
        let phase_report_eligible =
            hotsheet_ticketing::phase_report::reportable_completion(t).is_some();
        let tags_json = serde_json::to_string(&t.tags).unwrap_or_else(|_| "[]".into());
        let blocked_json = serde_json::to_string(
            &t.blocked_by
                .iter()
                .map(|u| u.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap_or_else(|_| "[]".into());
        let attachment_names_json = serde_json::to_string(
            &t.attachments
                .iter()
                .map(|attachment| attachment.filename.as_str())
                .collect::<Vec<_>>(),
        )
        .unwrap_or_else(|_| "[]".into());

        self.conn.execute(
            "INSERT INTO tickets(store_id,id,slug,title,details,category,priority,priority_rank,\
             status,status_rank,close_reason,duplicate_of,closed_at,up_next,tags_json,blocked_by_json,blocked_reason,\
             attachment_names_json,created_at,updated_at,completed_at,verified_at,claimed_by,claim_lease_expires_at,\
             worker_label,claim_count,file_path,content_hash,feedback_needed,has_media_annotation,legacy_number,claim_eta_at,claim_started_at,latest_confidence,started_phase,started_phase_since,created_by_json,group_name,group_key,claim_host,milestone_id,due_on,created_sort_key,updated_sort_key,phase_report_eligible) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37,?38,?39,?40,?41,?42,?43,?44,?45) \
             ON CONFLICT(store_id,id) DO UPDATE SET \
             slug=excluded.slug,title=excluded.title,details=excluded.details,category=excluded.category,\
             priority=excluded.priority,priority_rank=excluded.priority_rank,status=excluded.status,\
             status_rank=excluded.status_rank,close_reason=excluded.close_reason,duplicate_of=excluded.duplicate_of,\
             closed_at=excluded.closed_at,up_next=excluded.up_next,tags_json=excluded.tags_json,\
             blocked_by_json=excluded.blocked_by_json,blocked_reason=excluded.blocked_reason,attachment_names_json=excluded.attachment_names_json,created_at=excluded.created_at,updated_at=excluded.updated_at,\
             completed_at=excluded.completed_at,verified_at=excluded.verified_at,claimed_by=excluded.claimed_by,\
             claim_lease_expires_at=excluded.claim_lease_expires_at,worker_label=excluded.worker_label,\
             claim_count=excluded.claim_count,file_path=excluded.file_path,\
             feedback_needed=excluded.feedback_needed,has_media_annotation=excluded.has_media_annotation,\
             legacy_number=excluded.legacy_number,claim_eta_at=excluded.claim_eta_at,claim_started_at=excluded.claim_started_at,\
             latest_confidence=excluded.latest_confidence,started_phase=excluded.started_phase,\
             started_phase_since=excluded.started_phase_since,created_by_json=excluded.created_by_json,\
             group_name=excluded.group_name,group_key=excluded.group_key,claim_host=excluded.claim_host,\
             milestone_id=excluded.milestone_id,due_on=excluded.due_on,\
             created_sort_key=excluded.created_sort_key,updated_sort_key=excluded.updated_sort_key,\
             phase_report_eligible=excluded.phase_report_eligible",
            params![
                self.store_id, id, t.slug, t.title, t.details, t.category,
                enum_str(&t.priority), priority_rank(t.priority) as i64,
                enum_str(&t.status), t.status as i64,
                t.close_reason.as_ref().map(enum_str), t.duplicate_of,
                ts(&t.closed_at), t.up_next as i64, tags_json, blocked_json, t.blocked_reason, attachment_names_json,
                t.created_at.as_str(), t.updated_at.as_str(), ts(&t.completed_at), ts(&t.verified_at),
                t.claimed_by, ts(&t.claim_lease_expires_at), t.worker_label, t.claim_count,
                file_path, "", feedback_needed,
                t.attachments.iter().any(|attachment| !attachment.annotations.is_empty()) as i64,
                t.legacy_number, ts(&t.claim_eta_at),
                hotsheet_ticketing::ops::claim_started_at(t).map(|at| at.as_str().to_string()),
                hotsheet_ticketing::ops::latest_confidence(t).map(|score| i64::from(score.get())),
                t.started_phase.as_ref().map(enum_str),
                hotsheet_ticketing::phase_timing::started_phase_since(t).map(|at| at.as_str().to_string()),
                t.created_by.as_ref().and_then(|actor| serde_json::to_string(actor).ok()),
                t.group, t.group.as_deref().map(hotsheet_model::group_value_key),
                t.claim_host,
                t.milestone, t.due_on,
                timestamp_sort_blob(t.created_at.sort_key()),
                timestamp_sort_blob(t.updated_at.sort_key()),
                phase_report_eligible,
            ],
        )?;

        // Closed spans feed per-store estimates and the checkout timeline (HS2-9AP3M3).
        self.conn.execute(
            "DELETE FROM phase_spans WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        for (phase, duration_ms) in hotsheet_ticketing::phase_timing::closed_phase_durations(t) {
            self.conn.execute(
                "INSERT INTO phase_spans(store_id,ticket_id,phase,duration_ms) VALUES(?1,?2,?3,?4)",
                params![self.store_id, id, enum_str(&phase), duration_ms as i64],
            )?;
        }

        let rowid: i64 = self.conn.query_row(
            "SELECT rowid FROM tickets WHERE store_id=?1 AND id=?2",
            params![self.store_id, id],
            |r| r.get(0),
        )?;

        // tags table
        self.conn.execute(
            "DELETE FROM tags WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        for tag in &t.tags {
            self.conn.execute(
                "INSERT INTO tags(store_id,ticket_id,tag) VALUES(?1,?2,?3)",
                params![self.store_id, id, tag],
            )?;
        }

        // assignees facet (HS2-89) — the assignee query filter joins on this, like tags.
        self.conn.execute(
            "DELETE FROM assignees WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        for a in &t.assignees {
            self.conn.execute(
                "INSERT INTO assignees(store_id,ticket_id,assignee) VALUES(?1,?2,?3)",
                params![self.store_id, id, a],
            )?;
        }

        // reviews facet (HS2-T84F9F) — the review-requested filter joins on the person `who`.
        self.conn.execute(
            "DELETE FROM reviews WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        for r in &t.review_requests {
            self.conn.execute(
                "INSERT INTO reviews(store_id,ticket_id,who,requested_by) VALUES(?1,?2,?3,?4)",
                params![self.store_id, id, r.who, r.requested_by],
            )?;
        }

        // HS2-H5RN1C: normalize with Rust, exactly as the file scan does. The
        // case-sensitive trigram tokenizer must not add SQLite's different Unicode
        // folding (for example, long s must not become ASCII s).
        let notes = t
            .notes
            .iter()
            .map(|n| n.text.as_str())
            .collect::<Vec<_>>()
            .join(FTS_VALUE_SEPARATOR);
        let attachments = t
            .attachments
            .iter()
            .map(|attachment| attachment.filename.as_str())
            .collect::<Vec<_>>()
            .join(FTS_VALUE_SEPARATOR);
        self.conn
            .execute("DELETE FROM tickets_fts WHERE rowid=?1", params![rowid])?;
        #[cfg(test)]
        write_fault::check(write_fault::Point::AfterFtsDelete)?;
        self.conn.execute(
            "INSERT INTO tickets_fts(rowid,slug,title,tags,details,notes,attachments,legacy_number) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![rowid, t.slug.to_lowercase(), t.title.to_lowercase(), t.tags.join(FTS_VALUE_SEPARATOR).to_lowercase(), t.details.to_lowercase(), notes.to_lowercase(), attachments.to_lowercase(), t.legacy_number.clone().unwrap_or_default().to_lowercase()],
        )?;
        // Last: the hash reconcile compares, once every other row is in place.
        self.conn.execute(
            "UPDATE tickets SET content_hash=?1 WHERE store_id=?2 AND id=?3",
            params![content_hash, self.store_id, id],
        )?;
        self.note_written(&id)
    }

    /// HS2-GSF7AH: run one ticket's index write as a single unit. Outside a transaction it
    /// is its own `BEGIN IMMEDIATE` transaction (taking the write lock up front, so two
    /// writers never deadlock upgrading); inside a caller's transaction it is a savepoint,
    /// so that outer transaction still nests and decides. An error rolls the whole write
    /// back. A whole-store reconcile or rebuild (`bulk_write`) runs it bare instead: its
    /// own transaction is discarded on any error (HS2-X4GZT7).
    fn atomically<T>(
        &self,
        write: impl FnOnce() -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        const SAVEPOINT: &str = "hotsheet_ticket_write";
        let outermost = self.conn.is_autocommit();
        if !outermost && self.bulk_write.get() {
            // The enclosing bulk transaction rolls back as a whole on this error.
            return write();
        }
        if outermost {
            self.conn.execute_batch("BEGIN IMMEDIATE")?;
        } else {
            self.conn.execute_batch(&format!("SAVEPOINT {SAVEPOINT}"))?;
        }
        let rollback = || {
            // Best effort: the write's own error is what the caller must see.
            let _ = if outermost {
                self.conn.execute_batch("ROLLBACK")
            } else {
                self.conn
                    .execute_batch(&format!("ROLLBACK TO {SAVEPOINT}; RELEASE {SAVEPOINT}"))
            };
        };
        let value = match write() {
            Ok(value) => value,
            Err(error) => {
                rollback();
                return Err(error);
            }
        };
        let finish = if outermost {
            self.conn.execute_batch("COMMIT")
        } else {
            self.conn.execute_batch(&format!("RELEASE {SAVEPOINT}"))
        };
        if let Err(error) = finish {
            rollback();
            return Err(error.into());
        }
        Ok(value)
    }

    /// Remove a ticket from the index (a hard-removed / moved-away file), as one unit
    /// (HS2-GSF7AH): a failure part-way leaves the row and every facet in place.
    pub fn delete(&self, id: &Ulid) -> Result<(), IndexError> {
        self.atomically(|| self.delete_rows(id))
    }

    fn delete_rows(&self, id: &Ulid) -> Result<(), IndexError> {
        let id = id.to_string();
        if let Some(rowid) = self
            .conn
            .query_row(
                "SELECT rowid FROM tickets WHERE store_id=?1 AND id=?2",
                params![self.store_id, id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            self.conn
                .execute("DELETE FROM tickets_fts WHERE rowid=?1", params![rowid])?;
            #[cfg(test)]
            write_fault::check(write_fault::Point::AfterFtsDelete)?;
        }
        self.conn.execute(
            "DELETE FROM tickets WHERE store_id=?1 AND id=?2",
            params![self.store_id, id],
        )?;
        self.conn.execute(
            "DELETE FROM tags WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        self.conn.execute(
            "DELETE FROM assignees WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        self.conn.execute(
            "DELETE FROM reviews WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        self.conn.execute(
            "DELETE FROM phase_spans WHERE store_id=?1 AND ticket_id=?2",
            params![self.store_id, id],
        )?;
        self.note_written(&id)
    }

    /// Typical duration of each requested phase in this store. Omits phases with too
    /// little history and ignores trashed or moved tickets (HS2-YDGM04, HS2-9AP3M3).
    pub fn typical_phase_durations(
        &self,
        phases: impl IntoIterator<Item = StartedPhase>,
    ) -> Result<HashMap<StartedPhase, u64>, IndexError> {
        let phases: HashSet<_> = phases.into_iter().collect();
        let mut typical = HashMap::new();
        if phases.is_empty() {
            return Ok(typical);
        }
        let mut stmt = self.conn.prepare(
            "SELECT p.duration_ms FROM phase_spans p CROSS JOIN tickets t \
             ON t.store_id=p.store_id AND t.id=p.ticket_id \
             WHERE p.store_id=?1 AND p.phase=?2 AND p.duration_ms>=0 \
             AND t.status NOT IN ('deleted','moved')",
        )?;
        for phase in phases {
            let key = hotsheet_ticketing::phase_report::phase_key(phase);
            let values = stmt
                .query_map(params![self.store_id, key], |row| row.get::<_, u64>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(duration) = hotsheet_ticketing::phase_timing::typical_phase_duration(values)
            {
                typical.insert(phase, duration);
            }
        }
        Ok(typical)
    }

    /// Wall time in one phase, summed per ticket eligible for the unbounded phase
    /// report. The checkout combines samples from its linked stores before finding
    /// the median, so a store with one ticket contributes only one sample.
    pub fn completed_phase_durations(&self, phase: StartedPhase) -> Result<Vec<u64>, IndexError> {
        // Start with the requested phase's indexed range, in ticket order, even when
        // statistics would favor scanning the ticket table and regrouping its matches.
        let mut stmt = self.conn.prepare(
            "SELECT SUM(p.duration_ms) FROM phase_spans p CROSS JOIN tickets t \
             ON t.store_id=p.store_id AND t.id=p.ticket_id \
             WHERE p.store_id=?1 AND p.phase=?2 AND t.phase_report_eligible=1 \
             GROUP BY p.ticket_id",
        )?;
        Ok(stmt
            .query_map(
                params![
                    self.store_id,
                    hotsheet_ticketing::phase_report::phase_key(phase)
                ],
                |row| row.get::<_, u64>(0),
            )?
            .collect::<Result<Vec<_>, _>>()?)
    }

    /// Drop all rows and rebuild from a full store walk. Always safe (disposable).
    pub fn rebuild_from_store(&self, store: &FsStore) -> Result<usize, IndexError> {
        self.rebuild_from_paths(store, ticket_files(store)?)
    }

    fn rebuild_from_paths(
        &self,
        store: &FsStore,
        paths: Vec<PathBuf>,
    ) -> Result<usize, IndexError> {
        let transaction = self.conn.unchecked_transaction()?;
        self.conn
            .execute_batch(
                "DELETE FROM tickets; DELETE FROM tags; DELETE FROM assignees; DELETE FROM reviews; DELETE FROM phase_spans; DELETE FROM tickets_fts;",
            )?;
        let count = self.in_bulk_write(|| self.rebuild_rows(paths))?;
        self.record_git_state(store)?;
        transaction.commit()?;
        Ok(count)
    }

    /// HS2-X4GZT7: run a whole-store write loop inside its caller's transaction without
    /// a per-ticket savepoint (see `bulk_write`). Restores the previous flag either way.
    fn in_bulk_write<T>(
        &self,
        write: impl FnOnce() -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        let previous = self.bulk_write.replace(true);
        let cache: i64 = self
            .conn
            .pragma_query_value(None, "cache_size", |row| row.get(0))?;
        self.conn
            .pragma_update(None, "cache_size", BULK_WRITE_CACHE_KIB)?;
        let result = write();
        let restored = self.conn.pragma_update(None, "cache_size", cache);
        self.bulk_write.set(previous);
        let value = result?;
        restored?;
        Ok(value)
    }

    fn rebuild_rows(&self, paths: Vec<PathBuf>) -> Result<usize, IndexError> {
        let mut count = 0;
        for path in paths {
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    warn_vanished_ticket(&path, "rebuild");
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            // Resilience (HS2-PRVPCQ): a corrupt file must not abort a full rebuild — the
            // healthy tickets still index, the bad one is skipped with a warning.
            let ticket = match parse_ticket(&path, &bytes) {
                Ok(ticket) => ticket,
                Err(error) => {
                    tracing::warn!("skipping unparseable ticket {}: {error}", path.display());
                    continue;
                }
            };
            self.upsert(&ticket, &path.display().to_string(), &hash_bytes(&bytes))?;
            count += 1;
        }
        Ok(count)
    }

    /// Bring the (kept) index up to date with the store: re-parse + upsert only files
    /// whose content hash changed, and delete rows whose file is gone. Returns
    /// `(upserted, deleted)`. Cheaper than a full rebuild on a warm index — this is
    /// what makes "restore from disk on launch" fast (`docs/03` §3.4).
    pub fn reconcile(&self, store: &FsStore) -> Result<(usize, usize), IndexError> {
        let (upserted, deleted, _) = self.reconcile_with_invalidations(store)?;
        Ok((upserted, deleted))
    }

    /// As [`Self::reconcile`], also report when a corrupt file's source hash
    /// changed while its last healthy row was retained. A watcher must invalidate
    /// clients for that transition even though no row was upserted (HS2-R6FZ54).
    pub fn reconcile_with_invalidations(
        &self,
        store: &FsStore,
    ) -> Result<(usize, usize, bool), IndexError> {
        let mut details = ReconcileDetails::default();
        let (upserted, deleted) = self.reconcile_with_details(store, &mut details)?;
        Ok((upserted, deleted, details.corrupt_source_changed))
    }

    /// Reconcile a watched store and retain milestone transitions through the committed write.
    pub fn reconcile_for_watcher(&self, store: &FsStore) -> Result<WatchReconcile, IndexError> {
        let mut details = ReconcileDetails {
            milestone_moves: Some(Vec::new()),
            ..Default::default()
        };
        let (upserted, deleted) = self.reconcile_with_details(store, &mut details)?;
        Ok(WatchReconcile {
            index_changed: upserted + deleted > 0 || details.corrupt_source_changed,
            milestone_moves: details.milestone_moves.unwrap_or_default(),
        })
    }

    fn reconcile_with_details(
        &self,
        store: &FsStore,
        details: &mut ReconcileDetails,
    ) -> Result<(usize, usize), IndexError> {
        // One IMMEDIATE write transaction: each ticket's upsert is several statements (row
        // upsert, then delete + reinsert of its tags/assignees/reviews), so two openers
        // reconciling the same file must not interleave them. The later reconciler waits
        // on the busy timeout, then sees the winner's hashes and has nothing left to do
        // (HS2-0ATCY8).
        let transaction = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let counts = self.in_bulk_write(|| self.reconcile_in_transaction(store, details))?;
        transaction.commit()?;
        Ok(counts)
    }

    fn reconcile_in_transaction(
        &self,
        store: &FsStore,
        details: &mut ReconcileDetails,
    ) -> Result<(usize, usize), IndexError> {
        // Once an index has a Git baseline, reconcile the union of the committed HEAD
        // delta, current worktree delta, and the previous worktree delta. The last set is
        // essential when a dirty file is reverted or removed: it must be refreshed even
        // though it no longer appears in the current status. This makes warm reads
        // O(changed ticket files) instead of O(all ticket files), without hiding direct
        // edits made outside Hot Sheet.
        //
        // The baseline is trusted only when the store's own repository (or the enclosing
        // repository that tracks it as a designated root) recorded it. An unrelated
        // parent checkout, an owner change, or a cache from before owner tracking takes
        // the full walk instead (HS2-ABV2J3).
        let baseline = store
            .git_baseline()
            .map_err(|e| IndexError::Store(e.to_string()))?;
        if let Some(baseline) = baseline {
            let stored_head = self.get_meta("head")?;
            let stored_owner = self.get_meta(GIT_OWNER_META)?;
            if let (Some(stored), true) = (
                stored_head,
                stored_owner.as_deref() == Some(baseline.owner_key.as_str()),
            ) {
                // A stored HEAD the repository no longer has (rewritten or replaced
                // history) cannot produce a delta; fall through to the full walk.
                let committed = if stored == baseline.head {
                    Some(Vec::new())
                } else {
                    store
                        .changed_ticket_ids_between(&stored, &baseline.head)
                        .ok()
                };
                if let Some(mut ids) = committed {
                    ids.extend(baseline.dirty.iter().copied());
                    ids.extend(self.previous_dirty_ids()?);
                    // HS2-TRY0RD: and every ticket the watcher or a server write indexed
                    // since, which a revert or reset may have taken back out of the files.
                    ids.extend(self.written_ids()?);
                    ids.sort();
                    ids.dedup();
                    let result = self.reconcile_ids(store, ids, details)?;
                    self.write_git_state(&baseline)?;
                    return Ok(result);
                }
            }
        }
        let result = self.reconcile_full(store, details)?;
        self.record_git_state(store)?;
        Ok(result)
    }

    fn reconcile_ids(
        &self,
        store: &FsStore,
        ids: impl IntoIterator<Item = Ulid>,
        details: &mut ReconcileDetails,
    ) -> Result<(usize, usize), IndexError> {
        let mut upserted = 0;
        let mut deleted = 0;
        for id in ids {
            let path = store.ticket_path(&id);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let hash = hash_bytes(&bytes);
                    if self.content_hash(&id)?.as_deref() != Some(hash.as_str()) {
                        // Resilience (HS2-PRVPCQ): skip a corrupt file rather than aborting
                        // the delta reconcile; the healthy changed tickets still index.
                        let ticket = match parse_ticket(&path, &bytes) {
                            Ok(ticket) => ticket,
                            Err(error) => {
                                self.record_source_hash(&id, &hash)?;
                                details.corrupt_source_changed = true;
                                tracing::warn!(
                                    "skipping unparseable ticket {}: {error}",
                                    path.display()
                                );
                                continue;
                            }
                        };
                        details.record_milestone(self, &ticket)?;
                        self.upsert(&ticket, &path.display().to_string(), &hash)?;
                        upserted += 1;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if self.content_hash(&id)?.is_some() {
                        self.delete(&id)?;
                        warn_vanished_ticket(&path, "delta reconcile");
                        deleted += 1;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok((upserted, deleted))
    }

    fn previous_dirty_ids(&self) -> Result<Vec<Ulid>, IndexError> {
        let values = self
            .get_meta("dirty_ticket_ids")?
            .and_then(|value| serde_json::from_str::<Vec<String>>(&value).ok())
            .unwrap_or_default();
        Ok(values
            .into_iter()
            .filter_map(|value| Ulid::from_string(&value).ok())
            .collect())
    }

    /// Record the store's current Git baseline after a full walk, or clear any older
    /// one when the store has no trusted baseline now.
    fn record_git_state(&self, store: &FsStore) -> Result<(), IndexError> {
        match store
            .git_baseline()
            .map_err(|e| IndexError::Store(e.to_string()))?
        {
            Some(baseline) => self.write_git_state(&baseline),
            None => {
                self.conn.execute(
                    "DELETE FROM index_meta WHERE key IN ('head', 'dirty_ticket_ids', ?1)",
                    params![GIT_OWNER_META],
                )?;
                self.clear_written()
            }
        }
    }

    fn write_git_state(&self, baseline: &StoreGitBaseline) -> Result<(), IndexError> {
        self.set_meta(GIT_OWNER_META, &baseline.owner_key)?;
        self.set_meta("head", &baseline.head)?;
        self.set_meta(
            "dirty_ticket_ids",
            &serde_json::to_string(
                &baseline
                    .dirty
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            )
            .unwrap_or_else(|_| "[]".into()),
        )?;
        // Every written ticket has just been read against its file (HS2-TRY0RD).
        self.clear_written()
    }

    /// Full hash-walk reconcile: re-read every ticket file, upsert those whose content
    /// changed, delete index rows whose file is gone. Always correct (the fallback).
    fn reconcile_full(
        &self,
        store: &FsStore,
        details: &mut ReconcileDetails,
    ) -> Result<(usize, usize), IndexError> {
        self.reconcile_full_paths(ticket_files(store)?, details)
    }

    fn reconcile_full_paths(
        &self,
        paths: Vec<PathBuf>,
        details: &mut ReconcileDetails,
    ) -> Result<(usize, usize), IndexError> {
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut upserted = 0;
        for path in paths {
            // The filename stem is the ticket ULID.
            let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| Ulid::from_string(s).ok())
            else {
                continue;
            };
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    warn_vanished_ticket(&path, "reconcile");
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            seen.insert(id.to_string());
            let hash = hash_bytes(&bytes);
            if self.content_hash(&id)?.as_deref() != Some(hash.as_str()) {
                // Resilience (HS2-PRVPCQ): a single unparseable ticket file must not abort
                // the whole reconcile — that would leave the server unable to open the
                // project at all. Skip the bad file (keeping any prior good row so it's not
                // deleted) and keep indexing the healthy ones.
                let ticket = match parse_ticket(&path, &bytes) {
                    Ok(ticket) => ticket,
                    Err(error) => {
                        self.record_source_hash(&id, &hash)?;
                        details.corrupt_source_changed = true;
                        tracing::warn!("skipping unparseable ticket {}: {error}", path.display());
                        continue;
                    }
                };
                details.record_milestone(self, &ticket)?;
                self.upsert(&ticket, &path.display().to_string(), &hash)?;
                upserted += 1;
            }
        }

        let existing: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM tickets WHERE store_id=?1")?;
            stmt.query_map(params![self.store_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        let mut deleted = 0;
        for id in existing {
            if !seen.contains(&id)
                && let Ok(u) = Ulid::from_string(&id)
            {
                self.delete(&u)?;
                deleted += 1;
            }
        }
        Ok((upserted, deleted))
    }

    /// Every grouped ticket of this store, for the group directory (HS2-PDSHNN): listing,
    /// canonical spelling reuse, and rename/ungroup candidates without a store walk.
    pub fn group_members(
        &self,
    ) -> Result<Vec<hotsheet_ticketing::groups::GroupMember>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, group_name, status FROM tickets \
             WHERE store_id=?1 AND group_key IS NOT NULL AND status IS NOT 'moved' ORDER BY id",
        )?;
        let rows = stmt
            .query_map(params![self.store_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, name, status)| {
                Some(hotsheet_ticketing::groups::GroupMember {
                    id: Ulid::from_string(&id).ok()?.to_string(),
                    value: name,
                    live: status.as_deref() != Some("deleted"),
                })
            })
            .collect())
    }

    /// The milestone id the index holds for one ticket (HS2-A820C1): `None` when the ticket
    /// is not indexed or names none. Read before a re-index so a change event can name the
    /// old and new milestone.
    pub fn milestone_id(&self, id: &Ulid) -> Result<Option<String>, IndexError> {
        Ok(self
            .conn
            .query_row(
                "SELECT milestone_id FROM tickets WHERE store_id=?1 AND id=?2",
                params![self.store_id, id.to_string()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Every ticket of this store that names a milestone (HS2-A820C1, docs/38 §38.4), in
    /// every status: live, archived, Trash, and `moved` tombstones, so the roll-up can
    /// count dropped members and skip tombstones without a store walk.
    pub fn milestone_members(&self) -> Result<Vec<TicketRow>, IndexError> {
        let mut rows = Vec::new();
        for collection in [TicketCollection::All, TicketCollection::Trash] {
            rows.extend(self.query(&TicketQuery {
                collection: Some(collection),
                has_milestone: Some(true),
                ..TicketQuery::default()
            })?);
        }
        Ok(rows)
    }

    /// Run a structured + full-text query, returning list rows.
    pub fn query(&self, q: &TicketQuery) -> Result<Vec<TicketRow>, IndexError> {
        let mut wheres = vec!["t.store_id = ?".to_string()];
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(self.store_id.clone())];

        if let Some(s) = q.status {
            wheres.push("t.status = ?".into());
            args.push(Box::new(enum_str(&s)));
        }
        if let Some(collection) = q.collection {
            wheres.push(match collection {
                TicketCollection::Queue => {
                    "t.status <> 'backlog' AND t.status NOT IN ('archive','deleted','moved')".into()
                }
                TicketCollection::Archive => "t.status IN ('archive','moved')".into(),
                TicketCollection::Trash => "t.status = 'deleted'".into(),
                TicketCollection::All => "t.status <> 'deleted'".into(),
            });
        }
        if let Some(p) = q.priority {
            wheres.push("t.priority = ?".into());
            args.push(Box::new(enum_str(&p)));
        }
        if let Some(c) = &q.category {
            wheres.push("t.category = ?".into());
            args.push(Box::new(c.clone()));
        }
        if q.up_next_only {
            // HS2-HT20XB: Up Next is an active-work queue only, as the file scan
            // (`ops::matches`) and the summary counts enforce: a legacy or hand-edited
            // closed ticket that still carries the flag is not in it.
            wheres.push("(t.up_next = 1 AND t.status IN ('not_started','started'))".into());
        }
        if q.open_only {
            wheres.push(
                "t.close_reason IS NULL AND t.status NOT IN ('completed','verified','deleted','archive','moved')"
                    .into(),
            );
        }
        // Moved tombstones are hidden from lists unless the caller explicitly asks for them
        // via `status = moved` (docs/03 §3.5, HS2-T84F9F).
        if q.status.map(|s| enum_str(&s)).as_deref() != Some("moved")
            && !matches!(
                q.collection,
                Some(TicketCollection::Archive | TicketCollection::All)
            )
        {
            wheres.push("t.status IS NOT 'moved'".into());
        }
        if let Some(r) = q.close_reason {
            wheres.push("t.close_reason = ?".into());
            args.push(Box::new(enum_str(&r)));
        }
        if let Some(want) = q.closed {
            // `closed` = a close_reason is set; orthogonal to status (HS2-61).
            wheres.push(if want {
                "t.close_reason IS NOT NULL".into()
            } else {
                "t.close_reason IS NULL".into()
            });
        }
        // Assignee — via the assignees facet table (HS2-89), so the server-backed filter
        // works index-side too (previously silently ignored, HS2-20).
        if let Some(a) = &q.assignee {
            wheres.push(
                "t.id IN (SELECT ticket_id FROM assignees WHERE store_id=? AND assignee=?)".into(),
            );
            args.push(Box::new(self.store_id.clone()));
            args.push(Box::new(a.clone()));
        }
        // Review-requested — via the reviews facet table (HS2-T84F9F), mirroring assignees.
        if let Some(who) = &q.review_requested {
            wheres
                .push("t.id IN (SELECT ticket_id FROM reviews WHERE store_id=? AND who=?)".into());
            args.push(Box::new(self.store_id.clone()));
            args.push(Box::new(who.clone()));
        }
        if let Some(who) = &q.review_by {
            wheres.push(
                "t.id IN (SELECT ticket_id FROM reviews WHERE store_id=? AND requested_by=?)"
                    .into(),
            );
            args.push(Box::new(self.store_id.clone()));
            args.push(Box::new(who.clone()));
        }
        if let Some(want) = q.needs_review {
            let predicate = "(t.feedback_needed = 1 OR EXISTS (SELECT 1 FROM reviews WHERE store_id=t.store_id AND ticket_id=t.id))";
            wheres.push(if want {
                predicate.into()
            } else {
                format!("NOT {predicate}")
            });
        }
        if let Some(want) = q.ai_created {
            let predicate = hotsheet_ticketing::lifecycle::AI_INITIATED_SQL;
            wheres.push(if want {
                predicate.into()
            } else {
                format!("NOT {predicate}")
            });
        }
        // Store-evaluable `is:` states (HS2-VGPV7R): static SQL, one condition each.
        for state in &q.lifecycles {
            wheres.push(state.sql().into());
            if *state == hotsheet_ticketing::TicketLifecycle::Active {
                let now = q
                    .lifecycle_now
                    .unwrap_or_else(time::OffsetDateTime::now_utc)
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_default();
                args.push(Box::new(now));
            }
        }
        // HS2-27QCGC: a Boolean search compiled to one SQL condition.
        if let Some((_, expression)) = &q.expression {
            let now = q
                .lifecycle_now
                .unwrap_or_else(time::OffsetDateTime::now_utc);
            wheres.push(expression_sql(
                expression,
                &mut args,
                now,
                q.expression_context.as_deref(),
            ));
        }
        // Claimed / unclaimed — a lease holder is set or not (HS2-89).
        if let Some(want) = q.claimed {
            wheres.push(if want {
                "t.claimed_by IS NOT NULL".into()
            } else {
                "t.claimed_by IS NULL".into()
            });
        }
        // Blocked / unblocked: a non-empty user-facing reason is the source of truth.
        // Structured dependency edges are context and never create an invisible blocked state.
        if let Some(want) = q.blocked {
            // HS2-CC8MBX: the file scan's rule, any whitespace trimmed (`ops::is_blocked`).
            let is_blocked = "hotsheet_has_text(t.blocked_reason) = 1";
            wheres.push(if want {
                is_blocked.into()
            } else {
                format!("NOT {is_blocked}")
            });
        }
        // Group filters (HS2-PDSHNN, HS2-9KZSD4): `group_key` is the id, or a legacy
        // name's Unicode-lowercased key, computed in Rust because SQLite's lower() only
        // folds ASCII. A name matches legacy values plus the ids the caller resolved it to.
        if let Some(input) = &q.group {
            let mut keys = hotsheet_model::group_filter_keys(input);
            keys.extend(q.group_ids.iter().cloned());
            keys.sort();
            keys.dedup();
            if keys.is_empty() {
                wheres.push("0".into());
            } else {
                wheres.push(format!(
                    "t.group_key IN ({})",
                    vec!["?"; keys.len()].join(",")
                ));
                for key in keys {
                    args.push(Box::new(key));
                }
            }
        }
        if let Some(want) = q.has_group {
            wheres.push(if want {
                "t.group_key IS NOT NULL".into()
            } else {
                "t.group_key IS NULL".into()
            });
        }
        // Milestone filters (HS2-A820C1): the caller resolved titles to registry ids.
        if let Some(ids) = &q.milestone_ids {
            if ids.is_empty() {
                wheres.push("0".into());
            } else {
                wheres.push(format!(
                    "t.milestone_id IN ({})",
                    vec!["?"; ids.len()].join(",")
                ));
                for id in ids {
                    args.push(Box::new(id.clone()));
                }
            }
        }
        if let Some(want) = q.has_milestone {
            wheres.push(if want {
                "t.milestone_id IS NOT NULL".into()
            } else {
                "t.milestone_id IS NULL".into()
            });
        }
        // Effective due on or before a date (docs/38 §38.3): the own date, which must be
        // a real `YYYY-MM-DD` date, or an open milestone the caller found due by then.
        if let Some(date) = &q.due_before {
            let mut clause = "(t.due_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]' \
                 AND date(t.due_on) = t.due_on AND t.due_on <= ?)"
                .to_string();
            args.push(Box::new(date.clone()));
            if !q.due_milestone_ids.is_empty() {
                clause = format!(
                    "({clause} OR t.milestone_id IN ({}))",
                    vec!["?"; q.due_milestone_ids.len()].join(",")
                );
                for id in &q.due_milestone_ids {
                    args.push(Box::new(id.clone()));
                }
            }
            wheres.push(clause);
        }
        // Inclusive ranges are evaluated before paging. Legacy text bounds keep
        // the fast SQL text comparison (HS2-T84F9F, HS2-7T5YT7).
        for (col, val, op) in [
            ("created_at", &q.created_after, ">="),
            ("created_at", &q.created_before, "<="),
            ("updated_at", &q.updated_after, ">="),
            ("updated_at", &q.updated_before, "<="),
            ("completed_at", &q.completed_after, ">="),
            ("completed_at", &q.completed_before, "<="),
            ("verified_at", &q.verified_after, ">="),
            ("verified_at", &q.verified_before, "<="),
        ] {
            if let Some(v) = val {
                if Timestamp::new(v.as_str()).is_valid() {
                    wheres.push(format!("{COMPARE_TIMESTAMP_BOUND}(t.{col}, ?) {op} 0"));
                } else {
                    wheres.push(format!("t.{col} {op} ?"));
                }
                args.push(Box::new(v.clone()));
            }
        }
        // Derived completion confidence range (HS2-RD4M29): NULL never satisfies a bound.
        for (val, op) in [(q.min_confidence, ">="), (q.max_confidence, "<=")] {
            if let Some(v) = val {
                wheres.push(format!("t.latest_confidence {op} ?"));
                args.push(Box::new(i64::from(v)));
            }
        }
        if let Some(want) = q.has_attachment {
            wheres.push(if want {
                "t.attachment_names_json <> '[]'".into()
            } else {
                "t.attachment_names_json = '[]'".into()
            });
        }
        if let Some(want) = q.has_media_annotation {
            wheres.push(format!("t.has_media_annotation = {}", i64::from(want)));
        }
        for pattern in &q.attachment_patterns {
            // HS2-QZCX05: the file scan's matcher, so both paths agree name for name.
            wheres.push(ATTACHMENT_GLOB_SQL.into());
            args.push(Box::new(pattern.clone()));
        }
        if !q.tags.is_empty() {
            let placeholders = vec!["?"; q.tags.len()].join(",");
            wheres.push(format!(
                "t.id IN (SELECT ticket_id FROM tags WHERE store_id=? AND tag IN ({placeholders}) \
                 GROUP BY ticket_id HAVING COUNT(DISTINCT tag)=?)"
            ));
            args.push(Box::new(self.store_id.clone()));
            for tag in &q.tags {
                args.push(Box::new(tag.clone()));
            }
            args.push(Box::new(q.tags.len() as i64));
        }
        let mut from = "tickets t".to_string();
        match q.text.as_deref().map(text_match) {
            Some(TextMatch::Fts(text)) => {
                // Keep FTS as the outer loop. With an `id` sort SQLite otherwise prefers the
                // `(store_id,id)` index and probes FTS once per ticket, turning a selective
                // bounded search back into O(store size). The explicit CROSS JOIN preserves
                // the FTS-first plan and sorts only its matches.
                from = "tickets_fts f CROSS JOIN tickets t ON f.rowid = t.rowid".to_string();
                wheres.push("f.tickets_fts MATCH ?".into());
                args.push(Box::new(text));
            }
            // HS2-H5RN1C: text the trigram index cannot express (short or non-ASCII)
            // is matched as the file scan matches it, never dropped.
            Some(TextMatch::Substring(needle)) => {
                from = "tickets_fts f CROSS JOIN tickets t ON f.rowid = t.rowid".to_string();
                wheres.push(format!(
                    "{TEXT_CONTAINS}(?, f.slug, f.title, f.tags, f.details, f.notes, f.attachments, f.legacy_number) = 1"
                ));
                args.push(Box::new(needle));
            }
            Some(TextMatch::Blank) | None => {}
        }

        let order = match q.sort {
            SortKey::Id => "t.id",
            SortKey::Created => CREATED_ORDER_SQL,
            SortKey::Updated => UPDATED_ORDER_SQL,
            SortKey::Priority => "t.priority_rank",
            SortKey::Status => "t.status_rank",
            SortKey::Title => "lower(t.title)",
            SortKey::Confidence => CONFIDENCE_RANK_SQL,
        };

        // Keyset pagination (HS2-TCDTCH): rows strictly after the cursor row in the total
        // `(order, t.id)` sort order. The subquery selects the SAME sort expression from the
        // cursor row, so the row-value comparison is type-exact; a missing cursor row makes
        // the subquery NULL → an empty page (matching the ops::query file-scan path).
        if let Some(cursor) = q.page_after {
            if matches!(
                q.sort,
                SortKey::Priority | SortKey::Status | SortKey::Title | SortKey::Confidence
            ) {
                let primary_comparison = if q.descending { "<" } else { ">" };
                let cursor_primary =
                    format!("SELECT {order} FROM tickets t WHERE t.id = ? AND t.store_id = ?");
                let cursor_updated = format!(
                    "SELECT {UPDATED_ORDER_SQL} FROM tickets t WHERE t.id = ? AND t.store_id = ?"
                );
                let cursor_id = "SELECT t.id FROM tickets t WHERE t.id = ? AND t.store_id = ?";
                wheres.push(format!(
                    "(({order} {primary_comparison} ({cursor_primary})) OR \
                     ({order} = ({cursor_primary}) AND {UPDATED_ORDER_SQL} < ({cursor_updated})) OR \
                     ({order} = ({cursor_primary}) AND {UPDATED_ORDER_SQL} = ({cursor_updated}) \
                      AND t.id > ({cursor_id})))"
                ));
                for _ in 0..6 {
                    args.push(Box::new(cursor.to_string()));
                    args.push(Box::new(self.store_id.clone()));
                }
            } else {
                let comparison = if q.descending { "<" } else { ">" };
                wheres.push(format!(
                    "({order}, t.id) {comparison} (SELECT {order}, t.id FROM tickets t \
                     WHERE t.id = ? AND t.store_id = ?)"
                ));
                args.push(Box::new(cursor.to_string()));
                args.push(Box::new(self.store_id.clone()));
            }
        }

        // Value keyset (HS2-74H84S): rows strictly after a sort-key *value* in the shared
        // `checkout_order::compare` order, so the boundary row may be edited or purged
        // without ending or rewinding the traversal. Mirrors `compare` term by term:
        // chronological/id sorts tie on native then qualified identity in the requested
        // direction; categorical sorts tie recent-first, then ascending qualified identity.
        // Qualified ids are `{connection}:{id}` and compare bytewise, like Rust strings.
        if let Some(after) = &q.after_key {
            let key = &after.key;
            let qualified = "(? || t.id)";
            let prefix = format!("{}:", after.connection_id);
            let c = if q.descending { "<" } else { ">" };
            match q.sort {
                SortKey::Id => {
                    wheres.push(format!("(t.id {c} ? OR (t.id = ? AND {qualified} {c} ?))"));
                    args.push(Box::new(key.native_id.clone()));
                    args.push(Box::new(key.native_id.clone()));
                    args.push(Box::new(prefix));
                    args.push(Box::new(key.qualified_id.clone()));
                }
                SortKey::Created | SortKey::Updated => {
                    let value = if q.sort == SortKey::Created {
                        &key.created_at
                    } else {
                        &key.updated_at
                    };
                    wheres.push(format!("({order}, t.id, {qualified}) {c} (?, ?, ?)"));
                    args.push(Box::new(prefix));
                    args.push(Box::new(timestamp_sort_blob(TimestampSortKey::from_text(
                        value,
                    ))));
                    args.push(Box::new(key.native_id.clone()));
                    args.push(Box::new(key.qualified_id.clone()));
                }
                SortKey::Priority | SortKey::Status | SortKey::Title | SortKey::Confidence => {
                    let primary = match q.sort {
                        SortKey::Priority => "t.priority_rank",
                        SortKey::Status => "t.status_rank",
                        SortKey::Confidence => CONFIDENCE_RANK_SQL,
                        _ => "lower(t.title)",
                    };
                    let bound = if q.sort == SortKey::Title {
                        "lower(?)"
                    } else {
                        "?"
                    };
                    wheres.push(format!(
                        "({primary} {c} {bound} OR ({primary} = {bound} AND {UPDATED_ORDER_SQL} < ?) OR \
                         ({primary} = {bound} AND {UPDATED_ORDER_SQL} = ? AND {qualified} > ?))"
                    ));
                    let primary_value = || -> Box<dyn rusqlite::ToSql> {
                        match q.sort {
                            SortKey::Priority => Box::new(i64::from(key.priority_rank)),
                            SortKey::Status => Box::new(i64::from(key.status_rank)),
                            SortKey::Confidence => Box::new(i64::from(key.confidence_rank)),
                            _ => Box::new(key.title.clone()),
                        }
                    };
                    let updated = timestamp_sort_blob(TimestampSortKey::from_text(&key.updated_at));
                    args.push(primary_value());
                    args.push(primary_value());
                    args.push(Box::new(updated.clone()));
                    args.push(primary_value());
                    args.push(Box::new(updated));
                    args.push(Box::new(prefix));
                    args.push(Box::new(key.qualified_id.clone()));
                }
            }
        }

        let limit = match q.limit {
            Some(n) => format!(" LIMIT {n}"),
            None => String::new(),
        };
        let direction = if q.descending { " DESC" } else { "" };
        let order_clause = if matches!(
            q.sort,
            SortKey::Priority | SortKey::Status | SortKey::Title | SortKey::Confidence
        ) {
            format!("{order}{direction}, {UPDATED_ORDER_SQL} DESC, t.id")
        } else {
            format!("{order}{direction}, t.id{direction}")
        };
        let sql = format!(
            "SELECT t.id,t.slug,t.title,t.details,t.category,t.priority,t.status,t.up_next,\
             t.tags_json,t.blocked_by_json,t.blocked_reason,t.created_at,t.updated_at,t.completed_at,t.verified_at,\
             t.closed_at,t.close_reason,t.duplicate_of,t.claimed_by,t.claim_lease_expires_at,t.worker_label,t.claim_count,\
             t.feedback_needed,t.legacy_number,t.claim_eta_at,t.claim_started_at,t.latest_confidence,t.started_phase,t.started_phase_since,\
             (t.feedback_needed = 1 OR EXISTS (SELECT 1 FROM reviews WHERE store_id=t.store_id AND ticket_id=t.id)),\
             t.created_by_json,t.group_name,t.claim_host,t.milestone_id,t.due_on \
             FROM {from} WHERE {} ORDER BY {order_clause}{limit}",
            wheres.join(" AND ")
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let local_host = hotsheet_ticketing::claim_host::local_host_id();
        let rows = stmt
            .query_map(params_from_iter(args.iter().map(|b| b.as_ref())), |r| {
                let id: String = r.get(0)?;
                Ok(TicketRow {
                    connection_id: "git".into(),
                    native_id: id.clone(),
                    qualified_id: format!("git:{id}"),
                    pending_operation_ids: Vec::new(),
                    id,
                    slug: r.get(1)?,
                    title: r.get(2)?,
                    details: r.get(3)?,
                    category: r.get(4)?,
                    priority: r.get(5)?,
                    status: r.get(6)?,
                    started_phase: r.get(27)?,
                    up_next: r.get::<_, i64>(7)? != 0,
                    feedback_needed: r.get::<_, i64>(22)? != 0,
                    needs_review: r.get::<_, i64>(29)? != 0,
                    tags: json_vec(r.get::<_, String>(8)?),
                    blocked_by: json_vec(r.get::<_, String>(9)?),
                    blocked_reason: r.get(10)?,
                    group: r.get(31)?,
                    milestone: r.get(33)?,
                    due_on: r.get(34)?,
                    created_at: r.get(11)?,
                    created_by: r
                        .get::<_, Option<String>>(30)?
                        .and_then(|json| serde_json::from_str(&json).ok()),
                    updated_at: r.get(12)?,
                    completed_at: r.get(13)?,
                    verified_at: r.get(14)?,
                    closed_at: r.get(15)?,
                    close_reason: r.get(16)?,
                    duplicate_of: r.get(17)?,
                    claimed_by: r.get(18)?,
                    claim_lease_expires_at: r.get(19)?,
                    claim_eta_at: r.get(24)?,
                    claim_started_at: r.get(25)?,
                    started_phase_since: r.get(28)?,
                    started_phase_estimate_ms: None,
                    claim_standing: None,
                    worker_label: r.get(20)?,
                    // HS2-DQJPW0: relative to the host reading the index.
                    claim_origin: hotsheet_ticketing::claim_host::origin(
                        r.get::<_, Option<String>>(18)?.as_deref(),
                        r.get::<_, Option<String>>(32)?.as_deref(),
                        local_host.as_deref(),
                    ),
                    legacy_number: r.get(23)?,
                    claim_count: r.get::<_, i64>(21)? as u32,
                    latest_confidence: r
                        .get::<_, Option<i64>>(26)?
                        .and_then(|score| u8::try_from(score).ok()),
                    auto_context: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

// ---- helpers ---------------------------------------------------------------------

/// Every `<ULID>.md` path under `<store>/tickets/`.
fn ticket_files(store: &FsStore) -> Result<Vec<PathBuf>, IndexError> {
    let dir = store.root().join("tickets");
    let mut out = Vec::new();
    if dir.is_dir() {
        for shard in std::fs::read_dir(&dir)? {
            let shard = shard?;
            if !shard.file_type()?.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(shard.path())? {
                let path = entry?.path();
                if path.extension().and_then(|e| e.to_str()) == Some("md") {
                    out.push(path);
                }
            }
        }
    }
    Ok(out)
}

/// A Git checkout can remove a ticket after the directory walk but before its read.
/// Log only the ULID: the path may contain user data and the missing bytes are unavailable.
fn warn_vanished_ticket(path: &Path, operation: &str) {
    let id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("unknown");
    tracing::warn!("ticket {id} vanished during index {operation}; skipping it (HS2-PT0Y8A)");
}

fn parse_ticket(path: &Path, bytes: &[u8]) -> Result<Ticket, IndexError> {
    parse_file(&String::from_utf8_lossy(bytes)).map_err(|source| IndexError::Parse {
        path: path.display().to_string(),
        source,
    })
}

/// A SQLite WAL/SHM sidecar path (`<db>-wal`), for cleanup on a corrupt reopen.
/// Suffix of the never-deleted sidecar whose advisory lock serializes opening one index
/// file across threads and processes (HS2-0ATCY8).
pub(crate) const OPEN_LOCK_SUFFIX: &str = "-open.lock";

/// An exclusive OS advisory lock (`flock`) held while a process opens, initializes, or
/// recreates an index file. SQLite's own locking cannot cover these steps: switching a
/// fresh file to WAL can fail with an immediate `SQLITE_BUSY`, and a reader can see
/// another creator's half-written header as "not a database". The kernel releases the
/// lock if the holder dies. Windows takes the same lock with `LockFileEx` (HS2-AMAQSV):
/// without it, concurrent first opens failed there with an immediate `database is locked`.
struct OpenLock {
    #[cfg(not(windows))]
    _file: std::fs::File,
    #[cfg(windows)]
    _lock: hotsheet_ticketing::FileLock,
}

impl OpenLock {
    fn acquire(db_path: &Path) -> Result<Self, IndexError> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(sidecar(db_path, OPEN_LOCK_SUFFIX))?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            loop {
                // SAFETY: `file` owns a valid open descriptor for the whole call.
                if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                    break;
                }
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error.into());
                }
            }
        }
        #[cfg(windows)]
        return Ok(Self {
            _lock: hotsheet_ticketing::FileLock::acquire(file)?,
        });
        #[cfg(not(windows))]
        Ok(Self { _file: file })
    }
}

/// The index's store id: the canonical store root, as every opener derives it.
fn store_id_of(store: &FsStore) -> String {
    hotsheet_sync::paths::canonicalize(store.root())
        .unwrap_or_else(|_| store.root().to_path_buf())
        .display()
        .to_string()
}

/// HS2-WBSZKQ: say that a corrupt index file is being deleted and rebuilt.
fn warn_corrupt(db_path: &Path, error: &IndexError) {
    tracing::warn!(
        "index {} is corrupt ({error}); deleting it and rebuilding from the ticket \
         files (HS2-WBSZKQ)",
        db_path.display()
    );
}

/// Delete an index file and its WAL sidecars; the caller holds the [`OpenLock`].
fn discard_index_files(db_path: &Path) {
    let _ = std::fs::remove_file(db_path); // a leftover fails the reopen
    let _ = std::fs::remove_file(sidecar(db_path, "-wal")); // a leftover fails the reopen
    let _ = std::fs::remove_file(sidecar(db_path, "-shm")); // a leftover fails the reopen
}

fn sidecar(db_path: &Path, suffix: &str) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// SHA-256 hex of the file bytes — the change-detection content hash (§3.4).
pub fn hash_bytes(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn enum_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|x| x.as_str().map(String::from))
        .unwrap_or_default()
}

use hotsheet_ticketing::ops::priority_rank;

fn ts(o: &Option<hotsheet_model::Timestamp>) -> Option<String> {
    o.as_ref().map(|x| x.as_str().to_string())
}

fn json_vec(s: String) -> Vec<String> {
    serde_json::from_str(&s).unwrap_or_default()
}

/// Compile a [`hotsheet_ticketing::search_expression::SearchExpression`] over the
/// `tickets t` row (HS2-27QCGC). Every term reads an indexed column or facet; text terms use
/// the same literal substring rule as the `text` filter (HS2-H5RN1C).
fn expression_sql(
    expression: &hotsheet_ticketing::search_expression::SearchExpression,
    args: &mut Vec<Box<dyn rusqlite::ToSql>>,
    now: time::OffsetDateTime,
    context: Option<&CheckoutSearchContext>,
) -> String {
    use hotsheet_ticketing::search_expression::{
        SearchDateField, SearchExpression as E, SearchTerm as T,
    };
    let rfc3339 = |at: time::OffsetDateTime| {
        at.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    match expression {
        E::Not(inner) => format!("NOT ({})", expression_sql(inner, args, now, context)),
        E::And(left, right) => format!(
            "({} AND {})",
            expression_sql(left, args, now, context),
            expression_sql(right, args, now, context)
        ),
        E::Or(left, right) => format!(
            "({} OR {})",
            expression_sql(left, args, now, context),
            expression_sql(right, args, now, context)
        ),
        E::Term(term) => match term {
            T::Tag(name) => {
                args.push(Box::new(name.to_ascii_lowercase()));
                "EXISTS (SELECT 1 FROM tags WHERE store_id=t.store_id AND ticket_id=t.id AND lower(tag)=?)"
                    .into()
            }
            T::Group { key, ids } => {
                let mut keys = vec![key.clone()];
                keys.extend(ids.iter().cloned());
                let placeholders = vec!["?"; keys.len()].join(",");
                for key in keys {
                    args.push(Box::new(key));
                }
                format!("(t.group_key IS NOT NULL AND t.group_key IN ({placeholders}))")
            }
            T::HasGroup => "t.group_key IS NOT NULL".into(),
            T::Milestone { ids, .. } => {
                if ids.is_empty() {
                    "0".into()
                } else {
                    let placeholders = vec!["?"; ids.len()].join(",");
                    for id in ids {
                        args.push(Box::new(id.clone()));
                    }
                    // HS2-54PCWK: an unassigned ticket is not a member, even inside NOT.
                    format!("(t.milestone_id IS NOT NULL AND t.milestone_id IN ({placeholders}))")
                }
            }
            T::HasMilestone => "t.milestone_id IS NOT NULL".into(),
            T::Due(bound) => context.map_or_else(|| "0".into(), |context| {
                let (value, op) = match bound {
                    SearchDueBound::Date(op, date) => {
                        let sql = effective_due_sql(context, args);
                        args.push(Box::new(date.clone()));
                        (sql, op)
                    }
                    SearchDueBound::Deadline(op, limit) => {
                        let sql = effective_deadline_sql(context, args);
                        args.push(Box::new(*limit));
                        (sql, op)
                    }
                };
                // A missing date is false even inside NOT.
                let compare = match op {
                    DueComparison::Before => "<",
                    DueComparison::OnOrBefore => "<=",
                    DueComparison::After => ">",
                    DueComparison::OnOrAfter => ">=",
                };
                format!("COALESCE({value} {compare} ?, 0)")
            }),
            T::Overdue { at_ms } => context.map_or_else(|| "0".into(), |context| {
                let deadline = effective_deadline_sql(context, args);
                args.push(Box::new(*at_ms));
                format!("(t.status IN ('not_started','started','backlog') AND t.close_reason IS NULL AND COALESCE({deadline} < ?, 0))")
            }),
            T::HasCommit | T::Branch(_) => {
                let references = context.and_then(|context| match term {
                    T::Branch(name) => context.branch_references.get(name),
                    _ => Some(&context.commit_references),
                });
                references.map_or_else(|| "0".into(), |references| {
                    args.push(Box::new(serde_json::json!(references.texts()).to_string()));
                    "hotsheet_commit_references(t.slug, ?)".into()
                })
            }
            // HS2-F3WJ5Z: `NoteActor::matches_creator` in SQL. COALESCE keeps a ticket with no
            // recorded creator false here, so `NOT created-by:` matches it as the evaluator does.
            T::CreatedBy(value) => {
                let value = value.trim().to_ascii_lowercase();
                args.push(Box::new(value.clone()));
                args.push(Box::new(value));
                "COALESCE(lower(json_extract(t.created_by_json,'$.role')) = ? OR lower(json_extract(t.created_by_json,'$.id')) = ?, 0)".into()
            }
            // HS2-QZQQAD: the stored priority, as the structured `priority=` filter reads it.
            T::Priority(priority) => {
                args.push(Box::new(enum_str(priority)));
                "t.priority = ?".into()
            }
            T::Type(key) => {
                args.push(Box::new(key.clone()));
                // HS2-CC8MBX: `saved_views::category_key`, the documented rule, in Rust.
                "hotsheet_category_key(t.category) = ?".into()
            }
            T::Is(state) => {
                if *state == TicketLifecycle::Active {
                    args.push(Box::new(rfc3339(now)));
                }
                state.sql().into()
            }
            T::WaitingOnYou => "(t.status = 'started' AND t.feedback_needed = 1)".into(),
            T::HasAttachment => "t.attachment_names_json <> '[]'".into(),
            T::HasMediaAnnotation => "t.has_media_annotation = 1".into(),
            T::Attachment(pattern) => {
                // HS2-QZCX05: one matcher for the index and the file scan.
                args.push(Box::new(pattern.clone()));
                ATTACHMENT_GLOB_SQL.into()
            }
            T::Date {
                field,
                status,
                after,
                at,
            } => {
                let column = match field {
                    SearchDateField::Created => "created_at",
                    SearchDateField::Updated => "updated_at",
                    SearchDateField::Completed => "completed_at",
                    SearchDateField::Verified => "verified_at",
                };
                args.push(Box::new(rfc3339(*at)));
                let op = if *after { ">=" } else { "<=" };
                let compare = format!(
                    "(t.{column} IS NOT NULL AND {COMPARE_TIMESTAMP_BOUND}(t.{column}, ?) {op} 0)"
                );
                match status {
                    Some(status) => {
                        format!("(t.status = '{}' AND {compare})", enum_str(status))
                    }
                    None => compare,
                }
            }
            T::Text(text) => match text_match(text) {
                TextMatch::Fts(query) => {
                    args.push(Box::new(query));
                    "t.rowid IN (SELECT rowid FROM tickets_fts WHERE tickets_fts MATCH ?)".into()
                }
                TextMatch::Substring(needle) => {
                    args.push(Box::new(needle));
                    format!(
                        "t.rowid IN (SELECT rowid FROM tickets_fts WHERE {TEXT_CONTAINS}(?, slug, title, tags, details, notes, attachments, legacy_number) = 1)"
                    )
                }
                // A blank text term matches nothing, as `SearchTerm::Text` does in memory.
                TextMatch::Blank => "0".into(),
            },
        },
    }
}

fn effective_due_sql(
    context: &CheckoutSearchContext,
    args: &mut Vec<Box<dyn rusqlite::ToSql>>,
) -> String {
    args.push(Box::new(
        serde_json::json!(&context.milestone_dates).to_string(),
    ));
    "hotsheet_effective_due_on(t.due_on, t.milestone_id, ?)".to_owned()
}

fn effective_deadline_sql(
    context: &CheckoutSearchContext,
    args: &mut Vec<Box<dyn rusqlite::ToSql>>,
) -> String {
    let date = effective_due_sql(context, args);
    args.push(Box::new(context.time_zone.name.clone()));
    format!("hotsheet_due_deadline_ms({date}, ?)")
}

/// The SQL function behind [`TextMatch::Substring`] (HS2-7TYHES).
const TEXT_CONTAINS: &str = "hotsheet_text_contains";
/// HS2-QZCX05: an attachment glob, by `ops::filename_glob_matches` for any attachment name.
const ATTACHMENT_GLOB_SQL: &str = "EXISTS (SELECT 1 FROM json_each(t.attachment_names_json) WHERE hotsheet_filename_glob(?, value) = 1)";

/// Joins the values of a multi-valued FTS column (tags, notes, attachments). The FTS
/// tokenizer treats it as a separator, and the substring match splits on it so a needle
/// never matches across two values (HS2-7TYHES).
const FTS_VALUE_SEPARATOR: &str = "\u{1f}";

/// How one text search runs against the index.
#[derive(Debug, PartialEq, Eq)]
enum TextMatch {
    /// A literal ASCII phrase of at least three characters: an FTS5 trigram query.
    Fts(String),
    /// Short or non-ASCII text uses the file scan's Unicode lowercase substring rule.
    Substring(String),
    /// Only whitespace: no text condition.
    Blank,
}

fn text_match(text: &str) -> TextMatch {
    if text.trim().is_empty() {
        return TextMatch::Blank;
    }
    // HS2-H5RN1C: quote the whole needle, including punctuation and spacing.
    // Control characters include the multi-value separator and NUL; keep those
    // out of MATCH so a phrase cannot join two independent field values.
    if text.is_ascii() && text.len() >= 3 && !text.bytes().any(|byte| byte.is_ascii_control()) {
        return TextMatch::Fts(format!("\"{}\"", text.to_lowercase().replace('"', "\"\"")));
    }
    TextMatch::Substring(text.to_lowercase())
}

#[cfg(test)]
mod git_owner_tests;
#[cfg(test)]
mod tests;

/// HS2-GSF7AH: a test-only fault between a ticket write's statements, standing in for a
/// crash, a full disk or a lock timeout part-way through. One per thread, taken when hit.
#[cfg(test)]
pub(crate) mod write_fault {
    use std::cell::Cell;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Point {
        AfterFtsDelete,
    }

    thread_local! {
        /// The armed point and how many more writes reach it before one fails.
        static ARMED: Cell<Option<(Point, u32)>> = const { Cell::new(None) };
    }

    /// Fail the next write on this thread that reaches `point`.
    pub(crate) fn arm(point: Point) {
        arm_after(point, 0);
    }

    /// HS2-X4GZT7: let `passes` writes reach `point`, then fail the next one, so a test
    /// can fail a bulk loop after earlier tickets have been written.
    pub(crate) fn arm_after(point: Point, passes: u32) {
        ARMED.with(|armed| armed.set(Some((point, passes))));
    }

    pub(crate) fn check(point: Point) -> Result<(), super::IndexError> {
        match ARMED.with(|armed| armed.get()) {
            Some((armed, 0)) if armed == point => {
                ARMED.with(|armed| armed.set(None));
                Err(super::IndexError::Store(format!(
                    "injected index write fault at {point:?}"
                )))
            }
            Some((armed, passes)) if armed == point => {
                ARMED.with(|cell| cell.set(Some((armed, passes - 1))));
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
