//! One platform watcher start per waiter (HS2-N1QDZW).
//!
//! On macOS a file watcher is one event stream for all of its paths, and starting or
//! stopping a stream is a call into the system file-event service. That call took 60 ms
//! at the median and up to 1.4 s while many waiters started at once. `notify` 6 restarts
//! the stream on every `watch` call, so a waiter over four paths paid four starts and
//! three stops. [`PathWatcher::start`] registers every path first and starts once.
//!
//! Linux and Windows watch each path separately and have no stream to restart, so they
//! keep `notify` 6 and its per-path `watch` call unchanged. The event types below are
//! therefore the ones of the library in use on the platform; both expose the same
//! names, and the macOS backends of the two versions filter and translate events with
//! the same code.
//!
//! HS2-236XY3: [`PathWatcher::start_excluding`] leaves ignored trees out at the source on
//! macOS (FSEvents exclusion paths) and Linux (one inotify watch per directory, none under
//! an excluded one; see `tree_plan.rs` and `inotify_tree.rs`). Windows `ReadDirectoryChangesW`
//! watches a whole tree through one directory handle and has no way to leave a subtree out,
//! so there it is a plain watcher and consumers filter excluded paths themselves.

use std::path::Path;

#[cfg(not(target_os = "macos"))]
use notify as backend;
#[cfg(target_os = "macos")]
use notify_batched as backend;

#[cfg(any(target_os = "linux", test))]
pub(crate) use backend::ErrorKind;
use backend::Watcher;
pub use backend::{Error, Event, EventKind, RecursiveMode, event};

/// HS2-BN9MMJ: the in-process stand-in for the platform's file-event service.
pub use crate::in_process_stream::{InProcessStream, StartGate};

/// HS2-JP9ZBH (HS2-9GGNQQ): a raw platform stream for the `fseventsd` round-trip pre-flight of
/// real-stream tests in crates that have no watcher library of their own (HS2-N1QDZW keeps
/// them on this module). It bypasses [`PathWatcher`] on purpose, so a regression of ours is
/// never blamed on the host. Test support only; product code watches through [`PathWatcher`].
#[doc(hidden)]
pub fn raw_probe_stream(
    dir: &Path,
    events: std::sync::mpsc::Sender<Vec<std::path::PathBuf>>,
) -> Result<impl Send + use<>, String> {
    let mut watcher = backend::recommended_watcher(move |delivery: Delivery| {
        if let Ok(event) = delivery {
            let _ = events.send(event.paths); // the probe may have finished
        }
    })
    .map_err(|error| error.to_string())?;
    watcher
        .watch(dir, RecursiveMode::Recursive)
        .map_err(|error| error.to_string())?;
    Ok(watcher)
}

/// What a watcher hands its handler: an event, or the reason the platform lost some.
pub type Delivery = Result<Event, Error>;

/// HS2-2HZN2C: the most directories one watcher can leave out at the source
/// ([`PathWatcher::start_excluding`]); the limit of macOS `FSEventStreamSetExclusionPaths`.
#[cfg(not(target_os = "linux"))]
pub const MAX_EXCLUDED_PATHS: usize = 8;
/// HS2-236XY3: on Linux an exclusion is a subtree the per-directory watcher never walks,
/// which costs one path comparison per directory, so far more are accepted than macOS takes.
#[cfg(target_os = "linux")]
pub const MAX_EXCLUDED_PATHS: usize = 64;

/// A platform file watcher over a fixed set of paths, started once.
pub struct PathWatcher {
    watcher: Inner,
    starts: usize,
}

#[cfg(target_os = "macos")]
type SharedHandler = std::sync::Arc<std::sync::Mutex<dyn FnMut(Delivery) + Send>>;

enum Inner {
    Notify(backend::RecommendedWatcher),
    /// HS2-2HZN2C: a macOS stream with exclusion paths, which `notify` cannot set.
    #[cfg(target_os = "macos")]
    Excluding {
        stream: crate::fsevent_stream::ExcludingStream,
        paths: Vec<(std::path::PathBuf, RecursiveMode)>,
        excluded: Vec<std::path::PathBuf>,
        handler: SharedHandler,
    },
    /// HS2-236XY3: per-directory inotify watches that leave excluded subtrees out.
    #[cfg(target_os = "linux")]
    Tree(crate::inotify_tree::TreeWatcher),
    /// HS2-BN9MMJ: a watcher on an [`InProcessStream`].
    InProcess(crate::in_process_stream::Registration),
}

impl std::fmt::Debug for PathWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PathWatcher")
            .field("starts", &self.starts)
            .finish_non_exhaustive()
    }
}

impl PathWatcher {
    /// Watch every path in `paths` and deliver their events to `handler`. Each path
    /// must exist. Events are delivered from the moment this returns; nothing is
    /// delivered for a path while a later one is still being registered.
    ///
    /// HS2-P0EHD4: access events (an open, a read, a close without a write) are never
    /// delivered. notify 8's inotify backend reports every open of a watched file, so a
    /// consumer's own reads would otherwise wake it again; writes still arrive as create,
    /// modify and remove.
    pub fn start<F>(paths: &[(&Path, RecursiveMode)], mut handler: F) -> Result<Self, Error>
    where
        F: FnMut(Delivery) + Send + 'static,
    {
        let mut watcher = backend::recommended_watcher(move |delivery: Delivery| {
            if !is_access(&delivery) {
                handler(delivery);
            }
        })?;
        register(&mut watcher, paths)?;
        Ok(Self {
            watcher: Inner::Notify(watcher),
            starts: 1,
        })
    }

    /// HS2-2HZN2C: [`PathWatcher::start`], except that nothing inside `excluded` (at most
    /// [`MAX_EXCLUDED_PATHS`] directories) is reported. On macOS the file-event service
    /// drops those events itself, so a busy ignored build tree costs neither `fseventsd`'s
    /// routing to this process nor its callback. HS2-236XY3: on Linux each directory outside
    /// the excluded trees gets its own inotify watch, so those trees take no kernel watches
    /// and report nothing; symlinked directories below a root are not followed. An excluded
    /// directory's own creation and removal are still reported by its parent on both.
    /// Elsewhere (Windows) the platform has no such filter and this is
    /// [`PathWatcher::start`]: consumers still filter excluded paths themselves.
    pub fn start_excluding<F>(
        paths: &[(&Path, RecursiveMode)],
        excluded: &[&Path],
        handler: F,
    ) -> Result<Self, Error>
    where
        F: FnMut(Delivery) + Send + 'static,
    {
        if excluded.len() > MAX_EXCLUDED_PATHS {
            return Err(Error::generic(&format!(
                "more than {MAX_EXCLUDED_PATHS} excluded paths"
            )));
        }
        #[cfg(target_os = "linux")]
        if !excluded.is_empty() {
            let tree = crate::inotify_tree::TreeWatcher::start(paths, excluded, Box::new(handler))?;
            return Ok(Self {
                watcher: Inner::Tree(tree),
                starts: 1,
            });
        }
        #[cfg(target_os = "macos")]
        if !excluded.is_empty() {
            let handler: SharedHandler = std::sync::Arc::new(std::sync::Mutex::new(handler));
            let paths: Vec<_> = paths
                .iter()
                .map(|(path, mode)| (path.to_path_buf(), *mode))
                .collect();
            let excluded: Vec<_> = excluded.iter().map(|path| path.to_path_buf()).collect();
            let stream = start_excluding_stream(&paths, &excluded, &handler)?;
            return Ok(Self {
                watcher: Inner::Excluding {
                    stream,
                    paths,
                    excluded,
                    handler,
                },
                starts: 1,
            });
        }
        Self::start(paths, handler)
    }

    /// HS2-BN9MMJ: a watcher on an [`InProcessStream`], registered by it.
    pub(crate) fn in_process(registration: crate::in_process_stream::Registration) -> Self {
        Self {
            watcher: Inner::InProcess(registration),
            starts: 1,
        }
    }

    /// Watch one more path. On macOS this restarts the event stream once, so pass
    /// every path known at the start to [`PathWatcher::start`] instead.
    pub fn add(&mut self, path: &Path, mode: RecursiveMode) -> Result<(), Error> {
        self.change(&[], &[(path, mode)])
    }

    /// HS2-654VBY: stop watching `removed` and start watching `added` in one change. On
    /// macOS this is one event-stream restart, where a separate unwatch and watch were two.
    /// A path in `removed` that is not watched is ignored, as an unwatch of it would be.
    pub fn change(
        &mut self,
        removed: &[&Path],
        added: &[(&Path, RecursiveMode)],
    ) -> Result<(), Error> {
        if removed.is_empty() && added.is_empty() {
            return Ok(());
        }
        match &mut self.watcher {
            Inner::Notify(watcher) => reregister(watcher, removed, added)?,
            #[cfg(target_os = "macos")]
            Inner::Excluding {
                stream,
                paths,
                excluded,
                handler,
            } => {
                let mut wanted = paths.clone();
                wanted.retain(|(path, _)| !removed.contains(&path.as_path()));
                wanted.extend(added.iter().map(|(path, mode)| (path.to_path_buf(), *mode)));
                // A stream's paths are fixed: stop it, then start one over the new set.
                drop(std::mem::replace(
                    stream,
                    crate::fsevent_stream::ExcludingStream::stopped(),
                ));
                *stream = start_excluding_stream(&wanted, excluded, handler)?;
                *paths = wanted;
            }
            #[cfg(target_os = "linux")]
            Inner::Tree(tree) => tree.change(removed, added)?,
            Inner::InProcess(registration) => registration.change(removed, added)?,
        }
        self.starts += 1;
        Ok(())
    }

    /// How many times this watcher registered paths with the platform: one for
    /// [`PathWatcher::start`] and one for each [`PathWatcher::add`] or
    /// [`PathWatcher::change`]. On macOS each is one event-stream start.
    pub fn starts(&self) -> usize {
        self.starts
    }
}

#[cfg(target_os = "macos")]
fn start_excluding_stream(
    paths: &[(std::path::PathBuf, RecursiveMode)],
    excluded: &[std::path::PathBuf],
    handler: &SharedHandler,
) -> Result<crate::fsevent_stream::ExcludingStream, Error> {
    let refs: Vec<(&Path, RecursiveMode)> = paths
        .iter()
        .map(|(path, mode)| (path.as_path(), *mode))
        .collect();
    let excluded: Vec<&Path> = excluded.iter().map(std::path::PathBuf::as_path).collect();
    let handler = handler.clone();
    crate::fsevent_stream::ExcludingStream::start(
        &refs,
        &excluded,
        Box::new(move |delivery| {
            if !is_access(&delivery) {
                (handler
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner))(delivery);
            }
        }),
    )
}

/// HS2-P0EHD4: whether a delivery only reports that a file was accessed, which no
/// consumer treats as a change.
pub fn is_access(delivery: &Delivery) -> bool {
    matches!(delivery, Ok(event) if matches!(event.kind, EventKind::Access(_)))
}

/// HS2-AZFCB6: a watch on one directory's path that reports when the directory there
/// changes (removed, created, replaced, renamed away or back, its parent moved or removed)
/// without watching anything beneath the parent.
///
/// A consumer that must notice its directory vanish and return used to watch the parent
/// with a [`PathWatcher`]. On macOS that is an FSEvents stream, which is always recursive,
/// so every event beneath the parent reached the process; on a developer machine, a whole
/// projects folder. On macOS this watch is a kqueue vnode watch on the directory and on its
/// parent's entries (see `root_watch.rs`).
///
/// HS2-CRXWR9: on Linux and Windows a parent watch belongs to the parent's inode or handle,
/// so it ended when the parent was removed and a recreated parent was never seen. There this
/// watch follows the path instead: inotify on the parent's entries, the directory and every
/// ancestor (`root_watch_inotify.rs`), or `ReadDirectoryChangesW` on the parent's and the
/// grandparent's entries (`root_watch_windows.rs`), falling back to the nearest existing
/// ancestor while the parent is missing (decisions in `root_plan.rs`). On every platform the
/// handler runs only when the directory object at the path changed or may have left it, so
/// churn beside it delivers nothing. [`RootWatch::supported`] is still false on Windows until
/// the adapter has run there (HS2-PR9X5H).
pub struct RootWatch {
    #[cfg(target_os = "macos")]
    _watch: crate::root_watch::KqueueRootWatch,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    _watch: crate::root_plan::ThreadedRootWatch,
}

