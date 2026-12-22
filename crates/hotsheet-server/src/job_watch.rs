//! Native Job-store invalidations on the existing replay ring (HS2-WPFWS8).
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use hotsheet_jobs::watch::{
    BackgroundWatcher, PENDING_RECHECK, PathWatcher, RecursiveMode, StartStream, StreamProbe,
    WatchStatus,
};
use hotsheet_jobs::{JobStore, JournalProbe, Liveness, Unreadable};
use hotsheet_process_journal::ProcessJournal;
use hotsheet_sync::LockExt;
use tokio::sync::broadcast;

use crate::events::{ChangeEvent, EventLog, emit_change};
use crate::remote_change_runtime::{RegistryWatch, RemoteChanges};

/// HS2-8DMEHP: how a watch makes the probe that proves its stream, in the watched Jobs root.
type Probe = Box<dyn FnOnce(&Path) -> StreamProbe>;

/// How a watch starts its native stream, and whether it proves the stream first.
struct Stream {
    start: StartStream,
    probe: Option<Probe>,
}

pub(crate) const CHANGE_KIND: &str = "jobs_changed";

#[cfg(test)]
#[path = "job_watch_tests.rs"]
mod tests;

/// How long a scan waits before re-reading a checkout whose producer held its lock.
const BUSY_RETRY: Duration = Duration::from_millis(100);

struct Snapshot {
    home: PathBuf,
    store: JobStore,
    seen: Mutex<BTreeMap<String, Fingerprint>>,
    alive: AtomicBool,
    observed_ms: AtomicU64,
    deadline: Mutex<Option<u64>>,
    /// A checkout was busy at the last scan: re-read it after [`BUSY_RETRY`] of real
    /// time, whatever the store clock says (HS2-AMF5B5).
    retry_busy: AtomicBool,
    wake: Condvar,
    log: Arc<Mutex<EventLog>>,
    events: broadcast::Sender<ChangeEvent>,
    /// HS2-8DMEHP: whether the stream has proven that it delivers. Until then the deadline
    /// thread re-reads the Jobs and the remote-change registry every [`PENDING_RECHECK`]
    /// (local files only), so a stream that macOS accepted but does not deliver yet (its
    /// event service backlogged for minutes under load, HS2-HQJTR6) delays a change by at
    /// most that re-check. A watch started without a probe trusts its stream at once.
    proven: AtomicBool,
    registry: Option<Arc<RegistryWatch>>,
}

#[derive(Clone, Eq, PartialEq)]
struct Fingerprint {
    revision: u64,
    jobs: Vec<(String, u64, Liveness)>,
    unreadable: Vec<Unreadable>,
}

struct Scan {
    at_ms: u64,
    seen: BTreeMap<String, Fingerprint>,
    /// Checkouts a producer held during this scan; they keep their previous view
    /// until the bounded retry (HS2-AMF5B5).
    busy: BTreeSet<String>,
    deadline: Option<u64>,
}

fn earlier(current: &mut Option<u64>, next: Option<u64>) {
    if let Some(next) = next {
        *current = Some(current.map_or(next, |current| current.min(next)));
    }
}

