//! HS2-G5FYP6: ticket changes in the linked Git stores of a followed checkout that this
//! server does not host.
//!
//! A run follower learns of target ticket changes from this server's target feed
//! (`/checkouts/{checkout}/target-events`). A store the server hosts reports its changes
//! through its own file watcher. A linked store it does not host has none, so a claim a
//! headless `hotsheet-cli` writes there would reach the follower only on its next
//! reconnect. Hosting each such store for the feed costs an index, a native stream and a
//! polling bridge per store, which made loaded runs miss their deadlines (HS2-BDNJ5S).
//! Instead the feed keeps one file watcher on the store's `tickets` directory while
//! followers ask, and records each changed ticket file as a [`TARGET_STORE_CHANGE_KIND`]
//! event in the ordinary change log, so cursors and replay work as for hosted stores.
//! Only the feed reads that kind; it carries the ticket's id and no content.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hotsheet_jobs::watch::{
    BackgroundWatcher, Delivery, EventKind, PENDING_RECHECK, PathWatcher, RecursiveMode,
    StartStream, WatchStatus,
};
use hotsheet_model::Ulid;
use tokio::sync::broadcast;

use crate::events::{ChangeEvent, EventLog, emit_change};
use crate::store_watch_scope::TicketsWatchScope;
use hotsheet_sync::LockExt;

/// The change kind the target feed reads for a store this server does not host.
pub(crate) const TARGET_STORE_CHANGE_KIND: &str = "target_store_changed";

/// A watch nobody's feed asked for in this long is dropped at the next request.
const IDLE: Duration = Duration::from_secs(10 * 60);

/// HS2-268461: how long after a new directory's event the store is read once more.
/// notify's inotify backend delivers a new shard directory's create event before it arms
/// that directory's watch, so a ticket file renamed into it in between reports no event;
/// listing the directory at its event can come too early. One more read after this
/// delay finds it (local files only, each write recorded once). As for hosted stores
/// (HS2-ZER3MA), each burst of directory events schedules one read: never a poll.
const SHARD_RECHECK_DELAY: Duration = Duration::from_secs(1);

/// One linked Git store a feed request names: its connection id and root.
pub(crate) struct UnhostedStore {
    pub connection_id: String,
    pub root: PathBuf,
}

/// HS2-BN9MMJ: the most often a later request reads a watched store again.
const RECONCILE_SPACING: Duration = Duration::from_secs(1);

/// HS2-BN9MMJ: reads a watched store once and records each ticket file written since its
/// last read or event.
type Reconcile = Arc<dyn Fn() + Send + Sync>;

/// One store's running watch.
struct TicketWatch {
    _watcher: BackgroundWatcher,
    /// HS2-BN9MMJ: run at a later request for the watch (at most every
    /// [`RECONCILE_SPACING`]), so a stream that lags behind (an `fseventsd` backlog delays
    /// events by minutes) delays a linked store's write by no more than the follower's next
    /// request. Never on a timer.
    reconcile: Reconcile,
    /// Set once the stream is live and the read that follows going live is done.
    live: Arc<AtomicBool>,
    /// HS2-R49D43: the pending re-check ends once this is dropped.
    _pending: Arc<()>,
}

struct Watch {
    ticket: TicketWatch,
    reconciled: Instant,
    asked: Instant,
}

/// The `tickets` watches of unhosted followed stores, by connection id.
#[derive(Default)]
pub(crate) struct TargetStoreWatches {
    watches: Mutex<HashMap<String, Watch>>,
}

impl TargetStoreWatches {
    /// Keep a watch on each of `stores` (and only while feeds keep asking). HS2-F6F42W: a
    /// store first named here is watched from a background thread; every ticket written
    /// since this call is recorded once the stream is live, so a change after the caller's
    /// cursor is never lost. Watches unasked for [`IDLE`] are dropped.
    pub(crate) fn follow(
        &self,
        stores: Vec<UnhostedStore>,
        event_log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
    ) {
        self.follow_with(stores, event_log, events, &|| Box::new(PathWatcher::start));
    }

