//! Native Job-store invalidations on the existing replay ring (HS2-WPFWS8).
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hotsheet_jobs::JobStore;
use hotsheet_jobs::watch::{
    BackgroundWatcher, PathWatcher, RecursiveMode, StartStream, WatchStatus,
};
use hotsheet_sync::LockExt;
use tokio::sync::broadcast;

use crate::events::{ChangeEvent, EventLog, emit_change};

pub(crate) const CHANGE_KIND: &str = "jobs_changed";

#[cfg(test)]
#[path = "job_watch_tests.rs"]
mod tests;

struct Snapshot {
    store: JobStore,
    seen: Mutex<BTreeMap<String, u64>>,
    alive: AtomicBool,
    log: Arc<Mutex<EventLog>>,
    events: broadcast::Sender<ChangeEvent>,
}

impl Snapshot {
    fn read(store: &JobStore) -> io::Result<BTreeMap<String, u64>> {
        let mut revisions = BTreeMap::new();
        for checkout in store.checkouts().map_err(io::Error::other)? {
            let revision = store.revision(&checkout).map_err(io::Error::other)?;
            if revision > 0 {
                revisions.insert(checkout, revision);
            }
        }
        Ok(revisions)
    }

    fn reconcile(&self) {
        let mut seen = self.seen.lock_or_recover();
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let next = match Self::read(&self.store) {
            Ok(next) => next,
            Err(_) => {
                tracing::warn!(code = "jobs_watch_read_failed", "Job change scan failed");
                return;
            }
        };
        let changed: BTreeSet<_> = seen
            .keys()
            .chain(next.keys())
            .filter(|key| seen.get(*key) != next.get(*key))
            .cloned()
            .collect();
        *seen = next;
        for checkout in changed {
            emit_change(
                &self.log,
                &self.events,
                ChangeEvent {
                    cursor: None,
                    store: checkout,
                    kind: CHANGE_KIND.into(),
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
        }
    }
}

struct Watch {
    home: PathBuf,
    snapshot: Arc<Snapshot>,
    _watcher: BackgroundWatcher,
    #[cfg(test)]
    live: Arc<tokio::sync::Notify>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _guard = self.snapshot.seen.lock_or_recover();
        self.snapshot.alive.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct JobWatch {
    current: Mutex<Option<Watch>>,
}

impl JobWatch {
    pub(crate) fn ensure(
        &self,
        home: &Path,
        log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
    ) -> io::Result<()> {
        self.ensure_with(home, log, events, Box::new(PathWatcher::start))
    }

    pub(crate) fn ensure_with(
        &self,
        home: &Path,
        log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
        start: StartStream,
    ) -> io::Result<()> {
        let mut current = self.current.lock_or_recover();
        if let Some(watch) = current.as_ref().filter(|watch| watch.home == home) {
            // A request also covers a delayed platform delivery; this is not a poll.
            watch.snapshot.reconcile();
            return Ok(());
        }
        let root = home.join("jobs");
        let mut directory = std::fs::DirBuilder::new();
        directory.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        directory.create(&root)?;
        let root = hotsheet_sync::paths::canonicalize(&root)?;
        let store = JobStore::at(home);
        let snapshot = Arc::new(Snapshot {
            seen: Mutex::new(Snapshot::read(&store)?),
            store,
            alive: AtomicBool::new(true),
            log: log.clone(),
            events: events.clone(),
        });
        let changes = snapshot.clone();
        let status = snapshot.clone();
        #[cfg(test)]
        let live = Arc::new(tokio::sync::Notify::new());
        #[cfg(test)]
        let ready = live.clone();
        let watcher = BackgroundWatcher::start_with(
            &[(&root, RecursiveMode::Recursive)],
            move |_| changes.reconcile(),
            move |state| {
                // Cover writes before readiness, lost events and refused starts.
                status.reconcile();
                if state == WatchStatus::Refused {
                    tracing::warn!(code = "jobs_watch_start_refused", "Job watcher will retry");
                }
                #[cfg(test)]
                if state == WatchStatus::Live {
                    ready.notify_one();
                }
            },
            start,
        );
        *current = Some(Watch {
            home: home.into(),
            snapshot,
            _watcher: watcher,
            #[cfg(test)]
            live,
        });
        Ok(())
    }

    pub(crate) fn stop(&self) {
        self.current.lock_or_recover().take();
    }
}