impl std::fmt::Debug for RootWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RootWatch").finish_non_exhaustive()
    }
}

impl RootWatch {
    /// Start watching `root`'s path. The path need not exist yet. Returns once the watch
    /// is registered: every change after that runs `handler` (from the watch's own thread),
    /// and several changes before it runs may share one call.
    pub fn start<F>(root: &Path, handler: F) -> Result<Self, Error>
    where
        F: FnMut() + Send + 'static,
    {
        #[cfg(target_os = "macos")]
        {
            let watch = crate::root_watch::KqueueRootWatch::start(root, Box::new(handler))
                .map_err(Error::io)?;
            Ok(Self { _watch: watch })
        }
        #[cfg(target_os = "linux")]
        {
            let watch = crate::root_watch_inotify::start(
                root,
                Box::new(handler),
                #[cfg(test)]
                None,
            )
            .map_err(Error::io)?;
            Ok(Self { _watch: watch })
        }
        #[cfg(target_os = "windows")]
        {
            let watch =
                crate::root_watch_windows::start(root, Box::new(handler)).map_err(Error::io)?;
            Ok(Self { _watch: watch })
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let _ = (root, handler);
            Err(Error::generic(
                "no root watch on this platform; watch the parent instead",
            ))
        }
    }

    /// Whether consumers should use [`RootWatch::start`] on this platform instead of
    /// watching the parent. HS2-CRXWR9: the Windows adapter is built and its decisions are
    /// tested on every host, but it has not run on Windows yet, so Windows keeps the parent
    /// registration; flip this once HS2-PR9X5H has verified it there.
    pub fn supported() -> bool {
        cfg!(any(target_os = "macos", target_os = "linux"))
    }
}

/// HS2-F6F42W: an event that tells a consumer to read again because some changes may not
/// have been reported, as a platform's own rescan notice does. [`BackgroundWatcher`] sends
/// one when its stream goes live and while the platform refuses to start one.
pub fn rescan_event() -> Event {
    Event::new(EventKind::Any).set_flag(backend::event::Flag::Rescan)
}

/// The first wait before a refused stream start is tried again (HS2-F6F42W).
pub const START_RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(100);
/// The longest wait between attempts while the platform refuses to start a stream.
pub const START_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(5);

/// HS2-BN9MMJ: how long a real-stream test waits for one delivery it depends on. Tests wait
/// on ordered delivery (an event written after the ones they check), never on a quiet
/// window, so this only fails a delivery that never comes. A backlogged `fseventsd`
/// delivered a healthy stream's events minutes late (HS2-P702Y8); the bound stays inside
/// the test runner's ten-minute limit. Consumer behaviour is tested on [`InProcessStream`].
pub const REAL_STREAM_TEST_BOUND: std::time::Duration = std::time::Duration::from_secs(300);

/// How often an owner reads on its own while its stream is not live yet (HS2-F6F42W).
pub const PENDING_RECHECK: std::time::Duration = std::time::Duration::from_secs(1);

/// What a [`BackgroundWatcher`] reports to its owner, besides the events themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchStatus {
    /// The stream is live over every path asked for so far. Changes made before this were
    /// not reported: read once now.
    Live,
    /// The platform refused to start (or extend) the stream; it is tried again after a
    /// bounded backoff. Read now, since no event will say when something changed.
    Refused,
}

enum Command {
    Change {
        removed: Vec<std::path::PathBuf>,
        added: Vec<(std::path::PathBuf, RecursiveMode)>,
    },
    /// HS2-HQJTR6: the stream delivered a probe of the registration with this generation.
    Proven(u64),
    /// The owner dropped the watcher. A proven watcher's stream holds a sender too, so the
    /// channel alone would never close.
    Stop,
}

/// HS2-HQJTR6: the file-name prefix of every stream probe. The server's store watcher
/// uses the same prefix (HS2-190GDZ), so either one's probes are never taken for a change
/// by the other; a dot-file ending in `.tmp` matches the store's staged-write pattern.
pub const STREAM_PROBE_PREFIX: &str = ".hotsheet-watch-probe.";
/// HS2-HQJTR6: how long a proven watcher waits for its first probe before writing another;
/// each unanswered probe doubles it up to [`STREAM_PROBE_WAIT_MAX`].
pub const STREAM_PROBE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);
/// HS2-HQJTR6: the longest wait between probes while a stream lags.
pub const STREAM_PROBE_WAIT_MAX: std::time::Duration = std::time::Duration::from_secs(30);
static STREAM_PROBE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Told about each probe once written (a test's in-process stream reports it).
type ProbeWritten = std::sync::Arc<dyn Fn(&Path) + Send + Sync>;

/// HS2-HQJTR6: where a proven [`BackgroundWatcher`] writes the probes that prove its stream.
///
/// The platform accepting a registration does not mean it delivers: a backlogged
/// `fseventsd` held a live stream's events for minutes, with no dropped-event flag. A
/// probe written after the registration and delivered by it proves that every earlier
/// write is queued ahead of it (the platform delivers in order), so the owner's read after
/// [`WatchStatus::Live`] covers whatever the stream had not reported yet. The directory
/// must be one of the watched paths and writable by this process.
#[derive(Clone)]
pub struct StreamProbe {
    dir: std::path::PathBuf,
    /// Test seam: told about each probe once written, as an in-process stream must be.
    written: Option<ProbeWritten>,
}

impl std::fmt::Debug for StreamProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamProbe")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl StreamProbe {
    /// Probes written into `dir`, a watched directory.
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            written: None,
        }
    }

    /// Report each probe on `stream` as it is written, as the platform reports a write.
    pub fn reported_by(mut self, stream: &InProcessStream) -> Self {
        let stream = stream.clone();
        self.written = Some(std::sync::Arc::new(move |path: &Path| stream.changed(path)));
        self
    }

    /// Whether `name` is any watcher's probe file.
    pub fn is_probe(name: &std::ffi::OsStr) -> bool {
        name.to_str()
            .is_some_and(|name| name.starts_with(STREAM_PROBE_PREFIX))
    }

    /// Write (and remove again) one probe file, telling `expect` its name first, since its
    /// event can arrive before the write returns. False when it cannot be written.
    fn write(&self, expect: impl FnOnce(&std::ffi::OsStr)) -> bool {
        let name = format!(
            "{STREAM_PROBE_PREFIX}w{}.{}.tmp",
            std::process::id(),
            STREAM_PROBE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        expect(std::ffi::OsStr::new(&name));
        let path = self.dir.join(&name);
        if std::fs::File::create(&path).is_err() {
            return false;
        }
        if let Some(written) = &self.written {
            written(&path);
        }
        let _ = std::fs::remove_file(&path); // best-effort cleanup
        true
    }
}

/// HS2-HQJTR6: what a proven watcher's stream callback needs: the probes written since the
/// current registration, and where to say one arrived.
struct ProbeWatch {
    pending: std::sync::Mutex<ProbeGeneration>,
    proven: std::sync::Mutex<std::sync::mpsc::Sender<Command>>,
}

/// The current registration's generation and the probes written for it. A confirmation
/// names its generation, so one sent for an earlier registration (a late remove event of
/// its probe) never proves a later one.
#[derive(Default)]
struct ProbeGeneration {
    generation: u64,
    names: Vec<std::ffi::OsString>,
}

impl ProbeWatch {
    /// A new registration begins: earlier probes prove nothing. Returns its generation.
    fn begin(&self) -> u64 {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.generation += 1;
        pending.names.clear();
        pending.generation
    }

    /// Expect a probe named `name` for the current registration.
    fn expect(&self, name: &std::ffi::OsStr) {
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .names
            .push(name.to_os_string());
    }

    /// Remove every probe path from `delivery`; reports a probe of the current registration.
    /// `None` when nothing else is left to deliver.
    fn filter(&self, delivery: Delivery) -> Option<Delivery> {
        let Ok(mut event) = delivery else {
            return Some(delivery);
        };
        let before = event.paths.len();
        let mut current = None;
        event.paths.retain(|path| {
            let Some(name) = path.file_name().filter(|name| StreamProbe::is_probe(name)) else {
                return true;
            };
            let pending = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if pending.names.iter().any(|expected| expected == name) {
                current = Some(pending.generation);
            }
            false
        });
        if let Some(generation) = current {
            let _ = self
                .proven
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send(Command::Proven(generation));
        }
        (event.paths.len() == before || !event.paths.is_empty()).then_some(Ok(event))
    }
}

/// HS2-F6F42W: a [`PathWatcher`] whose owner never waits on the platform. On a loaded Mac
/// the file-event service delivered events within milliseconds but took up to 7 s to start
/// a stream, up to 19 s to restart one (adding or moving a path restarts it) and up to 46 s
/// to stop one. Here the stream is started, changed and stopped on its own thread, so:
/// - [`BackgroundWatcher::start`], [`BackgroundWatcher::add`], [`BackgroundWatcher::change`]
///   and dropping the watcher return at once; the owner reads what is already there itself;
/// - once a start or change has taken effect, `status` reports [`WatchStatus::Live`], and
///   the owner reads again to cover the changes the stream could not report yet;
/// - a refused start or change is retried with a bounded backoff ([`START_RETRY_FIRST`]
///   doubling to [`START_RETRY_MAX`]), reporting [`WatchStatus::Refused`] at each attempt,
///   until the watcher is dropped. Nothing gives up silently.
pub struct BackgroundWatcher {
    commands: Option<std::sync::mpsc::Sender<Command>>,
    starts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    live: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl std::fmt::Debug for BackgroundWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackgroundWatcher")
            .field("starts", &self.starts())
            .field("live", &self.is_live())
            .finish_non_exhaustive()
    }
}

/// How a background watcher starts its stream: the platform, or a test's stand-in.
pub type StartStream = Box<
    dyn FnMut(
            &[(&Path, RecursiveMode)],
            Box<dyn FnMut(Delivery) + Send>,
        ) -> Result<PathWatcher, Error>
        + Send,
>;

impl BackgroundWatcher {
    /// Watch `paths` from a background thread, delivering their events to `handler` and
    /// the stream's state to `status`. Returns at once.
    pub fn start<F, S>(paths: &[(&Path, RecursiveMode)], handler: F, status: S) -> Self
    where
        F: FnMut(Delivery) + Send + 'static,
        S: FnMut(WatchStatus) + Send + 'static,
    {
        Self::start_with(paths, handler, status, Box::new(PathWatcher::start))
    }

    /// [`BackgroundWatcher::start`] with the stream started by `start_stream`.
    pub fn start_with<F, S>(
        paths: &[(&Path, RecursiveMode)],
        handler: F,
        status: S,
        start_stream: StartStream,
    ) -> Self
    where
        F: FnMut(Delivery) + Send + 'static,
        S: FnMut(WatchStatus) + Send + 'static,
    {
        Self::run(paths, None, handler, status, start_stream)
    }