    /// [`TargetStoreWatches::follow`] with each new watch's stream started by `start()`.
    fn follow_with(
        &self,
        stores: Vec<UnhostedStore>,
        event_log: &Arc<Mutex<EventLog>>,
        events: &broadcast::Sender<ChangeEvent>,
        start: &dyn Fn() -> StartStream,
    ) {
        let now = Instant::now();
        let mut due: Vec<Reconcile> = Vec::new();
        let missing: Vec<UnhostedStore> = {
            let mut watches = self.watches.lock_or_recover();
            watches.retain(|_, watch| now.duration_since(watch.asked) < IDLE);
            stores
                .into_iter()
                .filter(|store| match watches.get_mut(&store.connection_id) {
                    Some(watch) => {
                        watch.asked = now;
                        // Until the stream is live the pending re-check reads the store.
                        if watch.ticket.live.load(Ordering::SeqCst)
                            && now.duration_since(watch.reconciled) >= RECONCILE_SPACING
                        {
                            watch.reconciled = now;
                            due.push(watch.ticket.reconcile.clone());
                        }
                        false
                    }
                    None => true,
                })
                .collect()
        };
        for reconcile in due {
            reconcile();
        }
        // A native stream can take seconds to start under load; other feeds keep going.
        for store in missing {
            let Some(ticket) = watch_tickets_with(&store, event_log, events, start()) else {
                continue;
            };
            // A concurrent request may have started the same watch; keep the first.
            self.watches
                .lock_or_recover()
                .entry(store.connection_id)
                .or_insert(Watch {
                    ticket,
                    reconciled: now,
                    asked: now,
                });
        }
    }

    /// Stop watching a store, for example once this server hosts it.
    pub(crate) fn forget(&self, connection_id: &str) {
        self.watches.lock_or_recover().remove(connection_id);
    }