impl Snapshot {
    fn read(store: &JobStore, home: &Path, maintain: bool) -> io::Result<Scan> {
        let mut scan = Scan {
            at_ms: store.now_ms(),
            seen: BTreeMap::new(),
            busy: BTreeSet::new(),
            deadline: None,
        };
        // A damaged journal cannot establish that an owner ended. The default
        // probe preserves unknown ownership and its existing grace (HS2-MY5648).
        let probe = JournalProbe::load(&ProcessJournal::at(home)).unwrap_or_default();
        for checkout in store.checkouts().map_err(io::Error::other)? {
            // A maintaining scan reads under the producer's lock, so it never sees a
            // Job saved before its revision bump. A busy checkout keeps its previous
            // fingerprint and is read again shortly (HS2-AMF5B5).
            let (revision, listing) = if maintain {
                match store
                    .try_observe(&checkout, &probe)
                    .map_err(io::Error::other)?
                {
                    Some(observed) => observed,
                    None => {
                        scan.busy.insert(checkout);
                        continue;
                    }
                }
            } else {
                (
                    store.revision(&checkout).map_err(io::Error::other)?,
                    store.list(&checkout).map_err(io::Error::other)?,
                )
            };
            let jobs = listing
                .jobs
                .into_iter()
                .map(|job| {
                    let liveness = job.liveness(scan.at_ms);
                    earlier(&mut scan.deadline, store.maintenance_deadline(&job, &probe));
                    // The lease may expire while this scan reads files. Do
                    // not skip the derived stalled transition (HS2-MY5648).
                    if liveness == Liveness::Live {
                        earlier(
                            &mut scan.deadline,
                            job.lease.as_ref().map(|lease| lease.expires_ms),
                        );
                    }
                    (job.id, job.revision, liveness)
                })
                .collect::<Vec<_>>();
            if revision > 0 || !jobs.is_empty() || !listing.unreadable.is_empty() {
                scan.seen.insert(
                    checkout,
                    Fingerprint {
                        revision,
                        jobs,
                        unreadable: listing.unreadable,
                    },
                );
            }
        }
        Ok(scan)
    }

