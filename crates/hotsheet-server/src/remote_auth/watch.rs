//! HS2-Q5FFWN: follow the shared machine catalog through the platform's file-event service.
//!
//! Servers on different primary stores share `remote-auth/machine.json` (HS2-YDDPN4). Each one
//! re-reads the file at its next request, but a device-list long poll waits without making
//! requests, so a revocation, approval or pairing made through another server reached a waiting
//! poll only after its limit. This watch wakes it from the file change instead, with the shared
//! watcher infrastructure and no timer:
//!
//! - [`BackgroundWatcher::start_proven`] over the catalog's directory, non-recursively. Every
//!   catalog write is a temporary file renamed over `machine.json`, which the directory reports
//!   as an event naming the catalog. Events naming anything else there (the lock, temporary
//!   files, the per-store catalogs, stream probes) are ignored.
//! - Until the stream has proven it delivers, the owner re-reads at the shared watcher's
//!   re-check ([`BackgroundWatcher::recheck`], local files only), and it re-reads once whenever
//!   the stream goes live or a start is refused, so a change made before the stream was live is
//!   never missed. A missing directory is a refused start, retried with the shared bounded
//!   backoff.
//! - A [`RootWatch`] on the directory's path re-registers the stream when the directory is
//!   removed, replaced or recreated (where the platform supports it).
//! - One thread drains every queued event before one forced re-read, so a burst of writes
//!   costs one read. The re-read wakes waiters only when what the device list shows changed
//!   (`visible` in the parent module), so another server's idle-activity writes wake nothing.
//!
//! The watch stops when the last [`super::RemoteAuth`] clone holding it drops.

use super::{Loaded, reload};
use hotsheet_jobs::watch::{
    BackgroundWatcher, Delivery, PathWatcher, RecursiveMode, RootWatch, StartStream, StreamProbe,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Weak};

/// What woke the watch thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    /// An event named the catalog file, or the platform asked for a rescan.
    Changed,
    /// The stream went live or a start was refused: read once now.
    Status,
    /// The directory at the catalog's path was removed, replaced or recreated.
    Root,
    /// The owner dropped the watch.
    Stop,
}

/// How the watch reaches the file-event service: the platform by default, an
/// [`hotsheet_jobs::watch::InProcessStream`] in tests.
pub(crate) struct Platform {
    start: StartStream,
    probe: Box<dyn Fn(&Path) -> StreamProbe + Send>,
    root_watch: bool,
}

impl Default for Platform {
    fn default() -> Self {
        Self {
            start: Box::new(PathWatcher::start),
            probe: Box::new(StreamProbe::new),
            root_watch: RootWatch::supported(),
        }
    }
}

#[cfg(test)]
impl Platform {
    /// Every stream and probe on `stream`; no root watch.
    pub(crate) fn in_process(stream: &hotsheet_jobs::watch::InProcessStream) -> Self {
        let probe_stream = stream.clone();
        Self {
            start: stream.start_stream(),
            probe: Box::new(move |dir| StreamProbe::new(dir).reported_by(&probe_stream)),
            root_watch: false,
        }
    }
}

/// A running catalog watch; dropping it stops the thread and the stream.
pub(crate) struct CatalogWatch {
    signals: Mutex<Sender<Signal>>,
    watcher: Arc<BackgroundWatcher>,
    /// Held only to keep the watch running; a `Mutex` because the Linux and Windows root
    /// watches are `Send` but not `Sync`, and the catalog is shared across threads.
    _root: Mutex<Option<RootWatch>>,
    reads: Arc<tokio::sync::watch::Sender<u64>>,
}

impl std::fmt::Debug for CatalogWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogWatch")
            .field("live", &self.is_live())
            .finish_non_exhaustive()
    }
}

/// Whether `delivery` may have changed the catalog file named `catalog`.
fn names_catalog(delivery: &Delivery, catalog: &std::ffi::OsStr) -> bool {
    match delivery {
        // A lost event may have been the catalog's.
        Err(_) => true,
        Ok(event) => {
            event.need_rescan()
                || event.paths.is_empty()
                || event
                    .paths
                    .iter()
                    .any(|path| path.file_name() == Some(catalog))
        }
    }
}

/// Take every signal already queued after `first`, so a burst costs one read.
fn drain(first: Signal, signals: &Receiver<Signal>) -> Vec<Signal> {
    let mut all = vec![first];
    all.extend(signals.try_iter());
    all
}