    /// HS2-HQJTR6: [`BackgroundWatcher::start`], except that [`WatchStatus::Live`] (and
    /// [`BackgroundWatcher::is_live`]) waits until the stream delivers a probe written into
    /// `probe`'s directory after each start or change. Until then
    /// [`BackgroundWatcher::recheck`] keeps asking the owner to read on its own, so a
    /// backlogged platform service delays a change by at most that re-check instead of the
    /// backlog. An unanswered probe is written again after [`STREAM_PROBE_WAIT`], doubling
    /// to [`STREAM_PROBE_WAIT_MAX`]; a probe that cannot be written leaves the stream
    /// trusted once started, as [`BackgroundWatcher::start`] does. Probe paths never reach
    /// `handler`.
    pub fn start_proven<F, S>(
        paths: &[(&Path, RecursiveMode)],
        probe: StreamProbe,
        handler: F,
        status: S,
    ) -> Self
    where
        F: FnMut(Delivery) + Send + 'static,
        S: FnMut(WatchStatus) + Send + 'static,
    {
        Self::run(
            paths,
            Some(probe),
            handler,
            status,
            Box::new(PathWatcher::start),
        )
    }

    /// [`BackgroundWatcher::start_proven`] with the stream started by `start_stream`.
    pub fn start_proven_with<F, S>(
        paths: &[(&Path, RecursiveMode)],
        probe: StreamProbe,
        handler: F,
        status: S,
        start_stream: StartStream,
    ) -> Self
    where
        F: FnMut(Delivery) + Send + 'static,
        S: FnMut(WatchStatus) + Send + 'static,
    {
        Self::run(paths, Some(probe), handler, status, start_stream)
    }

    fn run<F, S>(
        paths: &[(&Path, RecursiveMode)],
        probe: Option<StreamProbe>,
        handler: F,
        mut status: S,
        mut start_stream: StartStream,
    ) -> Self
    where
        F: FnMut(Delivery) + Send + 'static,
        S: FnMut(WatchStatus) + Send + 'static,
    {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::mpsc::RecvTimeoutError;
        use std::sync::{Arc, Mutex, PoisonError};
        let mut wanted: Vec<(std::path::PathBuf, RecursiveMode)> = paths
            .iter()
            .map(|(path, mode)| (path.to_path_buf(), *mode))
            .collect();
        let (commands, received) = std::sync::mpsc::channel::<Command>();
        let starts = Arc::new(AtomicUsize::new(0));
        let live = Arc::new(AtomicBool::new(false));
        let (thread_starts, thread_live) = (starts.clone(), live.clone());
        // HS2-HQJTR6: a proven watcher's callback strips probes and reports its own.
        let probe_watch = probe.as_ref().map(|_| {
            Arc::new(ProbeWatch {
                pending: Mutex::new(ProbeGeneration::default()),
                proven: Mutex::new(commands.clone()),
            })
        });
        let thread_probe_watch = probe_watch.clone();
        // One handler for every stream this thread starts, including restarts after a refusal.
        let handler = Arc::new(Mutex::new(handler));
        let forward = move || -> Box<dyn FnMut(Delivery) + Send> {
            let handler = handler.clone();
            let probe_watch = probe_watch.clone();
            Box::new(move |delivery| {
                let delivery = match &probe_watch {
                    Some(probe_watch) => match probe_watch.filter(delivery) {
                        Some(delivery) => delivery,
                        None => return,
                    },
                    None => delivery,
                };
                (handler.lock().unwrap_or_else(PoisonError::into_inner))(delivery);
            })
        };
        std::thread::Builder::new()
            .name("hotsheet-path-watcher".into())
            .spawn(move || {
                let mut watcher: Option<PathWatcher> = None;
                let mut pending: Vec<Command> = Vec::new();
                let mut retry = START_RETRY_FIRST;
                // HS2-HQJTR6: the generation of the registration a probe must prove.
                let mut generation = 0;
                'run: loop {
                    // Apply what was asked for: a first start, or the changes queued since.
                    let applied = match watcher.as_mut() {
                        None => {
                            for command in pending.drain(..) {
                                let Command::Change { removed, added } = command else {
                                    continue;
                                };
                                wanted.retain(|(path, _)| !removed.contains(path));
                                wanted.extend(added);
                            }
                            let refs: Vec<(&Path, RecursiveMode)> = wanted
                                .iter()
                                .map(|(path, mode)| (path.as_path(), *mode))
                                .collect();
                            if refs.is_empty() {
                                true
                            } else {
                                // HS2-HQJTR6: probes of an earlier registration prove nothing.
                                if let Some(probe_watch) = &thread_probe_watch {
                                    generation = probe_watch.begin();
                                }
                                match start_stream(&refs, forward()) {
                                    Ok(started) => {
                                        thread_starts.fetch_add(started.starts(), Ordering::SeqCst);
                                        watcher = Some(started);
                                        true
                                    }
                                    Err(_) => false,
                                }
                            }
                        }
                        Some(current) => {
                            let mut ok = true;
                            if let Some(probe_watch) = &thread_probe_watch {
                                generation = probe_watch.begin();
                            }
                            for command in pending.drain(..) {
                                let Command::Change { removed, added } = command else {
                                    continue;
                                };
                                let removed_refs: Vec<&Path> =
                                    removed.iter().map(std::path::PathBuf::as_path).collect();
                                let added_refs: Vec<(&Path, RecursiveMode)> = added
                                    .iter()
                                    .map(|(path, mode)| (path.as_path(), *mode))
                                    .collect();
                                wanted.retain(|(path, _)| !removed.contains(path));
                                wanted.extend(added.iter().cloned());
                                if current.change(&removed_refs, &added_refs).is_ok() {
                                    thread_starts.fetch_add(1, Ordering::SeqCst);
                                } else {
                                    ok = false;
                                }
                            }
                            if !ok {
                                // Start over with every path asked for, after the backoff.
                                drop(watcher.take());
                            }
                            ok
                        }
                    };
                    // HS2-HQJTR6: a proven watcher is live only once its probe arrives.
                    let proof = match (&probe, &thread_probe_watch) {
                        (Some(probe), Some(probe_watch)) if applied && watcher.is_some() => {
                            Some((probe, probe_watch))
                        }
                        _ => None,
                    };
                    let mut proven = true;
                    if let Some((probe, probe_watch)) = proof {
                        thread_live.store(false, Ordering::SeqCst);
                        let mut wait = STREAM_PROBE_WAIT;
                        proven = loop {
                            if !probe.write(|name| probe_watch.expect(name)) {
                                // Nothing to probe with: trust the started stream.
                                break true;
                            }
                            let asked = std::time::Instant::now();
                            // Wait out this probe's whole wait; a stale confirmation of an
                            // earlier registration does not end it.
                            let answer = loop {
                                let left = wait.saturating_sub(asked.elapsed());
                                match received.recv_timeout(left) {
                                    Ok(Command::Proven(of)) if of != generation => {}
                                    answer => break answer,
                                }
                            };
                            match answer {
                                Ok(Command::Proven(_)) => break true,
                                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                                    break 'run;
                                }
                                Ok(change) => {
                                    // A change re-registers and is proven again.
                                    pending.push(change);
                                    break false;
                                }
                                Err(RecvTimeoutError::Timeout) => {
                                    wait = (wait * 2).min(STREAM_PROBE_WAIT_MAX);
                                }
                            }
                        };
                    }
                    // Unproven: apply the change that interrupted the proof, then prove again.
                    if proven {
                        thread_live.store(applied && watcher.is_some(), Ordering::SeqCst);
                        if applied {
                            retry = START_RETRY_FIRST;
                            if watcher.is_some() {
                                status(WatchStatus::Live);
                            }
                            // Wait for the next change asked for, or the drop. A late probe
                            // of an already proven registration asks for nothing.
                            loop {
                                match received.recv() {
                                    Ok(Command::Proven(_)) => {}
                                    Ok(Command::Stop) | Err(_) => break 'run,
                                    Ok(command) => {
                                        pending.push(command);
                                        break;
                                    }
                                }
                            }
                        } else {
                            status(WatchStatus::Refused);
                            match received.recv_timeout(retry) {
                                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                                Ok(Command::Proven(_)) | Err(RecvTimeoutError::Timeout) => {}
                                Ok(command) => pending.push(command),
                            }
                            retry = (retry * 2).min(START_RETRY_MAX);
                        }
                    }
                    // Every change queued meanwhile is applied in one go. A dropped owner ends
                    // the thread here, before another start attempt (HS2-MGX6CW).
                    loop {
                        match received.try_recv() {
                            Ok(Command::Stop) => break 'run,
                            Ok(Command::Proven(_)) => {}
                            Ok(command) => pending.push(command),
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => break 'run,
                        }
                    }
                }
                // Stopping a stream can take tens of seconds; it happens here, never on the
                // owner's thread.
                drop(watcher);
            })
            .ok();
        Self {
            commands: Some(commands),
            starts,
            live,
        }
    }

    /// Watch one more path. Returns at once; [`WatchStatus::Live`] follows once it is in.
    pub fn add(&self, path: &Path, mode: RecursiveMode) {
        self.change(&[], &[(path, mode)]);
    }

    /// Stop watching `removed` and start watching `added`, in one change. Returns at once.
    pub fn change(&self, removed: &[&Path], added: &[(&Path, RecursiveMode)]) {
        if removed.is_empty() && added.is_empty() {
            return;
        }
        if let Some(commands) = &self.commands {
            self.live.store(false, std::sync::atomic::Ordering::SeqCst);
            let _ = commands.send(Command::Change {
                removed: removed.iter().map(|path| path.to_path_buf()).collect(),
                added: added
                    .iter()
                    .map(|(path, mode)| (path.to_path_buf(), *mode))
                    .collect(),
            });
        }
    }

    /// How many times this watcher registered paths with the platform so far.
    pub fn starts(&self) -> usize {
        self.starts.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether the stream is live over every path asked for so far.
    pub fn is_live(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How long the owner may wait before reading again on its own: [`PENDING_RECHECK`]
    /// while the stream is not live yet (its start or a change can take many seconds, and
    /// nothing reports what changes meanwhile), and `None` once events can be trusted.
    /// The re-check reads local files only, as `ChangeWaiter`'s safety re-check does.
    pub fn recheck(&self) -> Option<std::time::Duration> {
        (!self.is_live()).then_some(PENDING_RECHECK)
    }
}

impl Drop for BackgroundWatcher {
    fn drop(&mut self) {
        // Closing the channel ends the thread, which stops the stream itself. A proven
        // watcher's stream holds a sender too (HS2-HQJTR6), so say so as well.
        if let Some(commands) = self.commands.take() {
            let _ = commands.send(Command::Stop); // the receiver may be gone; nothing to tell
        }
    }
}

#[cfg(target_os = "macos")]
fn register(
    watcher: &mut backend::RecommendedWatcher,
    paths: &[(&Path, RecursiveMode)],
) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    // Every path is added to the stopped stream; the commit starts it once.
    let mut pending = watcher.paths_mut();
    for (path, mode) in paths {
        pending.add(path, *mode)?;
    }
    pending.commit()
}

#[cfg(target_os = "macos")]
fn reregister(
    watcher: &mut backend::RecommendedWatcher,
    removed: &[&Path],
    added: &[(&Path, RecursiveMode)],
) -> Result<(), Error> {
    let mut pending = watcher.paths_mut();
    for path in removed {
        // A path that was never watched (or is already gone) has nothing to stop.
        let _ = pending.remove(path);
    }
    for (path, mode) in added {
        pending.add(path, *mode)?;
    }
    pending.commit()
}

#[cfg(not(target_os = "macos"))]
fn reregister(
    watcher: &mut backend::RecommendedWatcher,
    removed: &[&Path],
    added: &[(&Path, RecursiveMode)],
) -> Result<(), Error> {
    for path in removed {
        let _ = watcher.unwatch(path);
    }
    register(watcher, added)
}