    fn reconcile(&self) {
        let mut seen = self.seen.lock_or_recover();
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let next = match Self::read(&self.store, &self.home, true) {
            Ok(next) => next,
            Err(_) => {
                tracing::warn!(code = "jobs_watch_read_failed", "Job change scan failed");
                let now = self.store.now_ms();
                self.observed_ms.store(now, Ordering::Release);
                // The read-error backoff supersedes the last successful scan's busy retry (HS2-2458DE).
                self.retry_busy.store(false, Ordering::Release);
                self.schedule(Some(now.saturating_add(30_000)));
                return;
            }
        };
        let mut next = next;
        for checkout in &next.busy {
            if let Some(previous) = seen.get(checkout) {
                next.seen.insert(checkout.clone(), previous.clone());
            }
        }
        let changed: BTreeSet<_> = seen
            .keys()
            .chain(next.seen.keys())
            .filter(|key| seen.get(*key) != next.seen.get(*key))
            .cloned()
            .collect();
        *seen = next.seen;
        self.observed_ms.store(next.at_ms, Ordering::Release);
        self.retry_busy
            .store(!next.busy.is_empty(), Ordering::Release);
        self.schedule(next.deadline);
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

    fn schedule(&self, deadline: Option<u64>) {
        *self.deadline.lock_or_recover() = deadline;
        self.wake.notify_all();
    }

    /// HS2-8DMEHP: read the Jobs and ask the registry to be read, as a delivered event
    /// would.
    fn reread(&self) {
        self.reconcile();
        if let Some(registry) = &self.registry {
            registry.request_reload();
        }
    }

    /// HS2-8DMEHP: how long the deadline thread may wait before the next unproven re-read,
    /// or `None` once the stream is proven.
    fn unproven_wait(&self, last: Instant) -> Option<Duration> {
        (!self.proven.load(Ordering::Acquire))
            .then(|| PENDING_RECHECK.saturating_sub(last.elapsed()))
    }

    fn deadlines(&self) {
        let mut deadline = self.deadline.lock_or_recover();
        let mut reread = Instant::now();
        while self.alive.load(Ordering::Acquire) {
            if self
                .unproven_wait(reread)
                .is_some_and(|wait| wait.is_zero())
            {
                drop(deadline);
                self.reread();
                reread = Instant::now();
                deadline = self.deadline.lock_or_recover();
                continue;
            }
            let now = self.store.now_ms();
            if now < self.observed_ms.load(Ordering::Acquire) {
                // Rollback can turn derived stalled liveness back into live
                // before the scheduled grace deadline (HS2-MY5648).
                drop(deadline);
                self.reconcile();
                deadline = self.deadline.lock_or_recover();
                continue;
            }
            match *deadline {
                Some(at) if at <= self.store.now_ms() => {
                    drop(deadline);
                    self.reconcile();
                    deadline = self.deadline.lock_or_recover();
                }
                // Lock contention is a real-time wait: a store clock that does not move
                // (a manual test clock) must not hold back the re-read (HS2-AMF5B5).
                _ if self.retry_busy.load(Ordering::Acquire) => {
                    deadline = self
                        .wake
                        .wait_timeout(deadline, BUSY_RETRY)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                    if self.retry_busy.load(Ordering::Acquire) {
                        drop(deadline);
                        self.reconcile();
                        deadline = self.deadline.lock_or_recover();
                    }
                }
                Some(at) => {
                    // Only re-read the clock on this cap, not files or the
                    // network: wall-clock changes and wake cannot postpone a
                    // due deadline for an entire retention window (HS2-MY5648).
                    let wait =
                        Duration::from_millis(at.saturating_sub(self.store.now_ms()).min(60_000));
                    let wait = self
                        .unproven_wait(reread)
                        .map_or(wait, |unproven| wait.min(unproven));
                    deadline = self
                        .wake
                        .wait_timeout(deadline, wait)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                None => match self.unproven_wait(reread) {
                    Some(wait) => {
                        deadline = self
                            .wake
                            .wait_timeout(deadline, wait)
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .0;
                    }
                    None => {
                        deadline = self
                            .wake
                            .wait(deadline)
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                    }
                },
            }
        }
    }
}

struct Watch {
    home: PathBuf,
    snapshot: Arc<Snapshot>,
    _watcher: BackgroundWatcher,
    timer: Option<std::thread::JoinHandle<()>>,
    #[cfg(test)]
    live: Arc<tokio::sync::Notify>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        {
            let _guard = self.snapshot.seen.lock_or_recover();
            let _deadline = self.snapshot.deadline.lock_or_recover();
            self.snapshot.alive.store(false, Ordering::Release);
            self.snapshot.wake.notify_all();
        }
        if let Some(timer) = self.timer.take() {
            let _ = timer.join(); // a panicked worker has nothing left to undo
        }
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
        remote_changes: &RemoteChanges,
    ) -> io::Result<()> {
        self.ensure_with_registry(
            home,
            log,
            events,
            Stream {
                start: Box::new(PathWatcher::start),
                probe: Some(Box::new(|dir: &Path| StreamProbe::new(dir))),
            },
            JobStore::at(home),
            Some(remote_changes),
        )
    }

    #[cfg(test)]
    pub(crate) fn ensure_with(
        &self,
        home: &Path,
        log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
        start: StartStream,
    ) -> io::Result<()> {
        self.ensure_store(home, log, events, start, JobStore::at(home))
    }

    #[cfg(test)]
    pub(crate) fn ensure_store(
        &self,
        home: &Path,
        log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
        start: StartStream,
        store: JobStore,
    ) -> io::Result<()> {
        let stream = Stream { start, probe: None };
        self.ensure_with_registry(home, log, events, stream, store, None)
    }

    fn ensure_with_registry(
        &self,
        home: &Path,
        log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
        stream: Stream,
        store: JobStore,
        remote_changes: Option<&RemoteChanges>,
    ) -> io::Result<()> {
        let Stream { start, probe } = stream;
        let prove = probe.is_some();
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
        let processes = home.join("processes");
        // Refused journal registration uses the watcher's existing bounded
        // recovery; a bad journal never disables deadline reconciliation.
        let _ = directory.create(&processes);
        let processes = hotsheet_sync::paths::canonicalize(&processes).unwrap_or(processes);
        let registry =
            remote_changes.and_then(|remote_changes| match remote_changes.register(home) {
                Ok(watch) => Some(Arc::new(watch)),
                Err(_) => {
                    tracing::warn!(
                        code = "remote_change_watch_unavailable",
                        "remote-change registry could not be watched"
                    );
                    None
                }
            });
        let baseline = Snapshot::read(&store, home, false)?;
        let snapshot = Arc::new(Snapshot {
            home: home.into(),
            seen: Mutex::new(baseline.seen),
            observed_ms: AtomicU64::new(baseline.at_ms),
            deadline: Mutex::new(baseline.deadline),
            retry_busy: AtomicBool::new(false),
            wake: Condvar::new(),
            store,
            alive: AtomicBool::new(true),
            log: log.clone(),
            events: events.clone(),
            proven: AtomicBool::new(!prove),
            registry: registry.clone(),
        });
        let timed = snapshot.clone();
        let timer = std::thread::Builder::new()
            .name("hotsheet-job-deadlines".into())
            .spawn(move || timed.deadlines())?;
        let changes = snapshot.clone();
        let status = snapshot.clone();
        #[cfg(test)]
        let live = Arc::new(tokio::sync::Notify::new());
        #[cfg(test)]
        let ready = live.clone();
        let mut paths = vec![
            (root.as_path(), RecursiveMode::Recursive),
            (processes.as_path(), RecursiveMode::Recursive),
        ];
        if let Some(watch) = &registry {
            paths.push((watch.directory(), RecursiveMode::NonRecursive));
        }
        let change_watch = registry.clone();
        let status_watch = registry.clone();
        let handler = move |delivery| {
            if let Some(watch) = &change_watch {
                if watch.observes(&delivery) {
                    watch.request_reload();
                }
                if watch.only_registry_paths(&delivery) {
                    return;
                }
            }
            changes.reconcile();
        };
        let on_status = move |state| {
            // HS2-8DMEHP: a proven stream (or one started without a probe) is live;
            // a refused one is re-read on its own until it is proven again.
            status
                .proven
                .store(!prove || state == WatchStatus::Live, Ordering::Release);
            // Cover writes before readiness, lost events and refused starts.
            status.reconcile();
            if let Some(watch) = &status_watch {
                watch.request_reload();
            }
            if state == WatchStatus::Refused {
                tracing::warn!(code = "jobs_watch_start_refused", "Job watcher will retry");
            }
            #[cfg(test)]
            if state == WatchStatus::Live {
                ready.notify_one();
            }
        };
        // HS2-8DMEHP: the probe goes in the watched Jobs root; the Job store skips files there.
        let watcher = match probe {
            Some(probe) => BackgroundWatcher::start_proven_with(
                &paths,
                probe(&root),
                handler,
                on_status,
                start,
            ),
            None => BackgroundWatcher::start_with(&paths, handler, on_status, start),
        };
        *current = Some(Watch {
            home: home.into(),
            snapshot,
            _watcher: watcher,
            timer: Some(timer),
            #[cfg(test)]
            live,
        });
        Ok(())
    }

    /// HS2-8DMEHP: [`JobWatch::ensure`]'s proven watch, on a test stream and probe.
    #[cfg(test)]
    pub(crate) fn ensure_proving(
        &self,
        home: &Path,
        log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
        start: StartStream,
        probe: Probe,
        remote_changes: &RemoteChanges,
    ) -> io::Result<()> {
        let stream = Stream {
            start,
            probe: Some(probe),
        };
        self.ensure_with_registry(
            home,
            log,
            events,
            stream,
            JobStore::at(home),
            Some(remote_changes),
        )
    }

    /// HS2-8DMEHP: whether the current watch trusts its stream.
    #[cfg(test)]
    pub(crate) fn proven(&self) -> bool {
        self.current
            .lock_or_recover()
            .as_ref()
            .is_some_and(|watch| watch.snapshot.proven.load(Ordering::Acquire))
    }

    pub(crate) fn stop(&self) {
        self.current.lock_or_recover().take();
    }

    #[cfg(test)]
    pub(crate) async fn wait_until_live(&self) {
        let live = self
            .current
            .lock_or_recover()
            .as_ref()
            .unwrap()
            .live
            .clone();
        tokio::time::timeout(std::time::Duration::from_secs(30), live.notified())
            .await
            .expect("the native jobs watcher did not become live");
    }

    #[cfg(test)]
    pub(crate) fn wake_deadlines(&self) {
        if let Some(watch) = self.current.lock_or_recover().as_ref() {
            let _deadline = watch.snapshot.deadline.lock_or_recover();
            watch.snapshot.wake.notify_all();
        }
    }
}
