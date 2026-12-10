//! HS2-QX5JWW: the machine-local record of the new tickets one store already offered to its
//! automation rules (`docs/39-automation-rules.md` §39.2). The engine's set of considered
//! tickets lived only in memory, so after a restart any external write to a ticket created in
//! the last ten minutes offered it again and started every matching rule's session a second
//! time. The record sits beside the live-state record at
//! `metrics/local/automation-offered.json`, which the store gitignores. A ticket is only ever
//! offered while it is new, so entries older than the new-ticket window (plus clock skew) are
//! dropped on every read and write, which bounds the file. An unreadable or missing record
//! starts empty.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use hotsheet_ticketing::FsStore;
use serde::{Deserialize, Serialize};

/// The record format. A record of another version is ignored rather than misread.
pub const RECORD_VERSION: u32 = 1;

/// How long an offer is remembered: the new-ticket window, the one minute of clock skew
/// `is_new` allows, and a minute's margin.
pub fn retention() -> Duration {
    crate::auto_group::NEW_TICKET_WINDOW + Duration::from_secs(120)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferedRecord {
    pub version: u32,
    /// When each ticket (by id) was offered, as Unix ms.
    #[serde(default)]
    pub offered: BTreeMap<String, i64>,
}

impl OfferedRecord {
    pub fn path(store: &FsStore) -> PathBuf {
        store
            .root()
            .join("metrics")
            .join("local")
            .join("automation-offered.json")
    }

    /// The store's record without entries older than [`retention`]; empty when missing,
    /// unreadable, or another version.
    pub fn load(store: &FsStore, now_ms: i64) -> OfferedRecord {
        let mut record = std::fs::read(Self::path(store))
            .ok()
            .and_then(|bytes| match serde_json::from_slice::<OfferedRecord>(&bytes) {
                Ok(record) => Some(record),
                Err(error) => {
                    tracing::warn!(store = %store.root().display(), %error, "ignoring an unreadable automation offer record");
                    None
                }
            })
            .filter(|record| record.version == RECORD_VERSION)
            .unwrap_or_default();
        record.version = RECORD_VERSION;
        record.expire(now_ms);
        record
    }

    /// Drop the offers older than [`retention`] (and any from the future beyond it).
    pub fn expire(&mut self, now_ms: i64) {
        let keep = i64::try_from(retention().as_millis()).unwrap_or(i64::MAX);
        self.offered.retain(|_, at| {
            now_ms.saturating_sub(*at) <= keep && at.saturating_sub(now_ms) <= keep
        });
    }

    pub fn contains(&self, ticket: &str) -> bool {
        self.offered.contains_key(ticket)
    }

    /// Remember `ticket` as offered and write the record atomically. A failed write is logged:
    /// the offer stays remembered for this run, as before HS2-QX5JWW.
    pub fn offer(&mut self, store: &FsStore, ticket: &str, now_ms: i64) -> bool {
        self.expire(now_ms);
        self.offered.insert(ticket.to_owned(), now_ms);
        let path = Self::path(store);
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            hotsheet_ticketing::metrics::ensure_gitignored(
                store,
                hotsheet_ticketing::store::METRICS_LOCAL_IGNORE,
            )?;
            let temp = path.with_extension("json.tmp");
            std::fs::write(
                &temp,
                serde_json::to_vec_pretty(&*self).map_err(std::io::Error::other)?,
            )?;
            hotsheet_sync::files::replace(&temp, &path)
        };
        match write() {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not save the automation offer record");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;

    #[test]
    fn hs2_qx5jww_offers_survive_a_reload_and_expire_after_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(
            dir.path().join("demo.hs2"),
            &hotsheet_ticketing::StoreMetadata::new("HS2"),
        )
        .unwrap();
        let now = 1_800_000_000_000;
        let mut record = OfferedRecord::load(&store, now);
        assert!(record.offered.is_empty(), "no record yet");
        assert!(record.offer(&store, "01TICKETA", now));
        // A new run reads the offer back.
        assert!(OfferedRecord::load(&store, now + MINUTE).contains("01TICKETA"));
        // The record is machine-local: the store ignores metrics/local/.
        let ignore = std::fs::read_to_string(store.root().join(".gitignore")).unwrap();
        assert!(ignore.lines().any(|line| line == "metrics/local/"));
        // Past the window plus skew the ticket is no longer new, so the offer is dropped.
        let later = now + i64::try_from(retention().as_millis()).unwrap() + 1;
        assert!(!OfferedRecord::load(&store, later).contains("01TICKETA"));
        // Writing another offer prunes the expired one from the file too.
        let mut next = OfferedRecord::load(&store, later);
        assert!(next.offer(&store, "01TICKETB", later));
        let reread: OfferedRecord =
            serde_json::from_slice(&std::fs::read(OfferedRecord::path(&store)).unwrap()).unwrap();
        assert_eq!(reread.offered.keys().collect::<Vec<_>>(), ["01TICKETB"]);
        // An unreadable record, or another version, starts empty.
        std::fs::write(OfferedRecord::path(&store), "not json").unwrap();
        assert!(OfferedRecord::load(&store, later).offered.is_empty());
        std::fs::write(
            OfferedRecord::path(&store),
            r#"{"version":9,"offered":{"x":1}}"#,
        )
        .unwrap();
        assert!(OfferedRecord::load(&store, later).offered.is_empty());
    }
}