#[cfg(not(target_os = "macos"))]
fn register(
    watcher: &mut backend::RecommendedWatcher,
    paths: &[(&Path, RecursiveMode)],
) -> Result<(), Error> {
    for (path, mode) in paths {
        watcher.watch(path, *mode)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    use super::*;

    /// Canonical fixture paths; a temporary directory can have another spelling.
    fn real(path: &Path) -> PathBuf {
        hotsheet_sync::paths::canonicalize(path).unwrap()
    }

    /// HS2-8BHA80: a live marker can arrive through an aliased parent directory.
    fn same_reported_file(reported: &Path, expected: &Path) -> bool {
        if reported == expected {
            return true;
        }
        if reported.file_name() != expected.file_name() {
            return false;
        }
        hotsheet_sync::paths::canonicalize(reported).is_ok_and(|reported| {
            hotsheet_sync::paths::canonicalize(expected)
                .is_ok_and(|expected| reported == expected && expected.is_file())
        })
    }

    fn watching(paths: &[(&Path, RecursiveMode)]) -> (PathWatcher, Receiver<Delivery>) {
        let (sender, receiver) = mpsc::channel();
        let watcher = PathWatcher::start(paths, move |delivery| {
            let _ = sender.send(delivery);
        })
        .unwrap();
        (watcher, receiver)
    }

    /// Wait for a content event on `path`; false when none arrives within
    /// [`REAL_STREAM_TEST_BOUND`]. HS2-BN9MMJ: the platform delivers in order, so this ends
    /// at the event; the bound only fails a delivery that never comes (a backlogged
    /// `fseventsd` delivered minutes late, which a ten-second wait took for a lost event).
    fn sees(receiver: &Receiver<Delivery>, path: &Path) -> bool {
        let deadline = Instant::now() + REAL_STREAM_TEST_BOUND;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining) {
                Ok(Ok(event)) => {
                    let content = matches!(
                        event.kind,
                        EventKind::Any
                            | EventKind::Create(_)
                            | EventKind::Modify(_)
                            | EventKind::Remove(_)
                    );
                    if content && event.paths.iter().any(|seen| seen == path) {
                        return true;
                    }
                }
                Ok(Err(_)) => {}
                Err(_) => return false,
            }
        }
    }

    /// HS2-BN9MMJ: every path reported up to and including the first event on `marker`,
    /// which the test writes after the writes it checks. The platform delivers in order, so
    /// an absent path among these was never reported, whatever the delivery's latency; a
    /// quiet window instead passed or failed with `fseventsd`'s backlog. HS2-6PCZ7V: only
    /// the Linux tree-watcher test still uses it; the real-stream tests wait through
    /// [`Bound::through`].
    #[cfg(target_os = "linux")]
    fn through(receiver: &Receiver<Delivery>, marker: &Path) -> Vec<PathBuf> {
        let deadline = Instant::now() + REAL_STREAM_TEST_BOUND;
        let mut seen = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining) {
                Ok(Ok(event)) => {
                    let done = event.paths.iter().any(|path| path == marker);
                    seen.extend(event.paths);
                    if done {
                        return seen;
                    }
                }
                Ok(Err(_)) => {}
                Err(_) => panic!("no event for {}", marker.display()),
            }
        }
    }

    /// HS2-6PCZ7V (HS2-3N936X): how long one real-stream test waits for all of its platform
    /// calls and deliveries together. Each wait ends at the event it needs, so a healthy
    /// stream ends them in seconds; under an `fseventsd` backlog the test fails with the
    /// stalled stage inside the runner's ten-minute limit instead of stacking one
    /// [`REAL_STREAM_TEST_BOUND`] per wait. Under 16-loop file churn the slowest test
    /// (three starts and stops) took 235 s, so it is half that limit, not 120 s.
    const REAL_STREAM_SMOKE_BOUND: Duration = Duration::from_secs(300);

    /// One real-stream test's shared deadline (HS2-6PCZ7V). Its waits rewrite the awaited
    /// file every second, keeping its contents (the HS2-BCKGBW pattern): a backlogged
    /// service can start a stream late, and a write made before that is never reported,
    /// while a rewrite after the start is. Every write a test checks against a marker was
    /// made before the marker's first write, so the ordering argument (HS2-BN9MMJ) holds.
    /// A stalled stage fails with its name, the time spent and the last paths seen. A
    /// directory cannot be rewritten, so waiting for one fails at once (HS2-Y1XJDD).
    /// The platform calls a backlog holds up (a stream's start, restart and stop) run on
    /// their own thread within the same deadline ([`Bound::call`]).
    struct Bound {
        started: Instant,
        deadline: Instant,
        markers: std::cell::Cell<usize>,
    }

    impl Bound {
        /// HS2-9GGNQQ: a real-stream test's deadline, after [`preflight`] has shown that
        /// `fseventsd` answers one round trip within its cap. The deadline starts after it.
        fn new() -> Self {
            preflight();
            Self::unprobed()
        }

        /// The deadline alone, for a test that needs no real stream.
        fn unprobed() -> Self {
            let started = Instant::now();
            Self {
                started,
                deadline: started + REAL_STREAM_SMOKE_BOUND,
                markers: std::cell::Cell::new(0),
            }
        }

        fn remaining(&self) -> Duration {
            self.deadline.saturating_duration_since(Instant::now())
        }

        /// Run a platform call that a backlogged service can hold up on its own thread, and
        /// fail with `stage` once the deadline passes instead of holding the test past the
        /// runner's limit. HS2-F6F42W measured starts of up to 7 s, restarts of up to 19 s
        /// and stops of up to 46 s on a loaded Mac.
        fn call<T: Send + 'static>(
            &self,
            stage: &str,
            work: impl FnOnce() -> T + Send + 'static,
        ) -> T {
            let (sender, result) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(work());
            });
            result
                .recv_timeout(self.remaining())
                .unwrap_or_else(|error| {
                    panic!(
                        "{stage}: the platform call had not returned after {:?} ({error:?})",
                        self.started.elapsed()
                    )
                })
        }

        /// A watcher started by `start` through [`Bound::call`].
        fn held(
            &self,
            stage: &str,
            start: impl FnOnce() -> (PathWatcher, Receiver<Delivery>) + Send + 'static,
        ) -> (Held, Receiver<Delivery>) {
            let (watcher, receiver) = self.call(stage, start);
            (Held(Some(watcher)), receiver)
        }

        /// [`watching`] through [`Bound::call`].
        fn watching(
            &self,
            stage: &str,
            paths: &[(&Path, RecursiveMode)],
        ) -> (Held, Receiver<Delivery>) {
            let owned: Vec<(PathBuf, RecursiveMode)> = paths
                .iter()
                .map(|(path, mode)| (path.to_path_buf(), *mode))
                .collect();
            self.held(stage, move || {
                let paths: Vec<(&Path, RecursiveMode)> = owned
                    .iter()
                    .map(|(path, mode)| (path.as_path(), *mode))
                    .collect();
                watching(&paths)
            })
        }

        /// Change `held`'s watcher (an add or a change restarts its stream) through
        /// [`Bound::call`].
        fn on(
            &self,
            held: &mut Held,
            stage: &str,
            change: impl FnOnce(&mut PathWatcher) + Send + 'static,
        ) {
            let mut watcher = held.0.take().expect("a held watcher");
            held.0 = Some(self.call(stage, move || {
                change(&mut watcher);
                watcher
            }));
        }

        /// Stop `held`'s watcher through [`Bound::call`], for a test that checks the stop.
        fn stop(&self, mut held: Held, stage: &str) {
            let watcher = held.0.take();
            self.call(stage, move || drop(watcher));
        }

        /// Wait for a content event on `path`, as [`sees`] does.
        fn sees(&self, receiver: &Receiver<Delivery>, path: &Path, stage: &str) {
            self.wait(receiver, path, true, stage);
        }

        /// Every path reported up to and including the first event on `marker` (HS2-BN9MMJ).
        fn through(
            &self,
            receiver: &Receiver<Delivery>,
            marker: &Path,
            stage: &str,
        ) -> Vec<PathBuf> {
            self.wait(receiver, marker, false, stage)
        }

        /// Prove the stream live: write a fresh marker in `dir` and wait for it. Writes made
        /// after this are reported, so a later absence is not vacuous.
        fn live(&self, receiver: &Receiver<Delivery>, dir: &Path, stage: &str) {
            let index = self.markers.get();
            self.markers.set(index + 1);
            let ready = dir.join(format!("ready-{index}"));
            fs::write(&ready, b"x").unwrap();
            self.through(receiver, &ready, stage);
        }

        fn wait(
            &self,
            receiver: &Receiver<Delivery>,
            awaited: &Path,
            content_only: bool,
            stage: &str,
        ) -> Vec<PathBuf> {
            // HS2-Y1XJDD: a directory's event cannot be made again, and a loaded `fseventsd`
            // sometimes never delivered a new directory's creation, so such a wait ran to the
            // bound. A test waits for a file in it, or through a marker, instead.
            assert!(
                !awaited.is_dir(),
                "{stage}: {} is a directory, whose event cannot be rewritten; wait for a file \
                 or through a marker instead",
                awaited.display()
            );
            let mut seen: Vec<PathBuf> = Vec::new();
            loop {
                match receiver.recv_timeout(self.remaining().min(Duration::from_secs(1))) {
                    Ok(Ok(event)) => {
                        let content = matches!(
                            event.kind,
                            EventKind::Any
                                | EventKind::Create(_)
                                | EventKind::Modify(_)
                                | EventKind::Remove(_)
                        );
                        let done = (content || !content_only)
                            && event
                                .paths
                                .iter()
                                .any(|path| same_reported_file(path, awaited));
                        seen.extend(event.paths);
                        if done {
                            return seen;
                        }
                    }
                    Ok(Err(_)) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < self.deadline => {
                        if let Ok(contents) = fs::read(awaited) {
                            fs::write(awaited, contents).unwrap();
                        }
                    }
                    Err(error) => panic!(
                        "{stage}: no event for {} after {:?} ({error:?}); {} paths seen, last {:?}",
                        awaited.display(),
                        self.started.elapsed(),
                        seen.len(),
                        &seen[seen.len().saturating_sub(5)..]
                    ),
                }
            }
        }
    }

    /// HS2-9GGNQQ: fail at once with an `fseventsd saturated:` message when one round trip
    /// through a raw `notify` FSEvents stream (not [`PathWatcher`], so a regression of ours
    /// is never blamed on the host) is over its cap. Returns at once off macOS.
    fn preflight() {
        crate::fsevents_preflight::require_healthy(|dir, events| {
            let mut watcher = backend::recommended_watcher(move |delivery: Delivery| {
                if let Ok(event) = delivery {
                    let _ = events.send(event.paths); // the probe may have finished
                }
            })
            .map_err(|error| error.to_string())?;
            watcher
                .watch(dir, RecursiveMode::Recursive)
                .map_err(|error| error.to_string())?;
            Ok(watcher)
        });
    }

    /// A real-stream test's platform watcher (HS2-6PCZ7V). Dropping it stops the stream on
    /// its own thread, so a backlogged stop never holds up the test; [`Bound::stop`] waits
    /// for the stop within the test's deadline.
    struct Held(Option<PathWatcher>);

    impl std::ops::Deref for Held {
        type Target = PathWatcher;

        fn deref(&self) -> &PathWatcher {
            self.0.as_ref().expect("a held watcher")
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            if let Some(watcher) = self.0.take() {
                std::thread::spawn(move || drop(watcher));
            }
        }
    }

    /// HS2-P0EHD4: access events are never delivered: reading a watched file (which
    /// notify 8's inotify backend reports as an open and a close) wakes nobody, while a
    /// write still arrives. Ported from main's batched-watch test with the classification.
    #[test]
    fn hs2_p0ehd4_reads_of_a_watched_file_are_not_delivered() {
        use backend::event::{AccessKind, AccessMode, CreateKind};
        let access = |kind| Ok(Event::new(EventKind::Access(kind)));
        assert!(is_access(&access(AccessKind::Open(AccessMode::Any))));
        assert!(is_access(&access(AccessKind::Close(AccessMode::Read))));
        assert!(!is_access(&Ok(Event::new(EventKind::Create(
            CreateKind::File
        )))));
        assert!(!is_access(&Ok(rescan_event())));
        let root = tempfile::tempdir().unwrap();
        let dir = real(root.path());
        let file = dir.join("watched");
        fs::write(&file, "x").unwrap();
        let bound = Bound::new();
        let (_watcher, receiver) = bound.watching("the start", &[(&dir, RecursiveMode::Recursive)]);
        fs::write(&file, "y").unwrap();
        // A write is delivered (HS2-6PCZ7V: rewritten with the same contents while awaited).
        bound.sees(&receiver, &file, "the write");
        // Let the write's own events arrive, then read many times.
        std::thread::sleep(Duration::from_millis(300));
        while receiver.try_recv().is_ok() {}
        for _ in 0..20 {
            assert_eq!(fs::read_to_string(&file).unwrap(), "y");
        }
        let deadline = Instant::now() + Duration::from_millis(700);
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if let Ok(delivery) = receiver.recv_timeout(left) {
                assert!(!is_access(&delivery), "an access event was delivered");
            }
        }
    }

    #[test]
    fn hs2_n1qdzw_several_paths_take_one_platform_start() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let directories: Vec<PathBuf> = ["a", "b", "c", "d"]
            .iter()
            .map(|name| {
                let directory = root.join(name);
                fs::create_dir_all(&directory).unwrap();
                directory
            })
            .collect();
        let paths: Vec<(&Path, RecursiveMode)> = directories
            .iter()
            .map(|directory| (directory.as_path(), RecursiveMode::Recursive))
            .collect();
        let bound = Bound::new();
        let (mut watcher, receiver) = bound.watching("the start", &paths);
        assert_eq!(watcher.starts(), 1, "four paths, one start");

        // Every path wakes, in an order that interleaves and repeats them.
        for (index, name) in [0, 2, 1, 3, 0, 0, 3].into_iter().zip("abcdefg".chars()) {
            let file = directories[index].join(name.to_string());
            fs::write(&file, b"x").unwrap();
            bound.sees(&receiver, &file, &format!("write {name}"));
        }

        // A path added later is a second start, and the earlier paths keep reporting.
        let late = root.join("late");
        fs::create_dir_all(&late).unwrap();
        let added = late.clone();
        bound.on(&mut watcher, "the added path's start", move |watcher| {
            watcher.add(&added, RecursiveMode::Recursive).unwrap();
        });
        assert_eq!(watcher.starts(), 2);
        for file in [late.join("x"), directories[1].join("y")] {
            fs::write(&file, b"x").unwrap();
            bound.sees(&receiver, &file, "after the added path");
        }
    }

    /// HS2-654VBY: moving a watch from one path to another is one more start, after
    /// which only the new path reports; moving it back and an empty change work too.
    #[test]
    fn hs2_654vby_a_change_moves_the_watch_in_one_start() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let (first, second) = (root.join("first"), root.join("second"));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let bound = Bound::new();
        let (mut watcher, receiver) =
            bound.watching("the first start", &[(&first, RecursiveMode::NonRecursive)]);
        assert_eq!(watcher.starts(), 1);
        let file = first.join("one");
        fs::write(&file, b"x").unwrap();
        bound.sees(&receiver, &file, "the first write");

        let (from, to) = (first.clone(), second.clone());
        bound.on(&mut watcher, "the change", move |watcher| {
            watcher
                .change(&[&from], &[(&to, RecursiveMode::Recursive)])
                .unwrap();
        });
        assert_eq!(watcher.starts(), 2, "an unwatch and a watch, one start");
        // HS2-6PCZ7V: the changed stream is live before `left` is written, so its absence
        // is the removed path's, not a late start's.
        bound.live(&receiver, &second, "the changed start");
        let left = first.join("left");
        let moved = second.join("moved");
        fs::write(&left, b"x").unwrap();
        fs::write(&moved, b"x").unwrap();
        assert!(
            !bound
                .through(&receiver, &moved, "after the change")
                .contains(&left)
        );

        // Nothing to change is no start; removing an unwatched path is not an error.
        bound.on(&mut watcher, "the empty change", |watcher| {
            watcher.change(&[], &[]).unwrap();
        });
        assert_eq!(watcher.starts(), 2);
        let (from, never, to) = (second.clone(), root.join("never"), first.clone());
        bound.on(&mut watcher, "the change back", move |watcher| {
            watcher
                .change(&[&from, &never], &[(&to, RecursiveMode::NonRecursive)])
                .unwrap();
        });
        assert_eq!(watcher.starts(), 3);
        let back = first.join("back");
        fs::write(&back, b"x").unwrap();
        bound.sees(&receiver, &back, "moved back");
    }

    #[test]
    fn hs2_n1qdzw_each_path_keeps_its_own_depth() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let (shallow, deep) = (root.join("shallow"), root.join("deep"));
        fs::create_dir_all(shallow.join("below")).unwrap();
        fs::create_dir_all(deep.join("below")).unwrap();
        let bound = Bound::new();
        let (_watcher, receiver) = bound.watching(
            "the start",
            &[
                (&shallow, RecursiveMode::NonRecursive),
                (&deep, RecursiveMode::Recursive),
            ],
        );
        // HS2-6PCZ7V: live before `hidden` is written, so its absence is the depth's.
        bound.live(&receiver, &deep, "the first delivery");

        // A file two levels under the shallow path is not reported; the write after it
        // under the deep path is, and delivery is ordered (HS2-BN9MMJ).
        let hidden = shallow.join("below/hidden");
        let nested = deep.join("below/nested");
        fs::write(&hidden, b"x").unwrap();
        fs::write(&nested, b"x").unwrap();
        assert!(
            !bound
                .through(&receiver, &nested, "the nested write")
                .contains(&hidden)
        );

        let direct = shallow.join("direct");
        fs::write(&direct, b"x").unwrap();
        bound.sees(&receiver, &direct, "the direct write");
    }

    #[test]
    fn hs2_n1qdzw_a_directory_created_after_the_start_reports_its_files() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let bound = Bound::new();
        let (_watcher, receiver) =
            bound.watching("the start", &[(&root, RecursiveMode::Recursive)]);
        // HS2-6PCZ7V: the stream is proven live first, so the directory is created after
        // the start.
        bound.live(&receiver, &root, "the first delivery");
        let created = root.join("later/deeper");
        fs::create_dir_all(&created).unwrap();
        let file = created.join("file");
        // Each attempt ends at a marker in the watched root (HS2-BN9MMJ: ordered delivery,
        // not a quiet window). Linux adds the watch of a new directory when it sees the
        // directory appear, and may miss a write made before that watch is armed; the next
        // attempt's write is reported. HS2-Y1XJDD: there is no separate wait for the
        // directory's own event. A loaded `fseventsd` took over 100 s per delivery and
        // sometimes never delivered that creation, so each sequential wait risked the bound.
        for attempt in 0.. {
            fs::write(&file, attempt.to_string()).unwrap();
            let marker = root.join(format!("marker-{attempt}"));
            fs::write(&marker, b"x").unwrap();
            if bound
                .through(&receiver, &marker, &format!("attempt {attempt}"))
                .contains(&file)
            {
                break;
            }
            assert!(attempt < 20, "no event under a directory created later");
        }
    }

    /// HS2-Y1XJDD: a wait for a directory fails at once, naming its stage, instead of
    /// running to the bound on a creation event the platform may never deliver. No stream
    /// is needed: the check comes before the first receive.
    #[test]
    fn hs2_y1xjdd_a_wait_for_a_directory_fails_at_once() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let (_sender, receiver) = mpsc::channel::<Delivery>();
        let bound = Bound::unprobed();
        for content_only in [true, false] {
            let started = Instant::now();
            let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                bound.wait(&receiver, &root, content_only, "the directory");
            }))
            .expect_err("a wait for a directory must fail");
            assert!(started.elapsed() < Duration::from_secs(1));
            let message = failure
                .downcast_ref::<String>()
                .expect("a formatted failure");
            assert!(
                message.starts_with("the directory: ") && message.contains("is a directory"),
                "{message}"
            );
        }
        // A file still waits for its event (here: the channel's first delivery).
        let file = root.join("file");
        fs::write(&file, b"x").unwrap();
        let (sender, receiver) = mpsc::channel::<Delivery>();
        sender
            .send(Ok(Event::new(EventKind::Modify(
                backend::event::ModifyKind::Any,
            ))
            .add_path(file.clone())))
            .unwrap();
        assert_eq!(bound.through(&receiver, &file, "the file"), vec![file]);
    }

    #[cfg(unix)]
    #[test]
    fn hs2_8bha80_wait_matches_only_the_live_aliased_content_event() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let root = real(directory.path());
        let original = root.join("original");
        let other = root.join("other");
        let alternate = root.join("alias");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&other).unwrap();
        symlink(&original, &alternate).unwrap();

        let awaited = original.join("ready");
        let unrelated = other.join("ready");
        let missing = root.join("missing/ready");
        let aliased = alternate.join("ready");
        fs::write(&awaited, b"x").unwrap();
        fs::write(&unrelated, b"x").unwrap();
        assert_ne!(aliased, awaited);
        assert!(same_reported_file(&missing, &missing));

        let (sender, receiver) = mpsc::channel::<Delivery>();
        let content = EventKind::Modify(backend::event::ModifyKind::Any);
        let access = EventKind::Access(backend::event::AccessKind::Any);
        for (kind, path) in [
            (access, aliased.clone()),
            (content, unrelated.clone()),
            (content, missing.clone()),
            (content, aliased.clone()),
        ] {
            sender.send(Ok(Event::new(kind).add_path(path))).unwrap();
        }
        drop(sender);

        let seen = Bound::unprobed().wait(&receiver, &awaited, true, "aliased file");
        assert_eq!(seen, vec![aliased.clone(), unrelated, missing, aliased]);
    }

    #[test]
    fn hs2_n1qdzw_a_missing_path_is_refused_and_no_path_is_an_idle_watcher() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let missing = root.join("missing");
        let refused = PathWatcher::start(
            &[
                (&root, RecursiveMode::Recursive),
                (&missing, RecursiveMode::Recursive),
            ],
            |_| {},
        );
        assert!(refused.is_err(), "a missing path must not start a watcher");

        let bound = Bound::new();
        let (mut watcher, receiver) = bound.watching("the idle start", &[]);
        assert_eq!(watcher.starts(), 1);
        fs::write(root.join("unwatched"), b"x").unwrap();
        assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
        // Empty, then refilled: the first real path starts it.
        let added = root.clone();
        bound.on(
            &mut watcher,
            "the first added path's start",
            move |watcher| {
                watcher.add(&added, RecursiveMode::Recursive).unwrap();
            },
        );
        let file = root.join("watched");
        fs::write(&file, b"x").unwrap();
        bound.sees(&receiver, &file, "the first added path");
    }

    #[test]
    fn hs2_n1qdzw_a_dropped_watcher_goes_quiet_and_a_new_one_reports_again() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let bound = Bound::new();
        for round in 0..3 {
            let (watcher, receiver) = bound.watching(
                &format!("round {round}'s start"),
                &[(&root, RecursiveMode::Recursive)],
            );
            let file = root.join(format!("round-{round}"));
            fs::write(&file, b"x").unwrap();
            bound.sees(&receiver, &file, &format!("round {round}"));
            bound.stop(watcher, &format!("round {round}'s stop"));
            // The handler went with the watcher, so the channel has closed.
            let deadline = Instant::now() + Duration::from_secs(10);
            while receiver.recv_timeout(Duration::from_millis(100)).is_ok() {
                assert!(
                    Instant::now() < deadline,
                    "a dropped watcher kept reporting"
                );
            }
            fs::write(root.join(format!("after-{round}")), b"x").unwrap();
            assert!(matches!(
                receiver.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ));
        }
    }

    /// How long these tests let the background thread take to report a state. HS2-BN9MMJ:
    /// they run on an [`InProcessStream`], so no platform service or `fseventsd` timing is
    /// involved; only this thread's own scheduling on a loaded runner.
    const PLATFORM: Duration = Duration::from_secs(30);

    /// HS2-F6F42W: a stream start the platform holds up holds up neither the owner nor its
    /// drop; `Live` follows once the start returns.
    #[test]
    fn hs2_f6f42w_a_blocked_start_holds_up_neither_the_owner_nor_its_drop() {
        let root = tempfile::tempdir().unwrap();
        let (entered, entering) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = std::sync::Mutex::new(released);
        let (status_tx, status) = mpsc::channel();
        let stream = InProcessStream::default();
        let started = Instant::now();
        let platform = stream.clone();
        let watcher = BackgroundWatcher::start_with(
            &[(root.path(), RecursiveMode::Recursive)],
            |_| {},
            move |state| {
                let _ = status_tx.send(state);
            },
            Box::new(move |paths, handler| {
                let _ = entered.send(());
                let _ = released.lock().unwrap().recv();
                platform.start(paths, handler)
            }),
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "start returned at once"
        );
        entering.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!watcher.is_live());
        assert_eq!(watcher.starts(), 0);
        release.send(()).unwrap();
        assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
        assert!(watcher.is_live());
        assert_eq!(watcher.starts(), 1);
        // A second watcher whose start never returns is dropped at once.
        let (_never, held) = mpsc::channel::<()>();
        let held = std::sync::Mutex::new(held);
        let stuck = BackgroundWatcher::start_with(
            &[(root.path(), RecursiveMode::Recursive)],
            |_| {},
            |_| {},
            Box::new(move |paths, handler| {
                let _ = held.lock().unwrap().recv();
                InProcessStream::default().start(paths, handler)
            }),
        );
        let dropping = Instant::now();
        drop(stuck);
        assert!(
            dropping.elapsed() < Duration::from_secs(2),
            "the drop returned at once"
        );
    }

    /// HS2-F6F42W: a refused start is reported and retried with a backoff that never
    /// shortens; a later success is live and delivers events; a drop ends the retries.
    #[test]
    fn hs2_f6f42w_a_refused_start_is_retried_with_backoff_until_it_starts() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = attempts.clone();
        let (status_tx, status) = mpsc::channel();
        let (sender, receiver) = mpsc::channel();
        let stream = InProcessStream::default();
        let platform = stream.clone();
        let watcher = BackgroundWatcher::start_with(
            &[(root.as_path(), RecursiveMode::Recursive)],
            move |delivery| {
                let _ = sender.send(delivery);
            },
            move |state| {
                let _ = status_tx.send((state, Instant::now()));
            },
            Box::new(move |paths, handler| {
                if counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 3 {
                    return Err(Error::generic("refused"));
                }
                platform.start(paths, handler)
            }),
        );
        let reports: Vec<(WatchStatus, Instant)> = (0..4)
            .map(|_| status.recv_timeout(PLATFORM).unwrap())
            .collect();
        let states: Vec<WatchStatus> = reports.iter().map(|(state, _)| *state).collect();
        assert_eq!(
            states,
            [
                WatchStatus::Refused,
                WatchStatus::Refused,
                WatchStatus::Refused,
                WatchStatus::Live
            ]
        );
        for (pair, floor) in reports.windows(2).zip([100_u64, 200]) {
            assert!(pair[1].1 - pair[0].1 >= Duration::from_millis(floor));
        }
        assert!(watcher.is_live());
        let file = root.join("after");
        fs::write(&file, b"x").unwrap();
        stream.changed(&file);
        assert!(sees(&receiver, &file), "the retried stream reports");
        assert_eq!(stream.starts(), 1, "refused starts register nothing");
        // Never started: refusals keep coming, then stop with the drop.
        let refused = BackgroundWatcher::start_with(
            &[(root.as_path(), RecursiveMode::Recursive)],
            |_| {},
            |_| {},
            Box::new(|_, _| Err(Error::generic("refused"))),
        );
        drop(refused);
    }

    /// Every delivery already queued, without waiting.
    fn drained(receiver: &Receiver<Delivery>) -> Vec<PathBuf> {
        receiver
            .try_iter()
            .filter_map(Result::ok)
            .flat_map(|event| event.paths)
            .collect()
    }

    /// HS2-HQJTR6: a proven watcher whose stream lags (held here, as a backlogged
    /// `fseventsd` holds its events) is not live, so its owner keeps re-checking; once the
    /// probe arrives, every write made before it has been delivered, `Live` follows, and no
    /// probe path ever reaches the owner.
    #[test]
    fn hs2_hqjtr6_a_proven_watcher_is_live_only_once_its_probe_arrives() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let stream = InProcessStream::default();
        stream.hold();
        let (status_tx, status) = mpsc::channel();
        let (sender, receiver) = mpsc::channel();
        let watcher = BackgroundWatcher::start_proven_with(
            &[(root.as_path(), RecursiveMode::Recursive)],
            StreamProbe::new(&root).reported_by(&stream),
            move |delivery| {
                let _ = sender.send(delivery);
            },
            move |state| {
                let _ = status_tx.send(state);
            },
            stream.start_stream(),
        );
        let early = root.join("early");
        fs::write(&early, b"x").unwrap();
        stream.changed(&early);
        let deadline = Instant::now() + PLATFORM;
        while stream.starts() == 0 {
            assert!(Instant::now() < deadline, "the stream never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Started, but its probe is held: not live, and the owner is asked to re-check.
        assert_eq!(
            status.recv_timeout(STREAM_PROBE_WAIT * 2),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        assert!(!watcher.is_live());
        assert_eq!(watcher.recheck(), Some(PENDING_RECHECK));

        stream.release();
        assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
        assert!(watcher.is_live());
        assert_eq!(watcher.recheck(), None);
        let delivered = drained(&receiver);
        assert!(delivered.contains(&early), "the held write came first");
        assert!(
            delivered.iter().all(|path| path
                .file_name()
                .is_none_or(|name| !StreamProbe::is_probe(name))),
            "probes never reach the owner: {delivered:?}"
        );
        // Afterwards events are trusted as before.
        let later = root.join("later");
        fs::write(&later, b"x").unwrap();
        stream.changed(&later);
        assert!(sees(&receiver, &later));
    }

    /// HS2-HQJTR6: an unanswered probe is written again after a wait, the first one the
    /// stream reports proves it; a later change unproves the watcher until a probe of the
    /// new registration arrives; a probe that cannot be written trusts the started stream.
    #[test]
    fn hs2_hqjtr6_unanswered_probes_repeat_and_each_change_is_proven_again() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let added = root.join("added");
        fs::create_dir(&added).unwrap();
        let stream = InProcessStream::default();
        let writes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (counted, reporter) = (writes.clone(), stream.clone());
        // The stream loses the first probe, as a registration that misses it would.
        let probe = StreamProbe {
            dir: root.clone(),
            written: Some(std::sync::Arc::new(move |path: &Path| {
                if counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0 {
                    reporter.changed(path);
                }
            })),
        };
        let (status_tx, status) = mpsc::channel();
        let started = Instant::now();
        let watcher = BackgroundWatcher::start_proven_with(
            &[(root.as_path(), RecursiveMode::NonRecursive)],
            probe,
            |_| {},
            move |state| {
                let _ = status_tx.send(state);
            },
            stream.start_stream(),
        );
        assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
        assert!(
            started.elapsed() >= STREAM_PROBE_WAIT,
            "it waited for the first"
        );
        assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 2);

        watcher.add(&added, RecursiveMode::Recursive);
        assert!(!watcher.is_live(), "a change is unproven at once");
        assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
        assert!(watcher.is_live());
        assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 3);

        let unwritable = BackgroundWatcher::start_proven_with(
            &[(root.as_path(), RecursiveMode::NonRecursive)],
            StreamProbe::new(&root.join("missing")),
            |_| {},
            |_| {},
            stream.start_stream(),
        );
        let deadline = Instant::now() + PLATFORM;
        while !unwritable.is_live() {
            assert!(Instant::now() < deadline, "an unprovable stream is trusted");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// HS2-HQJTR6: dropping a proven watcher, proven or still waiting for its probe, ends
    /// its thread and its stream, although that stream's callback holds a sender too.
    #[test]
    fn hs2_hqjtr6_a_dropped_proven_watcher_stops_its_stream() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        for held in [false, true] {
            let stream = InProcessStream::default();
            if held {
                stream.hold();
            }
            let (status_tx, status) = mpsc::channel();
            let watcher = BackgroundWatcher::start_proven_with(
                &[(root.as_path(), RecursiveMode::Recursive)],
                StreamProbe::new(&root).reported_by(&stream),
                |_| {},
                move |state| {
                    let _ = status_tx.send(state);
                },
                stream.start_stream(),
            );
            let deadline = Instant::now() + PLATFORM;
            while stream.watched().is_empty() {
                assert!(Instant::now() < deadline, "the stream never started");
                std::thread::sleep(Duration::from_millis(10));
            }
            if !held {
                assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
            }
            drop(watcher);
            while !stream.watched().is_empty() {
                assert!(
                    Instant::now() < deadline,
                    "the dropped watcher kept its stream"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// HS2-HQJTR6: the proven watcher's real-stream smoke test. The platform reports the
    /// probe, so the watcher goes live (the bound only fails a probe that never comes), and
    /// then reports a write without any probe path reaching the owner.
    /// HS2-6PCZ7V: its waits share one [`Bound`].
    #[test]
    fn hs2_hqjtr6_smoke_a_real_stream_proves_itself_and_reports_a_write() {
        let bound = Bound::new();
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let (status_tx, status) = mpsc::channel();
        let (sender, receiver) = mpsc::channel();
        let watcher = BackgroundWatcher::start_proven(
            &[(root.as_path(), RecursiveMode::NonRecursive)],
            StreamProbe::new(&root),
            move |delivery| {
                let _ = sender.send(delivery);
            },
            move |state| {
                let _ = status_tx.send(state);
            },
        );
        let state = status
            .recv_timeout(bound.remaining())
            .unwrap_or_else(|error| {
                panic!(
                    "the probe: no status after {:?} ({error:?})",
                    bound.started.elapsed()
                )
            });
        assert_eq!(state, WatchStatus::Live);
        assert!(watcher.is_live());
        let file = root.join("after-proof");
        fs::write(&file, b"x").unwrap();
        // The proven stream reports a write.
        bound.sees(&receiver, &file, "the write after the proof");
        let delivered = drained(&receiver);
        assert!(
            delivered.iter().all(|path| path
                .file_name()
                .is_none_or(|name| !StreamProbe::is_probe(name))),
            "probes never reach the owner: {delivered:?}"
        );
    }

    /// HS2-F6F42W: a path added to a live watcher is live without the owner waiting, and
    /// both old and new paths report; an empty change is nothing.
    #[test]
    fn hs2_f6f42w_an_added_path_goes_live_in_the_background() {
        let root = tempfile::tempdir().unwrap();
        let root = real(root.path());
        let (first, later) = (root.join("first"), root.join("later"));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&later).unwrap();
        let (status_tx, status) = mpsc::channel();
        let (sender, receiver) = mpsc::channel();
        let stream = InProcessStream::default();
        let watcher = BackgroundWatcher::start_with(
            &[(first.as_path(), RecursiveMode::Recursive)],
            move |delivery| {
                let _ = sender.send(delivery);
            },
            move |state| {
                let _ = status_tx.send(state);
            },
            stream.start_stream(),
        );
        assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
        watcher.change(&[], &[]);
        let asked = Instant::now();
        watcher.add(&later, RecursiveMode::Recursive);
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "add returned at once"
        );
        assert_eq!(status.recv_timeout(PLATFORM).unwrap(), WatchStatus::Live);
        assert_eq!(watcher.starts(), 2);
        assert_eq!(
            stream.watched(),
            [
                (first.clone(), RecursiveMode::Recursive),
                (later.clone(), RecursiveMode::Recursive)
            ]
        );
        for directory in [&later, &first] {
            let file = directory.join("file");
            fs::write(&file, b"x").unwrap();
            stream.changed(&file);
            assert!(sees(&receiver, &file), "no event for {}", file.display());
        }
        assert!(rescan_event().need_rescan());
    }

    /// Watch `root` recursively, leaving out `excluded`.
    fn watching_excluding(root: &Path, excluded: &[&Path]) -> (PathWatcher, Receiver<Delivery>) {
        let (sender, receiver) = mpsc::channel();
        let watcher = PathWatcher::start_excluding(
            &[(root, RecursiveMode::Recursive)],
            excluded,
            move |delivery| {
                let _ = sender.send(delivery);
            },
        )
        .unwrap();
        (watcher, receiver)
    }

    /// Write `count` files under each of `dirs` (creating them), then `marker`; wait for the
    /// marker's event and return every path reported up to it. FSEvents reports in order, so
    /// an excluded write made before the marker would have arrived by then. HS2-3N936X: only
    /// the Linux tree-watcher test still uses it; the others wait through [`Bound`].
    #[cfg(target_os = "linux")]
    fn churn_then_marker(
        receiver: &Receiver<Delivery>,
        dirs: &[PathBuf],
        count: usize,
        marker: &Path,
    ) -> Vec<PathBuf> {
        churn(dirs, count);
        fs::write(marker, b"x").unwrap();
        through(receiver, marker)
    }

    /// Write `count` files under each of `dirs`, creating them.
    fn churn(dirs: &[PathBuf], count: usize) {
        for dir in dirs {
            fs::create_dir_all(dir).unwrap();
            for index in 0..count {
                fs::write(dir.join(format!("out-{index}")), b"x").unwrap();
            }
        }
    }

    /// Paths in `seen` strictly inside one of `trees`: an excluded directory's own entry
    /// belongs to its parent (FSEvents may still report its creation just before the start).
    fn inside<'a>(seen: &'a [PathBuf], trees: &[PathBuf]) -> Vec<&'a PathBuf> {
        seen.iter()
            .filter(|path| {
                trees
                    .iter()
                    .any(|tree| path.starts_with(tree) && *path != tree)
            })
            .collect()
    }

    /// HS2-2HZN2C real-stream smoke test, bounded by one [`Bound`] (HS2-3N936X).
    /// Excluded build trees (given through the macOS `/var` symlink) are dropped by the
    /// platform, including directories created inside them after the start; a write beside
    /// them, in the excluded tree's own parent, is still seen. Changing the watched paths
    /// takes one more start and keeps the exclusions: the new root's excluded tree reports
    /// nothing, and the removed root reports nothing either.
    #[test]
    fn hs2_2hzn2c_smoke_exclusions_hold_on_the_platform_and_across_a_change() {
        let bound = Bound::new();
        let temp = tempfile::tempdir().unwrap();
        // The spelling as given: on macOS `/var/...`, a symlink to `/private/var/...`.
        let (given_one, given_two) = (temp.path().join("one"), temp.path().join("two"));
        let root = real(temp.path());
        let (one, two) = (root.join("one"), root.join("two"));
        let excluded = [
            given_one.join("target"),
            given_one.join(".claude/worktrees"),
            given_two.join("target"),
        ];
        for dir in &excluded {
            fs::create_dir_all(dir).unwrap();
        }
        fs::create_dir_all(one.join("src")).unwrap();
        let (start_root, start_excluded) = (given_one.clone(), excluded.clone());
        let (mut watcher, receiver) = bound.held("the first start", move || {
            let excluded: Vec<&Path> = start_excluded.iter().map(PathBuf::as_path).collect();
            watching_excluding(&start_root, &excluded)
        });
        // HS2-236XY3: Linux leaves excluded trees out too; Windows has no platform filter.
        let filtered = cfg!(any(target_os = "macos", target_os = "linux"));

        // Each stage first proves its stream live (a backlogged service starts a stream late,
        // and writes before that are never reported), so the checks below are not vacuous.
        let ready = one.join("src/ready");
        fs::write(&ready, b"x").unwrap();
        bound.through(&receiver, &ready, "first start");
        churn(
            &[
                one.join("target/debug/deps"),
                one.join(".claude/worktrees/agent/target/debug"),
            ],
            200,
        );
        let marker = one.join("src/tracked.rs");
        fs::write(&marker, b"x").unwrap();
        let seen = bound.through(&receiver, &marker, "excluded trees");
        if filtered {
            let leaked = inside(&seen, &[one.join("target"), one.join(".claude/worktrees")]);
            assert!(leaked.is_empty(), "excluded events delivered: {leaked:?}");
        }
        // The excluded directories' parent is still watched. Awaited on its own, as before
        // HS2-3N936X: under churn FSEvents may fold it into a directory-level event.
        let beside = one.join(".claude/settings.json");
        fs::write(&beside, b"{}").unwrap();
        bound.through(&receiver, &beside, "beside the excluded trees");

        let (from, to) = (given_one.clone(), given_two.clone());
        bound.on(&mut watcher, "the change", move |watcher| {
            watcher
                .change(&[&from], &[(&to, RecursiveMode::Recursive)])
                .unwrap();
        });
        assert_eq!(watcher.starts(), 2);
        let ready = two.join("ready");
        fs::write(&ready, b"x").unwrap();
        bound.through(&receiver, &ready, "the changed start");
        churn(&[two.join("target")], 50);
        let left = one.join("left");
        fs::write(&left, b"x").unwrap();
        let marker = two.join("marker");
        fs::write(&marker, b"x").unwrap();
        let seen = bound.through(&receiver, &marker, "after the change");
        if filtered {
            let leaked = inside(&seen, &[two.join("target")]);
            assert!(leaked.is_empty(), "excluded events delivered: {leaked:?}");
        }
        assert!(
            !seen.iter().any(|path| same_reported_file(path, &left)),
            "the removed root reported {}",
            left.display()
        );
    }

    /// HS2-2HZN2C: an empty exclusion list is the plain platform watcher (whose deliveries
    /// `hs2_n1qdzw_*` test), and more exclusions than the platform's limit are refused.
    /// HS2-3N936X: no delivery is awaited here.
    #[test]
    fn hs2_2hzn2c_no_exclusions_is_a_plain_watcher_and_the_limit_is_enforced() {
        let temp = tempfile::tempdir().unwrap();
        let root = real(temp.path());
        let watched = [(root.as_path(), RecursiveMode::Recursive)];
        let plain = PathWatcher::start_excluding(&watched, &[], |_| {}).unwrap();
        assert!(matches!(plain.watcher, Inner::Notify(_)), "{plain:?}");
        assert_eq!(plain.starts(), 1);

        let nine: Vec<PathBuf> = (0..=MAX_EXCLUDED_PATHS)
            .map(|index| root.join(format!("x{index}")))
            .collect();
        let nine: Vec<&Path> = nine.iter().map(PathBuf::as_path).collect();
        assert!(PathWatcher::start_excluding(&watched, &nine, |_| {}).is_err());
    }

    /// HS2-2HZN2C: the exclusions are paths, so they keep applying when the watched root is
    /// removed and created again; tracked writes in the new root are still reported.
    /// macOS only: an FSEvents stream follows the path, while Linux inotify watches the removed
    /// root's inode and reports nothing in its successor (HS2-236XY3 keeps that).
    /// HS2-3N936X: bounded by one [`Bound`] like the smoke test above; a write
    /// made while a backlogged service was still starting the stream went unreported, and
    /// the wait for it ran past the test runner's limit.
    #[cfg(target_os = "macos")]
    #[test]
    fn hs2_2hzn2c_exclusions_survive_the_root_being_recreated() {
        let bound = Bound::new();
        let temp = tempfile::tempdir().unwrap();
        let root = real(temp.path()).join("checkout");
        fs::create_dir_all(root.join("target")).unwrap();
        let start_root = root.clone();
        let (_watcher, receiver) = bound.held("the start", move || {
            watching_excluding(&start_root, &[&start_root.join("target")])
        });
        let first = root.join("first");
        fs::write(&first, b"x").unwrap();
        bound.through(&receiver, &first, "before the recreation");

        fs::remove_dir_all(&root).unwrap();
        fs::create_dir_all(&root).unwrap();
        churn(&[root.join("target")], 100);
        let again = root.join("again");
        fs::write(&again, b"x").unwrap();
        let seen = bound.through(&receiver, &again, "after the recreation");
        // The excluded directory's own removal and creation belong to its parent and are
        // reported; nothing inside it is.
        let target = root.join("target");
        let leaked: Vec<_> = seen
            .iter()
            .filter(|path| path.starts_with(&target) && **path != target)
            .collect();
        assert!(
            leaked.is_empty(),
            "recreated excluded tree reported {leaked:?}"
        );
    }

    /// HS2-236XY3: on Linux the excluding watcher keeps one inotify watch per tracked
    /// directory and follows the tree: a directory created after the start (with entries
    /// made before its watch), renamed within the tree, removed; nothing inside an excluded
    /// tree, created before or after the start; and no symlinked directory.
    #[cfg(target_os = "linux")]
    #[test]
    fn hs2_236xy3_linux_tree_watcher_follows_the_tree_and_skips_excluded_ones() {
        let temp = tempfile::tempdir().unwrap();
        let root = real(temp.path()).join("checkout");
        let outside = real(temp.path()).join("outside");
        for dir in ["src/a/b", "target/debug/deps", "node_modules/pkg"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("src/link")).unwrap();
        let excluded = [root.join("target"), root.join("node_modules")];
        let excluded: Vec<&Path> = excluded.iter().map(PathBuf::as_path).collect();
        let (watcher, receiver) = watching_excluding(&root, &excluded);
        let Inner::Tree(tree) = &watcher.watcher else {
            panic!("Linux exclusions use the tree watcher");
        };
        let tracked = |extra: &[&str]| {
            let mut dirs: Vec<PathBuf> = ["", "src", "src/a", "src/a/b"]
                .iter()
                .chain(extra)
                .map(|dir| {
                    if dir.is_empty() {
                        root.clone()
                    } else {
                        root.join(dir)
                    }
                })
                .collect();
            dirs.sort();
            dirs
        };
        let settles = |expected: Vec<PathBuf>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while tree.watched() != expected {
                assert!(Instant::now() < deadline, "watched {:?}", tree.watched());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        assert_eq!(tree.watched(), tracked(&[]));

        // Excluded churn, an excluded tree created later and the symlink's target report
        // nothing before a tracked marker.
        fs::create_dir_all(root.join("target/later/x")).unwrap();
        fs::write(outside.join("unseen"), b"x").unwrap();
        let seen = churn_then_marker(
            &receiver,
            &[
                root.join("target/debug/deps"),
                root.join("node_modules/pkg"),
            ],
            50,
            &root.join("src/marker"),
        );
        let leaked: Vec<_> = seen
            .iter()
            .filter(|path| {
                excluded
                    .iter()
                    .any(|dir| path.starts_with(dir) && path.as_path() != *dir)
                    || path.starts_with(&outside)
            })
            .collect();
        assert!(leaked.is_empty(), "{leaked:?}");
        assert_eq!(tree.watched(), tracked(&[]));

        // Created after the start, nested at once: every level is watched and reports.
        fs::create_dir_all(root.join("src/new/deep")).unwrap();
        settles(tracked(&["src/new", "src/new/deep"]));
        let file = root.join("src/new/deep/file");
        fs::write(&file, b"x").unwrap();
        assert!(sees(&receiver, &file));

        // Renamed within the tree: reported under the new path only.
        fs::rename(root.join("src/new"), root.join("src/a/moved")).unwrap();
        settles(tracked(&["src/a/moved", "src/a/moved/deep"]));
        let moved = root.join("src/a/moved/deep/again");
        fs::write(&moved, b"x").unwrap();
        assert!(sees(&receiver, &moved));

        // Removed, then recreated empty and refilled.
        fs::remove_dir_all(root.join("src/a/moved")).unwrap();
        settles(tracked(&[]));
        fs::create_dir(root.join("src/a/moved")).unwrap();
        settles(tracked(&["src/a/moved"]));
        let refilled = root.join("src/a/moved/refilled");
        fs::write(&refilled, b"x").unwrap();
        assert!(sees(&receiver, &refilled));

        // An excluded tree renamed into a tracked directory is watched from then on.
        fs::rename(root.join("target/later"), root.join("src/later")).unwrap();
        settles(tracked(&["src/a/moved", "src/later", "src/later/x"]));
        let inside = root.join("src/later/x/file");
        fs::write(&inside, b"x").unwrap();
        assert!(sees(&receiver, &inside));
    }

    struct RootNotice {
        ordinal: usize,
        #[cfg(target_os = "macos")]
        vnodes: crate::root_watch::ReportedVnodes,
    }

    /// A root watch whose handler runs are counted and queued.
    struct RootCalls {
        _watch: RootWatch,
        calls: Receiver<RootNotice>,
        count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        previous: std::cell::Cell<usize>,
        #[cfg(target_os = "linux")]
        probe: crate::root_watch_inotify::probe::RootWatchProbe,
    }

    impl RootCalls {
        fn start(root: &Path) -> Self {
            let (sender, calls) = mpsc::channel();
            let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = count.clone();
            #[cfg(not(target_os = "macos"))]
            let handler = move || {
                let ordinal = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                let _ = sender.send(RootNotice { ordinal });
            };
            #[cfg(target_os = "macos")]
            let watch = {
                let observed_count = count.clone();
                let handler = move || {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                };
                RootWatch {
                    _watch: crate::root_watch::KqueueRootWatch::start_observed(
                        root,
                        Box::new(handler),
                        move |vnodes| {
                            // The vnode observer runs on this thread immediately after the handler.
                            let ordinal = observed_count.load(std::sync::atomic::Ordering::SeqCst);
                            let _ = sender.send(RootNotice { ordinal, vnodes });
                        },
                    )
                    .unwrap(),
                }
            };
            #[cfg(target_os = "linux")]
            let probe = crate::root_watch_inotify::probe::RootWatchProbe::new(root);
            #[cfg(target_os = "linux")]
            let watch = RootWatch {
                _watch: crate::root_watch_inotify::start(
                    root,
                    Box::new(handler),
                    Some(probe.clone()),
                )
                .unwrap(),
            };
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let watch = RootWatch::start(root, handler).unwrap();
            Self {
                _watch: watch,
                calls,
                count,
                previous: std::cell::Cell::new(0),
                #[cfg(target_os = "linux")]
                probe,
            }
        }

        /// Wait for the handler to run after `what`, then drop calls already queued.
        fn reports(&self, what: &str) {
            self.reports_and_drain(what, |_| true);
        }

        fn reports_and_drain(&self, what: &str, matches: impl Fn(&RootNotice) -> bool) {
            self.reports_when(what, matches);
            while self.calls.try_recv().is_ok() {}
        }

        #[cfg(target_os = "macos")]
        fn reports_recreated_parent(&self, what: &str, path: &Path) {
            use std::os::unix::fs::MetadataExt;

            let root = fs::metadata(path).unwrap();
            let parent = fs::metadata(path.parent().unwrap()).unwrap();
            self.reports_and_drain(what, |notice| {
                notice
                    .vnodes
                    .holds_root_under((root.dev(), root.ino()), (parent.dev(), parent.ino()))
            });
        }

        /// Removing the root can report while the old parent is still watched. Wait for the
        /// watcher to fall back above the parent before recreating the path.
        fn reports_fallback(&self, what: &str) {
            #[cfg(target_os = "linux")]
            self.reports_when(what, |notice| {
                self.probe.reports_registration(notice.ordinal, None, None)
            });
            #[cfg(not(target_os = "linux"))]
            self.reports(what);
        }

        /// Before moving a recreated root again, wait for the callback that observed its
        /// replacement registration on platforms that expose that identity.
        fn reports_rearmed(&self, what: &str, root: &Path) {
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::fs::MetadataExt;

                let parent = fs::metadata(root.parent().unwrap()).unwrap();
                let root = fs::metadata(root).unwrap();
                self.reports_when(what, |notice| {
                    self.probe.reports_registration(
                        notice.ordinal,
                        Some((parent.dev(), parent.ino())),
                        Some((root.dev(), root.ino())),
                    )
                });
            }
            #[cfg(target_os = "macos")]
            self.reports_recreated_parent(what, root);
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            {
                let _ = root;
                self.reports(what);
            }
        }

        fn reports_when(&self, what: &str, matches: impl Fn(&RootNotice) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
                let Ok(notice) = self.calls.recv_timeout(remaining) else {
                    break;
                };
                self.previous.set(notice.ordinal);
                if matches(&notice) {
                    return;
                }
            }
            #[cfg(target_os = "linux")]
            panic!(
                "no matching notice after {what}; last received callback {}; {}",
                self.previous.get(),
                self.probe.describe()
            );
            #[cfg(not(target_os = "linux"))]
            panic!("no matching notice after {what}");
        }
    }

    /// HS2-CRXWR9 (HS2-R6FZ54 transitions): a root watch follows its path, not the objects
    /// on it. Churn beside the root reports nothing; the root moved away and back, removed
    /// and recreated; its parent removed, recreated and a store created inside it; the
    /// parent moved away and back; the grandparent removed and the whole chain recreated;
    /// and rapid flips of each, are all reported, and the watch keeps reporting afterwards
    /// (it re-anchored on the new parent). On Linux and macOS (HS2-ET0TWJ) the grandparent
    /// moved away and back is reported too (Windows watches no higher than the
    /// grandparent's entries).
    #[test]
    fn hs2_crxwr9_a_root_watch_follows_its_path_through_its_ancestors() {
        if !RootWatch::supported() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let base = real(temp.path());
        let grandparent = base.join("g");
        let parent = grandparent.join("projects");
        let root = parent.join("store.hs2");
        let sibling = parent.join("other-project");
        fs::create_dir_all(root.join("tickets")).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        let watched = RootCalls::start(&root);
        let away = parent.join("store-away");
        let parent_away = grandparent.join("projects-away");

        // Churn beside and inside the root, then one move: only the move reports.
        for index in 0..200 {
            let entry = parent.join(format!("entry-{index}"));
            fs::create_dir(&entry).unwrap();
            fs::remove_dir(&entry).unwrap();
            fs::write(sibling.join(format!("out-{index}")), b"x").unwrap();
            fs::write(root.join("tickets").join(format!("t-{index}.md")), b"x").unwrap();
        }
        fs::rename(&root, &away).unwrap();
        watched.reports("the move after the churn");
        let count = watched.count.load(std::sync::atomic::Ordering::SeqCst);
        assert!((1..=3).contains(&count), "{count} handler runs");
        fs::rename(&away, &root).unwrap();
        watched.reports("moved back");

        fs::remove_dir_all(&root).unwrap();
        watched.reports("removed");
        fs::create_dir_all(root.join("tickets")).unwrap();
        watched.reports("recreated");

        // The parent removed (its own watch ends), recreated empty, then a store created
        // inside the new parent; a later move proves the watch re-anchored on it.
        fs::remove_dir_all(&parent).unwrap();
        watched.reports_fallback("parent removed");
        fs::create_dir(&parent).unwrap();
        fs::create_dir(&root).unwrap();
        watched.reports_rearmed("a store created inside the recreated parent", &root);
        fs::rename(&root, &away).unwrap();
        watched.reports("moved away inside the recreated parent");
        fs::rename(&away, &root).unwrap();
        watched.reports("moved back inside the recreated parent");

        fs::rename(&parent, &parent_away).unwrap();
        watched.reports("parent moved away");
        fs::rename(&parent_away, &parent).unwrap();
        watched.reports("parent moved back");

        // The grandparent removed, then the whole chain recreated at once.
        fs::remove_dir_all(&grandparent).unwrap();
        watched.reports_fallback("grandparent removed");
        fs::create_dir_all(root.join("tickets")).unwrap();
        watched.reports_rearmed("the chain recreated", &root);
        fs::rename(&root, &away).unwrap();
        watched.reports("moved away after the chain returned");
        fs::rename(&away, &root).unwrap();
        watched.reports("moved back after the chain returned");

        if cfg!(any(target_os = "linux", target_os = "macos")) {
            let grandparent_away = base.join("g-away");
            fs::rename(&grandparent, &grandparent_away).unwrap();
            fs::rename(&grandparent_away, &grandparent).unwrap();
            watched.reports("grandparent flipped away and back");
        }

        // Rapid flips, each without waiting in between: every one is reported.
        for round in 0..10 {
            // HS2-5QRBPJ: a callback emitted before this flip may still be queued
            // or awaiting its paired vnode observation. It cannot acknowledge the flip.
            #[cfg(target_os = "macos")]
            let before_flip =
                (round == 2).then(|| watched.count.load(std::sync::atomic::Ordering::SeqCst));
            fs::rename(&root, &away).unwrap();
            fs::rename(&away, &root).unwrap();
            let flip = format!("root flip {round}");
            #[cfg(target_os = "macos")]
            match before_flip {
                Some(ordinal) => {
                    watched.reports_and_drain(&flip, |notice| notice.ordinal > ordinal)
                }
                None => watched.reports(&flip),
            }
            #[cfg(not(target_os = "macos"))]
            watched.reports(&flip);
            fs::rename(&parent, &parent_away).unwrap();
            fs::rename(&parent_away, &parent).unwrap();
            watched.reports(&format!("parent flip {round}"));
            fs::remove_dir_all(&parent).unwrap();
            fs::create_dir_all(&root).unwrap();
            let recreated = format!("parent recreated {round}");
            // HS2-5QRBPJ: wait for the replacement registration before issuing root flip 2.
            #[cfg(target_os = "macos")]
            if round == 1 {
                watched.reports_recreated_parent(&recreated, &root);
                continue;
            }
            watched.reports(&recreated);
        }

        // Dropped: once the calls made before the drop are taken, the handler is gone, so
        // nothing more can be reported.
        let RootCalls { _watch, calls, .. } = watched;
        drop(_watch);
        fs::remove_dir(&root).unwrap();
        loop {
            match calls.recv_timeout(Duration::from_secs(10)) {
                Ok(_) => {}
                Err(error) => {
                    assert_eq!(error, mpsc::RecvTimeoutError::Disconnected);
                    break;
                }
            }
        }
    }
}