impl CatalogWatch {
    /// Watch the catalog at `path` for the shared state behind `data` and `revision`.
    pub(crate) fn start(
        path: PathBuf,
        data: Weak<Mutex<Loaded>>,
        revision: Weak<tokio::sync::watch::Sender<u64>>,
        platform: Platform,
    ) -> Self {
        let dir = path
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let catalog = path.file_name().map(std::ffi::OsStr::to_os_string);
        let (signals, received) = std::sync::mpsc::channel::<Signal>();
        let events = signals.clone();
        let status = signals.clone();
        let watcher = Arc::new(BackgroundWatcher::start_proven_with(
            &[(&dir, RecursiveMode::NonRecursive)],
            (platform.probe)(&dir),
            move |delivery| {
                let changed = catalog
                    .as_deref()
                    .is_none_or(|catalog| names_catalog(&delivery, catalog));
                if changed {
                    let _ = events.send(Signal::Changed); // the watch may be stopping
                }
            },
            move |_| {
                let _ = status.send(Signal::Status); // the watch may be stopping
            },
            platform.start,
        ));
        let root = platform.root_watch.then(|| {
            let root_signals = signals.clone();
            RootWatch::start(&dir, move || {
                let _ = root_signals.send(Signal::Root); // the watch may be stopping
            })
            .inspect_err(|error| {
                tracing::warn!(
                    %error,
                    "remote auth catalog directory watch failed; a recreated directory is followed at the next request"
                );
            })
            .ok()
        });
        let reads = Arc::new(tokio::sync::watch::Sender::new(0));
        let thread = {
            let (watcher, reads, dir) = (watcher.clone(), reads.clone(), dir.clone());
            std::thread::Builder::new()
                .name("hotsheet-remote-auth-watch".into())
                .spawn(move || follow(&path, &dir, &data, &revision, &watcher, &received, &reads))
        };
        if let Err(error) = thread {
            tracing::warn!(%error, "remote auth catalog watch did not start");
        }
        Self {
            signals: Mutex::new(signals),
            watcher,
            _root: Mutex::new(root.flatten()),
            reads,
        }
    }

    /// How many times the watch re-read the catalog.
    pub(crate) fn reads(&self) -> tokio::sync::watch::Receiver<u64> {
        self.reads.subscribe()
    }

    /// Whether the stream is live and proven to deliver.
    pub(crate) fn is_live(&self) -> bool {
        self.watcher.is_live()
    }
}

impl Drop for CatalogWatch {
    fn drop(&mut self) {
        let signals = self
            .signals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = signals.send(Signal::Stop); // the thread may have ended already
    }
}