    #[cfg(test)]
    pub(crate) fn watched(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.watches.lock_or_recover().keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Whether the watch of `connection_id` is live and has read the store since.
    #[cfg(test)]
    fn live(&self, connection_id: &str) -> bool {
        self.watches
            .lock_or_recover()
            .get(connection_id)
            .is_some_and(|watch| watch.ticket.live.load(Ordering::SeqCst))
    }
}

/// Start the watch on `store`'s tickets directory, recording each changed ticket file.
///
/// HS2-F6F42W: the shared background watcher starts the stream on its own thread, so the
/// feed request that asked for it never waits on the platform (seconds on a loaded Mac),
/// and dropping an idle watch never waits for its stream to stop. A ticket written before
/// the stream was live is not reported by it, so going live (and each refused start while
/// it is retried) records every ticket file modified since the watch was asked for.
///
/// HS2-R49D43: a start took over a minute on a loaded machine, and a write made meanwhile
/// waited that long for the feed. Until the stream is live, the store is read again every
/// [`PENDING_RECHECK`], as `ChangeWaiter`'s safety re-check does: local files only, and
/// each modified ticket file recorded once. The re-check ends when the stream goes live or
/// the returned token is dropped.
fn watch_tickets_with(
    store: &UnhostedStore,
    event_log: &Arc<Mutex<EventLog>>,
    events: &broadcast::Sender<ChangeEvent>,
    start: StartStream,
) -> Option<TicketWatch> {
    // A store without a tickets directory has nothing to follow yet.
    let tickets = hotsheet_sync::paths::canonicalize(store.root.join("tickets")).ok()?;
    // HS2-VN96J5: on Windows a handle on `tickets` would keep the store from being moved.
    let scope = TicketsWatchScope::for_store(tickets.parent()?);
    watch_scoped_tickets(store, &tickets, scope, event_log, events, start)
}

/// [`watch_tickets_with`] watching `scope`'s directory, which tests set to the store root.
fn watch_scoped_tickets(
    store: &UnhostedStore,
    tickets: &Path,
    scope: TicketsWatchScope,
    event_log: &Arc<Mutex<EventLog>>,
    events: &broadcast::Sender<ChangeEvent>,
    start: StartStream,
) -> Option<TicketWatch> {
    let tickets = tickets.to_path_buf();
    let watch_dir = scope.watch_dir().to_path_buf();
    let (log, sender, connection) = (
        event_log.clone(),
        events.clone(),
        store.connection_id.clone(),
    );
    let emit = Arc::new(move |ids: Vec<String>| {
        for id in ids {
            emit_change(
                &log,
                &sender,
                ChangeEvent {
                    live: None,
                    cursor: None,
                    store: connection.clone(),
                    kind: TARGET_STORE_CHANGE_KIND.into(),
                    id,
                    slug: String::new(),
                    message: None,
                    activity: None,
                    assignment: None,
                    turn: None,
                    milestone: None,
                },
            );
        }
    });
    let on_event = emit.clone();
    let recent = Arc::new(Mutex::new(Recent::since(std::time::SystemTime::now())));
    let live = Arc::new(AtomicBool::new(false));
    let read = {
        let (recent, tickets, emit) = (recent.clone(), tickets.clone(), emit.clone());
        move || emit(changed_tickets(recent.lock_or_recover().changed(&tickets)))
    };
    // HS2-268461: a new directory asks for one later read of the store.
    let (shard_created, shard_rechecks) = std::sync::mpsc::channel::<()>();
    let noted = recent.clone();
    let rescan = read.clone();
    let handler = move |delivery: Delivery| {
        let Ok(mut event) = delivery else { return };
        // HS2-BN9MMJ: the platform dropped events (a backlogged service does): read the
        // store, whatever path the notice names.
        if event.need_rescan() {
            rescan();
            return;
        }
        if matches!(event.kind, EventKind::Access(_))
            || scope.admit_paths(&mut event.paths).is_none()
        {
            return;
        }
        if event.paths.iter().any(|path| path.is_dir()) {
            let _ = shard_created.send(()); // the receiver may be gone; nothing to tell
        }
        // HS2-BN9MMJ: each write is recorded once, whether this event or a read (a
        // re-check or a request's reconcile) finds it first.
        let fresh = noted.lock_or_recover().note(&event.paths);
        on_event(changed_tickets(fresh));
    };
    let on_status = read.clone();
    let went_live = live.clone();
    let status = move |status: WatchStatus| {
        on_status();
        // HS2-BN9MMJ: live only after the read that covers the start, so a test that
        // waits for `live` knows every later write is left to the stream or a reconcile.
        if status == WatchStatus::Live {
            went_live.store(true, Ordering::SeqCst);
        }
    };
    let watcher = BackgroundWatcher::start_with(
        &[(&watch_dir, RecursiveMode::Recursive)],
        handler,
        status,
        start,
    );
    let reconcile: Reconcile = Arc::new(read.clone());
    let shard_read = read.clone();
    let watch_live = live.clone();
    let spawned = std::thread::Builder::new()
        .name("target-store-shard-recheck".into())
        .spawn(move || shard_recheck(&shard_rechecks, &shard_read));
    if let Err(error) = spawned {
        tracing::warn!(%error, "no shard re-check for a linked store");
    }
    let pending = Arc::new(());
    let owner = Arc::downgrade(&pending);
    let spawned = std::thread::Builder::new()
        .name("target-store-recheck".into())
        .spawn(move || {
            loop {
                std::thread::sleep(PENDING_RECHECK);
                if live.load(Ordering::SeqCst) || owner.upgrade().is_none() {
                    return;
                }
                read();
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "no pending re-check for a linked store; it waits for its watch");
    }
    Some(TicketWatch {
        _watcher: watcher,
        reconcile,
        live: watch_live,
        _pending: pending,
    })
}

/// HS2-268461: for each burst of new-directory events, read the store once
/// [`SHARD_RECHECK_DELAY`] after the first of them. Ends when the watch's handler is
/// dropped (the watch stopped).
fn shard_recheck(created: &std::sync::mpsc::Receiver<()>, read: &dyn Fn()) {
    use std::sync::mpsc::RecvTimeoutError;
    while created.recv().is_ok() {
        let due = Instant::now() + SHARD_RECHECK_DELAY;
        // Directory events until then join this read.
        loop {
            match created.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        read();
    }
}

/// The ticket files of one store recorded since its watch was asked for, by their
/// modification time, so a re-check records each write once.
struct Recent {
    since: std::time::SystemTime,
    seen: HashMap<PathBuf, std::time::SystemTime>,
}

impl Recent {
    fn since(since: std::time::SystemTime) -> Self {
        Self {
            since,
            seen: HashMap::new(),
        }
    }

    /// HS2-BN9MMJ: the paths of a stream event that are news: a file (or a file directly
    /// in a reported directory) not recorded yet at its current modification time, or a
    /// path that is gone (a removal). Each is recorded as seen.
    fn note(&mut self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut fresh = Vec::new();
        let mut stamp = |path: PathBuf, fresh: &mut Vec<PathBuf>| match std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
        {
            Ok(modified) => {
                if self.seen.insert(path.clone(), modified) != Some(modified) {
                    fresh.push(path);
                }
            }
            Err(_) => {
                self.seen.remove(&path);
                fresh.push(path);
            }
        };
        for path in paths {
            if path.is_dir() {
                if let Ok(entries) = std::fs::read_dir(path) {
                    for entry in entries.flatten() {
                        if entry.path().is_file() {
                            stamp(entry.path(), &mut fresh);
                        }
                    }
                }
            } else {
                stamp(path.clone(), &mut fresh);
            }
        }
        fresh
    }

    /// The ticket files modified since the watch was asked for that were not recorded
    /// yet at their current modification time.
    fn changed(&mut self, tickets: &Path) -> Vec<PathBuf> {
        modified_since(tickets, self.since)
            .into_iter()
            .filter(|(path, modified)| self.seen.insert(path.clone(), *modified) != Some(*modified))
            .map(|(path, _)| path)
            .collect()
    }
}

/// The ticket files under `tickets` (its shard directories included) modified at or after
/// `since`, give or take the file system's timestamp granularity, with their times.
fn modified_since(
    tickets: &Path,
    since: std::time::SystemTime,
) -> Vec<(PathBuf, std::time::SystemTime)> {
    let floor = since
        .checked_sub(std::time::Duration::from_secs(2))
        .unwrap_or(since);
    let recent = |path: PathBuf| {
        std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .filter(|modified| *modified >= floor)
            .map(|modified| (path, modified))
    };
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(tickets) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Ok(inner) = std::fs::read_dir(&path) {
                found.extend(
                    inner
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.is_file())
                        .filter_map(recent),
                );
            }
        } else if let Some(file) = recent(path) {
            found.push(file);
        }
    }
    found
}

