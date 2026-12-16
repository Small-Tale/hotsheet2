//! Ticket-transition notifications for writes made when no server is running (HS2-8VAXXA,
//! `docs/32-notifier-plugins.md` §32.8). `hotsheet-cli` ticket commands and the serverless
//! `hotsheet-mcp` backend (HS2-FYZ5S9) both wrap their writes with a [`Watch`]. A running
//! server's store watcher already routes those writes, so this acts only when no live server
//! hosts the store; that is what keeps a transition from being sent twice. The messages come
//! from the same `crate::transitions` the server uses. A notification problem never
//! fails the write: it is reported on stderr and in the delivery log.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::transitions::{Origin, TicketFlags, TicketState, transition_messages};
use crate::{Dispatcher, EventKind, NotificationConfig, Outcome, Registry};
use hotsheet_index::{Index, IndexError, default_index_path};
use hotsheet_process_journal::process_liveness::pid_alive;
use hotsheet_ticketing::git_history::local_checkout_commit_references;
use hotsheet_ticketing::search_expression::CommitReferences;
use hotsheet_ticketing::{FsStore, KeyRegistry, OsKeychain, TicketRow};

/// The index rows a transition compares, captured before a ticket write runs.
pub struct Watch {
    home: PathBuf,
    store: FsStore,
    index_path: PathBuf,
    before: HashMap<String, TicketFlags>,
}

fn wants_ticket_events(config: &NotificationConfig) -> bool {
    config.rules.iter().any(|r| {
        r.enabled
            && r.events.iter().any(|e| {
                matches!(
                    e,
                    EventKind::TicketStatusChanged
                        | EventKind::TicketFeedbackNeeded
                        | EventKind::TicketBlocked
                )
            })
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    let canonical =
        |p: &Path| hotsheet_sync::paths::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canonical(a) == canonical(b)
}

/// Whether a live server registered itself as hosting `root` (`${HOTSHEET_HOME}/instances`).
pub fn server_hosts(home: &Path, root: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(home.join("instances")) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            return false;
        };
        let Ok(record) = serde_json::from_str::<serde_json::Value>(&text) else {
            return false;
        };
        let hosts = record
            .get("store_path")
            .and_then(|p| p.as_str())
            .is_some_and(|p| same_path(Path::new(p), root));
        hosts
            && record
                .get("pid")
                .and_then(serde_json::Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .is_some_and(pid_alive)
    })
}

fn flags(row: &TicketRow) -> TicketFlags {
    TicketFlags {
        status: row.status.clone().unwrap_or_default(),
        feedback_needed: row.feedback_needed,
        blocked: row
            .blocked_reason
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty())
            || !row.blocked_by.is_empty(),
    }
}

fn rows(store: &FsStore, index_path: &Path) -> Result<Vec<TicketRow>, IndexError> {
    Index::open_reconciled(index_path, store)?
        .query(&hotsheet_ticketing::ops::TicketQuery::default())
}

#[derive(Default)]
struct CheckoutCommitEvidence {
    by_root: RefCell<HashMap<PathBuf, Option<CommitReferences>>>,
}

impl CheckoutCommitEvidence {
    fn contains(&self, root: &Path, slug: &str) -> bool {
        self.by_root
            .borrow_mut()
            .entry(root.to_path_buf())
            .or_insert_with(|| local_checkout_commit_references(root).ok())
            .as_ref()
            .is_some_and(|references| references.contains(slug))
    }
}