/// The watch thread: wait for a signal (or the re-check while the stream is not proven yet),
/// drain the queue, and re-read once.
fn follow(
    path: &Path,
    dir: &Path,
    data: &Weak<Mutex<Loaded>>,
    revision: &Weak<tokio::sync::watch::Sender<u64>>,
    watcher: &BackgroundWatcher,
    signals: &Receiver<Signal>,
    reads: &tokio::sync::watch::Sender<u64>,
) {
    loop {
        let first = match watcher.recheck() {
            Some(wait) => match signals.recv_timeout(wait) {
                Ok(signal) => signal,
                Err(RecvTimeoutError::Timeout) => Signal::Status,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match signals.recv() {
                Ok(signal) => signal,
                Err(_) => return,
            },
        };
        let batch = drain(first, signals);
        if batch.contains(&Signal::Stop) {
            return;
        }
        if batch.contains(&Signal::Root) {
            // Register the directory now at the path again; a missing one is retried.
            watcher.change(&[dir], &[(dir, RecursiveMode::NonRecursive)]);
        }
        let (Some(data), Some(revision)) = (data.upgrade(), revision.upgrade()) else {
            return;
        };
        {
            let mut loaded = data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reload(path, &mut loaded, &revision, true);
        }
        reads.send_modify(|count| *count += 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(paths: &[&str]) -> Delivery {
        let mut event = hotsheet_jobs::watch::Event::new(hotsheet_jobs::watch::EventKind::Any);
        for path in paths {
            event = event.add_path(PathBuf::from(path));
        }
        Ok(event)
    }

    /// HS2-Q5FFWN: only the catalog's own name, a rescan or a lost event can change it; the
    /// lock, the atomic write's temporary file, per-store catalogs and probes cannot.
    #[test]
    fn only_events_naming_the_catalog_trigger_a_read() {
        let catalog = std::ffi::OsStr::new("machine.json");
        assert!(names_catalog(
            &event(&["/h/remote-auth/machine.json"]),
            catalog
        ));
        assert!(names_catalog(
            &event(&[
                "/h/remote-auth/.remote-auth-01ABC",
                "/h/remote-auth/machine.json"
            ]),
            catalog
        ));
        assert!(names_catalog(
            &Ok(hotsheet_jobs::watch::rescan_event()),
            catalog
        ));
        assert!(names_catalog(
            &Err(hotsheet_jobs::watch::Error::generic("lost")),
            catalog
        ));
        for other in [
            "/h/remote-auth/machine.json.lock",
            "/h/remote-auth/.remote-auth-01ABC",
            "/h/remote-auth/fa7f0ac045e2e2d0.json",
            "/h/remote-auth/.hotsheet-watch-probe.1",
        ] {
            assert!(!names_catalog(&event(&[other]), catalog), "{other}");
        }
    }

    /// A burst of queued signals is one read, and a stop anywhere in it ends the thread.
    #[test]
    fn a_burst_drains_into_one_batch() {
        let (send, receive) = std::sync::mpsc::channel();
        for signal in [Signal::Changed, Signal::Changed, Signal::Root] {
            send.send(signal).unwrap();
        }
        let first = receive.recv().unwrap();
        assert_eq!(
            drain(first, &receive),
            vec![Signal::Changed, Signal::Changed, Signal::Root]
        );
        assert!(receive.try_recv().is_err());
    }

    mod catalog {
        use super::super::super::{
            ACTIVITY_PERSIST_INTERVAL, AuthFailure, Grants, IssuedSession, RemoteAuth, Role,
            machine_catalog_path, wall_clock,
        };
        use super::super::Platform;
        use anyhow::Result;
        use hotsheet_jobs::watch::InProcessStream;
        use std::time::Duration;

        const SERVER: &str = "synthetic-server";
        const ORIGIN: &str = "http://localhost:4175";
        /// Bounds a wait for something that must happen; never a quiet window.
        const BOUND: Duration = Duration::from_secs(30);
        /// Longer than any test waits, so a poll that returns was woken, not timed out.
        const POLL_LIMIT: Duration = Duration::from_secs(600);

        fn pair(auth: &RemoteAuth, label: &str, now: i64) -> Result<IssuedSession> {
            let pairing = auth.request(label, ORIGIN, now)?.unwrap();
            auth.approve(&pairing.id, Role::ReadWrite, Grants::default(), now)?
                .unwrap();
            Ok(auth
                .redeem(&pairing.id, &pairing.challenge, ORIGIN, now)?
                .unwrap())
        }

        /// A second server on the same home, watching through `stream`, once its stream is
        /// proven live.
        async fn watching_server(home: &std::path::Path, stream: &InProcessStream) -> RemoteAuth {
            let auth = RemoteAuth::open_machine(home, SERVER)
                .unwrap()
                .watching_with(Platform::in_process(stream));
            let mut reads = auth.watch_reads().unwrap();
            tokio::time::timeout(BOUND, async {
                while !auth.watch_is_live() {
                    reads.changed().await.unwrap();
                }
            })
            .await
            .expect("the in-process stream goes live");
            auth
        }

        /// Wait until a watch read leaves `auth` satisfying `read` (HS2-2T0XHB). Waiting for any
        /// one read after a snapshot is not enough: a read the test did not cause, such as the
        /// watch's timed re-check, can land before the file holds the change.
        async fn read_until(auth: &RemoteAuth, read: impl Fn(&RemoteAuth) -> bool) {
            let mut reads = auth.watch_reads().unwrap();
            tokio::time::timeout(BOUND, async {
                while !read(auth) {
                    reads.changed().await.unwrap();
                }
            })
            .await
            .expect("the watch reads the catalog");
        }

        fn last_used(auth: &RemoteAuth) -> Option<i64> {
            auth.data
                .lock()
                .unwrap()
                .data
                .sessions
                .iter()
                .map(|entry| entry.device.last_used_at)
                .max()
        }

        fn all_revoked(auth: &RemoteAuth) -> bool {
            auth.data
                .lock()
                .unwrap()
                .data
                .sessions
                .iter()
                .all(super::super::super::SessionRecord::revoked)
        }

        /// HS2-Q5FFWN: a long poll on a server that receives no request wakes when another
        /// server pairs or revokes a device, as soon as the file event arrives; another
        /// server's idle-activity write is read but wakes nothing.
        #[tokio::test]
        async fn another_servers_changes_wake_a_waiting_poll_and_bookkeeping_does_not() -> Result<()>
        {
            let home = tempfile::tempdir()?;
            let catalog = machine_catalog_path(home.path());
            let now = wall_clock();
            let stream = InProcessStream::default();
            let first = RemoteAuth::open_machine(home.path(), SERVER)?;
            let second = watching_server(home.path(), &stream).await;

            // A pairing through the first server wakes the second's poll.
            let cursor = second.revision();
            let waiting = tokio::spawn({
                let second = second.clone();
                async move { second.changed_since(cursor, POLL_LIMIT).await }
            });
            let tablet = pair(&first, "Synthetic tablet", now)?;
            stream.changed(&catalog);
            tokio::time::timeout(BOUND, waiting)
                .await
                .expect("the poll wakes from the file event")?;
            assert_ne!(second.revision(), cursor);

            // An idle-activity write is read, and the poll keeps waiting.
            let cursor = second.revision();
            let waiting = tokio::spawn({
                let second = second.clone();
                async move { second.changed_since(cursor, POLL_LIMIT).await }
            });
            let used = now + ACTIVITY_PERSIST_INTERVAL + 1;
            let writes = *first.writes().borrow();
            first
                .authorize(tablet.token.expose(), None, None, false, used)?
                .unwrap();
            assert_eq!(
                *first.writes().borrow(),
                writes + 1,
                "activity was persisted"
            );
            stream.changed(&catalog);
            read_until(&second, |auth| last_used(auth) == Some(used)).await;
            assert_eq!(second.revision(), cursor, "bookkeeping wakes nothing");
            assert!(!waiting.is_finished());

            // A revocation through the first server wakes the same poll and holds here.
            assert!(first.revoke(&tablet.device.id)?);
            stream.changed(&catalog);
            tokio::time::timeout(BOUND, waiting)
                .await
                .expect("the poll wakes from the revocation")?;
            assert_ne!(second.revision(), cursor);
            assert_eq!(
                second
                    .authorize(tablet.token.expose(), None, None, false, used)?
                    .unwrap_err(),
                AuthFailure::Revoked
            );
            Ok(())
        }

        /// HS2-Q5FFWN: repeated changes each wake the next poll, and changes queued while the
        /// stream was backlogged all reach the device list once it delivers them.
        #[tokio::test]
        async fn repeated_and_backlogged_changes_each_reach_the_device_list() -> Result<()> {
            let home = tempfile::tempdir()?;
            let catalog = machine_catalog_path(home.path());
            let now = wall_clock();
            let stream = InProcessStream::default();
            let first = RemoteAuth::open_machine(home.path(), SERVER)?;
            let second = watching_server(home.path(), &stream).await;
            let mut devices = Vec::new();
            for index in 0..3 {
                let cursor = second.revision();
                let waiting = tokio::spawn({
                    let second = second.clone();
                    async move { second.changed_since(cursor, POLL_LIMIT).await }
                });
                devices.push(pair(&first, &format!("Synthetic device {index}"), now)?);
                stream.changed(&catalog);
                tokio::time::timeout(BOUND, waiting)
                    .await
                    .expect("each change wakes the next poll")?;
            }
            // A backlog: three revocations delivered together.
            stream.hold();
            for device in &devices {
                assert!(first.revoke(&device.device.id)?);
                stream.changed(&catalog);
            }
            let cursor = second.revision();
            assert!(!all_revoked(&second), "nothing was delivered yet");
            let mut reads = second.watch_reads().unwrap();
            stream.release();
            tokio::time::timeout(BOUND, async {
                while !all_revoked(&second) {
                    reads.changed().await.unwrap();
                }
            })
            .await
            .expect("every revocation reaches the second server");
            assert_ne!(second.revision(), cursor);
            Ok(())
        }

        /// HS2-Q5FFWN: dropping the last handle stops the thread and the stream.
        #[tokio::test]
        async fn dropping_the_last_handle_stops_the_watch() -> Result<()> {
            let home = tempfile::tempdir()?;
            let stream = InProcessStream::default();
            let auth = watching_server(home.path(), &stream).await;
            let mut reads = auth.watch_reads().unwrap();
            assert!(!stream.watched().is_empty());
            let clone = auth.clone();
            drop(auth);
            assert!(clone.watch_is_live(), "a clone keeps the watch");
            drop(clone);
            tokio::time::timeout(BOUND, async { while reads.changed().await.is_ok() {} })
                .await
                .expect("the watch thread ends");
            Ok(())
        }
    }
}