/// The ticket ids (file-name ULIDs) a set of event paths touches. A directory path stands
/// for the ticket files it holds, because a recursive backend can report only the new
/// shard directory a ticket lands in.
fn changed_tickets(paths: Vec<PathBuf>) -> Vec<String> {
    let id = |path: &Path| {
        (path.extension().and_then(|ext| ext.to_str()) == Some("md"))
            .then(|| Ulid::from_string(path.file_stem()?.to_str()?).ok())
            .flatten()
            .map(|id| id.to_string())
    };
    let mut ids = Vec::new();
    for path in paths {
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&path) {
                ids.extend(entries.flatten().filter_map(|entry| id(&entry.path())));
            }
        } else if let Some(found) = id(&path) {
            ids.push(found);
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_jobs::watch::InProcessStream;

    /// How long a test on the in-process stream waits for an outcome (HS2-BN9MMJ): no
    /// `fseventsd` timing is involved, only this watch's own threads on a loaded runner.
    const IN_PROCESS_BOUND: Duration = Duration::from_secs(30);

    fn wait_within(bound: Duration, what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + bound;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// How often ticket `id` was recorded.
    fn recorded(log: &Arc<Mutex<EventLog>>, id: &str) -> usize {
        log.lock_or_recover()
            .since(0)
            .0
            .iter()
            .filter(|event| event.kind == TARGET_STORE_CHANGE_KIND && event.id == id)
            .count()
    }

    fn canonical(path: &Path) -> PathBuf {
        hotsheet_sync::paths::canonicalize(path).unwrap()
    }

    /// Write a new ticket file into `shard`; returns its id and path.
    fn write_ticket(shard: &Path) -> (String, PathBuf) {
        let id = Ulid::new().to_string();
        let file = shard.join(format!("{id}.md"));
        std::fs::write(&file, "---\n---\n").unwrap();
        (id, file)
    }

    /// A followed store's ticket write is recorded once the watch is up; asking again
    /// keeps the one watch, and forgetting it stops recording. HS2-BN9MMJ: on the
    /// in-process stream, so no `fseventsd` timing is involved.
    #[test]
    fn hs2_g5fyp6_follow_records_ticket_writes_in_an_unhosted_store() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("linked");
        let shard = root.join("tickets").join("AB");
        std::fs::create_dir_all(&shard).unwrap();
        let log = Arc::new(Mutex::new(EventLog::default()));
        let (events, _keep) = broadcast::channel(16);
        let watches = TargetStoreWatches::default();
        let stream = InProcessStream::default();
        let start = || stream.start_stream();
        let store = || UnhostedStore {
            connection_id: "linked-connection".into(),
            root: root.clone(),
        };
        watches.follow_with(vec![store()], &log, &events, &start);
        watches.follow_with(vec![store()], &log, &events, &start);
        assert_eq!(watches.watched(), ["linked-connection"]);
        // No tickets directory yet: nothing to watch.
        watches.follow_with(
            vec![UnhostedStore {
                connection_id: "empty".into(),
                root: dir.path().join("empty"),
            }],
            &log,
            &events,
            &start,
        );
        assert_eq!(watches.watched(), ["linked-connection"]);
        wait_within(IN_PROCESS_BOUND, "the watch to go live", || {
            watches.live("linked-connection")
        });
        assert_eq!(stream.starts(), 1, "asking again keeps the one watch");
        // HS2-GQJZTH: Windows holds the root so an open child cannot prevent a move.
        let expected_watch_dir = if cfg!(windows) {
            canonical(&root)
        } else {
            canonical(&root.join("tickets"))
        };
        assert_eq!(
            stream.watched(),
            [(expected_watch_dir, RecursiveMode::Recursive)]
        );

        let (id, file) = write_ticket(&shard);
        stream.changed(&file);
        assert_eq!(recorded(&log, &id), 1);
        // The same write reported again (a platform may report it twice) is not news.
        stream.changed(&file);
        assert_eq!(recorded(&log, &id), 1);
        watches.forget("linked-connection");
        assert!(watches.watched().is_empty());
        // The stream stops on the watch's own thread (HS2-F6F42W), never the caller's.
        wait_within(IN_PROCESS_BOUND, "a forgotten watch to stop", || {
            stream.watched().is_empty()
        });
    }

    /// HS2-BN9MMJ: a live stream that lags behind (held here, as a backlogged `fseventsd`
    /// held events for minutes) does not hold up a write. The follower's next request reads
    /// the store and records it once; a request within [`RECONCILE_SPACING`] of the last
    /// read does not read again; the late event, once delivered, records nothing twice; a
    /// removal the stream reports is still recorded; and a rescan notice (events the
    /// platform dropped) reads the store.
    #[test]
    fn hs2_bn9mmj_a_lagging_stream_is_caught_up_by_the_next_request() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("linked");
        let shard = root.join("tickets").join("AB");
        std::fs::create_dir_all(&shard).unwrap();
        let log = Arc::new(Mutex::new(EventLog::default()));
        let (events, _keep) = broadcast::channel(16);
        let watches = TargetStoreWatches::default();
        let stream = InProcessStream::default();
        let start = || stream.start_stream();
        let store = || {
            vec![UnhostedStore {
                connection_id: "linked-connection".into(),
                root: root.clone(),
            }]
        };
        watches.follow_with(store(), &log, &events, &start);
        wait_within(IN_PROCESS_BOUND, "the watch to go live", || {
            watches.live("linked-connection")
        });
        stream.hold();

        let (first, first_file) = write_ticket(&shard);
        stream.changed(&first_file);
        // The watch was read when it went live, within the spacing of this request.
        watches.follow_with(store(), &log, &events, &start);
        assert_eq!(
            recorded(&log, &first),
            0,
            "within the spacing nothing is read"
        );
        // The spacing is this watch's own bound between reads, not a platform delay.
        std::thread::sleep(RECONCILE_SPACING);
        watches.follow_with(store(), &log, &events, &start);
        assert_eq!(
            recorded(&log, &first),
            1,
            "the next request reads the store"
        );

        stream.release();
        assert_eq!(
            recorded(&log, &first),
            1,
            "the late event records nothing twice"
        );

        std::fs::remove_file(&first_file).unwrap();
        stream.changed(&first_file);
        assert_eq!(recorded(&log, &first), 2, "the removal is recorded");

        let (second, _) = write_ticket(&shard);
        stream.report(
            hotsheet_jobs::watch::rescan_event().add_path(canonical(&root.join("tickets"))),
        );
        assert_eq!(
            recorded(&log, &second),
            1,
            "a rescan notice reads the store"
        );
        assert_eq!(watches.watched(), ["linked-connection"]);
    }
    /// HS2-R49D43: while the stream has not started (over a minute on a loaded machine),
    /// a ticket written in the store still reaches the log within the re-check, once per
    /// write, and dropping the watch ends the re-check.
    #[test]
    fn hs2_r49d43_a_write_before_the_stream_is_live_is_recorded_by_the_recheck() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("linked");
        let shard = root.join("tickets").join("AB");
        std::fs::create_dir_all(&shard).unwrap();
        let log = Arc::new(Mutex::new(EventLog::default()));
        let (events, _keep) = broadcast::channel(16);
        // A start that never finishes while the test runs.
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        let start: StartStream = Box::new(move |_, _| {
            let _ = held.lock_or_recover().recv();
            Err(hotsheet_jobs::watch::Error::generic("stopped"))
        });
        let store = UnhostedStore {
            connection_id: "linked-connection".into(),
            root: root.clone(),
        };
        let TicketWatch {
            _watcher: watcher,
            _pending: pending,
            ..
        } = watch_tickets_with(&store, &log, &events, start).unwrap();
        let recorded = |id: &str| {
            log.lock_or_recover()
                .since(0)
                .0
                .iter()
                .filter(|event| event.kind == TARGET_STORE_CHANGE_KIND && event.id == id)
                .count()
        };
        let until_recorded = |id: &str, times: usize| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while recorded(id) < times {
                assert!(Instant::now() < deadline, "the write was never recorded");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let id = Ulid::new().to_string();
        let file = shard.join(format!("{id}.md"));
        std::fs::write(&file, "---\n---\n").unwrap();
        until_recorded(&id, 1);
        assert!(!watcher.is_live());
        // Re-checks of an unchanged file record nothing more.
        std::thread::sleep(PENDING_RECHECK * 3);
        assert_eq!(recorded(&id), 1);
        // A later write to the same ticket is recorded again.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, "---\nstatus: started\n---\n").unwrap();
        until_recorded(&id, 2);
        // Dropped, the watch stops reading.
        drop((watcher, pending));
        std::thread::sleep(PENDING_RECHECK * 2);
        let other = Ulid::new().to_string();
        std::fs::write(shard.join(format!("{other}.md")), "---\n---\n").unwrap();
        std::thread::sleep(PENDING_RECHECK * 3);
        assert_eq!(recorded(&other), 0);
        // Only now may the stand-in start end (as refused, which reads once more).
        drop(hold);
    }

    /// HS2-268461: a new shard directory's event can arrive before its watch is armed
    /// (notify's inotify backend), so a ticket renamed into it right after the event
    /// reports nothing. The watch reads the store once more after the event, and the
    /// ticket is recorded once. Driven through the in-process stream (HS2-BN9MMJ), which
    /// delivers only the directory event.
    #[test]
    fn hs2_268461_a_ticket_in_a_new_shard_directory_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("linked");
        std::fs::create_dir_all(root.join("tickets")).unwrap();
        let log = Arc::new(Mutex::new(EventLog::default()));
        let (events, _keep) = broadcast::channel(64);
        let mut changes = events.subscribe();
        // HS2-BN9MMJ: the in-process stream delivers only what the test reports.
        let stream = InProcessStream::default();
        let store = UnhostedStore {
            connection_id: "linked-connection".into(),
            root: root.clone(),
        };
        let ticket = watch_tickets_with(&store, &log, &events, stream.start_stream()).unwrap();
        wait_within(IN_PROCESS_BOUND, "the stream to go live", || {
            ticket.live.load(Ordering::SeqCst)
        });
        // The new shard directory's event is delivered while it is still empty...
        let shard = root.join("tickets").join("XD");
        std::fs::create_dir_all(&shard).unwrap();
        // (An unclassified event, as a coalescing backend may report one.)
        stream.report(hotsheet_jobs::watch::Event::new(EventKind::Any).add_path(canonical(&shard)));
        // ...and the ticket lands in it afterwards, with no event of its own.
        let id = Ulid::new().to_string();
        std::fs::write(shard.join(format!("{id}.md")), "---\n---\n").unwrap();
        let (seen, recorded) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(change) = changes.blocking_recv() {
                if change.kind == TARGET_STORE_CHANGE_KIND && seen.send(change.id).is_err() {
                    return;
                }
            }
        });
        let found = loop {
            match recorded.recv_timeout(SHARD_RECHECK_DELAY * 10) {
                Ok(found) if found == id => break true,
                Ok(_) => {}
                Err(_) => break false,
            }
        };
        assert!(
            found,
            "the ticket in the new shard directory was never recorded"
        );
        let count = log
            .lock_or_recover()
            .since(0)
            .0
            .iter()
            .filter(|event| event.kind == TARGET_STORE_CHANGE_KIND && event.id == id)
            .count();
        assert_eq!(count, 1);
        drop(ticket);
    }

    /// HS2-VN96J5: in the store-root scope Windows uses, the watch holds the store root,
    /// records ticket writes and nothing beside `tickets/`, and the store can be moved.
    ///
    /// HS2-BN9MMJ: this module's real-stream smoke test. It waits on ordered delivery: the
    /// ticket is written after the file beside `tickets/`, so once the ticket is recorded
    /// the other file's event has been delivered (and rejected) too. The bound only fails a
    /// delivery that never comes; a backlogged `fseventsd` delivered minutes late.
    #[test]
    fn hs2_vn96j5_a_root_scoped_watch_records_only_ticket_files() {
        // HS2-JP9ZBH: a saturated `fseventsd` fails here, named, before the stream starts.
        crate::require_fsevents_round_trip();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("linked");
        let shard = root.join("tickets").join("AB");
        let git = root.join(".git").join("churn");
        std::fs::create_dir_all(&shard).unwrap();
        std::fs::create_dir_all(&git).unwrap();
        let log = Arc::new(Mutex::new(EventLog::default()));
        let (events, _keep) = broadcast::channel(16);
        let store = UnhostedStore {
            connection_id: "linked-connection".into(),
            root: root.clone(),
        };
        let canonical = hotsheet_sync::paths::canonicalize(&root).unwrap();
        let watched = Arc::new(Mutex::new(Vec::new()));
        let start: StartStream = {
            let watched = watched.clone();
            Box::new(move |paths, handler| {
                watched
                    .lock_or_recover()
                    .extend(paths.iter().map(|(path, _)| path.to_path_buf()));
                PathWatcher::start(paths, handler)
            })
        };
        let TicketWatch {
            _watcher: watcher,
            _pending: pending,
            ..
        } = watch_scoped_tickets(
            &store,
            &canonical.join("tickets"),
            TicketsWatchScope::new(&canonical, true),
            &log,
            &events,
            start,
        )
        .unwrap();
        let deadline = Instant::now() + hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND;
        while !watcher.is_live() {
            assert!(Instant::now() < deadline, "the watch never went live");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(*watched.lock_or_recover(), std::slice::from_ref(&canonical));
        let recorded = |id: &str| {
            log.lock_or_recover()
                .since(0)
                .0
                .iter()
                .any(|event| event.kind == TARGET_STORE_CHANGE_KIND && event.id == id)
        };
        // A ULID-named file outside `tickets/` is not a ticket.
        let outside = Ulid::new().to_string();
        std::fs::write(git.join(format!("{outside}.md")), "synthetic").unwrap();
        let id = Ulid::new().to_string();
        // HS2-YR66YZ: a saturated `fseventsd` can drop one event outright, so rewrite the
        // ticket each half second until it is recorded (the HS2-G64AHV pattern). A watch that
        // never records ticket files still fails at the bound.
        let deadline = Instant::now() + hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND;
        let mut rewritten = Instant::now() - Duration::from_secs(1);
        while !recorded(&id) {
            assert!(Instant::now() < deadline, "the write was never recorded");
            if rewritten.elapsed() >= Duration::from_millis(500) {
                std::fs::write(shard.join(format!("{id}.md")), "---\n---\n").unwrap();
                rewritten = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!recorded(&outside));
        std::fs::rename(&root, dir.path().join("moved")).expect("a watched store can move");
        drop((watcher, pending));
    }

    #[test]
    fn hs2_g5fyp6_changed_tickets_reads_ulid_files_and_shard_directories() {
        let dir = tempfile::tempdir().unwrap();
        let shard = dir.path().join("01");
        std::fs::create_dir(&shard).unwrap();
        let first = Ulid::new().to_string();
        let second = Ulid::new().to_string();
        std::fs::write(shard.join(format!("{first}.md")), "x").unwrap();
        std::fs::write(shard.join("notes.txt"), "x").unwrap();
        let ids = changed_tickets(vec![
            shard.clone(),
            dir.path().join(format!("{second}.md")),
            dir.path().join(format!("{first}.md")),
            dir.path().join("not-a-ulid.md"),
        ]);
        let mut want = vec![first, second];
        want.sort();
        assert_eq!(ids, want);
    }
}