#[derive(Debug, thiserror::Error)]
enum WatchError {
    #[error(transparent)]
    Config(#[from] crate::ConfigError),
    #[error(transparent)]
    Index(#[from] IndexError),
    #[error("{0}")]
    Delivery(String),
}

impl Watch {
    /// Start watching a write to the store at `store_path` when a rule wants ticket events
    /// and no live server hosts the store. `None` otherwise, or when the store cannot be read.
    pub fn before(home: &Path, store_path: &Path) -> Option<Self> {
        let config = NotificationConfig::load(home).ok()?;
        if !wants_ticket_events(&config) {
            return None;
        }
        let store = FsStore::open(store_path).ok()?;
        if server_hosts(home, store.root()) {
            return None;
        }
        let index_path = default_index_path(home, store.root()).ok()?;
        let before = rows(&store, &index_path)
            .ok()?
            .iter()
            .map(|row| (row.id.clone(), flags(row)))
            .collect();
        Some(Self {
            home: home.to_path_buf(),
            store,
            index_path,
            before,
        })
    }

    /// Diff the rows after the write and deliver each transition.
    pub fn after(self) {
        if let Err(error) = self.deliver() {
            tracing::warn!(error = %error, "ticket notifications were not sent");
        }
    }

    fn deliver(self) -> Result<(), WatchError> {
        let config = NotificationConfig::load(&self.home)?;
        let after = rows(&self.store, &self.index_path)?;
        let store_id = hotsheet_ticketing::git_connection_id(&self.store);
        let root = self.store.root().to_path_buf();
        let linked: Vec<_> =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(self.home.join("checkouts.json"))
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| {
                    same_path(Path::new(&c.root), &root)
                        || c.stores.iter().any(|s| same_path(Path::new(s), &root))
                })
                .collect();
        let project_name = linked
            .iter()
            .map(|c| c.alias.trim())
            .find(|a| !a.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                root.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.trim_end_matches(".hs2").to_string())
                    .unwrap_or_else(|| store_id.clone())
            });
        let origin = Origin {
            store: store_id,
            checkouts: linked.iter().map(|c| c.id.clone()).collect(),
            project_name,
        };
        let link_project = origin
            .checkouts
            .first()
            .cloned()
            .unwrap_or_else(|| root.display().to_string());
        let base = crate::links::link_base(&self.home, &config);
        let dispatcher = Dispatcher::new(
            Arc::new(Registry::live(&self.home)),
            Arc::new(KeyRegistry::new(&self.home, OsKeychain)),
            Some(&self.home),
        );
        let commit_evidence = CheckoutCommitEvidence::default();
        let mut failed = Vec::new();
        for row in &after {
            let previous = self.before.get(&row.id);
            let mut current = TicketState {
                id: row.id.clone(),
                slug: row.slug.clone(),
                title: row.title.clone(),
                category: row.category.clone().unwrap_or_default(),
                priority: row.priority.clone().unwrap_or_default(),
                tags: row.tags.clone(),
                blocked_reason: row.blocked_reason.clone(),
                flags: flags(row),
                views: Vec::new(),
            };
            if previous == Some(&current.flags) {
                continue;
            }
            // Read the full ticket only for a named saved view (HS2-G8NXNC). A Git scan
            // is shared for this checkout if evaluation reaches `has:commit` (HS2-SR4VEK).
            let ticket = OnceCell::new();
            let now = time::OffsetDateTime::now_utc();
            current.views = crate::views::memberships(&config, &linked, |checkout, query| {
                ticket
                    .get_or_init(|| {
                        ulid::Ulid::from_string(&row.id)
                            .ok()
                            .and_then(|id| self.store.read_ticket(&id).ok())
                    })
                    .as_ref()
                    .is_some_and(|t| {
                        query.matches_with_commits(t, now, &|| {
                            commit_evidence.contains(Path::new(&checkout.root), &t.slug)
                        })
                    })
            });
            for mut message in transition_messages(previous, &current, previous.is_none(), &origin)
            {
                if let Some(base) = &base {
                    message.url = Some(crate::links::deep_link(
                        base,
                        &link_project,
                        Some(&row.slug),
                    ));
                }
                for record in dispatcher.dispatch(&config, &message) {
                    if record.outcome == Outcome::Failed {
                        failed.push(format!(
                            "{}: {}",
                            record.channel,
                            record.error.unwrap_or_default()
                        ));
                    }
                }
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(WatchError::Delivery(failed.join("; ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_ticketing::StoreMetadata;
    use serde_json::json;

    #[test]
    fn hs2_n9jzeb_watch_uses_explicit_home_and_respects_host_registrations() {
        let fixture = tempfile::tempdir().unwrap();
        let home = fixture.path().join("machine-home");
        let store = fixture.path().join("tickets.hs2");
        FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        assert!(Watch::before(&home, &store).is_none());
        assert!(!home.join("index").exists());
        let config_path = NotificationConfig::path(&home);
        std::fs::write(&config_path, json!({"version": 1, "rules": []}).to_string()).unwrap();
        assert!(Watch::before(&home, &store).is_none());
        assert!(!home.join("index").exists());

        std::fs::write(
            config_path,
            json!({
                "version": 1,
                "channels": [{
                    "id": "fixture",
                    "notifier": "ntfy",
                    "settings": {"server": "http://127.0.0.1:1", "topic": "fixture"}
                }],
                "rules": [{
                    "id": "tickets",
                    "channels": ["fixture"],
                    "events": ["ticket.status_changed"]
                }]
            })
            .to_string(),
        )
        .unwrap();
        let instances = home.join("instances");
        std::fs::create_dir_all(&instances).unwrap();
        let registration = instances.join("host.json");
        let write_registration = |pid| {
            std::fs::write(
                &registration,
                json!({"pid": pid, "store_path": store.join(".")}).to_string(),
            )
            .unwrap();
        };
        write_registration(u64::from(std::process::id()));
        assert!(Watch::before(&home, &store).is_none());
        assert!(!home.join("index").exists());

        write_registration(u64::MAX);
        assert!(Watch::before(&home, &store).is_some());
        std::fs::remove_file(registration).unwrap();
        assert!(Watch::before(&home, &store).is_some());
    }
}
