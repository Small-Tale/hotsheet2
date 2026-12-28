//! Filesystem watcher (HS2-6): store and repository change monitoring.

use crate::events::{
    ChangeEvent, EventLog, INDEX_REPAIR_RETRY_MIN, IndexRepairs, emit_change,
    next_index_repair_delay,
};
use crate::multistore::{StoreEntry, StoreHost};
use crate::store_watch_scope::TicketsWatchScope;
use crate::{AppState, ExternalAnnouncements, LocalWriteHashes, multistore};
use hotsheet_index::hash_bytes;
use hotsheet_model::{Ulid, parse_file};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::milestone_rollup::{RollupThresholds, THRESHOLDS_SETTING};
use hotsheet_ticketing::project_time_zone::{TIME_ZONE_SETTING, time_zone_from_value};
use hotsheet_ticketing::settings::milestone_rollup_thresholds_from_value;
use std::path::Path as FsPath;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::broadcast;

// ---- filesystem watcher (HS2-6) --------------------------------------------------

/// Keeps the watcher alive; dropping it stops watching.
pub struct WatchHandle {
    _watcher: HeldWatcher,
}

#[cfg(test)]
impl WatchHandle {
    /// Whether a native watcher still polls through its bridge (HS2-190GDZ).
    fn native_bridge_held(&self) -> bool {
        match &self._watcher {
            HeldWatcher::Native { _hold: hold } => hold.0.with_lock(|state| state.bridge.is_some()),
            HeldWatcher::Poll { .. } => false,
        }
    }

    /// Raw native deliveries so far, and whether the store root is watched through a
    /// root watch rather than its parent (HS2-AZFCB6).
    fn native_deliveries(&self) -> (u64, bool) {
        match &self._watcher {
            HeldWatcher::Native { _hold: hold } => hold.0.with_lock(|state| {
                (
                    state.deliveries.load(Ordering::SeqCst),
                    state.root_watch.is_some(),
                )
            }),
            HeldWatcher::Poll { .. } => (0, false),
        }
    }
}

/// Keeps one checkout monitor alive. Initialization and repository inspection happen on
/// its background thread, so opening a project never waits for a recursive traversal.
pub(crate) struct RepositoryWatchHandle {
    stop: std::sync::mpsc::Sender<()>,
    pub(crate) watches_git: bool,
    pub(crate) milestone_settings: Option<Arc<CheckoutMilestoneSettingsWatch>>,
    /// HS2-D4QM8V: the registry state hosted writes and the monitor both compare against.
    pub(crate) registries: RegistryObservation,
    catch_up: RepositoryCatchUp,
    /// HS2-DM0ES8: what the monitor this handle keeps alive has done, so a route-level test
    /// can wait for the checkout's live stream that production registration started.
    #[cfg(all(test, any(target_os = "linux", windows)))]
    probe: Arc<RepositoryMonitorProbe>,
}

impl RepositoryWatchHandle {
    /// HS2-GMYHNT: a client asked about this checkout (it connected, reconnected or read
    /// its repository status), so compare everything once more now rather than when a
    /// lagging stream reports it. Returns at once.
    pub(crate) fn request_catch_up(&self) {
        self.catch_up.request();
    }

    /// HS2-DM0ES8: the probe of the monitor this handle keeps alive (the Linux and Windows
    /// route tests, HS2-YVGXYA).
    #[cfg(all(test, any(target_os = "linux", windows)))]
    pub(crate) fn probe(&self) -> Arc<RepositoryMonitorProbe> {
        Arc::clone(&self.probe)
    }
}

/// HS2-GMYHNT: lets a native repository monitor be asked to compare the checkout once more.
///
/// The monitor re-reads Git status only when its stream reports an event, and a backlogged
/// `fseventsd` holds those for minutes. A request hands the monitor a rescan delivery on
/// its own event channel, so it wakes at once and compares settings, registries and Git
/// status as it does after a platform rescan, through its refresh gate (which coalesces a
/// burst of requests). Requests come from client actions only, never a timer. A monitor
/// that compares on its own cadence (the Git-status fallback, a folder checkout) never
/// connects, and a request to it does nothing.
#[derive(Clone, Default)]
pub(crate) struct RepositoryCatchUp(
    Arc<Mutex<Option<std::sync::mpsc::Sender<hotsheet_jobs::watch::Delivery>>>>,
);

impl RepositoryCatchUp {
    /// Deliver later requests to the monitor reading `events`.
    fn connect(&self, events: std::sync::mpsc::Sender<hotsheet_jobs::watch::Delivery>) {
        *self.0.lock_or_recover() = Some(events);
    }

    /// Ask the connected monitor to compare once more; false when none is connected.
    pub(crate) fn request(&self) -> bool {
        self.0.lock_or_recover().as_ref().is_some_and(|events| {
            events
                .send(Ok(hotsheet_jobs::watch::rescan_event()))
                .is_ok()
        })
    }
}

impl Drop for RepositoryWatchHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(()); // the receiver may be gone; nothing to tell
    }
}

/// Held only for its `Drop`.
enum HeldWatcher {
    Native { _hold: NativeWatcherHold },
    Poll { _watcher: notify::PollWatcher },
}

/// A native watcher started on its own thread; `stopped` tells a still-starting thread to
/// discard the watcher it is creating.
#[derive(Default)]
struct NativeWatcherState {
    watcher: Option<NativeWatcher>,
    /// Bridges the native stream's start-up, and any later lag (HS2-P702Y8): polls until
    /// the stream proves it delivers.
    bridge: Option<notify::PollWatcher>,
    /// The freshness verifier this watcher registered (HS2-P702Y8), unregistered on drop.
    verifier: Option<(
        Arc<hotsheet_index::IndexFreshness>,
        hotsheet_index::FreshnessVerifier,
    )>,
    /// HS2-AZFCB6: reports the store root itself vanishing, returning or being replaced,
    /// so the native watcher need not watch the parent (macOS; HS2-CRXWR9: Linux and
    /// Windows, where a parent watch also ended with a removed parent).
    root_watch: Option<hotsheet_jobs::watch::RootWatch>,
    /// Raw callbacks from the native watcher and the root watch (measurement and tests).
    deliveries: Arc<AtomicU64>,
    stopped: bool,
    /// Wakes a supervisor waiting for its stream's probe when the handle is dropped.
    proof: Arc<StreamProof>,
}

/// The store's native event stream: notify's recommended watcher in production, an
/// in-process stream in tests that must not depend on `fseventsd` timing (HS2-P702Y8).
type NativeWatcher = Box<dyn notify::Watcher + Send>;
/// Receives the native stream's events.
type NativeHandler = Box<dyn FnMut(notify::Result<notify::Event>) + Send>;
/// Starts the native stream with its event handler.
type NativeStreamFactory = Box<dyn FnOnce(NativeHandler) -> notify::Result<NativeWatcher> + Send>;
/// Told about each probe as it is written; an in-process test stream reports it.
type ProbeObserver = Arc<dyn Fn(&FsPath) + Send + Sync>;

fn recommended_stream(handler: NativeHandler) -> notify::Result<NativeWatcher> {
    Ok(Box::new(notify::recommended_watcher(handler)?))
}

/// Signals for a native store watcher's supervisor thread.
enum SupervisorSignal {
    /// The store root or its watched directory may have been removed or replaced.
    Root(WatchRootSignal),
    /// Prove the stream current, falling back to the bridge if it lags (HS2-P702Y8).
    Verify,
}

/// File names of the probes a native registration must deliver before it is trusted
/// (HS2-190GDZ). A dot-file ending in `.tmp` matches the store's staged-write ignore
/// pattern, and the ticket listing skips plain files directly under `tickets/`.
const STREAM_PROBE_PREFIX: &str = ".hotsheet-watch-probe.";
/// How long the first probe waits; each unanswered probe doubles it up to
/// [`STREAM_PROBE_WAIT_MAX`].
const STREAM_PROBE_WAIT: Duration = Duration::from_secs(1);
const STREAM_PROBE_WAIT_MAX: Duration = Duration::from_secs(30);
/// After this many unanswered probes in a row the directory is registered again.
const STREAM_PROBE_ROUNDS_PER_REGISTRATION: u32 = 2;
static STREAM_PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Evidence that a native registration delivers events (HS2-190GDZ).
///
/// macOS FSEvents can return from a stream (re)start while `fseventsd` is busy and then
/// deliver nothing for the watched subtree, with no dropped-event flag. A fixed delay
/// cannot tell that apart from a live stream, so after every registration the supervisor
/// writes a probe file into the watched directory and waits for the stream to report it.
/// FSEvents and inotify deliver in order, so once a probe arrives every later write is
/// reported, and every rearm signal raised before the probe is already queued.
#[derive(Default)]
struct StreamProof {
    state: Mutex<StreamProofState>,
    changed: Condvar,
}

#[derive(Default)]
struct StreamProofState {
    /// Probes written since the current registration; only these prove it.
    pending: Vec<std::ffi::OsString>,
    seen: bool,
    stopped: bool,
    /// Test seam: probes the simulated stream fails to report before one proves it.
    drop_probes: usize,
    dropped: Vec<std::ffi::OsString>,
    /// Test seam: an in-process stream that reports each probe once it is written.
    written: Option<ProbeObserver>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProofOutcome {
    /// The stream reported a probe written after its registration.
    Proven,
    /// No probe could be written (read-only store, or the directory just vanished).
    Unwritable,
    /// Registering the directory again failed: it is no longer watched.
    Unregistered,
    /// The watcher handle was dropped.
    Stopped,
}

impl StreamProof {
    fn is_probe(name: &std::ffi::OsStr) -> bool {
        name.to_str()
            .is_some_and(|name| name.starts_with(STREAM_PROBE_PREFIX))
    }

    /// Called by the native callback. Returns whether `event` names a probe, which is
    /// never a store change; a probe of the current registration proves the stream.
    fn observe(&self, event: &notify::Event) -> bool {
        let mut probes = event
            .paths
            .iter()
            .filter_map(|path| path.file_name())
            .filter(|name| Self::is_probe(name))
            .peekable();
        if probes.peek().is_none() {
            return false;
        }
        let mut state = self.state.lock_or_recover();
        for name in probes {
            if !state.pending.iter().any(|pending| pending == name) {
                continue;
            }
            if state.dropped.iter().any(|dropped| dropped == name) {
                continue;
            }
            if state.drop_probes > 0 {
                state.drop_probes -= 1;
                state.dropped.push(name.to_os_string());
                continue;
            }
            state.seen = true;
            self.changed.notify_all();
        }
        true
    }

    /// Starts a proof for a new registration: earlier probes no longer count.
    fn begin(&self) -> bool {
        let mut state = self.state.lock_or_recover();
        state.pending.clear();
        state.seen = false;
        !state.stopped
    }

    fn stop(&self) {
        self.state.lock_or_recover().stopped = true;
        self.changed.notify_all();
    }

    /// Writes one probe into `dir` and waits up to `wait` for the stream to report any
    /// probe of the current registration. `None` means the wait timed out.
    fn probe(&self, dir: &FsPath, wait: Duration) -> Option<ProofOutcome> {
        let name = format!(
            "{STREAM_PROBE_PREFIX}{}.{}.tmp",
            std::process::id(),
            STREAM_PROBE_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let written = {
            let mut state = self.state.lock_or_recover();
            if state.stopped {
                return Some(ProofOutcome::Stopped);
            }
            if state.seen {
                return Some(ProofOutcome::Proven);
            }
            state.pending.push(name.clone().into());
            state.written.clone()
        };
        let path = dir.join(&name);
        if std::fs::File::create(&path).is_err() {
            return Some(ProofOutcome::Unwritable);
        }
        if let Some(written) = written {
            written(&path);
        }
        let _ = std::fs::remove_file(&path); // best-effort cleanup
        let state = self.state.lock_or_recover();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, wait, |state| !state.seen && !state.stopped)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.stopped {
            Some(ProofOutcome::Stopped)
        } else if state.seen {
            Some(ProofOutcome::Proven)
        } else {
            None
        }
    }
}

/// Waits until the native stream in `slot` reports a probe written into `dir`, its
/// recursively watched directory (HS2-190GDZ). Unanswered probes back off, and every
/// [`STREAM_PROBE_ROUNDS_PER_REGISTRATION`] of them the directory is registered again:
/// a registration that misses its own probe may never report that subtree.
/// `on_unanswered` runs after each unanswered probe with the count so far.
fn prove_native_stream<W: notify::Watcher + ?Sized>(
    proof: &StreamProof,
    watcher: &Mutex<impl WatcherSlot<W>>,
    dir: &FsPath,
    first_wait: Duration,
    mut on_unanswered: impl FnMut(u32),
) -> ProofOutcome {
    if !proof.begin() {
        return ProofOutcome::Stopped;
    }
    let mut wait = first_wait;
    let mut unanswered = 0;
    loop {
        if let Some(outcome) = proof.probe(dir, wait) {
            return outcome;
        }
        unanswered += 1;
        tracing::debug!(dir = %dir.display(), unanswered, "native watcher has not reported its probe");
        on_unanswered(unanswered);
        wait = (wait * 2).min(STREAM_PROBE_WAIT_MAX);
        if unanswered % STREAM_PROBE_ROUNDS_PER_REGISTRATION != 0 {
            continue;
        }
        tracing::warn!(dir = %dir.display(), unanswered, "native watcher missed its probes; registering it again");
        {
            let mut slot = watcher.lock_or_recover();
            let Some(watcher) = slot.live_watcher() else {
                return ProofOutcome::Stopped;
            };
            // HS2-536K1P: unwatching a path no longer watched fails harmlessly.
            if let Err(error) = watcher.unwatch(dir) {
                tracing::debug!(%error, "store watcher could not unwatch a directory");
            }
            if watcher
                .watch(dir, notify::RecursiveMode::Recursive)
                .is_err()
            {
                return ProofOutcome::Unregistered;
            }
        }
        if !proof.begin() {
            return ProofOutcome::Stopped;
        }
    }
}

/// The running watcher a proof registers again, unless its handle was dropped.
trait WatcherSlot<W: ?Sized> {
    fn live_watcher(&mut self) -> Option<&mut W>;
}

impl WatcherSlot<dyn notify::Watcher + Send> for NativeWatcherState {
    fn live_watcher(&mut self) -> Option<&mut (dyn notify::Watcher + Send + 'static)> {
        if self.stopped {
            return None;
        }
        self.watcher.as_deref_mut()
    }
}

/// A parent-directory signal survives deletion of the watched store directory.
#[derive(Clone, Copy)]
struct WatchRootSignal {
    root_removed: bool,
    tickets_removed: bool,
}

/// Identifies the directory object, not just its path, across startup races.
#[cfg(unix)]
fn watched_directory_identity(path: &FsPath) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn watched_directory_identity(path: &FsPath) -> Option<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, GetFileInformationByHandle,
    };

    // A directory needs BACKUP_SEMANTICS to open on Windows. Share deletion so
    // this short-lived identity probe does not block a store move (HS2-R6FZ54).
    let directory = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(directory.as_raw_handle(), &mut info) } == 0 {
        return None;
    }
    Some((
        u64::from(info.dwVolumeSerialNumber),
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

fn watch_root_signal(
    event: &notify::Event,
    root: &FsPath,
    tickets: &FsPath,
    canonical_root: Option<&FsPath>,
    canonical_tickets: Option<&FsPath>,
) -> Option<WatchRootSignal> {
    let root_event = event
        .paths
        .iter()
        .any(|path| path == root || canonical_root.is_some_and(|canonical| path == canonical));
    let tickets_event = event.paths.iter().any(|path| {
        path == tickets || canonical_tickets.is_some_and(|canonical| path == canonical)
    });
    if !root_event && !tickets_event {
        return None;
    }
    let removed = matches!(
        event.kind,
        notify::EventKind::Remove(_)
            | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
    );
    Some(WatchRootSignal {
        root_removed: removed && root_event,
        tickets_removed: removed && tickets_event,
    })
}

type NativeWatcherSlot = Arc<Mutex<NativeWatcherState>>;

/// Owns a started (or starting) native watcher; dropping it stops the watcher.
struct NativeWatcherHold(pub(crate) NativeWatcherSlot);

impl Drop for NativeWatcherHold {
    fn drop(&mut self) {
        let (watchers, proof, verifier) = self.0.with_lock(|state| {
            state.stopped = true;
            (
                (
                    state.watcher.take(),
                    state.bridge.take(),
                    state.root_watch.take(),
                ),
                state.proof.clone(),
                state.verifier.take(),
            )
        });
        if let Some((freshness, verifier)) = verifier {
            freshness.clear_verifier(&verifier);
        }
        proof.stop();
        // Stop the stream outside the lock and off the owner's thread (HS2-R72NB4).
        // Stopping a live native stream waits for its run-loop thread, which stops,
        // purges and invalidates the stream through `fseventsd`; on a loaded Mac that
        // took up to 46 s (HS2-F6F42W). A stopping server dropped this on its exit path,
        // so its exit waited out the post-drain watchdog instead of returning. The
        // `stopped` flag set above already keeps a still-starting stream from being kept.
        let stopping = std::thread::Builder::new()
            .name("hotsheet-store-watch-stop".into())
            .spawn(move || drop(watchers));
        if let Err(error) = stopping {
            tracing::warn!(%error, "could not stop the store watcher in the background");
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WatcherBackend {
    Recommended,
    Poll,
}

/// Watch the store's `tickets/` dir and keep the index + WS bus in sync with changes
/// made outside the server (CLI, `git pull`, another writer). A change whose content
/// hash already matches the index (e.g. the server's own write) is a no-op, so
/// server-driven writes don't double-emit (`docs/03` §3.4).
/// What a watcher thread keeps fresh: one store's entry, its URL id (for tagging change
/// events), and the shared broadcast bus. Store-scoped so the default store and any
/// `POST /stores`-registered store are watched by the same code (HS2-87).
#[derive(Clone)]
pub(crate) struct WatchTarget {
    pub(crate) entry: StoreEntry,
    pub(crate) store_id: String,
    pub(crate) host: StoreHost,
    pub(crate) local_write_hashes: LocalWriteHashes,
    pub(crate) external_announcements: ExternalAnnouncements,
    pub(crate) events: broadcast::Sender<ChangeEvent>,
    pub(crate) event_log: Arc<Mutex<EventLog>>,
    pub(crate) checkout_registry: hotsheet_ticketing::checkouts::CheckoutRegistry,
    pub(crate) index_repairs: IndexRepairs,
    pub(crate) worklist_refresher: crate::worklist_refresh::WorklistRefresher,
}

/// Watch the **default** store (back-compat entry point used by the server binary).
pub fn spawn_watcher(state: AppState) -> anyhow::Result<WatchHandle> {
    spawn_watcher_for(default_watch_target(&state), WatcherBackend::Recommended)
}

pub(crate) fn default_watch_target(state: &AppState) -> WatchTarget {
    WatchTarget {
        entry: state.default_entry(),
        store_id: multistore::store_url_id(&state.store),
        host: state.host.clone(),
        local_write_hashes: state.local_write_hashes.clone(),
        external_announcements: state.external_announcements.clone(),
        events: state.events.clone(),
        event_log: state.event_log.clone(),
        checkout_registry: state.checkout_registry.clone(),
        index_repairs: state.index_repairs.clone(),
        worklist_refresher: state.worklist_refresher.clone(),
    }
}

/// Start the default-store watcher with notify's deterministic polling backend.
///
/// This is a test seam for integration coverage that must coexist with other live macOS
/// FSEvents streams. Production startup continues to use [`spawn_watcher`].
#[doc(hidden)]
pub fn spawn_polling_watcher_for_test(state: AppState) -> anyhow::Result<WatchHandle> {
    spawn_watcher_for(default_watch_target(&state), WatcherBackend::Poll)
}

/// Dynamically registered stores use the native watcher on every platform (HS2-P3SSGR).
/// A native stream drops events from roughly its first 250ms, which is what made the
/// macOS registered-store test fail (HS2-SG1BKJ); the startup resync in
/// [`spawn_watcher_for`] covers that window. The 250ms polling fallback it replaces
/// re-walked every registered store four times a second and kept an idle server busy.
pub(crate) fn registered_watcher_backend() -> WatcherBackend {
    WatcherBackend::Recommended
}

/// Marks the synthetic event that asks a store's watch loop to re-check its tickets once
/// the native stream is live, covering writes made while the stream was starting.
const STARTUP_RESYNC: &str = "hotsheet-startup-resync";
/// Marks the resync after which the watcher is live: once it is applied, every write made
/// before the stream started is in the index, so a slug miss can trust it (HS2-3R0C6G).
const LIVE_RESYNC: &str = "hotsheet-live-resync";
/// A replaced store can have removed tickets as well as new files (HS2-R6FZ54).
const REARM_RESYNC: &str = "hotsheet-rearm-resync";
/// Queued once the native stream reported a probe written for a freshness verification:
/// FSEvents and inotify deliver in order, so once the watch loop applies it, every write
/// made before the probe is in the index (HS2-P702Y8).
const VERIFIED_MARKER: &str = "hotsheet-stream-verified";
/// When the startup resync runs; a native stream is live well within this (HS2-P3SSGR).
const STARTUP_RESYNC_DELAY: Duration = Duration::from_millis(1500);

/// The startup bridge's polling config. notify's poller compares mtimes in whole seconds, so an
/// edit landing in the same second as the previous scan looks unchanged; comparing contents
/// catches it at the next scan instead of waiting for the native stream, whose start can take
/// several seconds on a busy Mac (HS2-XAHR91). The bridge lives only until that stream is up.
pub(crate) fn startup_bridge_config() -> notify::Config {
    notify::Config::default()
        .with_poll_interval(Duration::from_millis(250))
        .with_compare_contents(true)
}

/// Whether two paths point at the same store root (canonicalized; lexical fallback).
pub(crate) fn same_path(a: &FsPath, b: &FsPath) -> bool {
    let canon =
        |p: &FsPath| hotsheet_sync::paths::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// Watch one store (any hosted store). The returned [`WatchHandle`] must be kept alive
/// for the watcher to run.
pub(crate) fn spawn_watcher_for(
    target: WatchTarget,
    backend: WatcherBackend,
) -> anyhow::Result<WatchHandle> {
    let scope = Arc::new(TicketsWatchScope::for_store(target.entry.store.root()));
    spawn_watcher_in_scope(target, backend, scope)
}

/// [`spawn_watcher_for`] with the native stream's directory and event filter chosen by
/// `scope` (HS2-VN96J5), so tests can run the Windows store-root scope on every platform.
pub(crate) fn spawn_watcher_in_scope(
    target: WatchTarget,
    backend: WatcherBackend,
    scope: Arc<TicketsWatchScope>,
) -> anyhow::Result<WatchHandle> {
    spawn_watcher_in_scope_with_startup_hooks(target, backend, scope, StartupHooks::default())
}

type StartupHook = Box<dyn FnOnce() + Send>;

/// Test seams in the native watcher's startup sequence.
#[derive(Default)]
struct StartupHooks {
    /// After the parent is registered, before the store's own directories.
    before_children: Option<StartupHook>,
    /// After the directories are registered, before their identity is sampled.
    after_watch_before_identity: Option<StartupHook>,
    /// After the identity is sampled, before the stream is proven.
    after_children: Option<StartupHook>,
    /// Probes the stream fails to report before one proves it, simulating a busy
    /// `fseventsd` (HS2-190GDZ).
    dropped_probes: usize,
    /// Watch the store's parent for root changes even where a root watch is available:
    /// the registration HS2-AZFCB6 and HS2-CRXWR9 replaced, kept for its measurement.
    parent_monitor: bool,
    /// Replaces the platform stream with an in-process one whose delivery a test controls,
    /// so a backlog can be simulated without depending on `fseventsd` (HS2-P702Y8).
    stream: Option<(NativeStreamFactory, ProbeObserver)>,
}

fn spawn_watcher_in_scope_with_startup_hooks(
    target: WatchTarget,
    backend: WatcherBackend,
    scope: Arc<TicketsWatchScope>,
    hooks: StartupHooks,
) -> anyhow::Result<WatchHandle> {
    use notify::{RecursiveMode, Watcher as _};
    let StartupHooks {
        before_children,
        after_watch_before_identity,
        after_children,
        dropped_probes,
        parent_monitor,
        stream,
    } = hooks;
    let (start_stream, probe_observer): (NativeStreamFactory, Option<ProbeObserver>) = match stream
    {
        Some((factory, observer)) => (factory, Some(observer)),
        None => (Box::new(recommended_stream), None),
    };

    // The tickets directory is derived from the store root, so the root needs no `parent()`
    // lookup that could fail at runtime (HS2-FXF07C).
    let store_root = target.entry.store.root().to_path_buf();
    let tickets_dir = store_root.join("tickets");
    // Only create the child. A retained target can outlive its store root (HS2-2CA8A9).
    if let Err(error) = std::fs::create_dir(&tickets_dir)
        && !tickets_dir.is_dir()
    {
        return Err(error.into());
    }

    let freshness = target.entry.freshness.clone();
    let (raw_tx, rx) = std::sync::mpsc::channel();
    // Every queued event counts as a pending reconcile until the loop applies it.
    let tx = QueuedSender {
        tx: raw_tx,
        freshness,
    };
    std::thread::spawn(move || watch_loop(rx, target));
    let watcher = match backend {
        WatcherBackend::Recommended => {
            // Starting a native stream (FSEventStreamStart on macOS) can take seconds under
            // load, and this runs on the project-open path, so the stream starts on its own
            // thread (HS2-P3SSGR). Until it has been live a moment, a short-lived poller bridges
            // the gap so a change made right after the store opens is still seen promptly; the
            // store is re-checked when the bridge starts and again when it is dropped, covering
            // writes made before either watcher took its first look.
            let slot: NativeWatcherSlot = Arc::default();
            let (proof, deliveries) =
                slot.with_lock(|state| (state.proof.clone(), state.deliveries.clone()));
            {
                let mut proof_state = proof.state.lock_or_recover();
                proof_state.drop_probes = dropped_probes;
                proof_state.written = probe_observer;
            }
            let started = slot.clone();
            std::thread::spawn(move || {
                let resync = tx.clone();
                let request_resync = |dir: &FsPath, info: &str| {
                    resync.send(Ok(resync_event(dir, info)));
                };
                let bridge_tx = tx.clone();
                let new_bridge = || {
                    let bridge_tx = bridge_tx.clone();
                    let bridge_root = store_root.clone();
                    let bridge_tickets = tickets_dir.clone();
                    let away = std::sync::atomic::AtomicBool::new(false);
                    notify::PollWatcher::new(
                        move |res| {
                            // The poller follows the path, so a moved store reads as every
                            // ticket deleted. Drop that, as the native scope does, keep misses
                            // walking, and reconcile the store once it returns (HS2-190GDZ).
                            if !bridge_root.is_dir() {
                                if !away.swap(true, Ordering::SeqCst) {
                                    bridge_tx.freshness.set_live(false);
                                }
                                return;
                            }
                            if away.swap(false, Ordering::SeqCst) {
                                bridge_tx.send(Ok(resync_event(&bridge_tickets, REARM_RESYNC)));
                            }
                            bridge_tx.send(res);
                        },
                        startup_bridge_config(),
                    )
                    .and_then(|mut bridge| {
                        bridge.watch(&tickets_dir, RecursiveMode::Recursive)?;
                        Ok(bridge)
                    })
                };
                let bridge = new_bridge();
                let bridged = bridge.is_ok();
                // Whether the bridge polls the store now; read by the root invalidation.
                let bridge_held = Arc::new(std::sync::atomic::AtomicBool::new(bridged));
                {
                    let mut slot = started.lock_or_recover();
                    if slot.stopped {
                        return;
                    }
                    slot.bridge = bridge.ok();
                }
                let invalidation = RootInvalidation {
                    tx: tx.clone(),
                    bridge_held: bridge_held.clone(),
                    tickets: tickets_dir.clone(),
                };
                // HS2-P702Y8: a scanning bridge is as trustworthy as the Poll backend, so the
                // index goes live through it after a full reconcile instead of waiting for a
                // native registration that can block for minutes under an fseventsd backlog.
                request_resync(
                    &tickets_dir,
                    if bridged {
                        REARM_RESYNC
                    } else {
                        STARTUP_RESYNC
                    },
                );
                let watch_dir = scope.watch_dir().to_path_buf();
                let Some(parent) = store_root.parent() else {
                    tracing::warn!(dir = %store_root.display(), "store watcher has no parent to monitor for recreation");
                    return;
                };
                let parent = parent.to_path_buf();
                let (signal_tx, rearm_rx) = std::sync::mpsc::channel::<SupervisorSignal>();
                // HS2-P702Y8: a lookup or a local write asks this supervisor to prove the
                // stream current. Registered before the stream starts; an early request is
                // answered by the startup proof's reconcile.
                let verify_tx = std::sync::Mutex::new(signal_tx.clone());
                let verifier: hotsheet_index::FreshnessVerifier = Arc::new(move || {
                    // The supervisor can exit before a retained verifier asks for another scan.
                    let _ = verify_tx.lock_or_recover().send(SupervisorSignal::Verify);
                });
                {
                    let mut slot = started.lock_or_recover();
                    if slot.stopped {
                        return;
                    }
                    resync.freshness.set_verifier(verifier.clone());
                    slot.verifier = Some((resync.freshness.clone(), verifier));
                }
                let rearm_tx = signal_tx.clone();
                drop(signal_tx);
                let signal_root = store_root.clone();
                let signal_tickets = tickets_dir.clone();
                // FSEvents spells `/var` as `/private/var`; use the stable parent's
                // canonical path because the store root may no longer exist.
                let canonical_signal_root = hotsheet_sync::paths::canonicalize(&parent)
                    .ok()
                    .and_then(|canonical| store_root.file_name().map(|name| canonical.join(name)));
                let canonical_signal_tickets = canonical_signal_root
                    .as_ref()
                    .map(|root| root.join("tickets"));
                let removal = invalidation.clone();
                let observed_proof = proof.clone();
                // HS2-AZFCB6: the root's own path is watched instead of registering the parent
                // with the native stream. On macOS (kqueue on the root and its parent's
                // entries) an FSEvents stream is recursive, so the parent registration routed
                // every event beneath it (a whole projects folder) to this process.
                // HS2-CRXWR9: on Linux the parent registration belonged to the parent's inode
                // and ended with a removed parent; the root watch falls back to the nearest
                // existing ancestor until the parent returns. Windows has the same gap and
                // keeps the parent registration until its root watch has run there
                // (HS2-PR9X5H).
                // Start it before the store's directories, as the parent was, so a
                // replacement during startup is reported. Every report is a possible
                // replacement: invalidate and let the supervisor re-register, prove and
                // reconcile.
                let root_rearm = rearm_tx.clone();
                let root_invalidation = invalidation.clone();
                let root_deliveries = deliveries.clone();
                let root_watch = (!parent_monitor && hotsheet_jobs::watch::RootWatch::supported())
                    .then(|| {
                        hotsheet_jobs::watch::RootWatch::start(&store_root, move || {
                            root_deliveries.fetch_add(1, Ordering::SeqCst);
                            root_invalidation.invalidate();
                            // Invalidation already happened. Only the live supervisor rearms this watch.
                            let _ = root_rearm.send(SupervisorSignal::Root(WatchRootSignal {
                                root_removed: true,
                                tickets_removed: false,
                            }));
                        })
                    })
                    .and_then(|started| {
                        started
                            .inspect_err(|error| {
                                tracing::warn!(dir = %store_root.display(), %error, "store root watch failed; watching its parent");
                            })
                            .ok()
                    });
                let mut watcher =
                    match start_stream(Box::new(move |res: notify::Result<notify::Event>| {
                        deliveries.fetch_add(1, Ordering::SeqCst);
                        if let Ok(event) = &res
                            && let Some(signal) = watch_root_signal(
                                event,
                                &signal_root,
                                &signal_tickets,
                                canonical_signal_root.as_deref(),
                                canonical_signal_tickets.as_deref(),
                            )
                        {
                            // HS2-R6FZ54: a native unwatch may block on FSEvents. Invalidate
                            // before the supervisor handles the signal, including root-only
                            // events that the scoped ticket stream does not admit.
                            if signal.root_removed || signal.tickets_removed {
                                removal.invalidate();
                            }
                            // This rearm wake is useful only while the supervisor is receiving.
                            let _ = rearm_tx.send(SupervisorSignal::Root(signal));
                        }
                        // A probe proves the stream; it is never a store change (HS2-190GDZ).
                        if let Ok(event) = &res
                            && observed_proof.observe(event)
                        {
                            return;
                        }
                        if is_access_event(&res) {
                            return;
                        }
                        if let Some(res) = scope.admit(res) {
                            tx.send(res);
                        }
                    })) {
                        Ok(watcher) => watcher,
                        Err(error) => {
                            tracing::warn!(
                                dir = %tickets_dir.display(),
                                %error,
                                "store watcher failed to start"
                            );
                            return;
                        }
                    };
                // Register the stable parent first (where no root watch reports the root:
                // the measurement seam, or a root watch that failed to start). If the store
                // vanishes during startup, a failed child registration must not discard this
                // signal. Linux inotify and Windows watch it without its subtree.
                if root_watch.is_none()
                    && let Err(error) = watcher.watch(&parent, RecursiveMode::NonRecursive)
                {
                    tracing::warn!(dir = %parent.display(), %error, "store watcher parent monitor failed");
                    return;
                }
                if let Some(hook) = before_children {
                    hook();
                }
                // Sample before registration too: replacing the directory between
                // watch() and the later sample would otherwise make a stale handle
                // appear to own the current path.
                let identity_before_watch = watched_directory_identity(&watch_dir);
                // On Linux/macOS, a shallow root watch sees `tickets/` return.
                let mut root_watched = watch_dir != store_root
                    && store_root.is_dir()
                    && watcher
                        .watch(&store_root, RecursiveMode::NonRecursive)
                        .is_ok();
                let mut watched_dir = watch_dir.is_dir()
                    && watcher.watch(&watch_dir, RecursiveMode::Recursive).is_ok();
                if watch_dir == store_root {
                    root_watched = watched_dir;
                }
                if let Some(hook) = after_watch_before_identity {
                    hook();
                }
                let watched_identity = watched_directory_identity(&watch_dir);
                if let Some(hook) = after_children {
                    hook();
                }
                {
                    let mut slot = started.lock_or_recover();
                    // The handle was dropped while the stream started: stop it again.
                    if slot.stopped {
                        return;
                    }
                    slot.watcher = Some(watcher);
                    slot.root_watch = root_watch;
                }
                // HS2-190GDZ: trust the stream only once it reports a probe written after
                // its registration. Signals for changes made before the probe are queued
                // by then, so the startup check below sees every replacement.
                // While a registration is unproven the bridge polls the store. Once a probe
                // goes unanswered, the bridge-backed index is trusted for misses after a full
                // reconcile, so a lagging `fseventsd` delays native delivery without making
                // the store look stale.
                // HS2-190GDZ: trust the stream only once it reports a probe written after
                // its registration. Signals for changes made before the probe are queued
                // by then, so the startup check below sees every replacement.
                // While a registration is unproven the bridge polls the store. Once a probe
                // goes unanswered, the bridge-backed index is trusted for misses after a full
                // reconcile, so a lagging `fseventsd` delays native delivery without making
                // the store look stale.
                let engage_bridge = || {
                    if started.with_lock(|slot| slot.bridge.is_none()) {
                        let bridge = new_bridge().ok();
                        let mut slot = started.lock_or_recover();
                        if slot.stopped {
                            return;
                        }
                        bridge_held.store(bridge.is_some(), Ordering::SeqCst);
                        slot.bridge = bridge;
                    }
                    request_resync(&tickets_dir, REARM_RESYNC);
                };
                let bridge_until_proven = |unanswered: u32| {
                    if unanswered == 1 {
                        engage_bridge();
                    }
                };
                let prove_registration = || {
                    prove_native_stream(
                        &proof,
                        &started,
                        &watch_dir,
                        STREAM_PROBE_WAIT,
                        &bridge_until_proven,
                    )
                };
                // Retires the bridge once the native stream reports this directory again,
                // returning whether one was held.
                let retire_bridge = || {
                    let bridge = started.with_lock(|slot| {
                        bridge_held.store(false, Ordering::SeqCst);
                        slot.bridge.take()
                    });
                    let held = bridge.is_some();
                    drop(bridge);
                    held
                };
                let prove = |watched_dir: &mut bool| {
                    let outcome = if *watched_dir {
                        prove_registration()
                    } else {
                        ProofOutcome::Unwritable
                    };
                    match outcome {
                        ProofOutcome::Proven => {}
                        // Nothing to probe: give the stream the former fixed start-up delay.
                        ProofOutcome::Unwritable => std::thread::sleep(STARTUP_RESYNC_DELAY),
                        ProofOutcome::Unregistered => *watched_dir = false,
                        ProofOutcome::Stopped => return false,
                    }
                    true
                };
                if !prove(&mut watched_dir) {
                    return;
                }
                // A child may have disappeared and returned while the native stream
                // started. Re-register its current path before trusting the index. A
                // verification request is answered by the reconcile below.
                // Drain every queued signal; the startup reconcile covers all of them.
                let startup_signals: Vec<SupervisorSignal> = rearm_rx.try_iter().collect();
                let changed_during_startup = startup_signals.iter().any(|signal| {
                    matches!(signal, SupervisorSignal::Root(signal) if signal.root_removed || signal.tickets_removed)
                }) || identity_before_watch != watched_identity
                    || watched_identity != watched_directory_identity(&watch_dir);
                let missing_during_startup = !watched_dir;
                if changed_during_startup || missing_during_startup {
                    let mut slot = started.lock_or_recover();
                    if slot.stopped {
                        return;
                    }
                    let Some(watcher) = slot.watcher.as_mut() else {
                        return;
                    };
                    if watched_dir {
                        // HS2-536K1P: unwatching a path no longer watched fails harmlessly.
                        if let Err(error) = watcher.unwatch(&watch_dir) {
                            tracing::debug!(%error, "store watcher could not unwatch a directory");
                        }
                        watched_dir = false;
                    }
                    if root_watched && watch_dir != store_root {
                        // HS2-536K1P: unwatching a path no longer watched fails harmlessly.
                        if let Err(error) = watcher.unwatch(&store_root) {
                            tracing::debug!(%error, "store watcher could not unwatch a directory");
                        }
                        root_watched = false;
                    }
                    if store_root.is_dir() && watch_dir != store_root {
                        root_watched = watcher
                            .watch(&store_root, RecursiveMode::NonRecursive)
                            .is_ok();
                    }
                    if watch_dir.is_dir() {
                        watched_dir = watcher.watch(&watch_dir, RecursiveMode::Recursive).is_ok();
                        if watch_dir == store_root {
                            root_watched = watched_dir;
                        }
                    }
                    drop(slot);
                    if watched_dir && !prove(&mut watched_dir) {
                        return;
                    }
                }
                // The native stream is proven: retire the bridge and re-check once more.
                retire_bridge();
                if watched_dir {
                    request_resync(&tickets_dir, REARM_RESYNC);
                } else {
                    resync.freshness.set_live(false);
                }
                while let Ok(signal) = rearm_rx.recv() {
                    let signal = match signal {
                        SupervisorSignal::Root(signal) => signal,
                        SupervisorSignal::Verify => {
                            // HS2-P702Y8: prove the stream current. A probe answered at once
                            // means every earlier write is queued; the marker reports that
                            // once applied. An overdue probe engages the bridge and a full
                            // reconcile, which keeps the index fresh until the stream catches
                            // up and is proven again.
                            let outcome = if watched_dir {
                                prove_registration()
                            } else {
                                ProofOutcome::Unwritable
                            };
                            let bridged = retire_bridge();
                            match outcome {
                                ProofOutcome::Stopped => return,
                                ProofOutcome::Unregistered => {
                                    watched_dir = false;
                                    if watch_dir == store_root {
                                        root_watched = false;
                                    }
                                    resync.freshness.set_live(false);
                                }
                                ProofOutcome::Proven | ProofOutcome::Unwritable => {}
                            }
                            if bridged {
                                request_resync(&tickets_dir, REARM_RESYNC);
                            } else {
                                request_resync(&tickets_dir, VERIFIED_MARKER);
                            }
                            continue;
                        }
                    };
                    // The signal can also describe a path that vanished before the callback
                    // observed a Remove event. Do not leave a stale index live while a native
                    // watch or unwatch waits on the platform run loop.
                    if signal.root_removed
                        || signal.tickets_removed
                        || !store_root.is_dir()
                        || !watch_dir.is_dir()
                    {
                        resync.freshness.set_live(false);
                    }
                    // HS2-P702Y8: a re-registration can block for minutes in a backlogged
                    // fseventsd. Bridge the store before it, so writes after the store's
                    // return are indexed meanwhile.
                    if watch_dir.is_dir()
                        && (!watched_dir || signal.root_removed || signal.tickets_removed)
                    {
                        engage_bridge();
                    }
                    let mut slot = started.lock_or_recover();
                    if slot.stopped {
                        return;
                    }
                    let Some(watcher) = slot.watcher.as_mut() else {
                        return;
                    };
                    if signal.root_removed || !store_root.is_dir() {
                        if watched_dir {
                            // HS2-536K1P: unwatching a path no longer watched fails harmlessly.
                            if let Err(error) = watcher.unwatch(&watch_dir) {
                                tracing::debug!(%error, "store watcher could not unwatch a directory");
                            }
                            watched_dir = false;
                            if watch_dir == store_root {
                                root_watched = false;
                            }
                        }
                        if root_watched && watch_dir != store_root {
                            // HS2-536K1P: unwatching a path no longer watched fails harmlessly.
                            if let Err(error) = watcher.unwatch(&store_root) {
                                tracing::debug!(%error, "store watcher could not unwatch a directory");
                            }
                            root_watched = false;
                        }
                    } else if (signal.tickets_removed || !watch_dir.is_dir()) && watched_dir {
                        // HS2-536K1P: unwatching a path no longer watched fails harmlessly.
                        if let Err(error) = watcher.unwatch(&watch_dir) {
                            tracing::debug!(%error, "store watcher could not unwatch a directory");
                        }
                        watched_dir = false;
                    }
                    if store_root.is_dir() && !root_watched && watch_dir != store_root {
                        root_watched = watcher
                            .watch(&store_root, RecursiveMode::NonRecursive)
                            .is_ok();
                    }
                    if watch_dir.is_dir()
                        && !watched_dir
                        && watcher.watch(&watch_dir, RecursiveMode::Recursive).is_ok()
                    {
                        watched_dir = true;
                        if watch_dir == store_root {
                            root_watched = true;
                        }
                        drop(slot);
                        // HS2-190GDZ: the index goes live only through the bridge or once the
                        // new registration reports a probe; the resync covers earlier writes.
                        let outcome = prove_registration();
                        // The native stream now reports this directory: retire any bridge
                        // that covered the wait. The resync covers writes it may have missed.
                        retire_bridge();
                        match outcome {
                            ProofOutcome::Stopped => return,
                            ProofOutcome::Unregistered => {
                                watched_dir = false;
                                if watch_dir == store_root {
                                    root_watched = false;
                                }
                                resync.freshness.set_live(false);
                                continue;
                            }
                            ProofOutcome::Proven | ProofOutcome::Unwritable => {}
                        }
                        request_resync(&tickets_dir, REARM_RESYNC);
                    }
                }
            });
            HeldWatcher::Native {
                _hold: NativeWatcherHold(slot),
            }
        }
        WatcherBackend::Poll => {
            let resync = tx.clone();
            let mut watcher = notify::PollWatcher::new(
                move |res| {
                    tx.send(res);
                },
                notify::Config::default().with_poll_interval(Duration::from_millis(250)),
            )?;
            watcher.watch(&tickets_dir, RecursiveMode::Recursive)?;
            // The poller is scanning: re-check writes made before it started, then go live.
            resync.send(Ok(resync_event(&tickets_dir, LIVE_RESYNC)));
            HeldWatcher::Poll { _watcher: watcher }
        }
    };
    Ok(WatchHandle { _watcher: watcher })
}

/// Stops trusting misses after a possible store replacement (HS2-R6FZ54). While the bridge
/// polls the store it also queues a full reconcile, so the index goes live again through
/// the bridge even while the supervisor is still proving a lagging stream and cannot
/// handle the signal (HS2-P702Y8).
#[derive(Clone)]
struct RootInvalidation {
    tx: QueuedSender,
    bridge_held: Arc<std::sync::atomic::AtomicBool>,
    tickets: std::path::PathBuf,
}

impl RootInvalidation {
    fn invalidate(&self) {
        self.tx.freshness.set_live(false);
        if self.bridge_held.load(Ordering::SeqCst) && self.tickets.is_dir() {
            self.tx.send(Ok(resync_event(&self.tickets, REARM_RESYNC)));
        }
    }
}

/// A watcher-event sender that counts each queued event as a pending reconcile on the
/// store's [`hotsheet_index::IndexFreshness`] until the watch loop applies it.
#[derive(Clone)]
pub(crate) struct QueuedSender {
    pub(crate) tx: std::sync::mpsc::Sender<notify::Result<notify::Event>>,
    pub(crate) freshness: Arc<hotsheet_index::IndexFreshness>,
}

impl QueuedSender {
    pub(crate) fn send(&self, event: notify::Result<notify::Event>) {
        self.freshness.event_queued();
        if self.tx.send(event).is_err() {
            // The loop is gone; nothing will apply it.
            self.freshness.events_applied(1);
        }
    }
}

/// The synthetic event asking the watch loop to re-check every ticket file under `dir`.
fn resync_event(dir: &FsPath, info: &str) -> notify::Event {
    notify::Event::new(notify::EventKind::Other)
        .add_path(dir.to_path_buf())
        .set_info(info)
}

pub(crate) fn repository_change_event(checkout_id: &str) -> ChangeEvent {
    ChangeEvent {
        live: None,
        cursor: None,
        store: checkout_id.to_string(),
        kind: "repository_changed".to_string(),
        id: checkout_id.to_string(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    }
}

/// Tell clients that a checkout's ticket group registry changed on disk (HS2-70JS8B): an entry
/// written by this server, by the CLI, or by a pull (`.hotsheet2/groups/`), or the machine-local
/// overlay of groups another clone added (`.hotsheet2/groups-remote.json`). A rename changes no
/// ticket, so without this other open clients kept the old name. Carries no names or paths.
pub(crate) fn group_registry_change_event(checkout_id: &str) -> ChangeEvent {
    ChangeEvent {
        live: None,
        cursor: None,
        store: checkout_id.to_string(),
        kind: "group_registry_changed".to_string(),
        id: checkout_id.to_string(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    }
}

/// The group registry's on-disk state: each entry's and the overlay's name, length, and
/// modification time. Cheap (one directory listing), so it is compared only after events.
pub(crate) fn group_registry_fingerprint(root: &FsPath) -> Vec<(String, u64, Option<SystemTime>)> {
    let stat = |path: &FsPath| {
        std::fs::metadata(path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()))
    };
    let mut entries: Vec<(String, u64, Option<SystemTime>)> =
        std::fs::read_dir(root.join(hotsheet_ticketing::groups::GROUP_REGISTRY_DIR))
            .map(|dir| {
                dir.filter_map(Result::ok)
                    .filter(|entry| !is_staging_file(&entry.file_name()))
                    .filter_map(|entry| {
                        let (len, modified) = stat(&entry.path())?;
                        Some((
                            entry.file_name().to_string_lossy().into_owned(),
                            len,
                            modified,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
    entries.sort();
    if let Some((len, modified)) =
        stat(&root.join(hotsheet_ticketing::groups::git_sync::GROUP_REMOTE_OVERLAY_FILE))
    {
        entries.push(("\0overlay".to_string(), len, modified));
    }
    entries
}

/// Whether a filesystem event touches the group registry or its remote overlay. Checked before the
/// Git-status filter, which skips the ignored overlay.
fn touches_group_registry(root: &FsPath, result: &hotsheet_jobs::watch::Delivery) -> bool {
    let Ok(event) = result else {
        return false;
    };
    let registry = path_spellings(&root.join(hotsheet_ticketing::groups::GROUP_REGISTRY_DIR));
    let overlay =
        path_spellings(&root.join(hotsheet_ticketing::groups::git_sync::GROUP_REMOTE_OVERLAY_FILE));
    event.paths.iter().any(|path| {
        registry.iter().any(|dir| path.starts_with(dir)) || overlay.iter().any(|file| path == file)
    })
}

/// Announce a group registry change when its fingerprint moved since the last observation.
fn announce_group_registry_change(
    root: &FsPath,
    registries: &RegistryObservation,
    checkout_id: &str,
    events: &broadcast::Sender<ChangeEvent>,
    event_log: &Arc<Mutex<EventLog>>,
) {
    registries.announce_if_moved(
        ObservedRegistry::Groups,
        root,
        checkout_id,
        events,
        event_log,
    );
}

/// A hidden file in a registry directory: the ticketing crate's atomic writes stage each entry
/// as `.<name>.<pid>.<n>.tmp` beside it. Never a registry entry, so a listing taken mid-write
/// must not count as its own state (HS2-D4QM8V).
fn is_staging_file(name: &std::ffi::OsStr) -> bool {
    name.as_encoded_bytes().first() == Some(&b'.')
}

/// A registry listing: each file's name, length, and modification time.
type RegistryFingerprint = Vec<(String, u64, Option<SystemTime>)>;

/// The checkout registries a [`RegistryObservation`] covers.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ObservedRegistry {
    /// `.hotsheet2/groups/` and the remote-group overlay: `group_registry_changed`.
    Groups,
    /// `.hotsheet2/milestones/`: `milestones_changed`.
    Milestones,
}

/// One registry's last observed listing.
#[derive(Debug)]
struct ObservedListing {
    listing: RegistryFingerprint,
    /// HS2-F8SHC8: a starting monitor's prime took this listing and nobody announced it. A
    /// hosted write can land between the monitor's registration and its prime, which runs on
    /// the monitor's thread after a first Git-status read; the prime then absorbs the write, and
    /// its route, comparing afterwards, found no move. A hosted write therefore still announces
    /// a primed listing once.
    primed: bool,
}

#[derive(Debug, Default)]
struct RegistryBaselines {
    groups: Option<ObservedListing>,
    milestones: Option<ObservedListing>,
}

/// HS2-D4QM8V: one registry observation per checkout, shared by this server's registry writes
/// and the checkout's repository monitor, like the settings watch (HS2-WSZ6HY). Each side
/// reads the listing and compares it with the last observed one under the same lock and
/// announces only a move, so a hosted write is announced once: by its route, or by the
/// monitor when it handled the file event first. Edits by other processes and pulls still
/// move the listing and are announced by the monitor. A listing only a monitor's prime
/// observed is still announced by the next hosted write (HS2-F8SHC8).
#[derive(Clone, Debug, Default)]
pub(crate) struct RegistryObservation(Arc<Mutex<RegistryBaselines>>);

impl RegistryObservation {
    /// Take the current listings as observed without announcing them. A monitor starts with
    /// this; a listing already observed (by a hosted write, or an earlier monitor of the same
    /// checkout) is kept.
    fn prime(&self, root: &FsPath) {
        let mut baselines = self.0.lock_or_recover();
        if baselines.groups.is_none() {
            baselines.groups = Some(ObservedListing {
                listing: group_registry_fingerprint(root),
                primed: true,
            });
        }
        if baselines.milestones.is_none() {
            baselines.milestones = Some(ObservedListing {
                listing: milestone_registry_fingerprint(root),
                primed: true,
            });
        }
    }

    /// The monitor's comparison: announce `registry`'s change event for `checkout_id` when its
    /// listing at `root` moved since the last observation (or none was taken yet). Returns
    /// whether it announced.
    pub(crate) fn announce_if_moved(
        &self,
        registry: ObservedRegistry,
        root: &FsPath,
        checkout_id: &str,
        events: &broadcast::Sender<ChangeEvent>,
        event_log: &Arc<Mutex<EventLog>>,
    ) -> bool {
        self.announce(registry, root, checkout_id, events, event_log, false)
    }

    /// A hosted write's comparison, after the write: like [`Self::announce_if_moved`], and also
    /// announces a listing that only a monitor's prime observed, which may hold this very write
    /// (HS2-F8SHC8). Returns whether it announced.
    pub(crate) fn announce_hosted_write(
        &self,
        registry: ObservedRegistry,
        root: &FsPath,
        checkout_id: &str,
        events: &broadcast::Sender<ChangeEvent>,
        event_log: &Arc<Mutex<EventLog>>,
    ) -> bool {
        self.announce(registry, root, checkout_id, events, event_log, true)
    }

    fn announce(
        &self,
        registry: ObservedRegistry,
        root: &FsPath,
        checkout_id: &str,
        events: &broadcast::Sender<ChangeEvent>,
        event_log: &Arc<Mutex<EventLog>>,
        hosted: bool,
    ) -> bool {
        let mut baselines = self.0.lock_or_recover();
        let (seen, next, event) = match registry {
            ObservedRegistry::Groups => (
                &mut baselines.groups,
                group_registry_fingerprint(root),
                group_registry_change_event(checkout_id),
            ),
            ObservedRegistry::Milestones => (
                &mut baselines.milestones,
                milestone_registry_fingerprint(root),
                milestones_change_event(checkout_id),
            ),
        };
        if seen
            .as_ref()
            .is_some_and(|seen| seen.listing == next && !(hosted && seen.primed))
        {
            return false;
        }
        *seen = Some(ObservedListing {
            listing: next,
            primed: false,
        });
        // Still under the lock: whichever observer stored the listing is the one announcing it.
        emit_change(event_log, events, event);
        true
    }
}

/// The checkout's milestone registry, project time zone or roll-up thresholds changed.
pub(crate) const MILESTONES_CHANGE_KIND: &str = "milestones_changed";

/// Tell clients to read the checkout's milestone registry and roll-ups again. Registry writes
/// and changes to effective shared settings use the same event. Carries no values or paths.
pub(crate) fn milestones_change_event(checkout_id: &str) -> ChangeEvent {
    ChangeEvent {
        live: None,
        cursor: None,
        store: checkout_id.to_string(),
        kind: MILESTONES_CHANGE_KIND.to_string(),
        id: checkout_id.to_string(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    }
}

/// The checkout's automation rules, its built-in rules' switches (HS2-FK6PBA) or its Group new
/// tickets switch changed (HS2-PV2F9H).
pub(crate) const AUTOMATION_CHANGE_KIND: &str = "automation_changed";

/// Tell clients showing Settings › Automation to read the rules and the Group new tickets switch
/// again (HS2-PV2F9H, docs/39 §39.4). Carries no values or paths.
pub(crate) fn automation_change_event(checkout_id: &str) -> ChangeEvent {
    ChangeEvent {
        kind: AUTOMATION_CHANGE_KIND.to_string(),
        ..milestones_change_event(checkout_id)
    }
}

/// The effective automation settings, compared as stored values (HS2-PV2F9H).
#[derive(Default, PartialEq, Eq)]
struct AutomationSettingsSnapshot {
    rules: Option<serde_json::Value>,
    /// The enabled built-in rules (HS2-FK6PBA).
    built_ins: Option<serde_json::Value>,
    auto_group: Option<serde_json::Value>,
}

impl AutomationSettingsSnapshot {
    fn read(settings: &hotsheet_ticketing::Settings) -> Self {
        let value = |key: &str| settings.get_effective(key).ok().flatten();
        Self {
            rules: value(hotsheet_ticketing::automation::SETTING),
            built_ins: value(hotsheet_ticketing::automation_built_ins::SETTING),
            auto_group: value(hotsheet_ticketing::AUTO_GROUP_NEW_TICKETS_SETTING),
        }
    }
}

#[derive(Default, PartialEq, Eq)]
struct MilestoneSettingsSnapshot {
    zone: Option<String>,
    thresholds: RollupThresholds,
    work_focus: Option<Vec<String>>,
}

impl MilestoneSettingsSnapshot {
    fn read(settings: &hotsheet_ticketing::Settings) -> Self {
        let Ok(mut shared) = settings.map(hotsheet_ticketing::Scope::Shared) else {
            return Self::default();
        };
        Self {
            zone: Some(time_zone_from_value(shared.get(TIME_ZONE_SETTING)).name),
            thresholds: milestone_rollup_thresholds_from_value(shared.remove(THRESHOLDS_SETTING))
                .unwrap_or_default(),
            // Read from the same shared snapshot as the other milestone settings.
            // Registry changes already have their own event (HS2-T5E0XX).
            work_focus: shared
                .remove(hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING)
                .map_or(Some(Vec::new()), |value| {
                    serde_json::from_value::<Vec<String>>(value).ok()
                })
                .map(|mut ids| {
                    // Duplicates are invalid, so retain them to wake followers when an
                    // edited settings file changes a valid selection into an invalid one.
                    ids.sort();
                    ids
                }),
        }
    }
}

/// One effective settings observation per checkout (HS2-WSZ6HY, HS2-ZAF8AV). Hosted writes
/// and filesystem watches compare a single shared snapshot under the same lock. It also covers
/// the automation settings (HS2-PV2F9H), announced with their own event.
pub(crate) struct CheckoutMilestoneSettingsWatch {
    settings: hotsheet_ticketing::Settings,
    paths: Vec<std::path::PathBuf>,
    seen: Mutex<MilestoneSettingsSnapshot>,
    automation: Mutex<AutomationSettingsSnapshot>,
    checkout_id: String,
    events: broadcast::Sender<ChangeEvent>,
    event_log: Arc<Mutex<EventLog>>,
}

impl CheckoutMilestoneSettingsWatch {
    fn new(
        checkout: &hotsheet_ticketing::checkouts::Checkout,
        events: broadcast::Sender<ChangeEvent>,
        event_log: Arc<Mutex<EventLog>>,
    ) -> Self {
        let settings = checkout.settings();
        let seen = MilestoneSettingsSnapshot::read(&settings);
        let automation = AutomationSettingsSnapshot::read(&settings);
        Self {
            automation: Mutex::new(automation),
            settings,
            paths: path_spellings(FsPath::new(&checkout.root))
                .iter()
                .map(|root| root.join(".hotsheet2/settings.json"))
                .collect(),
            seen: Mutex::new(seen),
            checkout_id: checkout.id.clone(),
            events,
            event_log,
        }
    }

    fn touches(&self, delivery: &hotsheet_jobs::watch::Delivery) -> bool {
        let Ok(event) = delivery else { return true };
        event.need_rescan()
            || event.paths.is_empty()
            || event.paths.iter().any(|changed| {
                self.paths
                    .iter()
                    .any(|file| changed == file || file.parent() == Some(changed.as_path()))
            })
    }

    pub(crate) fn refresh(&self) {
        let mut seen = self.seen.lock_or_recover();
        let mut next = MilestoneSettingsSnapshot::read(&self.settings);
        // Keep the last readable zone if the file is temporarily unreadable. The roll-up
        // reader uses default thresholds when the shared file or the setting is invalid.
        if next.zone.is_none() {
            next.zone.clone_from(&seen.zone);
        }
        if next != *seen {
            *seen = next;
            emit_change(
                &self.event_log,
                &self.events,
                milestones_change_event(&self.checkout_id),
            );
        }
        drop(seen);
        let mut automation = self.automation.lock_or_recover();
        let next = AutomationSettingsSnapshot::read(&self.settings);
        if next != *automation {
            *automation = next;
            emit_change(
                &self.event_log,
                &self.events,
                automation_change_event(&self.checkout_id),
            );
        }
    }
}

/// The milestone registry's on-disk state: each file's name, length, and modification time.
pub(crate) fn milestone_registry_fingerprint(
    root: &FsPath,
) -> Vec<(String, u64, Option<SystemTime>)> {
    let mut entries: Vec<(String, u64, Option<SystemTime>)> =
        std::fs::read_dir(root.join(hotsheet_ticketing::milestones::MILESTONE_REGISTRY_DIR))
            .map(|dir| {
                dir.filter_map(Result::ok)
                    .filter(|entry| !is_staging_file(&entry.file_name()))
                    .filter_map(|entry| {
                        let meta = std::fs::metadata(entry.path()).ok()?;
                        Some((
                            entry.file_name().to_string_lossy().into_owned(),
                            meta.len(),
                            meta.modified().ok(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
    entries.sort();
    entries
}

/// Whether a filesystem event touches the milestone registry directory.
fn touches_milestone_registry(root: &FsPath, result: &hotsheet_jobs::watch::Delivery) -> bool {
    let Ok(event) = result else {
        return false;
    };
    let registry =
        path_spellings(&root.join(hotsheet_ticketing::milestones::MILESTONE_REGISTRY_DIR));
    event
        .paths
        .iter()
        .any(|path| registry.iter().any(|dir| path.starts_with(dir)))
}

/// Announce `milestones_changed` when the milestone registry's fingerprint moved since the
/// last observation.
fn announce_milestones_change(
    root: &FsPath,
    registries: &RegistryObservation,
    checkout_id: &str,
    events: &broadcast::Sender<ChangeEvent>,
    event_log: &Arc<Mutex<EventLog>>,
) {
    registries.announce_if_moved(
        ObservedRegistry::Milestones,
        root,
        checkout_id,
        events,
        event_log,
    );
}

/// Monitor a checkout for working-tree, index, commit, and upstream changes. Setup always
/// happens off the request path. Native filesystem events trigger a Git status fingerprint,
/// and only a changed fingerprint is announced, so ignored build output never reaches
/// clients. Clients receive invalidations through WebSocket/long-poll and never simple-poll.
pub(crate) fn spawn_repository_watcher(
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    events: broadcast::Sender<ChangeEvent>,
    event_log: Arc<Mutex<EventLog>>,
    has_repository: bool,
    milestone_settings: Option<Arc<CheckoutMilestoneSettingsWatch>>,
    registries: RegistryObservation,
) -> anyhow::Result<RepositoryWatchHandle> {
    // Native events on every platform (HS2-4S9ENS): a second FSEvents stream works in-process
    // (HS2-P3SSGR), so macOS no longer runs `git status` on a timer. The Git-status poller is
    // the fallback when a native watcher cannot start.
    let milestone_settings = milestone_settings.unwrap_or_else(|| {
        Arc::new(CheckoutMilestoneSettingsWatch::new(
            checkout,
            events.clone(),
            event_log.clone(),
        ))
    });
    spawn_repository_monitor(
        checkout.root.clone().into(),
        checkout.id.clone(),
        RepositoryMonitorSignals {
            events,
            event_log,
            milestone_settings: Some(milestone_settings),
            registries,
            catch_up: RepositoryCatchUp::default(),
            probe: Arc::default(),
        },
        has_repository,
        if has_repository {
            run_native_repository_monitor
        } else {
            run_folder_milestone_settings_monitor
        },
    )
}

/// Folder checkouts have milestone settings too (HS2-ZAF8AV). Observe creation/replacement
/// of the settings directory and atomic settings file writes. The repository and registry
/// monitors belong to Git checkouts.
fn run_folder_milestone_settings_monitor(
    root: std::path::PathBuf,
    _checkout_id: String,
    signals: RepositoryMonitorSignals,
    stop: std::sync::mpsc::Receiver<()>,
) {
    run_folder_milestone_settings_monitor_with(
        root,
        signals,
        stop,
        cfg!(windows),
        Box::new(hotsheet_jobs::watch::PathWatcher::start),
    );
}

fn run_folder_milestone_settings_monitor_with(
    root: std::path::PathBuf,
    signals: RepositoryMonitorSignals,
    stop: std::sync::mpsc::Receiver<()>,
    recursive_root: bool,
    start_stream: hotsheet_jobs::watch::StartStream,
) {
    use hotsheet_jobs::watch::{
        BackgroundWatcher,
        RecursiveMode::{NonRecursive, Recursive},
        WatchStatus,
    };
    use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};

    let Some(settings) = signals.milestone_settings else {
        return;
    };
    let directory = root.join(".hotsheet2");
    // HS2-X7GSRS: Windows denies a checkout rename while a descendant directory handle is
    // open, even with delete sharing. A recursive native root watch uses one root handle
    // and observes settings creation/replacement and writes without opening the descendant.
    // Other platforms keep the nonrecursive root and rearm the settings-directory watch.
    let identity = || {
        (!recursive_root && directory.is_dir())
            .then(|| watched_directory_identity(&directory))
            .flatten()
    };
    let mut watched = identity();
    let mut paths = vec![(
        root.as_path(),
        if recursive_root {
            Recursive
        } else {
            NonRecursive
        },
    )];
    if watched.is_some() {
        paths.push((directory.as_path(), NonRecursive));
    }
    let (wake, events) = mpsc::channel();
    let status = wake.clone();
    let incoming = Arc::clone(&settings);
    let probe = signals.probe;
    let delivery_probe = Arc::clone(&probe);
    let status_probe = Arc::clone(&probe);
    let watcher = BackgroundWatcher::start_with(
        &paths,
        move |delivery| {
            delivery_probe.delivered.fetch_add(1, Ordering::Relaxed);
            if incoming.touches(&delivery) {
                #[cfg(test)]
                delivery_probe.folder_wakes.enqueue("delivery");
                let _ = wake.send(()); // the receiver may be gone; nothing to tell
            }
        },
        move |watch_status| {
            #[cfg(test)]
            status_probe.folder_wakes.enqueue(match watch_status {
                WatchStatus::Live => "live",
                WatchStatus::Refused => "refused",
            });
            if watch_status == WatchStatus::Live {
                status_probe.streams.fetch_add(1, Ordering::SeqCst);
            }
            let _ = status.send(()); // the receiver may be gone; nothing to tell
        },
        start_stream,
    );
    // While the platform watcher is starting or recovering, recheck local settings at the
    // same bounded cadence used by other filesystem observers. A live idle stream does no reads.
    while stop.try_recv() == Err(TryRecvError::Empty) {
        let received = events.recv_timeout(Duration::from_secs(1));
        match received {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) if !watcher.is_live() => {}
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let next = identity();
        if next != watched {
            #[cfg(test)]
            probe
                .folder_wakes
                .record(format!("identity {watched:?} -> {next:?}"));
            let removed = watched.map(|_| directory.as_path());
            let added = next.map(|_| (directory.as_path(), NonRecursive));
            watcher.change(removed.as_slice(), added.as_slice());
            watched = next;
        }
        settings.refresh();
        if watcher.is_live() {
            probe.reads.fetch_add(1, Ordering::SeqCst);
        } else {
            probe.bridge_reads.fetch_add(1, Ordering::SeqCst);
        }
        #[cfg(test)]
        if received.is_ok() {
            probe.folder_wakes.finish();
        }
    }
}

pub(crate) struct RepositoryMonitorSignals {
    pub(crate) events: broadcast::Sender<ChangeEvent>,
    pub(crate) event_log: Arc<Mutex<EventLog>>,
    pub(crate) milestone_settings: Option<Arc<CheckoutMilestoneSettingsWatch>>,
    /// HS2-D4QM8V: the registry listings shared with this server's registry writes.
    pub(crate) registries: RegistryObservation,
    /// HS2-GMYHNT: how the handle asks the monitor to compare once more.
    pub(crate) catch_up: RepositoryCatchUp,
    /// HS2-DM0ES8: the native monitor's counters, shared with its handle.
    pub(crate) probe: Arc<RepositoryMonitorProbe>,
}

/// One checkout monitor's loop: runs on its own thread until the stop channel fires.
type RepositoryMonitor =
    fn(std::path::PathBuf, String, RepositoryMonitorSignals, std::sync::mpsc::Receiver<()>);

fn spawn_repository_monitor(
    root: std::path::PathBuf,
    checkout_id: String,
    signals: RepositoryMonitorSignals,
    watches_git: bool,
    monitor: RepositoryMonitor,
) -> anyhow::Result<RepositoryWatchHandle> {
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    let milestone_settings = signals.milestone_settings.clone();
    let registries = signals.registries.clone();
    let catch_up = signals.catch_up.clone();
    #[cfg(all(test, any(target_os = "linux", windows)))]
    let probe = signals.probe.clone();
    std::thread::Builder::new()
        .name(format!("hotsheet-repository-{checkout_id}"))
        .spawn(move || monitor(root, checkout_id, signals, stop_rx))?;
    Ok(RepositoryWatchHandle {
        stop: stop_tx,
        watches_git,
        milestone_settings,
        registries,
        catch_up,
        #[cfg(all(test, any(target_os = "linux", windows)))]
        probe,
    })
}

/// How long filesystem events must pause before the checkout's Git status is re-read.
const REPOSITORY_EVENT_QUIET: Duration = Duration::from_millis(175);
/// The most often a checkout's Git status is re-read while events keep arriving (a build or
/// checkout in progress); matches the old poller's fastest rate, so a busy checkout costs no
/// more than before and an idle one costs nothing.
const REPOSITORY_FINGERPRINT_INTERVAL: Duration = Duration::from_millis(750);
/// A continuous event stream still gets its status re-read this often.
const REPOSITORY_MAX_EVENT_LATENCY: Duration = Duration::from_secs(1);

/// Decides when filesystem events warrant re-reading a checkout's Git status: after a pause in
/// the events, or periodically during a continuous stream, never more often than
/// [`REPOSITORY_FINGERPRINT_INTERVAL`].
#[derive(Debug)]
struct RepositoryRefreshGate {
    first_event: Option<Instant>,
    last_event: Option<Instant>,
    last_fingerprint: Option<Instant>,
}

impl RepositoryRefreshGate {
    fn new() -> Self {
        Self {
            first_event: None,
            last_event: None,
            last_fingerprint: None,
        }
    }

    fn note_event(&mut self, now: Instant) {
        self.first_event.get_or_insert(now);
        self.last_event = Some(now);
    }

    fn due(&self, now: Instant) -> bool {
        let (Some(first), Some(last)) = (self.first_event, self.last_event) else {
            return false;
        };
        let settled = now.duration_since(last) >= REPOSITORY_EVENT_QUIET
            || now.duration_since(first) >= REPOSITORY_MAX_EVENT_LATENCY;
        let rested = self
            .last_fingerprint
            .is_none_or(|at| now.duration_since(at) >= REPOSITORY_FINGERPRINT_INTERVAL);
        settled && rested
    }

    fn fingerprinted(&mut self, now: Instant) {
        self.first_event = None;
        self.last_event = None;
        self.last_fingerprint = Some(now);
    }

    /// How long the monitor may block waiting for the next event.
    fn wait(&self, now: Instant) -> Duration {
        let Some(first) = self.first_event else {
            return Duration::from_millis(250);
        };
        let last = self.last_event.unwrap_or(first);
        let quiet = REPOSITORY_EVENT_QUIET.saturating_sub(now.duration_since(last));
        let latency = REPOSITORY_MAX_EVENT_LATENCY.saturating_sub(now.duration_since(first));
        let rest = self.last_fingerprint.map_or(Duration::ZERO, |at| {
            REPOSITORY_FINGERPRINT_INTERVAL.saturating_sub(now.duration_since(at))
        });
        quiet.min(latency).max(rest).max(Duration::from_millis(10))
    }
}

/// Which filesystem events can change a checkout's Git status. Paths Git ignores (as of the
/// last refresh) and Git's object and log stores are skipped; everything else, including
/// watcher errors and rescan requests, may matter. Lock files are kept: Git updates its index
/// and refs by renaming `*.lock` into place, and FSEvents may report only the lock's path.
#[derive(Debug, Default)]
struct RepositoryEventFilter {
    ignored: Vec<std::path::PathBuf>,
    git_dirs: Vec<std::path::PathBuf>,
    /// HS2-2HZN2C: the last raw `ls-files` listing, so an unchanged one costs no further Git.
    listing: Vec<u8>,
    /// HS2-2HZN2C: whether `ignored` holds only entries an ignore pattern matches, which
    /// is what makes them safe to exclude from the platform stream.
    pattern_checked: bool,
}

impl RepositoryEventFilter {
    fn load(root: &FsPath) -> Self {
        let mut filter = Self {
            git_dirs: repository_git_dirs(root),
            ..Self::default()
        };
        filter.refresh_ignored(root);
        filter
    }

    /// Re-read the ignored paths, so a build directory created after startup stops
    /// triggering status reads once Git has confirmed it ignores it.
    fn refresh_ignored(&mut self, root: &FsPath) {
        let Ok(output) = hotsheet_ticketing::git::command()
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(root)
            .args([
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ])
            .output()
        else {
            return;
        };
        if !output.status.success() || output.stdout == self.listing {
            return;
        }
        self.listing = output.stdout;
        // HS2-2HZN2C: `--directory` also lists an untracked directory whose files all happen
        // to be ignored (`.claude/` holding only `.claude/worktrees/`). No pattern ignores it,
        // so a new file in it changes the status: keep only entries a pattern matches. If Git
        // cannot answer, keep the listing (the filter's old behavior) and exclude nothing.
        let checked = pattern_ignored_entries(root, &self.listing);
        self.pattern_checked = checked.is_some();
        let entries = checked.unwrap_or_else(|| self.listing.clone());
        let bases = path_spellings(root);
        self.ignored = entries
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                String::from_utf8_lossy(entry)
                    .trim_end_matches('/')
                    .to_string()
            })
            .flat_map(|relative| {
                bases
                    .iter()
                    .map(move |base| base.join(&relative))
                    .collect::<Vec<_>>()
            })
            .collect();
    }

    fn is_relevant(&self, result: &hotsheet_jobs::watch::Delivery) -> bool {
        let Ok(event) = result else {
            return true;
        };
        if event.need_rescan() || event.paths.is_empty() {
            return true;
        }
        event.paths.iter().any(|path| self.path_is_relevant(path))
    }

    /// HS2-2HZN2C: the most specific ignored entry `path` lies in, if any (Git lists both
    /// an untracked directory holding only ignored files and the ignored directory in it).
    fn ignored_entry(&self, path: &FsPath) -> Option<&std::path::PathBuf> {
        self.ignored
            .iter()
            .filter(|ignored| path.starts_with(ignored))
            .max_by_key(|ignored| ignored.components().count())
    }

    fn path_is_relevant(&self, path: &FsPath) -> bool {
        if self.ignored_entry(path).is_some() {
            return false;
        }
        for git_dir in &self.git_dirs {
            if let Ok(inside) = path.strip_prefix(git_dir) {
                return !(inside.starts_with("objects") || inside.starts_with("logs"));
            }
        }
        true
    }
}

/// A path as given and canonicalized (macOS reports `/private/var/...` for `/var/...`).
fn path_spellings(path: &FsPath) -> Vec<std::path::PathBuf> {
    let mut spellings = vec![path.to_path_buf()];
    if let Ok(canonical) = hotsheet_sync::paths::canonicalize(path)
        && canonical != path
    {
        spellings.push(canonical);
    }
    spellings
}

/// The checkout's Git directory and common directory (distinct for a linked worktree, whose
/// HEAD, index and refs live outside the working tree), in every spelling.
fn repository_git_dirs(root: &FsPath) -> Vec<std::path::PathBuf> {
    let Ok(output) = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(root)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut dirs: Vec<std::path::PathBuf> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.is_empty())
        .flat_map(|line| path_spellings(FsPath::new(line)))
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

/// Re-read a checkout's Git status and announce it when it differs from the last read.
/// Returns whether it changed.
fn announce_repository_change(
    root: &FsPath,
    previous: &mut Option<Vec<u8>>,
    checkout_id: &str,
    events: &broadcast::Sender<ChangeEvent>,
    event_log: &Arc<Mutex<EventLog>>,
) -> Option<bool> {
    let next = git_repository_fingerprint(root)?;
    let changed = previous.as_ref().is_some_and(|prior| prior != &next);
    *previous = Some(next);
    if changed {
        emit_change(event_log, events, repository_change_event(checkout_id));
    }
    Some(changed)
}

/// HS2-2HZN2C: what a native repository monitor has done, for tests and measurements.
#[derive(Debug, Default)]
pub(crate) struct RepositoryMonitorProbe {
    /// Every delivery the platform handed the monitor.
    delivered: AtomicU64,
    /// HS2-DNVWQT: the paths of deliveries inside an excluded directory (the first 256).
    /// Rescans and coalesced events, more frequent under an `fseventsd` backlog, name no
    /// such path, so these, not `delivered`, show whether exclusion works.
    inside_excluded: Mutex<Vec<std::path::PathBuf>>,
    /// HS2-6XKF8M: the last 64 event paths the filter dropped as ignored, and the ignored set
    /// it last read, so a test that misses an announcement can say why.
    dropped_as_ignored: Mutex<std::collections::VecDeque<std::path::PathBuf>>,
    ignored: Mutex<Vec<std::path::PathBuf>>,
    /// Streams started (the first one and each replacement).
    streams: AtomicU64,
    /// HS2-3YY505: observations by the start-up bridge and by the live monitor (Git status
    /// or folder settings).
    bridge_reads: AtomicU64,
    reads: AtomicU64,
    /// HS2-0BAN5Y: bounded, test-only trace of the folder monitor's actual wake/registration order.
    #[cfg(test)]
    folder_wakes: FolderWakeDiagnostics,
    /// The directories the live stream leaves out.
    excluded: Mutex<Vec<std::path::PathBuf>>,
    /// HS2-BN9MMJ: an in-process stream that replaces the platform's, so a test does not
    /// depend on `fseventsd` timing. It applies no exclusions.
    stream: Option<hotsheet_jobs::watch::InProcessStream>,
}

#[cfg(test)]
#[derive(Debug, Default)]
struct FolderWakeDiagnostics {
    queued: AtomicU64,
    completed: AtomicU64,
    history: Mutex<std::collections::VecDeque<String>>,
}

#[cfg(test)]
impl FolderWakeDiagnostics {
    fn enqueue(&self, cause: &str) {
        // Record the status wake before exposing the Live registration count to the test.
        let count = self.queued.fetch_add(1, Ordering::SeqCst) + 1;
        self.record(format!("queued #{count} {cause}"));
    }

    fn finish(&self) {
        let count = self.completed.fetch_add(1, Ordering::SeqCst) + 1;
        self.record(format!("completed wake #{count}"));
    }

    fn record(&self, entry: String) {
        let mut history = self.history.lock_or_recover();
        if history.len() == 64 {
            history.pop_front();
        }
        history.push_back(entry);
    }

    fn drained(&self) -> bool {
        self.queued.load(Ordering::SeqCst) == self.completed.load(Ordering::SeqCst)
    }
}

impl RepositoryMonitorProbe {
    /// HS2-BN9MMJ: a probe whose monitor runs on `stream` instead of the platform's.
    #[cfg(test)]
    pub(crate) fn on_stream(stream: hotsheet_jobs::watch::InProcessStream) -> Self {
        Self {
            stream: Some(stream),
            ..Self::default()
        }
    }

    // HS2-DNVWQT: the Unix measurement and the native route tests (HS2-YVGXYA) read the
    // raw delivery count.
    #[cfg(all(test, any(unix, windows)))]
    pub(crate) fn delivered(&self) -> u64 {
        self.delivered.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn dropped_as_ignored(&self) -> Vec<std::path::PathBuf> {
        self.dropped_as_ignored
            .lock_or_recover()
            .iter()
            .cloned()
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn ignored(&self) -> Vec<std::path::PathBuf> {
        self.ignored.lock_or_recover().clone()
    }

    fn note_dropped(&self, paths: &[std::path::PathBuf]) {
        let mut dropped = self.dropped_as_ignored.lock_or_recover();
        for path in paths {
            if dropped.len() == 64 {
                dropped.pop_front();
            }
            dropped.push_back(path.clone());
        }
    }

    #[cfg(test)]
    pub(crate) fn inside_excluded(&self) -> Vec<std::path::PathBuf> {
        self.inside_excluded.lock_or_recover().clone()
    }

    #[cfg(test)]
    pub(crate) fn streams(&self) -> u64 {
        self.streams.load(Ordering::SeqCst)
    }

    /// HS2-3YY505: comparisons the start-up bridge finished (each announced any change).
    #[cfg(test)]
    pub(crate) fn bridge_reads(&self) -> u64 {
        self.bridge_reads.load(Ordering::SeqCst)
    }

    /// HS2-3YY505: comparisons the live monitor finished (each announced any change).
    #[cfg(test)]
    pub(crate) fn reads(&self) -> u64 {
        self.reads.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn excluded(&self) -> Vec<std::path::PathBuf> {
        self.excluded.lock_or_recover().clone()
    }
}

/// HS2-2HZN2C: the paths no exclusion may cover: Git directories (watched or inside the
/// working tree) and the group registry with its ignored remote overlay, in every spelling.
fn repository_protected_paths(
    root: &FsPath,
    git_dirs: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let mut protected = git_dirs.to_vec();
    protected.extend(path_spellings(
        &root.join(hotsheet_ticketing::groups::GROUP_REGISTRY_DIR),
    ));
    protected.extend(path_spellings(
        &root.join(hotsheet_ticketing::groups::git_sync::GROUP_REMOTE_OVERLAY_FILE),
    ));
    protected
}

/// HS2-2HZN2C: the ignored directories the checkout's stream should leave out, in the
/// spelling the platform reports (macOS `/private/var` for `/var`).
fn desired_repository_exclusions(
    root: &FsPath,
    filter: &RepositoryEventFilter,
    churn: &std::collections::HashMap<std::path::PathBuf, u64>,
) -> Vec<std::path::PathBuf> {
    if !filter.pattern_checked {
        return Vec::new();
    }
    let reported_root = path_spellings(root)
        .pop()
        .unwrap_or_else(|| root.to_path_buf());
    let candidates: Vec<std::path::PathBuf> = filter
        .ignored
        .iter()
        .filter(|entry| entry.starts_with(&reported_root))
        .cloned()
        .collect();
    crate::repository_watch_exclusions::select_exclusions(
        &candidates,
        &repository_protected_paths(root, &filter.git_dirs),
        churn,
        hotsheet_jobs::watch::MAX_EXCLUDED_PATHS,
        FsPath::is_dir,
    )
}

/// HS2-2HZN2C: the entries of a raw `ls-files -z` listing that one of the checkout's ignore
/// patterns matches, in the same NUL-separated form; `None` when Git cannot answer.
fn pattern_ignored_entries(root: &FsPath, listing: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    if listing.is_empty() {
        return Some(Vec::new());
    }
    let mut child = hotsheet_ticketing::git::command()
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "--stdin", "-z"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = listing.to_vec();
    // Written from its own thread so a large answer cannot fill the pipe while we write.
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().ok()?;
    let _ = writer.join(); // a panicked worker has nothing left to undo
    // Exit status 1 means that nothing matched; anything else but 0 is an error.
    match output.status.code() {
        Some(0 | 1) => Some(output.stdout),
        _ => None,
    }
}

/// Start the checkout's stream over its working tree and any Git directory outside it,
/// leaving out `excluded`. Returns the watcher and the exclusions it actually applies.
fn start_repository_stream(
    watch_root: &FsPath,
    git_dirs: &[std::path::PathBuf],
    excluded: &[std::path::PathBuf],
    tx: &std::sync::mpsc::Sender<hotsheet_jobs::watch::Delivery>,
) -> Result<(hotsheet_jobs::watch::PathWatcher, Vec<std::path::PathBuf>), hotsheet_jobs::watch::Error>
{
    use hotsheet_jobs::watch::{PathWatcher, RecursiveMode};
    // A linked worktree keeps its HEAD, index and refs outside the working tree.
    // HS2-654VBY: every directory is registered before the watcher starts once; a
    // `watch` call per directory restarted the macOS event stream each time.
    let roots = path_spellings(watch_root);
    let mut outside: Vec<&std::path::Path> = Vec::new();
    for git_dir in git_dirs {
        if roots.iter().any(|root| git_dir.starts_with(root))
            || !git_dir.is_dir()
            || outside.contains(&git_dir.as_path())
        {
            continue;
        }
        outside.push(git_dir);
    }
    let mut paths = vec![(watch_root, RecursiveMode::Recursive)];
    paths.extend(outside.iter().map(|dir| (*dir, RecursiveMode::Recursive)));
    let excluded_refs: Vec<&FsPath> = excluded.iter().map(std::path::PathBuf::as_path).collect();
    // HS2-P0EHD4: `PathWatcher` never delivers access events, so a read of a watched
    // file (Linux inotify reports each open) does not re-read the repository.
    let handler = || {
        let tx = tx.clone();
        move |result| {
            let _ = tx.send(result); // the receiver may be gone; nothing to tell
        }
    };
    let error = match PathWatcher::start_excluding(&paths, &excluded_refs, handler()) {
        Ok(watcher) => return Ok((watcher, excluded.to_vec())),
        Err(error) => error,
    };
    // One directory that cannot be watched must not cost the others: watch the working
    // tree alone, as the per-directory registration did.
    tracing::warn!(
        checkout_root = %watch_root.display(),
        %error,
        "repository watcher could not watch an outside Git directory"
    );
    match PathWatcher::start_excluding(&paths[..1], &excluded_refs, handler()) {
        Ok(watcher) => Ok((watcher, excluded.to_vec())),
        Err(_) if !excluded.is_empty() => {
            // HS2-2HZN2C: a platform that refuses the exclusions still gets a plain stream;
            // the event filter drops ignored output as before.
            PathWatcher::start(&paths[..1], handler()).map(|watcher| (watcher, Vec::new()))
        }
        Err(error) => Err(error),
    }
}

fn run_native_repository_monitor(
    root: std::path::PathBuf,
    checkout_id: String,
    signals: RepositoryMonitorSignals,
    stop: std::sync::mpsc::Receiver<()>,
) {
    let probe = Arc::clone(&signals.probe);
    run_native_repository_monitor_with(root, checkout_id, signals, stop, true, &probe);
}

/// The native repository monitor; `exclude` turns the HS2-2HZN2C source exclusions on.
pub(crate) fn run_native_repository_monitor_with(
    root: std::path::PathBuf,
    checkout_id: String,
    signals: RepositoryMonitorSignals,
    stop: std::sync::mpsc::Receiver<()>,
    exclude: bool,
    probe: &RepositoryMonitorProbe,
) {
    type Started = Result<
        (hotsheet_jobs::watch::PathWatcher, Vec<std::path::PathBuf>),
        hotsheet_jobs::watch::Error,
    >;
    let RepositoryMonitorSignals {
        events,
        event_log,
        milestone_settings,
        registries,
        catch_up,
        ..
    } = &signals;
    let mut previous = git_repository_fingerprint(&root);
    registries.prime(&root);
    let mut filter = RepositoryEventFilter::load(&root);
    // HS2-2HZN2C: events dropped as ignored, by ignored entry, ranking exclusion candidates.
    let mut churn: std::collections::HashMap<std::path::PathBuf, u64> =
        std::collections::HashMap::new();
    let wanted = if exclude {
        desired_repository_exclusions(&root, &filter, &churn)
    } else {
        Vec::new()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    // HS2-GMYHNT: a catch-up request arrives as a rescan on this channel. One sent while the
    // bridge below still runs waits here and costs one more comparison once the stream is
    // live, which follows a bridge read anyway.
    catch_up.connect(tx.clone());
    // Starting a native stream can take many seconds on a busy Mac (HS2-XAHR91), so it starts
    // on its own thread while this one keeps the old Git-status poll going as a bridge.
    let stream_git_dirs = filter.git_dirs.clone();
    let spawn_start = |excluded: Vec<std::path::PathBuf>| {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Started>();
        let watch_root = root.clone();
        let git_dirs = stream_git_dirs.clone();
        let tx = tx.clone();
        let in_process = probe.stream.clone();
        std::thread::spawn(move || {
            // If the monitor already stopped, the send fails and the watcher is dropped.
            let started = match in_process {
                Some(stream) => stream
                    .start(
                        &[(&watch_root, hotsheet_jobs::watch::RecursiveMode::Recursive)],
                        {
                            let tx = tx.clone();
                            move |result| {
                                // The repository monitor may stop while the in-process stream delivers.
                                let _ = tx.send(result);
                            }
                        },
                    )
                    .map(|watcher| (watcher, Vec::new())),
                None => start_repository_stream(&watch_root, &git_dirs, &excluded, &tx),
            };
            let _ = ready_tx.send(started); // the receiver may be gone; nothing to tell
        });
        ready_rx
    };
    let ready_rx = spawn_start(wanted);
    let (mut watcher, mut excluded) = loop {
        match ready_rx.recv_timeout(REPOSITORY_FINGERPRINT_INTERVAL) {
            Ok(Ok(started)) => break started,
            Ok(Err(error)) => {
                tracing::warn!(
                    "native repository watcher for {} failed to start ({error}); falling back to Git status",
                    root.display()
                );
                run_git_repository_monitor(root, checkout_id, signals, stop);
                return;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stop.try_recv().is_ok() {
                    return;
                }
                // The bridge compares checkout settings and registries until native events
                // can report them.
                if let Some(settings) = milestone_settings {
                    settings.refresh();
                }
                announce_group_registry_change(&root, registries, &checkout_id, events, event_log);
                announce_milestones_change(&root, registries, &checkout_id, events, event_log);
                announce_repository_change(&root, &mut previous, &checkout_id, events, event_log);
                probe.bridge_reads.fetch_add(1, Ordering::SeqCst);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    };
    probe.streams.fetch_add(1, Ordering::SeqCst);
    *probe.excluded.lock_or_recover() = excluded.clone();
    // HS2-2HZN2C: a replacement stream with new exclusions, starting while the current one
    // keeps reporting.
    let mut replacement: Option<std::sync::mpsc::Receiver<Started>> = None;
    let mut last_replacement: Option<Instant> = None;

    let mut gate = RepositoryRefreshGate::new();
    // Compare once the stream is live, covering the moments since the bridge's last read.
    gate.note_event(Instant::now());
    let mut registry_touched = true;
    let mut milestones_touched = true;
    let mut milestone_settings_touched = milestone_settings.is_some();
    loop {
        if stop.try_recv().is_ok() {
            return;
        }
        if let Some(ready) = &replacement {
            match ready.try_recv() {
                Ok(Ok((next, next_excluded))) => {
                    let old = std::mem::replace(&mut watcher, next);
                    // Stopping a stream can take seconds on a busy Mac; never on this thread.
                    std::thread::spawn(move || drop(old));
                    excluded = next_excluded;
                    probe.streams.fetch_add(1, Ordering::SeqCst);
                    *probe.excluded.lock_or_recover() = excluded.clone();
                    replacement = None;
                    last_replacement = Some(Instant::now());
                    // Read once more: a newly watched directory's changes went unreported.
                    gate.note_event(Instant::now());
                    milestone_settings_touched = milestone_settings.is_some();
                }
                Ok(Err(error)) => {
                    tracing::warn!(
                        checkout_root = %root.display(),
                        %error,
                        "repository watcher kept its stream: the replacement did not start"
                    );
                    replacement = None;
                    last_replacement = Some(Instant::now());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => replacement = None,
            }
        }
        match rx.recv_timeout(gate.wait(Instant::now())) {
            Ok(result) => {
                probe.delivered.fetch_add(1, Ordering::Relaxed);
                // HS2-GMYHNT: a platform rescan or error (events were lost), or a client's
                // catch-up request, may cover any change: settings and registries too, not
                // only Git status.
                let rescan = match &result {
                    Ok(event) => event.need_rescan(),
                    Err(_) => true,
                };
                if let Ok(event) = &result
                    && !rescan
                {
                    let excluded = probe.excluded.lock_or_recover().clone();
                    let mut inside = probe.inside_excluded.lock_or_recover();
                    for path in &event.paths {
                        if inside.len() < 256 && excluded.iter().any(|dir| path.starts_with(dir)) {
                            inside.push(path.clone());
                        }
                    }
                }
                if rescan {
                    registry_touched = true;
                    milestones_touched = true;
                    milestone_settings_touched = milestone_settings.is_some();
                    gate.note_event(Instant::now());
                    continue;
                }
                if milestone_settings
                    .as_ref()
                    .is_some_and(|settings| settings.touches(&result))
                {
                    milestone_settings_touched = true;
                    gate.note_event(Instant::now());
                }
                if touches_group_registry(&root, &result) {
                    registry_touched = true;
                    gate.note_event(Instant::now());
                } else if touches_milestone_registry(&root, &result) {
                    // Committed files, so Git status would notice them too; the registry
                    // event is its own announcement (HS2-9PYNCN).
                    milestones_touched = true;
                    gate.note_event(Instant::now());
                } else if filter.is_relevant(&result) {
                    gate.note_event(Instant::now());
                } else if let Ok(event) = &result {
                    probe.note_dropped(&event.paths);
                    if exclude {
                        for path in &event.paths {
                            if let Some(entry) = filter.ignored_entry(path) {
                                *churn.entry(entry.clone()).or_default() += 1;
                            }
                        }
                    }
                }
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        if !gate.due(now) {
            continue;
        }
        gate.fingerprinted(now);
        if std::mem::take(&mut milestone_settings_touched)
            && let Some(settings) = milestone_settings
        {
            settings.refresh();
        }
        if std::mem::take(&mut registry_touched) {
            announce_group_registry_change(&root, registries, &checkout_id, events, event_log);
        }
        if std::mem::take(&mut milestones_touched) {
            announce_milestones_change(&root, registries, &checkout_id, events, event_log);
        }
        announce_repository_change(&root, &mut previous, &checkout_id, events, event_log);
        probe.reads.fetch_add(1, Ordering::SeqCst);
        // Events without a status change are usually new ignored output; a status change may
        // be a `.gitignore` edit or a forced add that stops Git ignoring a directory. Either
        // way, learn the ignored set again (HS2-2HZN2C; before, only the first case).
        filter.refresh_ignored(&root);
        (*probe.ignored.lock_or_recover()).clone_from(&filter.ignored);
        if exclude && replacement.is_none() {
            let desired = desired_repository_exclusions(&root, &filter, &churn);
            let still_ignored =
                |path: &FsPath| filter.ignored.iter().any(|entry| entry == path) || !path.exists();
            if crate::repository_watch_exclusions::replacement_due(
                &excluded,
                &desired,
                still_ignored,
                last_replacement,
                now,
            ) {
                replacement = Some(spawn_start(desired));
            }
        }
    }
}

fn git_repository_fingerprint(root: &FsPath) -> Option<Vec<u8>> {
    let output = hotsheet_ticketing::git::command()
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=false"])
        .args([
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
            "-z",
        ])
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

fn run_git_repository_monitor(
    root: std::path::PathBuf,
    checkout_id: String,
    signals: RepositoryMonitorSignals,
    stop: std::sync::mpsc::Receiver<()>,
) {
    // Git applies ignore rules before enumerating untracked paths, so target/, node_modules/,
    // and similar ignored trees do not participate in either startup or steady-state work.
    let mut previous = git_repository_fingerprint(&root);
    let RepositoryMonitorSignals {
        events,
        event_log,
        milestone_settings,
        registries,
        ..
    } = signals;
    registries.prime(&root);
    let mut unchanged_rounds = 0_u8;
    loop {
        let interval = if unchanged_rounds < 12 {
            Duration::from_millis(750)
        } else {
            Duration::from_secs(2)
        };
        if stop.recv_timeout(interval).is_ok() {
            return;
        }
        // Without native events, the registry listings are compared on the same cadence
        // (HS2-70JS8B, HS2-9PYNCN).
        if let Some(settings) = &milestone_settings {
            settings.refresh();
        }
        announce_group_registry_change(&root, &registries, &checkout_id, &events, &event_log);
        announce_milestones_change(&root, &registries, &checkout_id, &events, &event_log);
        let Some(next) = git_repository_fingerprint(&root) else {
            continue;
        };
        let changed = previous.as_ref().is_some_and(|prior| prior != &next);
        previous = Some(next);
        if changed {
            unchanged_rounds = 0;
            emit_change(&event_log, &events, repository_change_event(&checkout_id));
        } else {
            unchanged_rounds = unchanged_rounds.saturating_add(1);
        }
    }
}

pub(crate) fn watch_loop(
    rx: std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
    target: WatchTarget,
) {
    use std::sync::mpsc::RecvTimeoutError;

    let freshness = target.entry.freshness.clone();
    let mut retry_delay = INDEX_REPAIR_RETRY_MIN;
    let mut shard_rechecks = ShardRechecks::default();
    loop {
        // Retry queued index repairs on a bounded backoff so a store with no further
        // writes (and a missed watcher echo) still converges (HS2-5BAEX9). This is a
        // local timer over in-memory state; it issues no network requests. A pending
        // one-shot shard re-read (HS2-ZER3MA) may end the wait earlier.
        let repair_at = Instant::now() + retry_delay;
        let received = loop {
            let deadline = shard_rechecks
                .next_due()
                .map_or(repair_at, |due| due.min(repair_at));
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(first) => break Ok(first),
                Err(RecvTimeoutError::Timeout) => {
                    if apply_due_shard_rechecks(&target, &mut shard_rechecks, Instant::now()) {
                        regenerate_target_worklists(&target);
                    }
                    if Instant::now() >= repair_at {
                        break Err(RecvTimeoutError::Timeout);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(RecvTimeoutError::Disconnected);
                }
            }
        };
        let first = match received {
            Ok(first) => first,
            Err(RecvTimeoutError::Timeout) => {
                if target.index_repairs.has_pending(&target.store_id) {
                    let still = target.index_repairs.repair(&target.entry, &target.store_id);
                    retry_delay = next_index_repair_delay(retry_delay, still);
                    if !still {
                        regenerate_target_worklists(&target);
                    }
                } else {
                    retry_delay = INDEX_REPAIR_RETRY_MIN;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                // No stream feeds the index any more: a miss must walk again.
                freshness.set_live(false);
                return;
            }
        };
        let mut batch = WatchBatch::default();
        batch.add(&target, first);
        // Debounce a burst (editor save, git checkout touching many files), but close the
        // batch within a bound: a stream that never pauses must not starve it (HS2-TFBFRP).
        let opened = Instant::now();
        // A lookup may be waiting on a verification marker (HS2-P702Y8): every event
        // queued before it is already in the batch, so apply it without the quiet wait.
        while !batch.verified
            && let Some(wait) = watch_batch_wait(opened, Instant::now())
        {
            match rx.recv_timeout(wait) {
                Ok(next) => batch.add(&target, next),
                Err(_) => break,
            }
        }
        let WatchBatch {
            mut paths,
            events,
            goes_live,
            reconcile,
            shard_dirs,
            verified,
        } = batch;
        paths.sort();
        paths.dedup();
        let mut index_changed = false;
        let mut reconciled = true;
        if reconcile {
            // Keep reconciliation and publication in one index ownership interval (HS2-X1PCZ6).
            let mut index = target.entry.index.lock_or_recover();
            // HS2-TD8V3Y: another process may have deleted and rebuilt the file; reopen the
            // new one so this reconcile updates the file every reader shares.
            let reopened = match index.reopen_if_replaced() {
                Ok(reopened) => reopened,
                Err(error) => {
                    tracing::warn!(store = %target.store_id, %error, "replaced store index could not be reopened");
                    false
                }
            };
            let result = match index.reconcile_for_watcher(&target.entry.store) {
                // HS2-WBSZKQ: a corrupt page found here is as disposable as one found at
                // open: rebuild the file from the ticket files, then tell every client to
                // reread it.
                Err(error) if hotsheet_index::Index::is_corruption(&error) => {
                    tracing::warn!(store = %target.store_id, %error, "store index is corrupt; deleting and rebuilding it from the ticket files (HS2-WBSZKQ)");
                    index
                        .rebuild_after_corruption(&target.entry.store)
                        .and_then(|_| index.reconcile_for_watcher(&target.entry.store))
                        .map(|mut report| {
                            report.index_changed = true;
                            report
                        })
                }
                other => other,
            };
            let result = result.map(|mut report| {
                report.index_changed |= reopened;
                report
            });
            match result {
                Ok(report) => {
                    index_changed = report.index_changed;
                    for change in report.milestone_moves {
                        emit_change(
                            &target.event_log,
                            &target.events,
                            ChangeEvent {
                                live: None,
                                cursor: None,
                                store: target.store_id.clone(),
                                kind: "changed".into(),
                                id: change.id.to_string(),
                                slug: change.slug,
                                message: None,
                                activity: None,
                                assignment: None,
                                turn: None,
                                milestone: Some(crate::events::MilestoneChange {
                                    from: change.from,
                                    to: change.to,
                                }),
                            },
                        );
                    }
                    if index_changed {
                        // Files may have appeared before the replacement native watch.
                        // An aggregate invalidation makes every client reread the index.
                        emit_change(
                            &target.event_log,
                            &target.events,
                            ChangeEvent {
                                live: None,
                                cursor: None,
                                store: target.store_id.clone(),
                                kind: "changed".into(),
                                id: String::new(),
                                slug: String::new(),
                                message: None,
                                activity: None,
                                assignment: None,
                                turn: None,
                                milestone: None,
                            },
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!(store = %target.store_id, %error, "rearmed store index reconciliation failed");
                    reconciled = false;
                    freshness.set_live(false);
                }
            }
        }
        for path in &paths {
            index_changed |= handle_path_change(&target, path);
        }
        // Every event in the batch is now in the index (HS2-3R0C6G).
        if goes_live && reconciled {
            freshness.set_live(true);
        }
        freshness.events_applied(events);
        // A resync or a verified stream leaves the index current (HS2-P702Y8). Marked after
        // the events are counted applied, so a woken lookup sees the index in sync.
        if (goes_live && reconciled) || verified {
            freshness.mark_verified();
        }
        let applied = Instant::now();
        for dir in shard_dirs {
            shard_rechecks.schedule(dir, applied);
        }
        // A stream that never pauses must not starve a due re-read either.
        index_changed |= apply_due_shard_rechecks(&target, &mut shard_rechecks, applied);
        if !index_changed {
            continue;
        }
        regenerate_target_worklists(&target);
    }
}

/// How long after applying a batch that named a new shard directory the watch loop lists
/// that directory once more (HS2-ZER3MA).
const SHARD_RECHECK_DELAY: Duration = Duration::from_secs(1);

/// One-shot re-reads of shard directories (`tickets/<XY>`) that applied batches named
/// (HS2-ZER3MA). notify's inotify backend delivers a new directory's create event before
/// it arms the directory's watch, so a ticket file created in between reports no event.
/// Listing the directory when its event is applied covers a file that landed earlier; one
/// more listing after [`SHARD_RECHECK_DELAY`] covers a file that landed after that listing
/// but before the watch armed. Each directory event schedules at most one re-read, and a
/// directory already pending is not rescheduled: this is never a repeating poll.
#[derive(Default)]
struct ShardRechecks {
    pending: Vec<(std::path::PathBuf, Instant)>,
}

impl ShardRechecks {
    fn schedule(&mut self, dir: std::path::PathBuf, applied: Instant) {
        if self.pending.iter().all(|(pending, _)| *pending != dir) {
            self.pending.push((dir, applied + SHARD_RECHECK_DELAY));
        }
    }

    fn next_due(&self) -> Option<Instant> {
        self.pending.iter().map(|(_, due)| *due).min()
    }

    /// Removes and returns every directory whose re-read is due at `now`.
    fn take_due(&mut self, now: Instant) -> Vec<std::path::PathBuf> {
        let mut due = Vec::new();
        self.pending.retain(|(dir, at)| {
            if *at <= now {
                due.push(dir.clone());
                false
            } else {
                true
            }
        });
        due
    }
}

/// Re-reads each due shard directory and applies its ticket files whose bytes differ from
/// the index; returns whether the index changed. Already indexed files are skipped, so a
/// re-read after the normal event path applied a file announces nothing again.
fn apply_due_shard_rechecks(
    target: &WatchTarget,
    rechecks: &mut ShardRechecks,
    now: Instant,
) -> bool {
    let mut changed = false;
    for dir in rechecks.take_due(now) {
        for path in stale_shard_files(target, &dir) {
            changed |= handle_path_change(target, &path);
        }
    }
    changed
}

/// Whether a raw event path is a shard directory directly under the store's `tickets/`
/// directory (HS2-ZER3MA).
fn is_shard_dir(path: &FsPath) -> bool {
    path.parent()
        .and_then(|parent| parent.file_name())
        .is_some_and(|name| name == "tickets")
        && path.is_dir()
}

/// How long the watch loop waits for more events after the last one before applying a batch.
const WATCH_BATCH_QUIET: Duration = Duration::from_millis(150);
/// The longest a batch stays open while events keep arriving (HS2-TFBFRP). Without it, a
/// continuous stream (a bulk import, or unrelated churn the stream reports) kept the batch
/// open indefinitely and no ticket write in it was applied.
const WATCH_BATCH_MAX: Duration = Duration::from_secs(1);

/// How long to wait for the next event of a batch opened at `opened`, or `None` once the
/// batch must be applied.
fn watch_batch_wait(opened: Instant, now: Instant) -> Option<Duration> {
    let left = WATCH_BATCH_MAX.checked_sub(now.saturating_duration_since(opened))?;
    (!left.is_zero()).then(|| left.min(WATCH_BATCH_QUIET))
}

/// One debounced burst of watcher events: the ticket files to apply, how many queued
/// events it consumed, and whether applying it makes the watcher live.
#[derive(Default)]
struct WatchBatch {
    paths: Vec<std::path::PathBuf>,
    events: usize,
    goes_live: bool,
    reconcile: bool,
    /// Shard directories the batch's events named, each re-read once after it is applied
    /// (HS2-ZER3MA).
    shard_dirs: Vec<std::path::PathBuf>,
    /// A freshness verification is waiting on this batch (HS2-P702Y8): apply it at once.
    verified: bool,
}

impl WatchBatch {
    fn add(&mut self, target: &WatchTarget, res: notify::Result<notify::Event>) {
        self.events += 1;
        let lost_events = match &res {
            Ok(event) => event.need_rescan(),
            Err(_) => true,
        };
        if lost_events {
            // The stream may have dropped events: stop trusting misses, re-check every
            // ticket file against the index, and trust them again once that is applied.
            target.entry.freshness.set_live(false);
            self.paths.extend(stale_ticket_files(
                target,
                &target.entry.store.root().join("tickets"),
            ));
            // HS2-2J5V5W: a dropped event may have been a deletion. The walk above only
            // visits files that exist, so also queue each indexed ticket whose file is
            // gone; applying a missing path removes its row and announces the deletion.
            self.paths.extend(missing_ticket_files(target));
            self.goes_live = true;
            return;
        }
        if let Ok(event) = &res
            && event.info() == Some(LIVE_RESYNC)
        {
            self.goes_live = true;
        }
        if let Ok(event) = &res
            && event.info() == Some(REARM_RESYNC)
        {
            self.reconcile = true;
            self.goes_live = true;
            return;
        }
        if let Ok(event) = &res
            && event.info() == Some(VERIFIED_MARKER)
        {
            self.verified = true;
            return;
        }
        if let Ok(event) = &res
            && event.info().is_none()
        {
            for dir in event.paths.iter().filter(|path| is_shard_dir(path)) {
                if !self.shard_dirs.contains(dir) {
                    self.shard_dirs.push(dir.clone());
                }
            }
        }
        self.paths.extend(watch_event_paths(target, res));
    }
}

/// Refresh each checkout-local projection that consumes this store. The store is
/// syncable authority; worklists remain local per checkout and may aggregate stores. The
/// refresh runs on the shared refresher so it never overlaps a write-triggered one
/// (HS2-Z99TJN).
fn regenerate_target_worklists(target: &WatchTarget) {
    let registry = target.checkout_registry.clone();
    let host = target.host.clone();
    let store_root = target.entry.store.root().to_path_buf();
    target
        .worklist_refresher
        .request(store_root.clone(), move || {
            crate::events::regenerate_store_worklists(&registry, &host, &store_root);
        });
}

/// The ticket files one watcher event concerns; a startup resync yields the store's ticket
/// files whose bytes differ from the index.
fn watch_event_paths(
    target: &WatchTarget,
    res: notify::Result<notify::Event>,
) -> Vec<std::path::PathBuf> {
    if let Ok(event) = &res
        && matches!(event.info(), Some(STARTUP_RESYNC | LIVE_RESYNC))
    {
        return event
            .paths
            .iter()
            .flat_map(|dir| stale_ticket_files(target, dir))
            .collect();
    }
    event_paths(res)
}

/// Ticket files under `tickets_dir` (`<shard>/<ULID>.md`) whose content hash differs from
/// the store's index: the writes a starting native stream may have missed. Unchanged
/// tickets are skipped so a resync does not re-announce the whole store.
fn stale_ticket_files(target: &WatchTarget, tickets_dir: &FsPath) -> Vec<std::path::PathBuf> {
    stale_ticket_files_with_reader(target, tickets_dir, |path| std::fs::read(path))
}

fn stale_ticket_files_with_reader(
    target: &WatchTarget,
    tickets_dir: &FsPath,
    read: impl Fn(&FsPath) -> std::io::Result<Vec<u8>>,
) -> Vec<std::path::PathBuf> {
    let is_md = |path: &FsPath| path.extension().and_then(|e| e.to_str()) == Some("md");
    let mut files = Vec::new();
    let mut dirs = vec![tickets_dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                dirs.push(path);
            } else if is_md(&path) {
                files.push(path);
            }
        }
    }
    stale_among(target, files, read)
}

/// HS2-2J5V5W: the file path of every ticket the store's index holds whose file no longer
/// exists (deleted, or moved away by a checkout), for a lost-event rescan to apply.
fn missing_ticket_files(target: &WatchTarget) -> Vec<std::path::PathBuf> {
    let indexed = target
        .entry
        .index
        .lock_or_recover()
        .content_hashes()
        .unwrap_or_default();
    let mut missing: Vec<_> = indexed
        .into_keys()
        .map(|id| target.entry.store.ticket_path(&id))
        .filter(|path| !path.exists())
        .collect();
    missing.sort();
    missing
}

/// The ticket files directly inside one shard directory whose content hash differs from
/// the index (HS2-ZER3MA). Unlike [`stale_ticket_files`] it does not descend.
fn stale_shard_files(target: &WatchTarget, shard: &FsPath) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(shard) else {
        return Vec::new();
    };
    let files = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    stale_among(target, files, |path| std::fs::read(path))
}

/// The subset of `files` whose content hash differs from the store's index.
fn stale_among(
    target: &WatchTarget,
    files: Vec<std::path::PathBuf>,
    read: impl Fn(&FsPath) -> std::io::Result<Vec<u8>>,
) -> Vec<std::path::PathBuf> {
    // Read and hash every file before taking the index mutex (HS2-P867K1). Holding it across
    // the whole walk blocked every list, detail, and note save for the full read of the store
    // (about 600 ms for 2,000 tickets on a debug build), on each startup and every lost-event
    // rescan. A write that lands between the hash and the lookup only makes its file look
    // stale, and applying a stale path re-reads it, so the split never misses a change.
    let hashed: Vec<_> = files
        .into_iter()
        .filter_map(|path| {
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| Ulid::from_string(stem).ok())?;
            let bytes = read(&path).ok()?;
            Some((path, id, hash_bytes(&bytes)))
        })
        .collect();
    let indexed = target
        .entry
        .index
        .lock_or_recover()
        .content_hashes()
        .unwrap_or_default();
    hashed
        .into_iter()
        .filter(|(_, id, hash)| indexed.get(id) != Some(hash))
        .map(|(path, _, _)| path)
        .collect()
}

/// Whether an event only reports a file being opened or closed without a write (HS2-P0EHD4).
/// notify 8's inotify backend subscribes to `IN_OPEN`, so on Linux every read of a watched
/// file reports an access event. Treating one as a change would make a watcher re-read the file
/// it was told about, which reports another access: a read loop. A write still arrives as
/// `Modify` (and `Access(Close(Write))` carries no new content), so access events are dropped.
pub(crate) fn is_access_event(res: &notify::Result<notify::Event>) -> bool {
    matches!(res, Ok(event) if matches!(event.kind, notify::EventKind::Access(_)))
}

fn event_paths(res: notify::Result<notify::Event>) -> Vec<std::path::PathBuf> {
    match res {
        Ok(event) => expand_ticket_files(event.paths),
        Err(_) => Vec::new(),
    }
}

/// The ticket `.md` files a set of raw event paths touches. A ticket lands in a **new
/// shard directory** (`tickets/01/<ULID>.md`), and recursive-watch backends (Linux
/// inotify especially) reliably deliver the *directory*-create event but can miss the
/// file event created inside a brand-new subdir — so a bare `.md` filter drops the only
/// event we get and the reindex never fires. We therefore also expand any directory path
/// to the `.md` files it now contains, so a new shard dir's ticket is still picked up.
fn expand_ticket_files(paths: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {
    let is_md = |p: &std::path::Path| p.extension().and_then(|e| e.to_str()) == Some("md");
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&p) {
                out.extend(entries.flatten().map(|e| e.path()).filter(|p| is_md(p)));
            }
        } else if is_md(&p) {
            out.push(p);
        }
    }
    out
}

pub(crate) fn handle_path_change(target: &WatchTarget, path: &FsPath) -> bool {
    // The filename stem is the ticket ULID.
    let Some(id) = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| Ulid::from_string(s).ok())
    else {
        return false;
    };
    let index = &target.entry.index;
    let repairs = &target.index_repairs;
    let emit_with = |kind: &str,
                     id: String,
                     slug: String,
                     milestone: Option<crate::events::MilestoneChange>| {
        emit_change(
            &target.event_log,
            &target.events,
            ChangeEvent {
                live: None,
                cursor: None,
                store: target.store_id.clone(),
                kind: kind.to_string(),
                id,
                slug,
                message: None,
                activity: None,
                assignment: None,
                turn: None,
                milestone,
            },
        );
    };
    let emit = |kind: &str, id: String, slug: String| emit_with(kind, id, slug, None);

    if !path.exists() {
        // HS2-MA28WR: one path of a ticket going away is not the ticket going away. A
        // format activation (or a pull of one) writes the ticket at its suffix shard and
        // removes the prefix-shard file, and the two events can arrive in either order or
        // in separate batches. While a file for this id exists at any path, index it from
        // there instead of deleting the row.
        let current = target.entry.store.ticket_path(&id);
        if current != path && current.exists() {
            return handle_path_change(target, &current);
        }
        let local_echo = target.local_write_hashes.with_lock(|writes| {
            writes.retain(|_, at| at.elapsed() <= Duration::from_secs(5));
            writes
                .remove(&(target.store_id.clone(), id.to_string(), String::new()))
                .is_some()
        });
        repairs.write_or_schedule(&target.entry, &target.store_id, id, |index| {
            index.delete(&id)
        });
        if local_echo {
            return false;
        }
        emit("deleted", id.to_string(), String::new());
        return true;
    }

    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let hash = hash_bytes(&bytes);
    let already = index.with_lock(|index| index.content_hash(&id).ok().flatten());
    // HS2-5WD1NP: an echo of the server's own write is bytes the server wrote *and*
    // indexed. Within the echo window the file can also be reverted to those bytes
    // after another write moved the row on (an undo, `git checkout --`); that is a
    // change the index has not seen, so it is applied rather than dropped as an echo.
    let local_echo = already.as_deref() == Some(hash.as_str())
        && target.local_write_hashes.with_lock(|writes| {
            writes.retain(|_, at| at.elapsed() <= Duration::from_secs(5));
            writes.contains_key(&(target.store_id.clone(), id.to_string(), hash.clone()))
        });
    if local_echo {
        return false;
    }

    // An unmarked event is external. Preserve its worklist invalidation even when its
    // bytes happen to match the current index row.
    if already.as_deref() == Some(hash.as_str()) {
        // HS2-G3HJZH: the CLI and serverless MCP update the shared index right after their own
        // write, so their write often reaches this watcher already indexed. It is still a change
        // this server did not make (its own writes are local echoes above): announce the ticket,
        // or ticket-level subscribers (notifications, Announcer Highlights) never hear of it.
        // A write usually arrives as several file events (and rescans): announce each distinct
        // content of a ticket once, so one CLI note is one `changed`, not three.
        let fresh = target.external_announcements.with_lock(|announced| {
            announced.retain(|_, (_, at)| at.elapsed() <= Duration::from_secs(5));
            let key = (target.store_id.clone(), id.to_string());
            if announced.get(&key).is_some_and(|(seen, _)| *seen == hash) {
                return false;
            }
            announced.insert(key, (hash.clone(), Instant::now()));
            true
        });
        if fresh && let Ok(ticket) = parse_file(&String::from_utf8_lossy(&bytes)) {
            emit("changed", ticket.id.to_string(), ticket.slug.clone());
        }
        return true;
    }

    let Ok(ticket) = parse_file(&String::from_utf8_lossy(&bytes)) else {
        // Preserve the last healthy row, but remember the corrupt bytes. Otherwise a
        // manual repair that restores the previous healthy content compares equal to
        // the stale hash and is incorrectly treated as a no-op.
        repairs.write_or_schedule(&target.entry, &target.store_id, id, |index| {
            index.record_source_hash(&id, &hash)
        });
        let (_, slug) = hotsheet_ticketing::recover_ticket_identity(path);
        // Keep the last healthy indexed row available, but wake every client so its
        // resilient refresh can replace that stale projection with recovery UI.
        emit("changed", id.to_string(), slug.unwrap_or_default());
        return true;
    };
    let file = path.display().to_string();
    // HS2-A820C1: an external edit (CLI, pull) that moves the ticket between milestones
    // names both, as a server write does.
    repairs.upsert_and_publish(
        &target.entry,
        &target.store_id,
        &ticket,
        &file,
        &hash,
        |milestone, _| {
            emit_with(
                "changed",
                ticket.id.to_string(),
                ticket.slug.clone(),
                milestone,
            )
        },
    );
    true
}

#[cfg(test)]
mod watcher_tests {
    use super::{
        EventLog, RepositoryEventFilter, RepositoryMonitorSignals, RepositoryRefreshGate,
        WatcherBackend, expand_ticket_files, git_repository_fingerprint,
        registered_watcher_backend, repository_change_event, run_git_repository_monitor,
        spawn_repository_monitor, watch_root_signal,
    };
    use notify::{Event, EventKind};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn hs2_wsz6hy_zone_observation_deduplicates_writes_and_replays_fallback_changes() {
        let dir = tempfile::tempdir().unwrap();
        let checkout =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(dir.path().join("checkouts.json"))
                .register(dir.path(), None, None, Vec::new())
                .unwrap();
        let settings = checkout.settings();
        let (events, mut receiver) = tokio::sync::broadcast::channel(16);
        let event_log = Arc::new(Mutex::new(EventLog::default()));
        let zone = Arc::new(super::CheckoutMilestoneSettingsWatch::new(
            &checkout,
            events.clone(),
            event_log.clone(),
        ));
        let set = |key: &str, value: &str| {
            settings
                .set(
                    key,
                    serde_json::json!(value),
                    hotsheet_ticketing::Scope::Shared,
                )
                .unwrap();
        };
        set("time_zone", "UTC");
        set("fixture_note", "unrelated");
        zone.refresh();
        assert!(receiver.try_recv().is_err());
        set("time_zone", "Europe/Berlin");
        zone.refresh();
        let first = receiver.try_recv().unwrap();
        assert_eq!(first.kind, super::MILESTONES_CHANGE_KIND);
        assert_eq!(first.store, checkout.id);
        zone.refresh();
        assert!(receiver.try_recv().is_err());

        git(dir.path(), &["init", "--quiet"]);
        let _fallback = spawn_repository_monitor(
            dir.path().to_path_buf(),
            checkout.id,
            RepositoryMonitorSignals {
                events,
                event_log: event_log.clone(),
                milestone_settings: Some(zone.clone()),
                registries: Default::default(),
                catch_up: Default::default(),
                probe: Default::default(),
            },
            true,
            run_git_repository_monitor,
        )
        .unwrap();
        set("time_zone", "Asia/Tokyo");
        let second = tokio::time::timeout(std::time::Duration::from_secs(8), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second.kind, super::MILESTONES_CHANGE_KIND);
        assert_eq!(second.store, first.store);
        zone.refresh();
        let log = event_log.lock().unwrap();
        let (replay, overflow) = log.since(first.cursor.unwrap());
        assert!(!overflow);
        assert_eq!(
            replay
                .iter()
                .filter(|event| event.kind == super::MILESTONES_CHANGE_KIND)
                .count(),
            1
        );
        assert_eq!(replay[0].cursor, second.cursor);
    }

    #[test]
    fn hs2_zaf8av_one_observation_normalizes_thresholds_and_coalesces_shared_keys() {
        use hotsheet_ticketing::Scope;
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let checkout =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(dir.path().join("checkouts.json"))
                .register(dir.path(), None, None, Vec::new())
                .unwrap();
        let settings = checkout.settings();
        let (events, mut receiver) = tokio::sync::broadcast::channel(16);
        let observation = super::CheckoutMilestoneSettingsWatch::new(
            &checkout,
            events,
            Arc::new(Mutex::new(EventLog::default())),
        );
        let replace = |value: serde_json::Value| {
            settings
                .replace_scope(Scope::Shared, value.as_object().unwrap())
                .unwrap();
            observation.refresh();
        };
        replace(json!({"milestone_rollup_thresholds": {}, "fixture_note": "unrelated"}));
        assert!(receiver.try_recv().is_err());

        replace(
            json!({"time_zone": "Europe/Berlin", "milestone_rollup_thresholds": {"stale_hours": 0}}),
        );
        let first = receiver.try_recv().unwrap();
        assert_eq!(first.kind, super::MILESTONES_CHANGE_KIND);
        assert_eq!(first.id, checkout.id);
        assert_eq!(first.store, checkout.id);
        observation.refresh();
        replace(
            json!({"time_zone": "Europe/Berlin", "milestone_rollup_thresholds": {"stale_hours": 0, "confidence_floor": 70}}),
        );
        assert!(receiver.try_recv().is_err());

        // A manually edited invalid key falls back to the same thresholds as a reset.
        replace(
            json!({"time_zone": "Europe/Berlin", "milestone_rollup_thresholds": {"confidence_floor": 101}}),
        );
        let second = receiver.try_recv().unwrap();
        assert_eq!(second.kind, super::MILESTONES_CHANGE_KIND);
        assert_eq!(second.cursor, first.cursor.map(|cursor| cursor + 1));
        replace(json!({"time_zone": "Europe/Berlin"}));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn hs2_t5e0xx_shared_focus_emits_one_milestone_settings_event_per_change() {
        use hotsheet_ticketing::{
            Scope, milestones::MilestoneRegistry, settings::FOCUSED_MILESTONES_SETTING,
        };
        let dir = tempfile::tempdir().unwrap();
        let checkout =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(dir.path().join("checkouts.json"))
                .register(dir.path(), None, None, Vec::new())
                .unwrap();
        let settings = checkout.settings();
        let registry = MilestoneRegistry::for_checkout(dir.path());
        let beta = registry.create("Beta", None, None).unwrap();
        let future = registry.create("Future", None, None).unwrap();
        let (events, mut receiver) = tokio::sync::broadcast::channel(16);
        let observation = super::CheckoutMilestoneSettingsWatch::new(
            &checkout,
            events,
            Arc::new(Mutex::new(EventLog::default())),
        );
        let write = |ids: &[&str]| {
            settings
                .set(
                    FOCUSED_MILESTONES_SETTING,
                    serde_json::json!(ids),
                    Scope::Shared,
                )
                .unwrap();
            observation.refresh();
        };
        write(&[]);
        assert!(receiver.try_recv().is_err());
        write(&[&beta.id, &future.id]);
        let first = receiver.try_recv().unwrap();
        assert_eq!(first.kind, super::MILESTONES_CHANGE_KIND);
        write(&[&future.id, &beta.id]);
        assert!(receiver.try_recv().is_err());
        write(&[&beta.id]);
        let second = receiver.try_recv().unwrap();
        assert_eq!(second.kind, super::MILESTONES_CHANGE_KIND);
        assert_eq!(second.cursor, first.cursor.map(|cursor| cursor + 1));
        let invalid = serde_json::json!({(FOCUSED_MILESTONES_SETTING):[&beta.id,&beta.id]});
        settings
            .replace_scope(Scope::Shared, invalid.as_object().unwrap())
            .unwrap();
        assert!(settings.milestone_focus().is_err());
        observation.refresh();
        assert_eq!(
            receiver.try_recv().unwrap().kind,
            super::MILESTONES_CHANGE_KIND
        );
        write(&[]);
        assert_eq!(
            receiver.try_recv().unwrap().kind,
            super::MILESTONES_CHANGE_KIND
        );
        assert!(receiver.try_recv().is_err());
    }

    /// HS2-X7GSRS: exercise both folder registration strategies, with an initially
    /// unavailable Windows stream, exact re-registration paths, and live idle behavior.
    #[tokio::test]
    async fn hs2_x7gsrs_folder_settings_transitions_and_idle_reads() {
        for recursive_root in [false, true] {
            folder_settings_transitions(
                recursive_root,
                Some(hotsheet_jobs::watch::InProcessStream::default()),
                false,
            )
            .await;
        }
    }

    /// HS2-0BAN5Y: an earlier queued relevant delivery can observe the real interval
    /// between the two non-atomic directory replacement operations. Both identity
    /// transitions are legitimate registrations; the eventual paths and idle filter
    /// must still be correct.
    #[tokio::test]
    async fn hs2_0ban5y_folder_settings_late_delivery_observes_missing_directory() {
        folder_settings_transitions(
            false,
            Some(hotsheet_jobs::watch::InProcessStream::default()),
            true,
        )
        .await;
    }

    /// The actual Windows folder monitor must observe settings through one root handle
    /// and still permit the checkout directory to move while the monitor is live.
    #[cfg(windows)]
    #[tokio::test]
    async fn hs2_x7gsrs_native_folder_settings_watch_permits_relocation() {
        folder_settings_transitions(true, None, false).await;
    }

    struct FolderSettingsObservations {
        receiver: tokio::sync::broadcast::Receiver<super::ChangeEvent>,
        settings: Arc<super::CheckoutMilestoneSettingsWatch>,
        probe: Arc<super::RepositoryMonitorProbe>,
    }

    impl FolderSettingsObservations {
        fn reads(&self) -> u64 {
            self.probe.reads() + self.probe.bridge_reads()
        }

        fn drain_folder_wakes(&self) {
            wait_for_monitor("the queued folder settings observations to finish", || {
                self.probe.folder_wakes.drained()
            });
        }

        async fn expect_threshold(&mut self, expected: u32, before: u64) {
            let deadline = tokio::time::Instant::now() + SLOW_START_BOUND;
            loop {
                let event = tokio::time::timeout_at(deadline, self.receiver.recv())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("folder settings did not announce stale_hours {expected}")
                    })
                    .unwrap();
                assert_eq!(event.kind, super::MILESTONES_CHANGE_KIND);
                assert_eq!(event.id, self.settings.checkout_id);
                assert_eq!(event.store, self.settings.checkout_id);
                let seen = self.settings.seen.lock().unwrap();
                if seen.thresholds.stale_hours == expected
                    && event.cursor == Some(self.settings.event_log.lock().unwrap().seq)
                {
                    drop(seen);
                    wait_for_monitor("the folder settings observation to finish", || {
                        self.reads() > before
                    });
                    return;
                }
            }
        }

        // Native events can trail a completed write. Require a whole pending-recheck
        // period with neither observations nor notices before measuring idle or moving.
        async fn idle(&mut self) -> u64 {
            let deadline = tokio::time::Instant::now() + SLOW_START_BOUND;
            loop {
                let before = self.reads();
                assert!(
                    tokio::time::timeout(Duration::from_millis(1_250), self.receiver.recv())
                        .await
                        .is_err(),
                    "identical settings must not announce another change"
                );
                if self.reads() == before {
                    return before;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "folder monitor did not become idle"
                );
            }
        }
    }

    async fn folder_settings_transitions(
        recursive_root: bool,
        stream: Option<hotsheet_jobs::watch::InProcessStream>,
        late_equivalent_delivery: bool,
    ) {
        use hotsheet_jobs::watch::{Event as WatchEvent, EventKind as WatchEventKind, event};
        use std::{fs, path::Path};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir(&root).unwrap();
        let checkout =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(dir.path().join("checkouts.json"))
                .register(&root, None, None, Vec::new())
                .unwrap();
        let root = std::path::PathBuf::from(&checkout.root);
        let settings_dir = root.join(".hotsheet2");
        let settings_file = settings_dir.join("settings.json");
        let unrelated = root.join("other/.hotsheet2/settings.json");
        fs::create_dir_all(unrelated.parent().unwrap()).unwrap();
        assert!(!settings_dir.exists());

        let (events, receiver) = tokio::sync::broadcast::channel(16);
        let event_log = Arc::new(Mutex::new(EventLog::default()));
        let settings = Arc::new(super::CheckoutMilestoneSettingsWatch::new(
            &checkout,
            events.clone(),
            event_log.clone(),
        ));
        let probe = Arc::new(super::RepositoryMonitorProbe::default());
        let mut observations = FolderSettingsObservations {
            receiver,
            settings: settings.clone(),
            probe: probe.clone(),
        };
        let catch_up = super::RepositoryCatchUp::default();
        let signals = RepositoryMonitorSignals {
            events,
            event_log,
            milestone_settings: Some(settings),
            registries: Default::default(),
            catch_up: catch_up.clone(),
            probe: probe.clone(),
        };
        let start = stream.as_ref().map(|stream| stream.start_stream());
        let held_start = stream
            .as_ref()
            .filter(|_| recursive_root)
            .map(|stream| stream.hold_starts());
        let (stop, stop_rx) = std::sync::mpsc::channel();
        let monitor_root = root.clone();
        let worker = std::thread::spawn(move || match start {
            Some(start) => super::run_folder_milestone_settings_monitor_with(
                monitor_root,
                signals,
                stop_rx,
                recursive_root,
                start,
            ),
            None => super::run_folder_milestone_settings_monitor(
                monitor_root,
                checkout.id,
                signals,
                stop_rx,
            ),
        });
        let monitor = InProcessRepositoryMonitor {
            stop,
            worker: Some(worker),
            catch_up,
            probe: probe.clone(),
        };

        let report = |kind, paths: &[&Path]| {
            if let Some(stream) = &stream {
                let mut event = WatchEvent::new(kind);
                for path in paths {
                    event = event.add_path(path.to_path_buf());
                }
                stream.report(event);
            }
        };
        let write = |path: &Path, stale_hours: u32| {
            fs::write(
                path,
                serde_json::to_vec(&serde_json::json!({
                    "milestone_rollup_thresholds": { "stale_hours": stale_hours }
                }))
                .unwrap(),
            )
            .unwrap();
        };
        let rename_event = WatchEventKind::Modify(event::ModifyKind::Name(event::RenameMode::Both));
        let created_folder = WatchEventKind::Create(event::CreateKind::Folder);
        let staged = settings_dir.join("settings.tmp");
        let replace_threshold = |value| {
            write(&staged, value);
            hotsheet_sync::files::replace(&staged, &settings_file).unwrap();
            report(rename_event, &[&staged, &settings_file]);
        };
        let wait_live = || {
            wait_for_monitor("the folder settings stream's initial observation", || {
                probe.streams() >= 1 && probe.reads() >= 1
            });
        };
        let expect_registration = |settings_present| {
            if let Some(stream) = &stream {
                use hotsheet_jobs::watch::RecursiveMode::{NonRecursive, Recursive};
                let expected = if recursive_root {
                    vec![(root.clone(), Recursive)]
                } else if settings_present {
                    vec![
                        (root.clone(), NonRecursive),
                        (settings_dir.clone(), NonRecursive),
                    ]
                } else {
                    vec![(root.clone(), NonRecursive)]
                };
                assert_eq!(stream.watched(), expected);
            }
        };
        let mut registrations = 1;
        let mut rearm = |settings_present| {
            if !recursive_root {
                registrations += 1;
                wait_for_monitor("the changed settings-directory registration", || {
                    probe.streams() >= registrations
                });
            }
            expect_registration(settings_present);
        };

        if let Some(gate) = &held_start {
            assert!(gate.wait_for_waiting(1, SLOW_START_BOUND));
        } else {
            wait_live();
            expect_registration(false);
        }
        let before = observations.reads();
        fs::create_dir(&settings_dir).unwrap();
        write(&settings_file, 12);
        report(created_folder, &[&settings_dir]);
        observations.expect_threshold(12, before).await;
        if let Some(gate) = held_start {
            assert_eq!(probe.streams(), 0);
            assert!(probe.bridge_reads() > 0);
            gate.open();
            wait_live();
            assert!(
                observations.receiver.try_recv().is_err(),
                "stream startup must deduplicate the bridge"
            );
        }
        rearm(true);

        // Atomic replacement and equivalent repeated publication.
        let before = observations.reads();
        replace_threshold(13);
        observations.expect_threshold(13, before).await;
        let before = observations.reads();
        if late_equivalent_delivery {
            // Make the prior equivalent write's normal delivery arrive during the
            // rename-away interval, without adding an artificial path or wake.
            observations.drain_folder_wakes();
            stream.as_ref().unwrap().hold();
        }
        replace_threshold(13);
        if !late_equivalent_delivery {
            wait_for_monitor("the equivalent settings replacement observation", || {
                observations.reads() > before
            });
            if stream.is_some() {
                // HS2-0BAN5Y: a read may have consumed an earlier Live wake. All
                // relevant in-process reports have been delivered synchronously;
                // wait for their own observations before replacing the directory.
                observations.drain_folder_wakes();
            }
            assert!(
                observations.receiver.try_recv().is_err(),
                "equivalent settings must stay quiet"
            );
        }

        // Directory replacement, removal, and recreation. Nonrecursive watches
        // follow its new identity; the recursive plan keeps the original root handle.
        if stream.is_none() {
            observations.idle().await;
        }
        let mut before = observations.reads();
        let away = root.join("old-settings");
        fs::rename(&settings_dir, &away).unwrap();
        if late_equivalent_delivery {
            stream.as_ref().unwrap().release();
            observations.expect_threshold(48, before).await;
            rearm(false);
            before = observations.reads();
        }
        fs::create_dir(&settings_dir).unwrap();
        write(&settings_file, 14);
        report(rename_event, &[&settings_dir, &away]);
        observations.expect_threshold(14, before).await;
        rearm(true);

        if stream.is_none() {
            observations.idle().await;
        }
        let before = observations.reads();
        fs::remove_dir_all(&settings_dir).unwrap();
        report(
            WatchEventKind::Remove(event::RemoveKind::Folder),
            &[&settings_dir],
        );
        observations.expect_threshold(48, before).await;
        rearm(false);

        let before = observations.reads();
        fs::create_dir(&settings_dir).unwrap();
        write(&settings_file, 15);
        report(created_folder, &[&settings_dir]);
        observations.expect_threshold(15, before).await;
        rearm(true);

        let before = observations.reads();
        fs::remove_file(&settings_file).unwrap();
        report(
            WatchEventKind::Remove(event::RemoveKind::File),
            &[&settings_file],
        );
        observations.expect_threshold(48, before).await;
        let before = observations.reads();
        write(&settings_file, 16);
        report(
            WatchEventKind::Create(event::CreateKind::File),
            &[&settings_file],
        );
        observations.expect_threshold(16, before).await;

        // Automation settings share this observation and preserve their own event.
        let next_auto_group = !observations
            .settings
            .automation
            .lock()
            .unwrap()
            .auto_group
            .as_ref()
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let before = observations.reads();
        fs::write(
            &staged,
            serde_json::to_vec(&serde_json::json!({
                "milestone_rollup_thresholds": { "stale_hours": 16 },
                "auto_group_new_tickets": next_auto_group
            }))
            .unwrap(),
        )
        .unwrap();
        hotsheet_sync::files::replace(&staged, &settings_file).unwrap();
        report(rename_event, &[&staged, &settings_file]);
        let event = tokio::time::timeout(SLOW_START_BOUND, observations.receiver.recv())
            .await
            .expect("folder automation settings announcement")
            .unwrap();
        assert_eq!(event.kind, super::AUTOMATION_CHANGE_KIND);
        assert_eq!(event.id, observations.settings.checkout_id);
        assert_eq!(event.store, observations.settings.checkout_id);
        wait_for_monitor("the automation settings observation", || {
            observations.reads() > before
        });

        // Recursive delivery of a nested lookalike path must not wake the settings
        // reader, including while idle across the one-second pending recheck period.
        let before = observations.idle().await;
        let deliveries = probe.delivered.load(std::sync::atomic::Ordering::Relaxed);
        write(&unrelated, 99);
        report(
            WatchEventKind::Modify(event::ModifyKind::Any),
            &[&unrelated],
        );
        if recursive_root {
            wait_for_monitor("delivery of an unrelated recursive path", || {
                probe.delivered.load(std::sync::atomic::Ordering::Relaxed) > deliveries
            });
        }
        assert_eq!(
            observations.idle().await,
            before,
            "live idle must not read unrelated settings"
        );
        if let Some(stream) = &stream {
            let expected = if recursive_root {
                1
            } else if late_equivalent_delivery {
                6
            } else {
                5
            };
            assert_eq!(registrations, expected);
            assert_eq!(
                probe.streams(),
                registrations,
                "folder watcher trace: {:?}",
                probe.folder_wakes.history.lock().unwrap()
            );
            assert_eq!(
                stream.starts() as u64,
                registrations,
                "actual stream starts"
            );
            if late_equivalent_delivery {
                eprintln!(
                    "HS2-0BAN5Y six legitimate registrations: {:?}",
                    probe.folder_wakes.history.lock().unwrap()
                );
            }
        }

        if stream.is_none() {
            // Single live native rename, with no retry or watch removal.
            fs::rename(&root, dir.path().join("moved-project")).unwrap();
        }
        drop(monitor);
    }

    #[cfg(windows)]
    #[test]
    fn hs2_r6fz54_windows_directory_identity_changes_after_recreation() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("store");
        std::fs::create_dir(&root).unwrap();
        let original = super::watched_directory_identity(&root).unwrap();
        std::fs::rename(&root, parent.path().join("old-store")).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert_ne!(super::watched_directory_identity(&root), Some(original));
    }

    #[test]
    fn hs2_r6fz54_only_root_and_tickets_events_rearm_a_store() {
        let root = std::path::Path::new("/synthetic/store");
        let tickets = root.join("tickets");
        let sibling = root.with_file_name("other");
        assert!(
            watch_root_signal(
                &Event::new(EventKind::Create(notify::event::CreateKind::Folder)).add_path(sibling),
                root,
                &tickets,
                None,
                None,
            )
            .is_none()
        );
        let removed = watch_root_signal(
            &Event::new(EventKind::Remove(notify::event::RemoveKind::Folder))
                .add_path(root.to_path_buf()),
            root,
            &tickets,
            None,
            None,
        )
        .unwrap();
        assert!(removed.root_removed);
        assert!(!removed.tickets_removed);
        let created = watch_root_signal(
            &Event::new(EventKind::Create(notify::event::CreateKind::Folder))
                .add_path(tickets.clone()),
            root,
            &tickets,
            None,
            None,
        )
        .unwrap();
        assert!(!created.root_removed && !created.tickets_removed);
        let canonical = std::path::Path::new("/private/synthetic/store");
        assert!(
            watch_root_signal(
                &Event::new(EventKind::Create(notify::event::CreateKind::Folder))
                    .add_path(canonical.to_path_buf()),
                root,
                &tickets,
                Some(canonical),
                Some(&canonical.join("tickets")),
            )
            .is_some()
        );
    }
    use std::time::Duration;
    use std::time::Instant;

    #[test]
    fn startup_resync_finds_only_ticket_files_the_index_has_not_seen() {
        use hotsheet_model::{Timestamp, Ulid};
        use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let create = |title: &str| {
            ops::create(
                &store,
                Ulid::new(),
                "HS",
                Timestamp::new("2026-09-28T00:00:00Z"),
                NewTicket {
                    title: title.into(),
                    category: "task".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let indexed = create("indexed before the watcher started");
        let state = super::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let tickets = dir.path().join("tickets");
        // Everything on disk is indexed: a resync touches nothing.
        assert!(super::stale_ticket_files(&target, &tickets).is_empty());
        // A write the starting stream missed (new ticket) and an external edit are found.
        let missed = create("written while the stream was starting");
        let mut edited = store.read_ticket(&indexed.id).unwrap();
        edited.title = "edited while the stream was starting".into();
        store.write_ticket(&edited).unwrap();
        let mut stale: Vec<_> = super::stale_ticket_files(&target, &tickets)
            .into_iter()
            .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
            .collect();
        stale.sort();
        let mut expected = vec![indexed.id.to_string(), missed.id.to_string()];
        expected.sort();
        assert_eq!(stale, expected);
    }

    /// A full resync reads every ticket file; the index mutex every list, detail, and note save
    /// needs must stay free while it does (HS2-P867K1). A controlled read of a regular ticket
    /// file holds the walk at that boundary until the test releases it (HS2-TES8M0).
    #[test]
    fn a_resync_reads_ticket_files_without_holding_the_index_lock() {
        use hotsheet_model::Ulid;
        use hotsheet_ticketing::{FsStore, StoreMetadata};
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let state = super::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let tickets = dir.path().join("tickets");
        let shard = tickets.join("ZZ");
        std::fs::create_dir_all(&shard).unwrap();
        let file = shard.join(format!("{}.md", Ulid::new()));
        std::fs::write(&file, b"synthetic ticket bytes").unwrap();
        let index = target.entry.index.clone();
        let (reading_tx, reading_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let walk = std::thread::spawn({
            let tickets = tickets.clone();
            move || {
                let stale = super::stale_ticket_files_with_reader(&target, &tickets, |path| {
                    let bytes = std::fs::read(path)?;
                    reading_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(bytes)
                })
                .len();
                let _ = result_tx.send(stale);
            }
        });
        reading_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("resync did not reach the ticket read");
        let lock_free = index.try_lock().is_ok();
        let still_blocked = matches!(
            result_rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        );
        release_tx.send(()).unwrap();
        // The unindexed "file" is reported stale once the walk finishes.
        let stale = result_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("resync did not finish after the read was released");
        walk.join().unwrap();
        assert!(
            lock_free,
            "the resync held the index lock while reading ticket files"
        );
        assert!(still_blocked, "resync finished during the blocked read");
        assert_eq!(stale, 1);
    }

    #[test]
    fn registered_stores_use_the_native_watcher_instead_of_polling() {
        // Polling re-walked every registered store four times a second (HS2-P3SSGR).
        assert_eq!(registered_watcher_backend(), WatcherBackend::Recommended);
    }

    #[test]
    fn the_refresh_gate_waits_for_quiet_bounds_latency_and_rate_limits() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut gate = RepositoryRefreshGate::new();
        // Idle: nothing is due, however long it waits.
        assert!(!gate.due(at(10_000)));

        // One event is due once the events pause.
        gate.note_event(at(0));
        assert!(!gate.due(at(100)));
        assert!(gate.due(at(175)));
        gate.fingerprinted(at(175));
        assert!(!gate.due(at(5_000)), "a read clears the pending events");

        // An event soon after a read waits out the minimum interval.
        gate.note_event(at(200));
        assert!(!gate.due(at(400)), "quiet, but read too recently");
        assert!(gate.due(at(925)));
        gate.fingerprinted(at(925));

        // A continuous stream (a build) is still read within the latency bound.
        for ms in (2_000..3_200).step_by(50) {
            gate.note_event(at(ms));
        }
        assert!(
            gate.due(at(3_000)),
            "continuous events must not starve the read"
        );

        // Empty, refill, repeat: the gate returns to idle after each read.
        gate.fingerprinted(at(3_000));
        assert!(!gate.due(at(4_000)));
        gate.note_event(at(4_000));
        assert!(gate.due(at(4_175)));
    }

    #[test]
    fn the_event_filter_skips_ignored_output_and_git_internals() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet"]);
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("target/debug/artifact"), "build output").unwrap();
        let mut filter = RepositoryEventFilter::load(root);
        let event = |path: std::path::PathBuf| {
            Ok(
                hotsheet_jobs::watch::Event::new(hotsheet_jobs::watch::EventKind::Any)
                    .add_path(path),
            )
        };
        let git_dir = filter.git_dirs[0].clone();

        assert!(!filter.is_relevant(&event(root.join("target/debug/artifact"))));
        assert!(!filter.is_relevant(&event(git_dir.join("objects/ab/cdef"))));
        assert!(filter.is_relevant(&event(git_dir.join("index.lock"))));
        assert!(filter.is_relevant(&event(git_dir.join("index"))));
        assert!(filter.is_relevant(&event(git_dir.join("refs/heads/main"))));
        assert!(filter.is_relevant(&event(root.join("src/lib.rs"))));
        assert!(filter.is_relevant(&Err(hotsheet_jobs::watch::Error::generic("dropped"))));
        // A canonical spelling of an ignored path (macOS /private/var) is still ignored.
        let canonical = hotsheet_sync::paths::canonicalize(root)
            .unwrap()
            .join("target/debug/artifact");
        assert!(!filter.is_relevant(&event(canonical)));

        // An ignored directory created after startup is learned on refresh.
        std::fs::write(root.join(".gitignore"), "target/\ndist/\n").unwrap();
        std::fs::create_dir_all(root.join("dist")).unwrap();
        std::fs::write(root.join("dist/bundle.js"), "x").unwrap();
        assert!(filter.is_relevant(&event(root.join("dist/bundle.js"))));
        filter.refresh_ignored(root);
        assert!(!filter.is_relevant(&event(root.join("dist/bundle.js"))));

        // HS2-2HZN2C: Git lists `.claude/` as ignored while it holds only an ignored
        // directory, but no pattern ignores it: a new file beside the ignored one counts.
        std::fs::write(
            root.join(".gitignore"),
            "target/\ndist/\n.claude/worktrees/\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join(".claude/worktrees/agent")).unwrap();
        std::fs::write(root.join(".claude/worktrees/agent/file"), "x").unwrap();
        filter.refresh_ignored(root);
        assert!(filter.pattern_checked);
        assert!(!filter.is_relevant(&event(root.join(".claude/worktrees/agent/file"))));
        assert!(filter.is_relevant(&event(root.join(".claude/settings.json"))));
    }

    fn git(root: &std::path::Path, args: &[&str]) {
        let status = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(root)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn git_repository_fingerprint_excludes_ignored_trees() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "--quiet"]);
        std::fs::write(dir.path().join(".gitignore"), "target/\nnode_modules/\n").unwrap();
        let before = git_repository_fingerprint(dir.path()).unwrap();

        std::fs::create_dir_all(dir.path().join("target/deep/build")).unwrap();
        std::fs::write(
            dir.path().join("target/deep/build/artifact"),
            "large output",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/package")).unwrap();
        std::fs::write(dir.path().join("node_modules/package/index.js"), "ignored").unwrap();
        assert_eq!(git_repository_fingerprint(dir.path()).unwrap(), before);

        std::fs::write(dir.path().join("visible.txt"), "working tree").unwrap();
        assert_ne!(git_repository_fingerprint(dir.path()).unwrap(), before);
    }

    #[tokio::test]
    async fn git_repository_monitor_emits_once_for_a_stable_change() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "--quiet"]);
        let (events, _) = tokio::sync::broadcast::channel(8);
        let mut receiver = events.subscribe();
        let handle = spawn_repository_monitor(
            dir.path().to_path_buf(),
            "checkout-42".into(),
            RepositoryMonitorSignals {
                events,
                event_log: Arc::new(Mutex::new(EventLog::default())),
                milestone_settings: None,
                registries: Default::default(),
                catch_up: Default::default(),
                probe: Default::default(),
            },
            true,
            run_git_repository_monitor,
        )
        .unwrap();

        // Let the monitor establish its baseline before changing the working tree.
        tokio::time::sleep(Duration::from_millis(850)).await;
        std::fs::write(dir.path().join("changed.txt"), "changed").unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
            .await
            .expect("repository invalidation arrived promptly")
            .unwrap();
        assert_eq!(event.kind, "repository_changed");
        assert_eq!(event.store, "checkout-42");
        assert!(
            tokio::time::timeout(Duration::from_millis(900), receiver.recv())
                .await
                .is_err(),
            "an idle repository must not emit repeated invalidations"
        );
        drop(handle);
    }

    struct InProcessRepositoryMonitor {
        stop: std::sync::mpsc::Sender<()>,
        worker: Option<std::thread::JoinHandle<()>>,
        /// HS2-GMYHNT: what the monitor's handle would ask a catch-up through.
        catch_up: super::RepositoryCatchUp,
        /// HS2-3YY505: what the monitor has done.
        probe: Arc<super::RepositoryMonitorProbe>,
    }

    impl Drop for InProcessRepositoryMonitor {
        fn drop(&mut self) {
            let _ = self.stop.send(());
            if let Some(worker) = self.worker.take() {
                let result = worker.join();
                if !std::thread::panicking() {
                    result.expect("in-process repository monitor exited cleanly");
                }
            }
        }
    }

    /// HS2-BN9MMJ: the native repository monitor on an in-process stream.
    /// HS2-HK5PMF: drop joins the worker before the temporary repository disappears.
    fn in_process_monitor(
        root: &std::path::Path,
        checkout_id: &str,
        events: tokio::sync::broadcast::Sender<super::ChangeEvent>,
        stream: &hotsheet_jobs::watch::InProcessStream,
    ) -> InProcessRepositoryMonitor {
        in_process_monitor_observing(root, checkout_id, events, stream, Default::default())
    }

    /// [`in_process_monitor`] sharing `registries` with the caller (HS2-D4QM8V).
    fn in_process_monitor_observing(
        root: &std::path::Path,
        checkout_id: &str,
        events: tokio::sync::broadcast::Sender<super::ChangeEvent>,
        stream: &hotsheet_jobs::watch::InProcessStream,
        registries: super::RegistryObservation,
    ) -> InProcessRepositoryMonitor {
        let monitor = spawn_in_process_monitor(root, checkout_id, events, stream, registries);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while monitor.probe.streams() == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the in-process stream never started"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        monitor
    }

    /// [`in_process_monitor_observing`] without waiting for the stream to start, so a test
    /// can hold that start (HS2-3YY505).
    fn spawn_in_process_monitor(
        root: &std::path::Path,
        checkout_id: &str,
        events: tokio::sync::broadcast::Sender<super::ChangeEvent>,
        stream: &hotsheet_jobs::watch::InProcessStream,
        registries: super::RegistryObservation,
    ) -> InProcessRepositoryMonitor {
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let catch_up = super::RepositoryCatchUp::default();
        let thread_catch_up = catch_up.clone();
        let probe = Arc::new(super::RepositoryMonitorProbe::on_stream(stream.clone()));
        let (root, checkout_id, thread_probe) =
            (root.to_path_buf(), checkout_id.to_owned(), probe.clone());
        let worker = std::thread::spawn(move || {
            super::run_native_repository_monitor_with(
                root,
                checkout_id,
                RepositoryMonitorSignals {
                    events,
                    event_log: Arc::new(Mutex::new(EventLog::default())),
                    milestone_settings: None,
                    registries,
                    catch_up: thread_catch_up,
                    probe: Default::default(),
                },
                stop_rx,
                false,
                &thread_probe,
            );
        });
        InProcessRepositoryMonitor {
            stop: stop_tx,
            worker: Some(worker),
            catch_up,
            probe,
        }
    }

    /// How long a slow-start test waits for an outcome on the in-process stream
    /// (HS2-3YY505): the bridge's 750 ms rounds and the monitor's settle many times over.
    const SLOW_START_BOUND: Duration = Duration::from_secs(30);

    fn wait_for_monitor(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + SLOW_START_BOUND;
        while !done() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// HS2-3YY505: while the native stream's start is held (a busy `fseventsd` holding
    /// FSEventStreamStart), the Git-status bridge announces a working-tree change before
    /// any stream exists, and announces it once: neither its next round nor the comparison
    /// that follows the stream's start repeats it. Once the stream is live the bridge reads
    /// no more, and a change the stream reports is announced once.
    #[tokio::test]
    async fn hs2_3yy505_the_repository_bridge_covers_a_slow_stream_start_then_stops() {
        let dir = tempfile::tempdir().unwrap();
        let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
        git(root, &["init", "--quiet"]);
        let (events, _) = tokio::sync::broadcast::channel(16);
        let mut receiver = events.subscribe();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        let gate = stream.hold_starts();
        let monitor =
            spawn_in_process_monitor(root, "checkout-slow", events, &stream, Default::default());
        assert!(
            gate.wait_for_waiting(1, SLOW_START_BOUND),
            "the monitor starts its stream"
        );
        let probe = monitor.probe.clone();

        std::fs::write(
            root.join("before-live.txt"),
            "written while the stream starts",
        )
        .unwrap();
        let event = tokio::time::timeout(SLOW_START_BOUND, receiver.recv())
            .await
            .expect("the bridge announced a change made while the stream started")
            .unwrap();
        assert_eq!(event.kind, "repository_changed");
        assert_eq!(event.store, "checkout-slow");
        assert_eq!(probe.streams(), 0, "announced before any stream started");
        assert_eq!(stream.starts(), 0);
        // A whole bridge round after the announcing one finds nothing new.
        let announced_by = probe.bridge_reads();
        wait_for_monitor("another bridge round", || {
            probe.bridge_reads() >= announced_by + 2
        });
        assert!(
            receiver.try_recv().is_err(),
            "the bridge announced one change twice"
        );

        gate.open();
        wait_for_monitor("the comparison that follows the stream's start", || {
            probe.streams() == 1 && probe.reads() >= 1
        });
        assert!(
            receiver.try_recv().is_err(),
            "the live monitor repeated a change the bridge announced"
        );
        let bridge_reads = probe.bridge_reads();

        std::fs::write(root.join("after-live.txt"), "reported by the stream").unwrap();
        stream.changed(&root.join("after-live.txt"));
        let event = tokio::time::timeout(SLOW_START_BOUND, receiver.recv())
            .await
            .expect("the live stream's change was announced")
            .unwrap();
        assert_eq!(event.kind, "repository_changed");
        // The broadcast can wake this task before the monitor records the read (HS2-CZ3E5R).
        wait_for_monitor("the completed live comparison", || probe.reads() >= 2);
        assert!(receiver.try_recv().is_err(), "one change, one announcement");
        assert_eq!(
            probe.bridge_reads(),
            bridge_reads,
            "the bridge stopped once the stream was live"
        );
        assert_eq!(probe.streams(), 1);
        drop(monitor);
    }

    /// HS2-3YY505: a monitor stopped while its stream's start is held exits without waiting
    /// for that start, and the stream that starts afterwards is dropped at once: no thread
    /// waits on the monitor and no registration outlives it.
    #[test]
    fn hs2_3yy505_stopping_the_repository_monitor_mid_start_leaks_no_thread_or_watcher() {
        let dir = tempfile::tempdir().unwrap();
        let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
        git(root, &["init", "--quiet"]);
        let (events, _) = tokio::sync::broadcast::channel(16);
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        let gate = stream.hold_starts();
        let monitor =
            spawn_in_process_monitor(root, "checkout-stop", events, &stream, Default::default());
        assert!(gate.wait_for_waiting(1, SLOW_START_BOUND));
        let probe = monitor.probe.clone();
        // Dropping stops the monitor and joins its thread.
        let (stopped_tx, stopped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(monitor);
            let _ = stopped_tx.send(());
        });
        stopped
            .recv_timeout(SLOW_START_BOUND)
            .expect("the monitor thread exited while its stream start was held");
        assert_eq!(gate.waiting(), 1, "the start is still held");
        assert_eq!(probe.streams(), 0);

        gate.open();
        wait_for_monitor("the late stream to start and be dropped", || {
            stream.starts() == 1 && stream.watched().is_empty()
        });
        assert_eq!(
            probe.streams(),
            0,
            "the stopped monitor never took the stream"
        );
    }

    /// The native monitor announces working-tree and commit changes, but not ignored build
    /// output, and stays silent while idle (HS2-4S9ENS). HS2-BN9MMJ: on the in-process
    /// stream, which reports the paths each change touches, so no `fseventsd` timing is
    /// involved; the waits below cover only the monitor's own settle and Git status read.
    #[tokio::test]
    async fn native_repository_monitor_announces_status_changes_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
        git(root, &["init", "--quiet"]);
        git(root, &["config", "user.email", "test@example.com"]);
        git(root, &["config", "user.name", "Test"]);
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        let mut receiver = events.subscribe();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        let _monitor = in_process_monitor(root, "checkout-7", events, &stream);
        // Let the read that follows the stream's start settle.
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        while receiver.try_recv().is_ok() {}

        let expect_change = async |receiver: &mut tokio::sync::broadcast::Receiver<_>, what| {
            let event: super::ChangeEvent =
                tokio::time::timeout(Duration::from_secs(10), receiver.recv())
                    .await
                    .unwrap_or_else(|_| panic!("{what} was not announced"))
                    .unwrap();
            assert_eq!(event.kind, "repository_changed");
            assert_eq!(event.store, "checkout-7");
        };
        let expect_quiet = async |receiver: &mut tokio::sync::broadcast::Receiver<_>, what| {
            let quiet: Result<Result<super::ChangeEvent, _>, _> =
                tokio::time::timeout(Duration::from_millis(1_500), receiver.recv()).await;
            assert!(quiet.is_err(), "{what} must not be announced");
        };

        std::fs::write(root.join("visible.txt"), "working tree").unwrap();
        stream.changed(&root.join("visible.txt"));
        expect_change(&mut receiver, "an untracked file").await;

        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::write(root.join("target/debug/artifact"), "build output").unwrap();
        stream.changed(&root.join("target/debug/artifact"));
        expect_quiet(&mut receiver, "ignored build output").await;

        git(root, &["add", "."]);
        stream.changed(&root.join(".git/index"));
        expect_change(&mut receiver, "staging").await;
        git(root, &["commit", "--quiet", "-m", "first"]);
        stream.changed(&root.join(".git/index"));
        stream.changed(&root.join(".git/HEAD"));
        expect_change(&mut receiver, "a commit").await;
        expect_quiet(&mut receiver, "an idle checkout").await;
    }

    /// HS2-GMYHNT: a stream that lags behind (held here, as a backlogged `fseventsd` holds
    /// its events) delays a working-tree change only until a client asks about the checkout:
    /// the catch-up request compares at once and announces the change, the held event is
    /// not announced again when it arrives, and a request with nothing changed is silent.
    #[tokio::test]
    async fn hs2_gmyhnt_a_catch_up_request_announces_a_change_a_held_stream_has_not_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
        git(root, &["init", "--quiet"]);
        let (events, _) = tokio::sync::broadcast::channel(16);
        let mut receiver = events.subscribe();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        let monitor = in_process_monitor(root, "checkout-lag", events, &stream);
        // Let the read that follows the stream's start settle.
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        while receiver.try_recv().is_ok() {}
        let quiet = async |receiver: &mut tokio::sync::broadcast::Receiver<super::ChangeEvent>,
                           what: &str| {
            let quiet = tokio::time::timeout(Duration::from_millis(1_500), receiver.recv()).await;
            assert!(quiet.is_err(), "{what} must not be announced");
        };

        stream.hold();
        std::fs::write(root.join("visible.txt"), "working tree").unwrap();
        stream.changed(&root.join("visible.txt"));
        quiet(&mut receiver, "a change the held stream has not reported").await;

        assert!(
            monitor.catch_up.request(),
            "the native monitor accepts catch-ups"
        );
        let event = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .expect("the catch-up announced the change")
            .unwrap();
        assert_eq!(event.kind, "repository_changed");
        assert_eq!(event.store, "checkout-lag");

        stream.release();
        quiet(&mut receiver, "the late event of an announced change").await;
        assert!(monitor.catch_up.request());
        quiet(&mut receiver, "a catch-up with nothing changed").await;
    }

    /// HS2-GMYHNT: a catch-up asks nothing of a monitor that never connected (the Git-status
    /// fallback and folder monitors compare on their own), and stops reaching a monitor
    /// that stopped.
    #[test]
    fn hs2_gmyhnt_a_catch_up_needs_a_running_native_monitor() {
        let catch_up = super::RepositoryCatchUp::default();
        assert!(!catch_up.request());
        let (events, received) = std::sync::mpsc::channel();
        catch_up.connect(events);
        assert!(catch_up.request());
        let delivered = received.try_recv().unwrap().unwrap();
        assert!(delivered.need_rescan());
        drop(received);
        assert!(!catch_up.request());
    }

    /// HS2-BN9MMJ: the repository monitor's real-stream smoke test. Once the platform's
    /// stream has started (the Git-status bridge has stopped), a working-tree write is
    /// announced only if that stream reports it. The bound fails only a delivery that never
    /// comes; a backlogged `fseventsd` delivered minutes late.
    #[tokio::test]
    async fn hs2_bn9mmj_smoke_native_repository_monitor_reports_a_real_write() {
        // HS2-9GGNQQ: a saturated `fseventsd` fails here, named, before the stream starts.
        crate::require_fsevents_round_trip();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet"]);
        let (events, _) = tokio::sync::broadcast::channel(16);
        let mut receiver = events.subscribe();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let probe = Arc::new(super::RepositoryMonitorProbe::default());
        let (thread_root, thread_probe) = (root.to_path_buf(), probe.clone());
        std::thread::spawn(move || {
            super::run_native_repository_monitor_with(
                thread_root,
                "checkout-smoke".into(),
                RepositoryMonitorSignals {
                    events,
                    event_log: Arc::new(Mutex::new(EventLog::default())),
                    milestone_settings: None,
                    registries: Default::default(),
                    catch_up: Default::default(),
                    probe: Default::default(),
                },
                stop_rx,
                true,
                &thread_probe,
            );
        });
        let bound = hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND;
        let deadline = tokio::time::Instant::now() + bound;
        while probe.streams() == 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the real stream never started"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The read that follows the start settles; nothing changed yet.
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        while receiver.try_recv().is_ok() {}
        std::fs::write(root.join("visible.txt"), "working tree").unwrap();
        let event = tokio::time::timeout(bound, receiver.recv())
            .await
            .expect("the real stream reported the write")
            .unwrap();
        assert_eq!(event.kind, "repository_changed");
        assert_eq!(event.store, "checkout-smoke");
        let _ = stop_tx.send(());
    }

    /// HS2-70JS8B: a group registry entry write (a rename by another process) and a write to the
    /// ignored remote-group overlay each announce `group_registry_changed` for the checkout, from
    /// the native and the Git-status monitor alike; an idle registry stays silent. HS2-BN9MMJ:
    /// the native monitor runs on the in-process stream, which reports each write.
    #[tokio::test]
    async fn repository_monitors_announce_group_registry_changes() {
        for name in ["native", "git"] {
            let dir = tempfile::tempdir().unwrap();
            let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
            git(root, &["init", "--quiet"]);
            // The overlay is machine-local and ignored, as in a real checkout.
            std::fs::write(root.join(".gitignore"), ".hotsheet2/groups-remote.json\n").unwrap();
            let registry = root.join(hotsheet_ticketing::groups::GROUP_REGISTRY_DIR);
            std::fs::create_dir_all(&registry).unwrap();
            std::fs::write(
                registry.join("01GROUPAAAAAAAAAAAAAAAAAAA.json"),
                r#"{"name":"Before"}"#,
            )
            .unwrap();
            let (events, _) = tokio::sync::broadcast::channel(32);
            let mut receiver = events.subscribe();
            let stream = hotsheet_jobs::watch::InProcessStream::default();
            let (_native, _git) = if name == "native" {
                (
                    Some(in_process_monitor(
                        root,
                        &format!("checkout-{name}"),
                        events,
                        &stream,
                    )),
                    None,
                )
            } else {
                (
                    None,
                    Some(
                        spawn_repository_monitor(
                            root.to_path_buf(),
                            format!("checkout-{name}"),
                            RepositoryMonitorSignals {
                                events,
                                event_log: Arc::new(Mutex::new(EventLog::default())),
                                milestone_settings: None,
                                registries: Default::default(),
                                catch_up: Default::default(),
                                probe: Default::default(),
                            },
                            true,
                            run_git_repository_monitor,
                        )
                        .unwrap(),
                    ),
                )
            };
            tokio::time::sleep(Duration::from_millis(1_000)).await;
            while receiver.try_recv().is_ok() {}
            let registry_event =
                async |receiver: &mut tokio::sync::broadcast::Receiver<super::ChangeEvent>,
                       what: &str| {
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                    loop {
                        let event = tokio::time::timeout_at(deadline, receiver.recv())
                            .await
                            .unwrap_or_else(|_| panic!("{name}: {what} was not announced"))
                            .unwrap();
                        if event.kind == "group_registry_changed" {
                            assert_eq!(event.id, format!("checkout-{name}"));
                            assert!(event.slug.is_empty() && event.message.is_none());
                            return;
                        }
                    }
                };

            let entry = registry.join("01GROUPAAAAAAAAAAAAAAAAAAA.json");
            std::fs::write(&entry, r#"{"name":"Renamed"}"#).unwrap();
            stream.changed(&entry);
            registry_event(&mut receiver, "a registry rename").await;
            let overlay =
                root.join(hotsheet_ticketing::groups::git_sync::GROUP_REMOTE_OVERLAY_FILE);
            std::fs::write(&overlay, r#"{"entries":[]}"#).unwrap();
            stream.changed(&overlay);
            registry_event(&mut receiver, "an overlay write").await;
            let quiet: Vec<_> = {
                tokio::time::sleep(Duration::from_millis(2_000)).await;
                std::iter::from_fn(|| receiver.try_recv().ok())
                    .filter(|event| event.kind == "group_registry_changed")
                    .collect()
            };
            assert!(
                quiet.is_empty(),
                "{name}: an idle registry was announced: {quiet:?}"
            );
        }
    }

    /// The registry announcements (`group_registry_changed`, `milestones_changed`) each client
    /// received until the monitor reported `sentinel`'s write as `repository_changed`. The
    /// monitor compares the registries before Git status in every pass, so by then it has
    /// compared every registry event delivered before the sentinel.
    async fn registry_announcements_until(
        clients: &mut [tokio::sync::broadcast::Receiver<super::ChangeEvent>],
        stream: &hotsheet_jobs::watch::InProcessStream,
        sentinel: &std::path::Path,
    ) -> Vec<Vec<String>> {
        std::fs::write(sentinel, "sentinel").unwrap();
        stream.changed(sentinel);
        let mut seen = Vec::new();
        for client in clients.iter_mut() {
            let mut kinds = Vec::new();
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let event = tokio::time::timeout_at(deadline, client.recv())
                    .await
                    .expect("the sentinel write was announced")
                    .unwrap();
                if event.kind == "repository_changed" {
                    break;
                }
                if event.kind == "group_registry_changed" || event.kind == "milestones_changed" {
                    kinds.push(event.kind);
                }
            }
            seen.push(kinds);
        }
        seen
    }

    /// HS2-D4QM8V: a registry write through this server is announced once to every client,
    /// whether its route announces before the monitor handles the file event or after it, for
    /// the group and the milestone registry alike. An edit by another process is still
    /// announced by the monitor, and a hidden staging file of an atomic write is not a change.
    #[tokio::test]
    async fn hs2_d4qm8v_a_hosted_registry_write_is_announced_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
        git(root, &["init", "--quiet"]);
        // Registry writes leave Git status alone here, so each `repository_changed` is a
        // sentinel's.
        std::fs::write(root.join(".gitignore"), ".hotsheet2/\n").unwrap();
        let groups = root.join(hotsheet_ticketing::groups::GROUP_REGISTRY_DIR);
        let milestones = root.join(hotsheet_ticketing::milestones::MILESTONE_REGISTRY_DIR);
        std::fs::create_dir_all(&groups).unwrap();
        std::fs::create_dir_all(&milestones).unwrap();
        let group = groups.join("01GROUPAAAAAAAAAAAAAAAAAAA.json");
        let milestone = milestones.join("7K3M9P2QXA.json");
        std::fs::write(&group, r#"{"name":"Before"}"#).unwrap();
        std::fs::write(&milestone, r#"{"title":"A","state":"open"}"#).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let event_log = Arc::new(Mutex::new(EventLog::default()));
        let registries = super::RegistryObservation::default();
        let stream = hotsheet_jobs::watch::InProcessStream::default();
        let _monitor = in_process_monitor_observing(
            root,
            "checkout-d4qm8v",
            events.clone(),
            &stream,
            registries.clone(),
        );
        // Two open clients of the checkout.
        let mut clients = [events.subscribe(), events.subscribe()];
        let mut sentinels = 0;
        let mut announced =
            async |clients: &mut [tokio::sync::broadcast::Receiver<super::ChangeEvent>]| {
                sentinels += 1;
                let sentinel = root.join(format!("sentinel-{sentinels}.txt"));
                registry_announcements_until(clients, &stream, &sentinel).await
            };
        assert_eq!(
            announced(&mut clients).await,
            [[""; 0]; 2],
            "the start is silent"
        );

        let hosted = |which: super::ObservedRegistry| {
            registries.announce_hosted_write(which, root, "checkout-d4qm8v", &events, &event_log)
        };
        for (which, path, kind) in [
            (
                super::ObservedRegistry::Groups,
                &group,
                "group_registry_changed",
            ),
            (
                super::ObservedRegistry::Milestones,
                &milestone,
                "milestones_changed",
            ),
        ] {
            // The route announces first; the file event arrives afterwards and stays silent.
            std::fs::write(path, format!(r#"{{"name":"{kind} route first"}}"#)).unwrap();
            assert!(hosted(which), "{kind}: the route announced its write");
            stream.changed(path);
            assert_eq!(announced(&mut clients).await, [[kind]; 2], "route first");

            // The monitor handles the file event first; the route's announcement stays silent.
            std::fs::write(path, format!(r#"{{"name":"{kind} watcher first"}}"#)).unwrap();
            stream.changed(path);
            assert_eq!(announced(&mut clients).await, [[kind]; 2], "watcher first");
            assert!(!hosted(which), "{kind}: the write was already announced");
            assert_eq!(announced(&mut clients).await, [[""; 0]; 2], "watcher first");

            // Another process edits the registry: the monitor announces it once.
            std::fs::write(path, format!(r#"{{"name":"{kind} external edit"}}"#)).unwrap();
            stream.changed(path);
            assert_eq!(announced(&mut clients).await, [[kind]; 2], "external edit");

            // A staging file beside an entry is never a registry state of its own.
            let staging = path.with_file_name(format!(".{kind}.json.1.0.tmp"));
            std::fs::write(&staging, "partial").unwrap();
            stream.changed(&staging);
            assert_eq!(announced(&mut clients).await, [[""; 0]; 2], "staging file");
            std::fs::remove_file(&staging).unwrap();
            stream.changed(&staging);
            assert_eq!(
                announced(&mut clients).await,
                [[""; 0]; 2],
                "staging removed"
            );
        }
    }

    /// HS2-F8SHC8: a monitor primes its registry observation on its own thread, after its first
    /// Git-status read, so a hosted write can land between the monitor's registration and its
    /// prime. The prime then absorbs the write; the route, comparing afterwards, must still
    /// announce it, once, and the monitor stays silent for it. Later writes announce as before.
    #[test]
    fn hs2_f8shc8_a_write_absorbed_by_a_monitors_prime_is_announced_by_its_route() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (events, mut client) = tokio::sync::broadcast::channel(64);
        let event_log = Arc::new(Mutex::new(EventLog::default()));
        for (which, registry_dir, kind) in [
            (
                super::ObservedRegistry::Groups,
                hotsheet_ticketing::groups::GROUP_REGISTRY_DIR,
                "group_registry_changed",
            ),
            (
                super::ObservedRegistry::Milestones,
                hotsheet_ticketing::milestones::MILESTONE_REGISTRY_DIR,
                "milestones_changed",
            ),
        ] {
            let registry_dir = root.join(registry_dir);
            std::fs::create_dir_all(&registry_dir).unwrap();
            let entry = registry_dir.join("01ENTRYAAAAAAAAAAAAAAAAAAA.json");
            let observation = super::RegistryObservation::default();
            let monitor = || {
                observation.announce_if_moved(which, root, "checkout-f8shc8", &events, &event_log)
            };
            let route = || {
                observation.announce_hosted_write(
                    which,
                    root,
                    "checkout-f8shc8",
                    &events,
                    &event_log,
                )
            };
            // The route writes, the starting monitor primes, then the route compares.
            std::fs::write(&entry, r#"{"name":"Synthetic before prime"}"#).unwrap();
            observation.prime(root);
            assert!(!monitor(), "{kind}: the monitor saw nothing new");
            assert!(route(), "{kind}: the route announced its absorbed write");
            assert!(!route(), "{kind}: once");
            assert!(!monitor(), "{kind}: the monitor stays silent for it");

            // A primed listing that already holds no hosted write still costs one announcement
            // at most, and a later write announces as before.
            std::fs::write(&entry, r#"{"name":"Synthetic after prime, longer"}"#).unwrap();
            assert!(route(), "{kind}: a later hosted write");
            assert!(!monitor(), "{kind}: its file event");
            std::fs::write(&entry, r#"{"name":"Synthetic external edit, longest"}"#).unwrap();
            assert!(monitor(), "{kind}: another process's edit");
            assert!(!route(), "{kind}: already announced");

            let announced = std::iter::from_fn(|| client.try_recv().ok())
                .filter(|event| event.kind == kind && event.id == "checkout-f8shc8")
                .count();
            assert_eq!(announced, 3, "{kind}");
        }
    }

    /// HS2-D4QM8V: the server's own announcement path shares the observation with the checkout's
    /// repository monitor: `AppState::announce_group_registry_changed` and
    /// `announce_milestones_changed` (what the group and milestone routes call after a write)
    /// emit once, and the Git-status monitor that compares the registries every round stays
    /// silent for that write, while it still announces another process's edit.
    #[tokio::test]
    async fn hs2_d4qm8v_server_registry_writes_are_not_announced_again_by_the_monitor() {
        let dir = tempfile::tempdir().unwrap();
        let root = hotsheet_sync::paths::canonicalize(dir.path())
            .unwrap()
            .join("code");
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "--quiet"]);
        let store = hotsheet_ticketing::FsStore::init_git(
            dir.path().join("tickets"),
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        let registry = dir.path().join("home/checkouts.json");
        let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
            .register(&root, None, None, vec![store.root().to_path_buf()])
            .unwrap();
        let state = crate::AppState::new(store, "secret".into())
            .unwrap()
            .with_machine_home(dir.path().join("home"))
            .with_checkout_registry(&registry);
        let groups = root.join(hotsheet_ticketing::groups::GROUP_REGISTRY_DIR);
        let milestones = root.join(hotsheet_ticketing::milestones::MILESTONE_REGISTRY_DIR);
        std::fs::create_dir_all(&groups).unwrap();
        std::fs::create_dir_all(&milestones).unwrap();
        let handle = spawn_repository_monitor(
            root.clone(),
            checkout.id.clone(),
            RepositoryMonitorSignals {
                events: state.events.clone(),
                event_log: state.event_log.clone(),
                milestone_settings: None,
                registries: Default::default(),
                catch_up: Default::default(),
                probe: Default::default(),
            },
            true,
            run_git_repository_monitor,
        )
        .unwrap();
        state
            .repository_watchers
            .lock()
            .unwrap()
            .insert(checkout.id.clone(), handle);
        let mut clients = [state.events.subscribe(), state.events.subscribe()];
        let count = |clients: &mut [tokio::sync::broadcast::Receiver<super::ChangeEvent>],
                     kind: &str| {
            clients
                .iter_mut()
                .map(|client| {
                    std::iter::from_fn(|| client.try_recv().ok())
                        .filter(|event| event.kind == kind && event.id == checkout.id)
                        .count()
                })
                .collect::<Vec<_>>()
        };
        // Longer than two monitor rounds (750 ms each at first).
        let rounds = || tokio::time::sleep(std::time::Duration::from_millis(2_000));
        rounds().await;
        assert_eq!(count(&mut clients, "group_registry_changed"), [0, 0]);

        for (dir, kind) in [
            (&groups, "group_registry_changed"),
            (&milestones, "milestones_changed"),
        ] {
            let entry = dir.join("01ENTRYAAAAAAAAAAAAAAAAAAA.json");
            std::fs::write(&entry, r#"{"name":"Hosted"}"#).unwrap();
            if kind == "group_registry_changed" {
                state.announce_group_registry_changed(&root);
            } else {
                state.announce_milestones_changed(&root);
            }
            rounds().await;
            assert_eq!(count(&mut clients, kind), [1, 1], "{kind}: a hosted write");
            std::fs::write(&entry, r#"{"name":"Edited elsewhere"}"#).unwrap();
            rounds().await;
            assert_eq!(
                count(&mut clients, kind),
                [1, 1],
                "{kind}: an external edit"
            );
        }
        drop(
            state
                .repository_watchers
                .lock()
                .unwrap()
                .remove(&checkout.id),
        );
    }

    /// HS2-9PYNCN: a milestone file created, edited, or removed by another process (or a pull)
    /// announces `milestones_changed` for the checkout, from the native and the Git-status
    /// monitor alike, and not `group_registry_changed`; an idle registry stays silent.
    #[tokio::test]
    async fn repository_monitors_announce_milestone_registry_changes() {
        for name in ["native", "git"] {
            let dir = tempfile::tempdir().unwrap();
            let root = &hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
            git(root, &["init", "--quiet"]);
            let registry = root.join(hotsheet_ticketing::milestones::MILESTONE_REGISTRY_DIR);
            std::fs::create_dir_all(&registry).unwrap();
            let (events, _) = tokio::sync::broadcast::channel(64);
            let mut receiver = events.subscribe();
            let stream = hotsheet_jobs::watch::InProcessStream::default();
            let (_native, _git) = if name == "native" {
                (
                    Some(in_process_monitor(
                        root,
                        &format!("checkout-{name}"),
                        events,
                        &stream,
                    )),
                    None,
                )
            } else {
                (
                    None,
                    Some(
                        spawn_repository_monitor(
                            root.to_path_buf(),
                            format!("checkout-{name}"),
                            RepositoryMonitorSignals {
                                events,
                                event_log: Arc::new(Mutex::new(EventLog::default())),
                                milestone_settings: None,
                                registries: Default::default(),
                                catch_up: Default::default(),
                                probe: Default::default(),
                            },
                            true,
                            run_git_repository_monitor,
                        )
                        .unwrap(),
                    ),
                )
            };
            tokio::time::sleep(Duration::from_millis(1_000)).await;
            while receiver.try_recv().is_ok() {}
            let milestones_event =
                async |receiver: &mut tokio::sync::broadcast::Receiver<super::ChangeEvent>,
                       what: &str| {
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                    loop {
                        let event = tokio::time::timeout_at(deadline, receiver.recv())
                            .await
                            .unwrap_or_else(|_| panic!("{name}: {what} was not announced"))
                            .unwrap();
                        assert_ne!(event.kind, "group_registry_changed", "{name}: {what}");
                        if event.kind == "milestones_changed" {
                            assert_eq!(event.id, format!("checkout-{name}"));
                            assert!(event.slug.is_empty() && event.message.is_none());
                            return;
                        }
                    }
                };
            let entry = registry.join("7K3M9P2QXA.json");
            // Create, edit, remove, then create again: each is announced.
            for (what, text) in [
                (
                    "a create",
                    Some("{\n  \"title\": \"A\",\n  \"state\": \"open\"\n}\n"),
                ),
                (
                    "an edit",
                    Some("{\n  \"title\": \"A\",\n  \"state\": \"closed\"\n}\n"),
                ),
                ("a removal", None),
                ("a re-create", Some("{\"title\":\"B\",\"state\":\"open\"}")),
            ] {
                match text {
                    Some(text) => std::fs::write(&entry, text).unwrap(),
                    None => std::fs::remove_file(&entry).unwrap(),
                }
                stream.changed(&entry);
                milestones_event(&mut receiver, what).await;
            }
            let quiet: Vec<_> = {
                tokio::time::sleep(Duration::from_millis(2_000)).await;
                std::iter::from_fn(|| receiver.try_recv().ok())
                    .filter(|event| event.kind == "milestones_changed")
                    .collect()
            };
            assert!(
                quiet.is_empty(),
                "{name}: an idle registry was announced: {quiet:?}"
            );
        }
    }

    #[test]
    fn expands_a_new_shard_dir_to_its_ticket_file() {
        // Reproduces the inotify new-subdir race deterministically (no real FS events):
        // only the directory event survives, and it must still yield the ticket file.
        let dir = tempfile::tempdir().unwrap();
        let shard = dir.path().join("tickets/01");
        std::fs::create_dir_all(&shard).unwrap();
        let ticket = shard.join("01ARZ3NDEKTSV4RRFFQ69G5FAV.md");
        std::fs::write(&ticket, "x").unwrap();
        std::fs::write(shard.join("README.txt"), "ignore").unwrap();

        // A directory-only event expands to just the .md file inside it.
        assert_eq!(
            expand_ticket_files(vec![shard.clone()]),
            vec![ticket.clone()]
        );
        // A direct .md file event passes through unchanged.
        assert_eq!(
            expand_ticket_files(vec![ticket.clone()]),
            vec![ticket.clone()]
        );
        // Non-.md paths are ignored.
        assert!(expand_ticket_files(vec![shard.join("README.txt")]).is_empty());
    }

    #[test]
    fn repository_invalidation_is_checkout_scoped_and_not_a_ticket_change() {
        let event = repository_change_event("checkout-42");
        assert_eq!(event.kind, "repository_changed");
        assert_eq!(event.store, "checkout-42");
        assert_eq!(event.id, "checkout-42");
        assert!(event.slug.is_empty());
    }
}

/// HS2-3R0C6G: the watcher keeps the store entry's index freshness current, so a slug
/// miss is final only while every queued event and repair has been applied.
#[cfg(test)]
mod freshness_tests {
    use super::in_process_native::InProcessStream;
    use super::{
        LIVE_RESYNC, QueuedSender, REARM_RESYNC, WatcherBackend, resync_event, watch_loop,
    };
    use crate::store_watch_scope::TicketsWatchScope;
    use hotsheet_index::IndexError;
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn store() -> (tempfile::TempDir, FsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        (dir, store)
    }

    fn create(store: &FsStore, title: &str) -> hotsheet_model::Ticket {
        create_with_id(store, Ulid::new(), title)
    }

    fn create_with_id(store: &FsStore, id: Ulid, title: &str) -> hotsheet_model::Ticket {
        ops::create(
            store,
            id,
            "HS",
            Timestamp::new("2026-10-16T00:00:00Z"),
            NewTicket {
                title: title.into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // HS2-R6FZ54: macOS FSEvents may spend tens of seconds in a native watch()
    // registration even when this test has the full Nextest runner. Wait for the
    // observable rearm result instead of mistaking registration latency for a lost watch.
    // HS2-190GDZ: a startup hook runs only after that registration, so it shares the bound.
    // HS2-BN9MMJ: under an `fseventsd` backlog a registration's proof and its events came
    // minutes late; every wait here ends at the state it needs, so the shared real-stream
    // bound only fails a delivery that never comes.
    fn native_deadline() -> Duration {
        if cfg!(target_os = "macos") {
            hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND
        } else {
            Duration::from_secs(30)
        }
    }

    fn wait_for_native_rearm(what: &str, mut done: impl FnMut() -> bool) {
        // HS2-JP9ZBH: a saturated `fseventsd` fails here, named; the deadline starts after.
        crate::require_fsevents_round_trip();
        let deadline = Instant::now() + native_deadline();
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn movable_watch_scopes() -> &'static [bool] {
        // HS2-VN96J5: on NTFS a watcher beneath the store prevents its parent
        // directory from moving. Windows production watches the root for that
        // reason; the tickets scope is movable only on Unix.
        if cfg!(windows) {
            &[true]
        } else {
            &[false, true]
        }
    }

    /// Drives the real watch loop with hand-fed events, walking the freshness states:
    /// starting → live → event queued → applied → events lost → rescanned → stopped.
    #[test]
    fn the_watch_loop_walks_every_freshness_transition() {
        let (dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let freshness = entry.freshness.clone();
        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        let tickets = dir.path().join("tickets");

        // Starting: a write made before the stream is live still resolves (walk).
        let early = create(&store, "written while the watcher started");
        assert!(!freshness.in_sync());
        assert_eq!(entry.resolve(&early.slug).unwrap().unwrap().id, early.id);

        // Live once the live resync is applied; it indexed the early write.
        tx.send(Ok(resync_event(&tickets, LIVE_RESYNC)));
        assert!(
            !freshness.in_sync(),
            "a queued resync is a pending reconcile"
        );
        wait_for("the live resync", || freshness.in_sync());
        assert_eq!(entry.resolve(&early.slug).unwrap().unwrap().id, early.id);
        assert!(entry.resolve("HS-NOSUCH").unwrap().is_none());

        // An external write whose event is queued: out of sync until it is applied, and
        // the miss walks in the meantime.
        let external = create(&store, "external write");
        let path = store.ticket_path(&external.id);
        tx.send(Ok(notify::Event::new(notify::EventKind::Any).add_path(path)));
        assert!(!freshness.in_sync());
        assert_eq!(
            entry.resolve(&external.slug).unwrap().unwrap().id,
            external.id
        );
        wait_for("the external write", || freshness.in_sync());
        assert_eq!(
            entry.resolve(&external.slug).unwrap().unwrap().id,
            external.id
        );

        // A write whose event never arrives is the documented blind spot: in sync, its
        // slug misses. A watcher error (possible lost events) rescans and finds it.
        let unseen = create(&store, "event never delivered");
        assert!(entry.resolve(&unseen.slug).unwrap().is_none());
        tx.send(Err(notify::Error::generic("simulated overflow")));
        assert!(!freshness.in_sync());
        wait_for("the rescan", || freshness.in_sync());
        assert_eq!(entry.resolve(&unseen.slug).unwrap().unwrap().id, unseen.id);

        // A rescan request behaves the same way.
        let rescanned = create(&store, "found by a rescan request");
        tx.send(Ok(
            notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan)
        ));
        wait_for("the rescan request", || freshness.in_sync());
        assert_eq!(
            entry.resolve(&rescanned.slug).unwrap().unwrap().id,
            rescanned.id
        );

        // Stopping the stream ends the loop and drops back to walking misses.
        drop(tx);
        looping.join().unwrap();
        assert!(!freshness.in_sync());
        let after_stop = create(&store, "written after the watcher stopped");
        assert_eq!(
            entry.resolve(&after_stop.slug).unwrap().unwrap().id,
            after_stop.id
        );
    }

    /// HS2-2J5V5W: a ticket file deleted while its event was dropped (FSEvents `MustScan`,
    /// an inotify overflow) is gone from the index once the rescan is applied, before the
    /// watcher reports itself live and verified again; for a rescan request and for a
    /// watcher error alike.
    #[test]
    fn hs2_2j5v5w_a_lost_event_rescan_removes_rows_whose_files_are_gone() {
        let (dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let freshness = entry.freshness.clone();
        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        let tickets = dir.path().join("tickets");
        tx.send(Ok(resync_event(&tickets, LIVE_RESYNC)));
        wait_for("the live resync", || freshness.in_sync());

        let indexed = |id: &Ulid| {
            hotsheet_sync::LockExt::lock_or_recover(&*entry.index)
                .content_hash(id)
                .unwrap()
        };
        let lost: [notify::Result<notify::Event>; 2] = [
            Ok(notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan)),
            Err(notify::Error::generic("simulated overflow")),
        ];
        for (round, event) in lost.into_iter().enumerate() {
            let doomed = create(&store, &format!("deleted while events were lost {round}"));
            let kept = create(&store, &format!("still present {round}"));
            for ticket in [&doomed, &kept] {
                tx.send(Ok(notify::Event::new(notify::EventKind::Any)
                    .add_path(store.ticket_path(&ticket.id))));
            }
            wait_for("both tickets indexed", || {
                freshness.in_sync() && indexed(&doomed.id).is_some() && indexed(&kept.id).is_some()
            });

            // The deletion's own event is dropped; only the lost-event signal arrives.
            std::fs::remove_file(store.ticket_path(&doomed.id)).unwrap();
            tx.send(event);
            assert!(!freshness.in_sync());
            wait_for("the rescan", || freshness.in_sync());
            assert_eq!(
                indexed(&doomed.id),
                None,
                "round {round}: the gone file's row is removed"
            );
            assert!(
                indexed(&kept.id).is_some(),
                "round {round}: a present ticket stays"
            );
            assert!(entry.resolve(&doomed.slug).unwrap().is_none());
        }
        drop(tx);
        looping.join().unwrap();
    }

    #[test]
    fn a_failed_index_write_keeps_misses_walking_until_its_repair_lands() {
        let (_dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        entry.freshness.set_live(true);
        assert!(entry.freshness.in_sync());

        let ticket = create(&store, "index write fails");
        assert!(!target.index_repairs.write_or_schedule(
            &entry,
            &target.store_id,
            ticket.id,
            |_| Err(IndexError::Store("injected".into())),
        ));
        assert!(!entry.freshness.in_sync());
        assert_eq!(entry.resolve(&ticket.slug).unwrap().unwrap().id, ticket.id);

        assert!(!target.index_repairs.repair(&entry, &target.store_id));
        assert!(entry.freshness.in_sync());
        assert_eq!(entry.resolve(&ticket.slug).unwrap().unwrap().id, ticket.id);
    }

    /// HS2-ZER3MA: each directory event schedules one re-read; a pending directory is not
    /// rescheduled, a taken re-read is gone, and a later event schedules a fresh one.
    #[test]
    fn hs2_zer3ma_a_shard_recheck_is_one_shot_per_directory_event() {
        use super::{SHARD_RECHECK_DELAY, ShardRechecks};
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let shard = std::path::PathBuf::from("tickets/01");
        let other = std::path::PathBuf::from("tickets/02");
        let mut rechecks = ShardRechecks::default();
        assert_eq!(rechecks.next_due(), None, "nothing pending at first");
        assert!(rechecks.take_due(at(10_000)).is_empty());

        rechecks.schedule(shard.clone(), start);
        // A repeated event for a pending directory neither duplicates nor postpones it.
        rechecks.schedule(shard.clone(), at(500));
        rechecks.schedule(other.clone(), at(300));
        assert_eq!(rechecks.next_due(), Some(start + SHARD_RECHECK_DELAY));
        assert!(
            rechecks.take_due(at(999)).is_empty(),
            "not due before the delay"
        );
        assert_eq!(rechecks.take_due(at(1_000)), vec![shard.clone()]);
        assert_eq!(
            rechecks.next_due(),
            Some(at(300) + SHARD_RECHECK_DELAY),
            "the interleaved directory keeps its own due time"
        );
        assert_eq!(rechecks.take_due(at(5_000)), vec![other]);
        assert_eq!(rechecks.next_due(), None, "a taken re-read never repeats");

        // Empty, then refilled by a later event for the same directory.
        rechecks.schedule(shard.clone(), at(6_000));
        assert_eq!(rechecks.take_due(at(7_000)), vec![shard]);
        assert!(rechecks.take_due(at(60_000)).is_empty());
    }

    /// HS2-ZER3MA: a due re-read indexes a ticket file that arrived with no event, and a
    /// re-read of a file already indexed announces nothing (idempotent).
    #[test]
    fn hs2_zer3ma_a_due_shard_recheck_indexes_only_unindexed_files() {
        use super::{SHARD_RECHECK_DELAY, ShardRechecks, apply_due_shard_rechecks};
        let (_dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        target.entry.freshness.set_live(true);
        let mut changes = target.events.subscribe();
        let ticket = create(&store, "landed without an event");
        let shard = store
            .ticket_path(&ticket.id)
            .parent()
            .unwrap()
            .to_path_buf();
        assert!(target.entry.resolve(&ticket.slug).unwrap().is_none());

        let mut rechecks = ShardRechecks::default();
        let applied = Instant::now();
        rechecks.schedule(shard.clone(), applied);
        assert!(!apply_due_shard_rechecks(&target, &mut rechecks, applied));
        assert!(target.entry.resolve(&ticket.slug).unwrap().is_none());
        assert!(apply_due_shard_rechecks(
            &target,
            &mut rechecks,
            applied + SHARD_RECHECK_DELAY
        ));
        assert_eq!(
            target.entry.resolve(&ticket.slug).unwrap().unwrap().id,
            ticket.id
        );
        let announced = changes.try_recv().unwrap();
        assert_eq!(
            (announced.kind.as_str(), announced.slug.as_str()),
            ("changed", ticket.slug.as_str())
        );

        // Already indexed: a second directory event's re-read is a no-op.
        rechecks.schedule(shard, applied);
        assert!(!apply_due_shard_rechecks(
            &target,
            &mut rechecks,
            applied + SHARD_RECHECK_DELAY
        ));
        assert!(changes.try_recv().is_err(), "nothing announced again");
        // A missing directory (removed since its event) is skipped quietly.
        rechecks.schedule(_dir.path().join("tickets/ZZ"), applied);
        assert!(!apply_due_shard_rechecks(
            &target,
            &mut rechecks,
            applied + SHARD_RECHECK_DELAY
        ));
    }

    /// HS2-ZER3MA: the real watch loop applies a new shard directory's event while the
    /// directory is still empty; the ticket file then lands with no event (the inotify
    /// window before the new directory's watch arms) and must still be indexed.
    #[test]
    fn hs2_zer3ma_a_file_landing_after_its_shard_event_is_indexed() {
        let (dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let freshness = entry.freshness.clone();
        let mut changes = target.events.subscribe();
        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        tx.send(Ok(resync_event(&dir.path().join("tickets"), LIVE_RESYNC)));
        wait_for("the live resync", || freshness.in_sync());

        for round in 0..2 {
            // Capture a real ticket's bytes, then empty its shard directory.
            let ticket = create(&store, &format!("late file {round}"));
            let path = store.ticket_path(&ticket.id);
            let shard = path.parent().unwrap().to_path_buf();
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();

            let folder = notify::EventKind::Create(notify::event::CreateKind::Folder);
            tx.send(Ok(notify::Event::new(folder).add_path(shard)));
            wait_for("the directory event", || freshness.in_sync());
            assert!(
                entry.resolve(&ticket.slug).unwrap().is_none(),
                "round {round}: the directory was empty when its event applied"
            );

            std::fs::write(&path, bytes).unwrap();
            wait_for("the one-shot shard re-read", || {
                entry.resolve(&ticket.slug).unwrap().is_some()
            });
            let announced = loop {
                let change = changes.try_recv().unwrap();
                if change.slug == ticket.slug {
                    break change;
                }
            };
            assert_eq!(announced.kind, "changed");
        }

        drop(tx);
        looping.join().unwrap();
    }

    #[test]
    fn hs2_2ca8a9_startup_leaves_a_removed_checkout_absent() {
        let fixture = tempfile::tempdir().unwrap();
        let checkout = fixture.path().join("checkout");
        let store = FsStore::init(checkout.join("store"), &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let moved = fixture.path().join("moved");
        std::fs::rename(&checkout, &moved).unwrap();
        assert!(!checkout.exists());

        let result = super::spawn_watcher_for(target, WatcherBackend::Poll);
        assert!(!checkout.exists(), "watcher created the removed checkout");
        let error = result
            .err()
            .expect("watcher must stop when the store is gone");
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(FsStore::open(moved.join("store")).is_ok());
    }

    #[test]
    fn hs2_2ca8a9_startup_initializes_the_missing_child_of_a_live_store() {
        let (dir, store) = store();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let tickets = dir.path().join("tickets");
        std::fs::remove_dir(&tickets).unwrap();

        let handle = super::spawn_watcher_for(target, WatcherBackend::Poll).unwrap();

        assert!(tickets.is_dir());
        wait_for("the watcher to go live", || entry.freshness.in_sync());
        drop(handle);
        wait_for("the watcher to stop", || !entry.freshness.in_sync());
    }

    #[test]
    fn hs2_2ca8a9_competing_startups_accept_a_shared_tickets_child() {
        let (dir, store) = store();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let tickets = dir.path().join("tickets");
        std::fs::remove_dir(&tickets).unwrap();

        let begin = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let peer_target = target.clone();
            let peer_begin = &begin;
            let peer = scope.spawn(move || {
                peer_begin.wait();
                let _handle = super::spawn_watcher_for(peer_target, WatcherBackend::Poll).unwrap();
            });
            begin.wait();
            let _handle = super::spawn_watcher_for(target, WatcherBackend::Poll).unwrap();
            peer.join().unwrap();
        });

        assert!(tickets.is_dir());
        assert!(FsStore::open(dir.path()).is_ok());
    }

    #[test]
    fn hs2_2ca8a9_startup_preserves_a_file_in_place_of_the_tickets_directory() {
        let (dir, store) = store();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let tickets = dir.path().join("tickets");
        std::fs::remove_dir(&tickets).unwrap();
        std::fs::write(&tickets, b"unrelated fixture file").unwrap();

        let result = super::spawn_watcher_for(target, WatcherBackend::Poll);
        let error = result.err().expect("a file cannot be watched as tickets");

        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&tickets).unwrap(), b"unrelated fixture file");
    }

    /// The deterministic polling backend goes live on its own, and a genuine miss then
    /// skips the walk while an external write still lands through the stream.
    #[test]
    fn a_running_watcher_goes_live_and_still_sees_external_writes() {
        let (_dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let handle = super::spawn_watcher_for(target, WatcherBackend::Poll).unwrap();
        wait_for("the watcher to go live", || entry.freshness.in_sync());
        assert!(entry.resolve("HS-NOSUCH").unwrap().is_none());

        let external = create(&store, "written by another process");
        wait_for("the external write to be indexed", || {
            entry
                .index
                .lock()
                .unwrap()
                .slug_candidates(&external.slug)
                .unwrap()
                == vec![external.id]
        });
        wait_for("the watcher to settle", || entry.freshness.in_sync());
        assert_eq!(
            entry.resolve(&external.slug).unwrap().unwrap().id,
            external.id
        );
        drop(handle);
        wait_for("the watcher to stop", || !entry.freshness.in_sync());
    }

    #[test]
    fn hs2_tfbfrp_a_batch_closes_after_a_quiet_gap_or_its_bound() {
        let opened = Instant::now();
        assert_eq!(
            super::watch_batch_wait(opened, opened),
            Some(super::WATCH_BATCH_QUIET)
        );
        let late = opened + super::WATCH_BATCH_MAX - Duration::from_millis(40);
        assert_eq!(
            super::watch_batch_wait(opened, late),
            Some(Duration::from_millis(40))
        );
        assert_eq!(
            super::watch_batch_wait(opened, opened + super::WATCH_BATCH_MAX),
            None
        );
        assert_eq!(
            super::watch_batch_wait(opened, opened + super::WATCH_BATCH_MAX * 3),
            None
        );
    }

    /// A stream that never pauses for the quiet gap kept the batch open, so a ticket
    /// write queued in it was never applied (HS2-TFBFRP). Each write must land while the
    /// stream continues, including repeated writes to the same ticket.
    #[test]
    fn hs2_tfbfrp_a_continuous_event_stream_does_not_starve_a_ticket_write() {
        let (dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let mut events = target.events.subscribe();
        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: entry.freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let noise = {
            let tx = tx.clone();
            let stop = stop.clone();
            let lock = dir.path().join("tickets").join("not-a-ticket.lock");
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    tx.send(Ok(
                        notify::Event::new(notify::EventKind::Any).add_path(lock.clone())
                    ));
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        };
        let ticket = create(&store, "written during a stream");
        let path = store.ticket_path(&ticket.id);
        let mut previous = "written during a stream";
        for title in ["first edit", "second edit"] {
            let body = std::fs::read_to_string(&path)
                .unwrap()
                .replace(previous, title);
            std::fs::write(&path, body).unwrap();
            previous = title;
            tx.send(Ok(
                notify::Event::new(notify::EventKind::Any).add_path(path.clone())
            ));
            wait_for("the ticket write to be applied mid-stream", || {
                while let Ok(event) = events.try_recv() {
                    if event.kind == "changed" && event.id == ticket.id.to_string() {
                        return true;
                    }
                }
                false
            });
            assert_eq!(
                entry
                    .index
                    .lock()
                    .unwrap()
                    .content_hash(&ticket.id)
                    .unwrap(),
                Some(hotsheet_index::hash_bytes(&std::fs::read(&path).unwrap()))
            );
        }
        assert!(!noise.is_finished(), "the stream was still running");
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        noise.join().unwrap();
        drop(tx);
        looping.join().unwrap();
    }

    /// HS2-MA28WR: a format activation writes a ticket at its suffix shard and removes its
    /// prefix-shard file. The removal, applied before or after the create and in its own
    /// batch, never deletes the ticket's row while the ticket exists at the other path; a
    /// ticket whose every path is gone is deleted.
    #[test]
    fn hs2_ma28wr_removing_one_shard_path_keeps_a_ticket_that_exists_at_another() {
        let (_dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let indexed = |id: &hotsheet_model::Ulid| {
            target.entry.index.lock().unwrap().content_hash(id).unwrap()
        };
        let prefix_path = |id: &hotsheet_model::Ulid| {
            let id = id.to_string();
            store
                .root()
                .join("tickets")
                .join(&id[..2])
                .join(format!("{id}.md"))
        };
        // HS2-XSEQ4Z: fixed ids. Current ULIDs start with `01`, so a random id ending in
        // `01` (1 in 1024) has one shard path for both layouts and nothing to migrate.
        for (removal_first, raw_id) in [
            (true, "01MA20RE9YS11GHNW5DPGY5R7Z"),
            (false, "01MA20RE9YS11GHNW5DPGY5RK4"),
        ] {
            let ticket = create_with_id(
                &store,
                Ulid::from_string(raw_id).unwrap(),
                &format!("migrated, removal first {removal_first}"),
            );
            let suffix = store.ticket_path(&ticket.id);
            let legacy = prefix_path(&ticket.id);
            assert_ne!(suffix, legacy, "the two layouts differ for this id");
            // Before the activation: the ticket lived at its prefix shard and was indexed there.
            std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
            std::fs::rename(&suffix, &legacy).unwrap();
            assert!(super::handle_path_change(&target, &legacy));
            assert!(indexed(&ticket.id).is_some());
            // The activation: suffix written, prefix removed; events in either order.
            std::fs::copy(&legacy, &suffix).unwrap();
            std::fs::remove_file(&legacy).unwrap();
            let events = if removal_first {
                [legacy.clone(), suffix.clone()]
            } else {
                [suffix.clone(), legacy.clone()]
            };
            for path in &events {
                super::handle_path_change(&target, path);
                assert!(
                    indexed(&ticket.id).is_some(),
                    "removal first {removal_first}: the row survives {}",
                    path.display()
                );
            }
            assert_eq!(
                target.entry.resolve(&ticket.slug).unwrap().unwrap().id,
                ticket.id
            );
            // Gone from every path: the row goes.
            std::fs::remove_file(&suffix).unwrap();
            assert!(super::handle_path_change(&target, &legacy));
            assert!(super::handle_path_change(&target, &suffix));
            assert_eq!(indexed(&ticket.id), None);
        }
        // HS2-XSEQ4Z: the id class that failed. Both layouts name one file, which is
        // indexed while it exists and deleted once it is gone.
        let ticket = create_with_id(
            &store,
            Ulid::from_string("01MA20RE9YS11GHNW5DPGY5R01").unwrap(),
            "one path for both layouts",
        );
        let path = store.ticket_path(&ticket.id);
        assert_eq!(path, prefix_path(&ticket.id), "both layouts coincide");
        assert!(super::handle_path_change(&target, &path));
        assert!(indexed(&ticket.id).is_some());
        std::fs::remove_file(&path).unwrap();
        assert!(super::handle_path_change(&target, &path));
        assert_eq!(indexed(&ticket.id), None);
    }

    /// HS2-5WD1NP: within the five-second echo window, a ticket reverted to bytes the
    /// server wrote, after another write moved the index on, is re-indexed rather than
    /// skipped as the server's own echo; the echo itself (the row already holding those
    /// bytes) stays silent.
    #[test]
    fn hs2_5wd1np_a_revert_to_the_servers_bytes_within_the_echo_window_is_indexed() {
        let (_dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let ticket = create(&store, "server wrote this");
        let path = store.ticket_path(&ticket.id);
        let indexed = || {
            target
                .entry
                .index
                .lock()
                .unwrap()
                .content_hash(&ticket.id)
                .unwrap()
        };
        // The server's own write: indexed, and its hash recorded as an echo.
        let server_bytes = std::fs::read(&path).unwrap();
        let server_hash = hotsheet_index::hash_bytes(&server_bytes);
        target
            .entry
            .index
            .lock()
            .unwrap()
            .upsert(&ticket, &path.display().to_string(), &server_hash)
            .unwrap();
        target.local_write_hashes.lock().unwrap().insert(
            (
                target.store_id.clone(),
                ticket.id.to_string(),
                server_hash.clone(),
            ),
            Instant::now(),
        );
        assert!(
            !super::handle_path_change(&target, &path),
            "the echo stays silent"
        );
        // An external write moves the index on.
        hotsheet_ticketing::ops::update(
            &store,
            &ticket.id,
            crate::now(),
            hotsheet_ticketing::TicketPatch {
                title: Some("edited elsewhere".into()),
                ..hotsheet_ticketing::TicketPatch::default()
            },
        )
        .unwrap();
        assert!(super::handle_path_change(&target, &path));
        assert_ne!(indexed().as_deref(), Some(server_hash.as_str()));
        // Within the echo window, the file goes back to the server's bytes.
        std::fs::write(&path, &server_bytes).unwrap();
        assert!(
            super::handle_path_change(&target, &path),
            "the revert is applied"
        );
        assert_eq!(indexed().as_deref(), Some(server_hash.as_str()));
        assert_eq!(
            target.entry.resolve(&ticket.slug).unwrap().unwrap().title,
            "server wrote this"
        );
    }

    /// HS2-G3HJZH: the CLI updates the shared index right after its own write, so the write
    /// can reach the watcher already indexed. It is still announced with its ticket id, once per
    /// distinct content however many file events report it; a later different write announces
    /// again; the server's own write (a local echo) stays silent.
    #[test]
    fn hs2_g3hjzh_an_external_write_already_indexed_is_announced_once() {
        let (_dir, store) = store();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let mut events = target.events.subscribe();
        let ticket = create(&store, "written by the CLI");
        let path = store.ticket_path(&ticket.id);
        // What the CLI does after writing: index the new bytes itself. Returns their hash.
        let cli_indexes = || {
            let current = store.read_ticket(&ticket.id).unwrap();
            let hash = hotsheet_index::hash_bytes(&std::fs::read(&path).unwrap());
            target
                .entry
                .index
                .lock()
                .unwrap()
                .upsert(&current, &path.display().to_string(), &hash)
                .unwrap();
            hash
        };
        let announced_ids =
            |events: &mut tokio::sync::broadcast::Receiver<crate::events::ChangeEvent>| {
                let mut ids = Vec::new();
                while let Ok(event) = events.try_recv() {
                    assert_eq!(
                        (event.kind.as_str(), event.slug.as_str()),
                        ("changed", ticket.slug.as_str())
                    );
                    ids.push(event.id);
                }
                ids
            };
        let rewrite = |title: &str| {
            hotsheet_ticketing::ops::update(
                &store,
                &ticket.id,
                crate::now(),
                hotsheet_ticketing::TicketPatch {
                    title: Some(title.into()),
                    ..hotsheet_ticketing::TicketPatch::default()
                },
            )
            .unwrap();
        };
        cli_indexes();
        // Several file events for one write: announced once, invalidation kept each time.
        for _ in 0..3 {
            assert!(super::handle_path_change(&target, &path));
        }
        assert_eq!(announced_ids(&mut events), [ticket.id.to_string()]);
        // A later CLI write with different content announces again, once.
        rewrite("written by the CLI again");
        cli_indexes();
        assert!(super::handle_path_change(&target, &path));
        assert!(super::handle_path_change(&target, &path));
        assert_eq!(announced_ids(&mut events), [ticket.id.to_string()]);
        // The server's own write is a local echo: nothing.
        rewrite("written by the server");
        let hash = cli_indexes();
        target.local_write_hashes.lock().unwrap().insert(
            (target.store_id.clone(), ticket.id.to_string(), hash),
            Instant::now(),
        );
        assert!(!super::handle_path_change(&target, &path));
        assert!(announced_ids(&mut events).is_empty());
    }

    #[test]
    fn hs2_r6fz54_rearm_resync_reconciles_removed_and_new_tickets() {
        let (dir, store) = store();
        let old = create(&store, "old store ticket");
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let mut events = target.events.subscribe();
        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: entry.freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        let tickets = dir.path().join("tickets");
        tx.send(Ok(resync_event(&tickets, LIVE_RESYNC)));
        wait_for("initial store to become live", || entry.freshness.in_sync());

        let away = dir.path().with_file_name(format!(
            "{}-away",
            dir.path().file_name().unwrap().to_string_lossy()
        ));
        std::fs::rename(dir.path(), &away).unwrap();
        entry.freshness.set_live(false);
        let replacement = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let new = create(&replacement, "replacement store ticket");
        tx.send(Ok(resync_event(&tickets, REARM_RESYNC)));
        wait_for("replacement store to reconcile", || {
            entry.freshness.in_sync()
        });
        assert!(
            entry
                .index
                .lock()
                .unwrap()
                .slug_candidates(&old.slug)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            entry
                .index
                .lock()
                .unwrap()
                .slug_candidates(&new.slug)
                .unwrap(),
            vec![new.id]
        );
        wait_for("replacement store to announce an index change", || {
            while let Ok(event) = events.try_recv() {
                if event.kind == "changed" && event.id.is_empty() {
                    return true;
                }
            }
            false
        });
        drop(tx);
        looping.join().unwrap();
        std::fs::remove_dir_all(away).unwrap();
    }

    #[tokio::test]
    async fn hs2_x1pcz6_rearm_and_patch_publish_each_milestone_move_once() {
        use hotsheet_sync::LockExt;
        use serde_json::json;

        let (dir, store) = store();
        let mut ticket = create(&store, "Milestone member");
        let milestone = "84Z13Q0S5X";
        ticket.milestone = Some(milestone.into());
        store.write_ticket(&ticket).unwrap();

        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let mut events = target.events.subscribe();
        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: entry.freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        let tickets = dir.path().join("tickets");

        // Persist the same link removal as PATCH, and let rearm consume the new file before
        // the route publishes its write. Wait for the aggregate event from that reconcile.
        ticket.milestone = None;
        store.write_ticket(&ticket).unwrap();
        tx.send(Ok(resync_event(&tickets, REARM_RESYNC)));
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let event = events.recv().await.unwrap();
                if event.kind == "changed" && event.id.is_empty() {
                    break;
                }
            }
        })
        .await
        .unwrap();
        state.changed_in(&entry, "updated", &ticket);

        // Reverse the order for relinking: the writer publishes first, then rearm runs.
        ticket.milestone = Some(milestone.into());
        store.write_ticket(&ticket).unwrap();
        state.changed_in(&entry, "updated", &ticket);
        tx.send(Ok(resync_event(&tickets, REARM_RESYNC)));
        drop(tx);
        looping.join().unwrap();

        // HS2-WFNQKA: read the change ring itself, which the channels mirror.
        let (events, overflow, seq) = state.event_log.with_lock(|log| {
            let (events, overflow) = log.since(0);
            (events, overflow, log.seq)
        });
        assert!(!overflow);
        let page = serde_json::to_value(&events).unwrap();
        let events = page.as_array().unwrap();
        let moves: Vec<_> = events
            .iter()
            .filter_map(|event| event.get("milestone"))
            .collect();
        assert_eq!(
            moves,
            [
                &json!({"from": milestone, "to": null}),
                &json!({"from": null, "to": milestone})
            ],
            "{page}"
        );
        assert_eq!(json!(seq), events.last().unwrap()["cursor"]);
    }

    #[test]
    fn hs2_r6fz54_rearm_resync_invalidates_a_corrupt_source_hash() {
        let (_dir, store) = store();
        let ticket = create(&store, "healthy before rearm");
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let mut events = target.events.subscribe();
        let healthy_hash = entry
            .index
            .lock()
            .unwrap()
            .content_hash(&ticket.id)
            .unwrap();
        let corrupt_bytes = format!(
            "{}unexpected trailing content\n",
            hotsheet_model::to_file_string(&ticket)
        );
        std::fs::write(store.ticket_path(&ticket.id), corrupt_bytes.as_bytes()).unwrap();

        let (raw, rx) = std::sync::mpsc::channel();
        let tx = QueuedSender {
            tx: raw,
            freshness: entry.freshness.clone(),
        };
        let looping = std::thread::spawn(move || watch_loop(rx, target));
        tx.send(Ok(resync_event(
            &store.root().join("tickets"),
            REARM_RESYNC,
        )));
        let corrupt_hash = hotsheet_index::hash_bytes(corrupt_bytes.as_bytes());
        assert_ne!(healthy_hash.as_deref(), Some(corrupt_hash.as_str()));
        wait_for("corrupt source hash to be recorded during rearm", || {
            entry.freshness.in_sync()
                && entry
                    .index
                    .lock()
                    .unwrap()
                    .content_hash(&ticket.id)
                    .unwrap()
                    .as_deref()
                    == Some(corrupt_hash.as_str())
        });
        assert_eq!(
            entry
                .index
                .lock()
                .unwrap()
                .slug_candidates(&ticket.slug)
                .unwrap(),
            vec![ticket.id],
            "the last healthy row stays indexed"
        );
        wait_for("corrupt source hash to invalidate clients", || {
            while let Ok(event) = events.try_recv() {
                if event.kind == "changed" && event.id.is_empty() {
                    return true;
                }
            }
            false
        });
        drop(tx);
        looping.join().unwrap();
    }

    /// HS2-70RN33: on the in-process stream wherever a root watch is supported
    /// ([`behaviour_stream`]); the root watch reports the moves and drives each rearm.
    #[test]
    fn hs2_r6fz54_native_watcher_rearms_after_store_recreation() {
        for &watch_root in movable_watch_scopes() {
            let stream = behaviour_stream();
            let stream = stream.as_ref();
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("store");
            let away = parent.path().join("away");
            let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let old = create(&store, "old store ticket");
            let state = crate::AppState::new(store, "secret".into()).unwrap();
            let target = super::default_watch_target(&state);
            let entry = target.entry.clone();
            let scope = Arc::new(TicketsWatchScope::new(&root, watch_root));
            let handle = spawn_scoped(target, scope, Default::default(), stream);
            wait_on(stream, "native watcher to become live", || {
                entry.freshness.in_sync()
            });

            std::fs::rename(&root, &away).unwrap();
            wait_on(
                stream,
                &format!("deleted store to be marked out of sync (watch_root={watch_root})"),
                || !entry.freshness.in_sync(),
            );
            let replacement = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let first = create(&replacement, "replacement ticket");
            report_recreated(stream, &replacement, &[&first]);
            wait_on(stream, "recreated store to replace its index", || {
                entry.freshness.in_sync()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&old.slug)
                        .unwrap()
                        .is_empty()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&first.slug)
                        .unwrap()
                        == vec![first.id]
            });
            let later = create(&replacement, "external write after rearm");
            report_write(stream, &replacement, &later);
            // HS2-P702Y8: a lagging stream answers through the bridge instead.
            entry.freshness.request_verification();
            wait_on(
                stream,
                "rearmed native watch to index an external write",
                || {
                    entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&later.slug)
                        .unwrap()
                        == vec![later.id]
                },
            );

            std::fs::rename(&root, parent.path().join("away-again")).unwrap();
            wait_on(
                stream,
                &format!("second removal to mark the store out of sync (watch_root={watch_root})"),
                || !entry.freshness.in_sync(),
            );
            let replacement = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let second = create(&replacement, "second replacement ticket");
            report_recreated(stream, &replacement, &[&second]);
            wait_on(stream, "second recreation to replace its index", || {
                entry.freshness.in_sync()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&later.slug)
                        .unwrap()
                        .is_empty()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&second.slug)
                        .unwrap()
                        == vec![second.id]
            });
            drop(handle);
        }
    }

    /// A hosted store at `<temp>/projects/store` with a busy sibling project beside it.
    struct SiblingLayout {
        temp: tempfile::TempDir,
        parent: std::path::PathBuf,
        root: std::path::PathBuf,
        sibling: std::path::PathBuf,
        store: FsStore,
    }

    fn sibling_layout() -> SiblingLayout {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("projects");
        let root = parent.join("store");
        let sibling = parent.join("other-project/target/debug");
        std::fs::create_dir_all(&sibling).unwrap();
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        SiblingLayout {
            temp,
            parent,
            root,
            sibling,
            store,
        }
    }

    /// How long a test on the in-process stream waits for an outcome (HS2-VNR1AF, as
    /// `stream_proof_tests`): no `fseventsd` timing is involved, only the bridge's poll, the
    /// batch bound and the first probe waits, many times over on a loaded runner.
    const IN_PROCESS_BOUND: Duration = Duration::from_secs(30);

    /// Wait for `done`: within [`IN_PROCESS_BOUND`] on the in-process stream, else within the
    /// real-stream bound ([`wait_for_native_rearm`]).
    fn wait_on(stream: Option<&InProcessStream>, what: &str, mut done: impl FnMut() -> bool) {
        if stream.is_none() {
            return wait_for_native_rearm(what, done);
        }
        let deadline = Instant::now() + IN_PROCESS_BOUND;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// HS2-70RN33: the stream a store-watcher behaviour test runs on. Where a root watch
    /// reports the root's moves and recreations (macOS, Linux), the in-process one, so an
    /// `fseventsd` backlog cannot hold a write past the wait; the root watch and the files
    /// stay real. Windows still registers the parent (HS2-PR9X5H) and keeps the platform
    /// stream.
    fn behaviour_stream() -> Option<InProcessStream> {
        hotsheet_jobs::watch::RootWatch::supported().then(InProcessStream::default)
    }

    /// How long a startup hook's report is awaited on `stream` (as [`wait_on`]).
    fn bound_on(stream: Option<&InProcessStream>) -> Duration {
        if stream.is_some() {
            IN_PROCESS_BOUND
        } else {
            native_deadline()
        }
    }

    /// The store watcher with `scope`'s directories and `hooks`, on `stream` when given.
    fn spawn_scoped(
        target: super::WatchTarget,
        scope: Arc<TicketsWatchScope>,
        hooks: super::StartupHooks,
        stream: Option<&InProcessStream>,
    ) -> super::WatchHandle {
        // HS2-JP9ZBH: on the platform stream, a saturated `fseventsd` fails here, named,
        // before the stream starts.
        if stream.is_none() {
            crate::require_fsevents_round_trip();
        }
        super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            scope,
            super::StartupHooks {
                stream: stream.and_then(InProcessStream::hooks),
                ..hooks
            },
        )
        .unwrap()
    }

    /// Report a store created at a watched path on `stream`, as the platform reports it to
    /// the root's shallow registration (HS2-VNR1AF: the root can be reported before
    /// `tickets/` exists), then each of `tickets` written into it.
    fn report_recreated(
        stream: Option<&InProcessStream>,
        store: &FsStore,
        tickets: &[&hotsheet_model::Ticket],
    ) {
        let Some(stream) = stream else {
            return;
        };
        for dir in [store.root().to_path_buf(), store.root().join("tickets")] {
            stream.report(
                notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::Folder))
                    .add_path(dir),
            );
        }
        for ticket in tickets {
            stream.wrote(store, ticket);
        }
    }

    /// Report `ticket` written into `store` on `stream`, when given.
    fn report_write(
        stream: Option<&InProcessStream>,
        store: &FsStore,
        ticket: &hotsheet_model::Ticket,
    ) {
        if let Some(stream) = stream {
            stream.wrote(store, ticket);
        }
    }

    /// Start the production store watcher, or the parent registration HS2-AZFCB6 replaced
    /// (`parent_monitor`), and wait until it is live. HS2-VNR1AF: on `stream` when given,
    /// instead of the platform stream; the root watch stays the platform's.
    fn live_store_watcher(
        state: &crate::AppState,
        root: &std::path::Path,
        parent_monitor: bool,
        stream: Option<&InProcessStream>,
    ) -> (super::WatchHandle, crate::multistore::StoreEntry) {
        // HS2-JP9ZBH: on the platform stream, a saturated `fseventsd` fails here, named,
        // before the stream starts.
        if stream.is_none() {
            crate::require_fsevents_round_trip();
        }
        let target = super::default_watch_target(state);
        let entry = target.entry.clone();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            Arc::new(TicketsWatchScope::for_store(root)),
            super::StartupHooks {
                parent_monitor,
                stream: stream.and_then(InProcessStream::hooks),
                ..Default::default()
            },
        )
        .unwrap();
        wait_on(stream, "native watcher to become live", || {
            entry.freshness.in_sync() && !handle.native_bridge_held()
        });
        (handle, entry)
    }

    fn indexed(entry: &crate::multistore::StoreEntry, ticket: &hotsheet_model::Ticket) -> bool {
        entry
            .index
            .lock()
            .unwrap()
            .slug_candidates(&ticket.slug)
            .unwrap()
            == vec![ticket.id]
    }

    /// This process's CPU time so far (user and system); zero where not measured.
    fn process_cpu() -> Duration {
        #[cfg(unix)]
        {
            // SAFETY: `usage` is plain data that `getrusage` fills for this process.
            let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
            // SAFETY: a valid destination for the calling process's usage.
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
            let time = |value: libc::timeval| {
                Duration::from_secs(value.tv_sec as u64)
                    + Duration::from_micros(value.tv_usec as u64)
            };
            time(usage.ru_utime) + time(usage.ru_stime)
        }
        #[cfg(not(unix))]
        Duration::ZERO
    }

    /// Write `files` files into a sibling project of the store, then one ticket into the
    /// store, and wait for that ticket to be indexed. Returns the native deliveries in
    /// between (FSEvents reports in order, so a sibling event would have arrived by then),
    /// the process CPU time spent, and whether a root watch replaced the parent watch.
    /// notify drops events outside its non-recursive paths in its own callback, before
    /// these are counted: the records the parent registration routed to the process are
    /// measured in `hotsheet-jobs` (`hs2_azfcb6_measure_records_routed_*`).
    /// HS2-VNR1AF: on `stream` when given, which is handed every write as the platform's
    /// recursive stream would see it and routes it only to registered directories.
    fn sibling_churn_deliveries(
        parent_monitor: bool,
        files: usize,
        stream: Option<&InProcessStream>,
    ) -> (u64, Duration, bool) {
        let layout = sibling_layout();
        let state = crate::AppState::new(layout.store.clone(), "secret".into()).unwrap();
        let (handle, entry) = live_store_watcher(&state, &layout.root, parent_monitor, stream);
        let (before, root_watch) = handle.native_deliveries();
        let cpu = process_cpu();
        for index in 0..files {
            let path = layout.sibling.join(format!("out-{index}.o"));
            std::fs::write(&path, b"x").unwrap();
            if let Some(stream) = stream {
                stream.report(
                    notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File))
                        .add_path(path),
                );
            }
        }
        let marker = create(&layout.store, "written after the sibling churn");
        if let Some(stream) = stream {
            stream.wrote(&layout.store, &marker);
        }
        wait_on(stream, "the ticket after the churn to be indexed", || {
            indexed(&entry, &marker)
        });
        let (after, _) = handle.native_deliveries();
        (after - before, process_cpu() - cpu, root_watch)
    }

    /// HS2-AZFCB6: the store watcher no longer registers its parent with FSEvents, whose
    /// streams are recursive: thousands of writes in a sibling project deliver nothing,
    /// and a ticket written after them is still indexed. HS2-CRXWR9: Linux and Windows use a
    /// root watch too, which wakes on the parent's entries but reports nothing for them
    /// (Windows keeps the parent registration until HS2-PR9X5H).
    /// HS2-VNR1AF: what decides this is which directories the watcher registers, so it runs
    /// on the in-process stream, which routes the churn as a recursive platform stream would;
    /// under an `fseventsd` backlog the real stream held the marker past the test runner's
    /// limit. The parent registration it replaced receives the churn on the same stream, so
    /// the bound discriminates. HS2-70RN33: only `store_root_scope_tests::hs2_vn96j5_smoke_*`
    /// keeps the real stream.
    #[test]
    fn hs2_azfcb6_sibling_churn_never_reaches_the_store_watcher() {
        // Windows registers the parent (HS2-PR9X5H), whose sibling events only notify's own
        // non-recursive filter drops, so it stays on the platform stream.
        let stream = hotsheet_jobs::watch::RootWatch::supported().then(InProcessStream::default);
        let (delivered, _, root_watch) = sibling_churn_deliveries(false, 3000, stream.as_ref());
        assert_eq!(root_watch, hotsheet_jobs::watch::RootWatch::supported());
        // The ticket write itself: its file, the staged write and the shard directory.
        assert!(
            delivered < 40,
            "{delivered} deliveries for one ticket write"
        );
        if root_watch {
            let stream = InProcessStream::default();
            let (delivered, _, _) = sibling_churn_deliveries(true, 3000, Some(&stream));
            assert!(
                delivered >= 3000,
                "the parent registration received {delivered} deliveries"
            );
        }
    }

    /// HS2-AZFCB6 measurement: deliveries after notify's filter and the server process CPU
    /// with the parent registration it replaced against the root watch, under the same
    /// sibling churn. Run explicitly:
    /// `HS2_AZFCB6_FILES=20000 cargo nextest run -p hotsheet-server --lib --run-ignored only
    /// -E 'test(/hs2_azfcb6_measure/)' --no-capture`.
    #[test]
    #[ignore = "measurement harness for HS2-AZFCB6; prints before/after numbers"]
    fn hs2_azfcb6_measure_sibling_churn_with_and_without_the_parent_watch() {
        let files = std::env::var("HS2_AZFCB6_FILES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(10_000);
        for round in 0..2 {
            for parent_monitor in [true, false] {
                let (delivered, cpu, root_watch) =
                    sibling_churn_deliveries(parent_monitor, files, None);
                eprintln!(
                    "HS2-AZFCB6 round={round} files={files} parent_watch={parent_monitor} \
                     root_watch={root_watch} deliveries={delivered} process_cpu_ms={}",
                    cpu.as_millis()
                );
            }
        }
    }

    /// HS2-CP4HJ7 measurement: how long a native store registration blocks while sibling
    /// loops churn files (each creates and then deletes 200 files in its own temporary
    /// directory, as the HS2-P702Y8 reproducer does). It times the production registration
    /// (notify 6: `watch` the root, then `watch` the tickets directory, which stops and
    /// restarts the stream) against one batched start of both paths (`PathWatcher`, which
    /// commits every path before the stream starts once), and each one's drop. Run
    /// explicitly: `HS2_CP4HJ7_LOOPS=4 HS2_CP4HJ7_ROUNDS=10 cargo nextest run -p
    /// hotsheet-server --lib --run-ignored only -E 'test(/hs2_cp4hj7_measure/)' --no-capture`.
    #[test]
    #[ignore = "measurement harness for HS2-CP4HJ7; prints registration latencies"]
    fn hs2_cp4hj7_measure_native_registration_under_churn() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let setting = |name: &str, default: usize| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        let (loops, rounds) = (
            setting("HS2_CP4HJ7_LOOPS", 4),
            setting("HS2_CP4HJ7_ROUNDS", 10),
        );
        let stop = Arc::new(AtomicBool::new(false));
        let churn: Vec<_> = (0..loops)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let dir = tempfile::tempdir().unwrap();
                    while !stop.load(Ordering::Relaxed) {
                        for index in 0..200 {
                            let _ = std::fs::write(dir.path().join(format!("f{index}")), b"x");
                        }
                        for index in 0..200 {
                            let _ = std::fs::remove_file(dir.path().join(format!("f{index}")));
                        }
                    }
                })
            })
            .collect();
        let mut rows: Vec<[Duration; 5]> = Vec::new();
        for round in 0..rounds {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("store");
            let tickets = root.join("tickets");
            std::fs::create_dir_all(&tickets).unwrap();
            let started = Instant::now();
            let mut sequential = crate::watcher::recommended_stream(Box::new(|_| {})).unwrap();
            sequential
                .watch(&root, notify::RecursiveMode::NonRecursive)
                .unwrap();
            let first = started.elapsed();
            sequential
                .watch(&tickets, notify::RecursiveMode::Recursive)
                .unwrap();
            let both = started.elapsed();
            let dropping = Instant::now();
            drop(sequential);
            let sequential_drop = dropping.elapsed();
            let started = Instant::now();
            let batched = hotsheet_jobs::watch::PathWatcher::start(
                &[
                    (&root, hotsheet_jobs::watch::RecursiveMode::NonRecursive),
                    (&tickets, hotsheet_jobs::watch::RecursiveMode::Recursive),
                ],
                |_| {},
            )
            .unwrap();
            let batched_start = started.elapsed();
            let dropping = Instant::now();
            drop(batched);
            let batched_drop = dropping.elapsed();
            eprintln!(
                "HS2-CP4HJ7 round={round} loops={loops} first_watch_ms={} both_watches_ms={} \
                 sequential_drop_ms={} batched_start_ms={} batched_drop_ms={}",
                first.as_millis(),
                both.as_millis(),
                sequential_drop.as_millis(),
                batched_start.as_millis(),
                batched_drop.as_millis()
            );
            rows.push([first, both, sequential_drop, batched_start, batched_drop]);
        }
        stop.store(true, Ordering::Relaxed);
        for worker in churn {
            worker.join().unwrap();
        }
        let names = [
            "first_watch",
            "both_watches",
            "sequential_drop",
            "batched_start",
            "batched_drop",
        ];
        for (column, name) in names.iter().enumerate() {
            let mut values: Vec<Duration> = rows.iter().map(|row| row[column]).collect();
            values.sort();
            if let (Some(median), Some(max)) = (values.get(values.len() / 2), values.last()) {
                eprintln!(
                    "HS2-CP4HJ7 summary loops={loops} {name} median_ms={} max_ms={}",
                    median.as_millis(),
                    max.as_millis()
                );
            }
        }
    }

    /// HS2-AZFCB6 (HS2-R6FZ54 transitions through the root watch): a store moved away and
    /// back, its parent renamed away and back, and the parent removed and recreated with a
    /// new store. Writes made while the store was away are reconciled once it returns,
    /// and writes after each transition are indexed.
    /// HS2-VNR1AF: where a root watch reports the root's moves (macOS, Linux), the store's
    /// own stream is the in-process one and each write is reported on it, so an `fseventsd`
    /// backlog cannot hold a write past the wait; the root watch and the files stay real.
    /// HS2-70RN33: only `store_root_scope_tests::hs2_vn96j5_smoke_*` keeps the real stream.
    #[test]
    fn hs2_azfcb6_the_store_watcher_follows_its_root_without_the_parent() {
        let layout = sibling_layout();
        let SiblingLayout {
            temp,
            parent,
            root,
            store,
            ..
        } = &layout;
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        // Windows still registers the parent (HS2-PR9X5H) and stays on the platform stream.
        let stream = hotsheet_jobs::watch::RootWatch::supported().then(InProcessStream::default);
        let stream = stream.as_ref();
        let wrote = |store: &FsStore, ticket: &hotsheet_model::Ticket| {
            if let Some(stream) = stream {
                stream.wrote(store, ticket);
            }
        };
        let (handle, entry) = live_store_watcher(&state, root, false, stream);
        assert_eq!(
            handle.native_deliveries().1,
            hotsheet_jobs::watch::RootWatch::supported()
        );

        // Moved away, written to while away, moved back.
        let away = parent.join("store-away");
        std::fs::rename(root, &away).unwrap();
        wait_on(stream, "the moved store to be out of sync", || {
            !entry.freshness.in_sync()
        });
        let while_away = create(&FsStore::open(&away).unwrap(), "written while away");
        std::fs::rename(&away, root).unwrap();
        wait_on(stream, "the returned store to reconcile", || {
            entry.freshness.in_sync() && indexed(&entry, &while_away)
        });
        let after_return = create(store, "written after the return");
        wrote(store, &after_return);
        wait_on(stream, "a write after the return", || {
            indexed(&entry, &after_return)
        });

        // The parent renamed away and back.
        let moved_parent = temp.path().join("projects-moved");
        // HS2-PR9X5H: NTFS refuses to rename a directory while a handle is open beneath it,
        // and the platform stream holds the store root on Windows (HS2-C3REQ1), so a hosted
        // store's parent cannot be renamed there. The refusal changes nothing: the store
        // stays in sync and a later write is indexed.
        if cfg!(windows) && stream.is_none() {
            let refused = std::fs::rename(parent, &moved_parent).unwrap_err();
            assert_eq!(
                refused.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{refused}"
            );
            assert!(root.is_dir() && !moved_parent.exists());
            let after_refusal = create(store, "written after the refused parent rename");
            wait_on(stream, "a write after the refused parent rename", || {
                entry.freshness.in_sync() && indexed(&entry, &after_refusal)
            });
            // The removal below needs the root watch, which Windows has not enabled yet.
            return;
        }
        std::fs::rename(parent, &moved_parent).unwrap();
        let while_parent_away = create(
            &FsStore::open(moved_parent.join("store")).unwrap(),
            "written while the parent was away",
        );
        std::fs::rename(&moved_parent, parent).unwrap();
        // macOS reconciles on the return itself; Linux inotify follows the moved directory
        // and reconciles with the next admitted event (the store-scope guard, HS2-MY8BWM).
        let after_parent = create(store, "written after the parent returned");
        wrote(store, &after_parent);
        wait_on(
            stream,
            "the store to reconcile after its parent returned",
            || {
                entry.freshness.in_sync()
                    && indexed(&entry, &while_parent_away)
                    && indexed(&entry, &after_parent)
            },
        );

        // The parent removed, then recreated with a new store at the same path. A watch on
        // the parent's inode or handle would end with it; the root watch falls back to the
        // grandparent until the parent returns (HS2-CRXWR9). Windows still watches the parent
        // until its root watch has run there (HS2-PR9X5H).
        if !hotsheet_jobs::watch::RootWatch::supported() {
            return;
        }
        let old = after_parent;
        std::fs::remove_dir_all(parent).unwrap();
        wait_on(stream, "the removed store to be out of sync", || {
            !entry.freshness.in_sync()
        });
        let replacement = FsStore::init(root, &StoreMetadata::new("HS")).unwrap();
        // The recreated directories, as the platform reports them to the root's shallow
        // registration: the root watch can report the root before `tickets/` exists.
        if let Some(stream) = stream {
            for dir in [root.to_path_buf(), root.join("tickets")] {
                stream.report(
                    notify::Event::new(notify::EventKind::Create(
                        notify::event::CreateKind::Folder,
                    ))
                    .add_path(dir),
                );
            }
        }
        let first = create(&replacement, "in the recreated store");
        wrote(&replacement, &first);
        wait_on(stream, "the recreated store to replace the index", || {
            entry.freshness.in_sync()
                && indexed(&entry, &first)
                && entry
                    .index
                    .lock()
                    .unwrap()
                    .slug_candidates(&old.slug)
                    .unwrap()
                    .is_empty()
        });
        let later = create(&replacement, "after the recreation");
        wrote(&replacement, &later);
        wait_on(stream, "a write after the recreation", || {
            indexed(&entry, &later)
        });
        drop(handle);
    }

    /// HS2-CRXWR9: the store watcher follows its path above the parent too. The grandparent
    /// removed (the parent and store with it) and the whole chain recreated with a new store
    /// replaces the index; then the parent removed and recreated with yet another store,
    /// three times without waiting in between, ends on the last store's tickets.
    /// HS2-70RN33: on the in-process stream ([`behaviour_stream`]); only the real-stream
    /// smoke test (`store_root_scope_tests::hs2_vn96j5_smoke_*`) needs the platform's.
    #[test]
    fn hs2_crxwr9_the_store_watcher_follows_a_recreated_grandparent_and_rapid_parents() {
        // Windows keeps the parent registration until its root watch has run there
        // (HS2-PR9X5H).
        if !hotsheet_jobs::watch::RootWatch::supported() {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let grandparent = temp.path().join("g");
        let parent = grandparent.join("projects");
        let root = parent.join("store");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        // HS2-70RN33: on the in-process stream; the root watch stays real.
        let stream = behaviour_stream();
        let stream = stream.as_ref();
        let (handle, entry) = live_store_watcher(&state, &root, false, stream);
        let old = create(&store, "before the grandparent went");
        report_write(stream, &store, &old);
        wait_on(stream, "the first write", || indexed(&entry, &old));
        let gone = |entry: &crate::multistore::StoreEntry, ticket: &hotsheet_model::Ticket| {
            entry
                .index
                .lock()
                .unwrap()
                .slug_candidates(&ticket.slug)
                .unwrap()
                .is_empty()
        };

        std::fs::remove_dir_all(&grandparent).unwrap();
        wait_on(stream, "the removed store to be out of sync", || {
            !entry.freshness.in_sync()
        });
        let replacement = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let first = create(&replacement, "in the store under the new grandparent");
        report_recreated(stream, &replacement, &[&first]);
        wait_on(stream, "the recreated chain to replace the index", || {
            entry.freshness.in_sync() && indexed(&entry, &first) && gone(&entry, &old)
        });

        let mut last = first;
        for round in 0..3 {
            std::fs::remove_dir_all(&parent).unwrap();
            let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let ticket = create(&store, &format!("in the store of round {round}"));
            report_recreated(stream, &store, &[&ticket]);
            let previous = last.clone();
            wait_on(
                stream,
                &format!("round {round} to replace the index"),
                || entry.freshness.in_sync() && indexed(&entry, &ticket) && gone(&entry, &previous),
            );
            last = ticket;
        }
        let store = FsStore::open(&root).unwrap();
        let later = create(&store, "after the rounds");
        report_write(stream, &store, &later);
        wait_on(stream, "a write after the rounds", || {
            indexed(&entry, &later)
        });
        drop(handle);
    }

    /// HS2-70RN33: on the in-process stream ([`behaviour_stream`]); the replacement is
    /// reported on it as the platform reports it, and the root watch stays real.
    #[test]
    fn hs2_r6fz54_recreation_during_native_startup_replaces_the_watched_directory() {
        for (watch_root, before_identity_sample) in
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .filter(|(watch_root, _)| movable_watch_scopes().contains(watch_root))
        {
            let stream = behaviour_stream();
            let reporter = stream.clone();
            let stream = stream.as_ref();
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("store");
            let away = parent.path().join("old-store");
            let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let old = create(&store, "old startup ticket");
            let state = crate::AppState::new(store, "secret".into()).unwrap();
            let target = super::default_watch_target(&state);
            let entry = target.entry.clone();
            let scope = Arc::new(TicketsWatchScope::new(&root, watch_root));
            let (ready, replaced) = std::sync::mpsc::channel();
            let replacement_root = root.clone();
            let hook: super::StartupHook = Box::new(move || {
                std::fs::rename(&replacement_root, &away).unwrap();
                let store = FsStore::init(&replacement_root, &StoreMetadata::new("HS")).unwrap();
                let new = create(&store, "replacement during startup");
                report_recreated(reporter.as_ref(), &store, &[&new]);
                ready.send((new.slug, new.id)).unwrap();
            });
            let (between_watch_and_identity, after_children) = if before_identity_sample {
                (Some(hook), None)
            } else {
                (None, Some(hook))
            };
            let handle = spawn_scoped(
                target,
                scope,
                super::StartupHooks {
                    after_watch_before_identity: between_watch_and_identity,
                    after_children,
                    ..Default::default()
                },
                stream,
            );
            let (new_slug, new_id) = replaced.recv_timeout(bound_on(stream)).unwrap();
            wait_on(stream, "startup replacement to reconcile", || {
                entry.freshness.in_sync()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&old.slug)
                        .unwrap()
                        .is_empty()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&new_slug)
                        .unwrap()
                        == vec![new_id]
            });
            let replacement = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let later = create(&replacement, "write after startup rearm");
            report_write(stream, &replacement, &later);
            wait_on(
                stream,
                "startup rearm to index a later external write",
                || {
                    entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&later.slug)
                        .unwrap()
                        == vec![later.id]
                },
            );
            drop(handle);
        }
    }

    /// HS2-70RN33: on the in-process stream, as the startup recreation test above.
    #[test]
    fn hs2_r6fz54_missing_child_during_native_startup_waits_for_recreation() {
        for watch_root in [false, true] {
            let stream = behaviour_stream();
            let reporter = stream.clone();
            let stream = stream.as_ref();
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("store");
            let away = parent.path().join("old-store");
            let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let old = create(&store, "old startup ticket");
            let state = crate::AppState::new(store, "secret".into()).unwrap();
            let target = super::default_watch_target(&state);
            let entry = target.entry.clone();
            let scope = Arc::new(TicketsWatchScope::new(&root, watch_root));
            let removed_root = root.clone();
            let before = Box::new(move || std::fs::rename(&removed_root, &away).unwrap());
            let (ready, replaced) = std::sync::mpsc::channel();
            let replacement_root = root.clone();
            let after = Box::new(move || {
                let store = FsStore::init(&replacement_root, &StoreMetadata::new("HS")).unwrap();
                let new = create(&store, "replacement after missing child");
                report_recreated(reporter.as_ref(), &store, &[&new]);
                ready.send((new.slug, new.id)).unwrap();
            });
            let handle = spawn_scoped(
                target,
                scope,
                super::StartupHooks {
                    before_children: Some(before),
                    after_children: Some(after),
                    ..Default::default()
                },
                stream,
            );
            let (new_slug, new_id) = replaced.recv_timeout(bound_on(stream)).unwrap();
            wait_on(stream, "missing startup child to reconcile", || {
                entry.freshness.in_sync()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&old.slug)
                        .unwrap()
                        .is_empty()
                    && entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&new_slug)
                        .unwrap()
                        == vec![new_id]
            });
            drop(handle);
        }
    }
}

#[cfg(test)]
mod in_process_native {
    //! HS2-P702Y8: the store watcher's in-process native stream, shared by the stream-proof
    //! tests and (HS2-VNR1AF) the store-watcher behaviour tests, so neither depends on
    //! `fseventsd` timing.
    use hotsheet_ticketing::FsStore;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    pub(super) fn probe_event(path: PathBuf) -> notify::Event {
        notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File))
            .add_path(path)
    }

    /// An in-process native stream (HS2-P702Y8). It reports, in order, the events a test
    /// hands it and every probe the supervisor writes, for paths under a registered
    /// directory. While held it queues them, as a backlogged `fseventsd` does, and
    /// releasing it delivers the queue in order.
    #[derive(Clone, Default)]
    pub(super) struct InProcessStream(Arc<Mutex<InProcessStreamState>>);

    #[derive(Default)]
    struct InProcessStreamState {
        handler: Option<super::NativeHandler>,
        watched: Vec<PathBuf>,
        /// Recursive registrations: the store's watched directory, first and again.
        registrations: usize,
        held: bool,
        queued: std::collections::VecDeque<notify::Event>,
        /// HS2-R72NB4: makes the next stop block, as a backlogged `fseventsd` does: the
        /// stopping watcher reports that it entered, then waits to be released.
        stop_gate: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
        /// HS2-3YY505: makes the next start block, as a busy `fseventsd` holds
        /// FSEventStreamStart: the starting watcher reports that it entered, then waits to
        /// be released.
        start_gate: Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
        /// HS2-3YY505: streams started, and those not yet stopped.
        starts: usize,
        live: usize,
    }

    struct InProcessWatcher(InProcessStream);

    impl Drop for InProcessWatcher {
        fn drop(&mut self) {
            let gate = self.0.0.lock().unwrap().stop_gate.take();
            if let Some((entered, release)) = gate {
                let _ = entered.send(());
                let _ = release.recv();
            }
            // A stopped stream drops its handler, as the platform's does (HS2-3YY505).
            let mut state = self.0.0.lock().unwrap();
            state.live -= 1;
            state.handler = None;
            state.watched.clear();
        }
    }

    impl notify::Watcher for InProcessWatcher {
        fn new<F: notify::EventHandler>(_: F, _: notify::Config) -> notify::Result<Self> {
            unreachable!("constructed by InProcessStream::hooks")
        }
        fn watch(&mut self, path: &Path, mode: notify::RecursiveMode) -> notify::Result<()> {
            let mut state = self.0.0.lock().unwrap();
            state.watched.push(path.to_path_buf());
            if mode == notify::RecursiveMode::Recursive {
                state.registrations += 1;
            }
            Ok(())
        }
        fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
            self.0
                .0
                .lock()
                .unwrap()
                .watched
                .retain(|watched| watched != path);
            Ok(())
        }
        fn kind() -> notify::WatcherKind {
            notify::WatcherKind::NullWatcher
        }
    }

    impl InProcessStream {
        /// The startup hook that replaces the platform stream with this one.
        pub(super) fn hooks(&self) -> Option<(super::NativeStreamFactory, super::ProbeObserver)> {
            let stream = self.clone();
            let factory: super::NativeStreamFactory = Box::new(move |handler| {
                let gate = stream.0.lock().unwrap().start_gate.take();
                if let Some((entered, release)) = gate {
                    let _ = entered.send(());
                    let _ = release.recv();
                }
                let mut state = stream.0.lock().unwrap();
                state.handler = Some(handler);
                state.starts += 1;
                state.live += 1;
                drop(state);
                Ok(Box::new(InProcessWatcher(stream)) as super::NativeWatcher)
            });
            let stream = self.clone();
            let observer: super::ProbeObserver = Arc::new(move |path: &Path| {
                stream.report(probe_event(path.to_path_buf()));
            });
            Some((factory, observer))
        }

        /// Reports `event` now, or queues it while held. Unwatched paths are not reported.
        pub(super) fn report(&self, event: notify::Event) {
            let mut state = self.0.lock().unwrap();
            if !event
                .paths
                .iter()
                .any(|path| state.watched.iter().any(|dir| path.starts_with(dir)))
            {
                return;
            }
            if state.held {
                state.queued.push_back(event);
            } else if let Some(handler) = state.handler.as_mut() {
                handler(Ok(event));
            }
        }

        pub(super) fn wrote(&self, store: &FsStore, ticket: &hotsheet_model::Ticket) {
            self.report(
                notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File))
                    .add_path(store.ticket_path(&ticket.id)),
            );
        }

        pub(super) fn hold(&self) {
            self.0.lock().unwrap().held = true;
        }

        pub(super) fn release(&self) {
            let mut state = self.0.lock().unwrap();
            state.held = false;
            while let Some(event) = state.queued.pop_front() {
                if let Some(handler) = state.handler.as_mut() {
                    handler(Ok(event));
                }
            }
        }

        pub(super) fn registrations(&self) -> usize {
            self.0.lock().unwrap().registrations
        }

        /// Make the next start block until the returned sender sends or drops; the receiver
        /// reports when that start began (HS2-3YY505).
        pub(super) fn block_next_start(
            &self,
        ) -> (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) {
            let (entered_tx, entered) = std::sync::mpsc::channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            self.0.lock().unwrap().start_gate = Some((entered_tx, release_rx));
            (release, entered)
        }

        /// Streams started so far, and those still running (HS2-3YY505).
        pub(super) fn streams(&self) -> (usize, usize) {
            let state = self.0.lock().unwrap();
            (state.starts, state.live)
        }

        /// Make the next stop block until the returned sender sends or drops; the
        /// receiver reports when that stop began (HS2-R72NB4).
        pub(super) fn block_next_stop(
            &self,
        ) -> (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) {
            let (entered_tx, entered) = std::sync::mpsc::channel();
            let (release, release_rx) = std::sync::mpsc::channel();
            self.0.lock().unwrap().stop_gate = Some((entered_tx, release_rx));
            (release, entered)
        }
    }
}

#[cfg(test)]
mod stream_proof_tests {
    //! HS2-190GDZ: a native registration is trusted only after it reports a probe.
    use super::in_process_native::{InProcessStream, probe_event};
    use super::{
        NativeWatcherState, ProofOutcome, STREAM_PROBE_PREFIX, StreamProof, WatcherBackend,
        WatcherSlot, prove_native_stream,
    };
    use crate::store_watch_scope::TicketsWatchScope;
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_sync::LockExt;
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The name of the `index`th probe written since the current registration began.
    fn pending(proof: &StreamProof, index: usize) -> Option<PathBuf> {
        proof
            .state
            .lock_or_recover()
            .pending
            .get(index)
            .map(PathBuf::from)
    }

    #[test]
    fn hs2_190gdz_a_reported_probe_proves_the_stream_and_is_not_a_store_change() {
        let dir = tempfile::tempdir().unwrap();
        let proof = Arc::new(StreamProof::default());
        assert!(proof.begin());
        let waiting = {
            let proof = proof.clone();
            let dir = dir.path().to_path_buf();
            std::thread::spawn(move || proof.probe(&dir, Duration::from_secs(60)))
        };
        wait_for("the probe to be written", || pending(&proof, 0).is_some());
        let name = pending(&proof, 0).unwrap();
        assert!(name.to_str().unwrap().starts_with(STREAM_PROBE_PREFIX));
        // A store change is not a probe and proves nothing.
        assert!(!proof.observe(&probe_event(
            dir.path().join("01ARZ3NDEKTSV4RRFFQ69G5FAV.md")
        )));
        // A probe another registration wrote is consumed but proves nothing either.
        let foreign = dir
            .path()
            .join(format!("{STREAM_PROBE_PREFIX}1.999999.tmp"));
        assert!(proof.observe(&probe_event(foreign)));
        assert!(!proof.state.lock_or_recover().seen);
        assert!(proof.observe(&probe_event(dir.path().join(&name))));
        assert_eq!(waiting.join().unwrap(), Some(ProofOutcome::Proven));
        // The probe file itself never outlives its write.
        assert!(!dir.path().join(&name).exists());
        // Once proven, a further probe returns at once without writing.
        assert_eq!(
            proof.probe(dir.path(), Duration::from_secs(60)),
            Some(ProofOutcome::Proven)
        );
    }

    #[test]
    fn hs2_190gdz_a_probe_from_an_earlier_registration_does_not_prove_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let proof = Arc::new(StreamProof::default());
        assert!(proof.begin());
        assert_eq!(proof.probe(dir.path(), Duration::from_millis(10)), None);
        let stale = pending(&proof, 0).unwrap();
        // The directory is registered again: the old probe arrives late.
        assert!(proof.begin());
        assert!(proof.observe(&probe_event(dir.path().join(&stale))));
        assert!(!proof.state.lock_or_recover().seen);
        let waiting = {
            let proof = proof.clone();
            let dir = dir.path().to_path_buf();
            std::thread::spawn(move || proof.probe(&dir, Duration::from_secs(60)))
        };
        wait_for("the new probe to be written", || {
            pending(&proof, 0).is_some()
        });
        let fresh = pending(&proof, 0).unwrap();
        assert_ne!(fresh, stale);
        assert!(proof.observe(&probe_event(dir.path().join(fresh))));
        assert_eq!(waiting.join().unwrap(), Some(ProofOutcome::Proven));
    }

    #[test]
    fn hs2_190gdz_dropping_the_handle_ends_a_proof_wait() {
        let dir = tempfile::tempdir().unwrap();
        let proof = Arc::new(StreamProof::default());
        assert!(proof.begin());
        let waiting = {
            let proof = proof.clone();
            let dir = dir.path().to_path_buf();
            std::thread::spawn(move || proof.probe(&dir, Duration::from_secs(600)))
        };
        wait_for("the probe to be written", || pending(&proof, 0).is_some());
        proof.stop();
        assert_eq!(waiting.join().unwrap(), Some(ProofOutcome::Stopped));
        // A stopped proof neither begins again nor writes another probe.
        assert!(!proof.begin());
        assert_eq!(
            proof.probe(dir.path(), Duration::from_secs(600)),
            Some(ProofOutcome::Stopped)
        );
    }

    #[test]
    fn hs2_190gdz_a_directory_that_takes_no_probe_is_unwritable() {
        let dir = tempfile::tempdir().unwrap();
        let proof = StreamProof::default();
        assert!(proof.begin());
        assert_eq!(
            proof.probe(&dir.path().join("missing"), Duration::from_secs(600)),
            Some(ProofOutcome::Unwritable)
        );
    }

    #[test]
    fn hs2_190gdz_the_simulated_busy_stream_drops_only_the_requested_probes() {
        let dir = tempfile::tempdir().unwrap();
        let proof = StreamProof::default();
        proof.state.lock_or_recover().drop_probes = 1;
        assert!(proof.begin());
        assert_eq!(proof.probe(dir.path(), Duration::from_millis(1)), None);
        let first = dir.path().join(pending(&proof, 0).unwrap());
        // Every event of the dropped probe is ignored, not just the first.
        assert!(proof.observe(&probe_event(first.clone())));
        assert!(proof.observe(&probe_event(first)));
        assert!(!proof.state.lock_or_recover().seen);
        assert_eq!(proof.probe(dir.path(), Duration::from_millis(1)), None);
        let second = dir.path().join(pending(&proof, 1).unwrap());
        assert!(proof.observe(&probe_event(second)));
        assert!(proof.state.lock_or_recover().seen);
    }

    /// Records registrations and, while armed, reports each probe as soon as it is written.
    struct FakeWatcher {
        calls: Arc<Mutex<Vec<String>>>,
        fail_watch: bool,
    }

    impl notify::Watcher for FakeWatcher {
        fn new<F: notify::EventHandler>(_: F, _: notify::Config) -> notify::Result<Self> {
            unreachable!("constructed directly")
        }
        fn watch(&mut self, path: &Path, _: notify::RecursiveMode) -> notify::Result<()> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("watch {}", path.display()));
            if self.fail_watch {
                return Err(notify::Error::path_not_found());
            }
            Ok(())
        }
        fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("unwatch {}", path.display()));
            Ok(())
        }
        fn kind() -> notify::WatcherKind {
            notify::WatcherKind::NullWatcher
        }
    }

    struct FakeSlot {
        watcher: Option<FakeWatcher>,
        stopped: bool,
    }

    impl WatcherSlot<FakeWatcher> for FakeSlot {
        fn live_watcher(&mut self) -> Option<&mut FakeWatcher> {
            if self.stopped {
                return None;
            }
            self.watcher.as_mut()
        }
    }

    fn fake_slot(fail_watch: bool) -> (Mutex<FakeSlot>, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let slot = Mutex::new(FakeSlot {
            watcher: Some(FakeWatcher {
                calls: calls.clone(),
                fail_watch,
            }),
            stopped: false,
        });
        (slot, calls)
    }

    #[test]
    fn hs2_190gdz_unanswered_probes_register_the_directory_again() {
        let dir = tempfile::tempdir().unwrap();
        let proof = Arc::new(StreamProof::default());
        let (slot, calls) = fake_slot(false);
        let slot = Arc::new(slot);
        // The stream answers only once the directory has been registered again, as a
        // registration that came up dead under a busy fseventsd would.
        let answering = {
            let proof = proof.clone();
            let calls = calls.clone();
            let dir = dir.path().to_path_buf();
            std::thread::spawn(move || {
                wait_for("the directory to be registered again", || {
                    calls.lock().unwrap().len() >= 2
                });
                // Report the newest probe until one lands in the current registration;
                // another re-registration may race a report and void it.
                wait_for("a probe of the new registration to prove it", || {
                    let newest = proof.state.lock_or_recover().pending.last().cloned();
                    if let Some(name) = newest {
                        proof.observe(&probe_event(dir.join(name)));
                    }
                    proof.state.lock_or_recover().seen
                });
            })
        };
        let mut unanswered = Vec::new();
        let outcome = prove_native_stream(
            &proof,
            &*slot,
            dir.path(),
            Duration::from_millis(1),
            |count| unanswered.push(count),
        );
        answering.join().unwrap();
        assert_eq!(outcome, ProofOutcome::Proven);
        // Every unanswered probe was reported in order, and re-registration came in
        // unwatch/watch pairs, one per two unanswered probes.
        assert!(unanswered.len() >= 2);
        assert!(unanswered.iter().copied().eq(1..=unanswered.len() as u32));
        let display = dir.path().display();
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), unanswered.len() / 2 * 2);
        for pair in calls.chunks(2) {
            assert_eq!(
                pair,
                [format!("unwatch {display}"), format!("watch {display}")]
            );
        }
    }

    #[test]
    fn hs2_190gdz_a_failed_registration_or_a_dropped_handle_ends_the_proof() {
        let dir = tempfile::tempdir().unwrap();
        let (failing, _) = fake_slot(true);
        assert_eq!(
            prove_native_stream(
                &StreamProof::default(),
                &failing,
                dir.path(),
                Duration::from_millis(1),
                |_| {}
            ),
            ProofOutcome::Unregistered
        );
        let (dropped, calls) = fake_slot(false);
        dropped.lock().unwrap().stopped = true;
        assert_eq!(
            prove_native_stream(
                &StreamProof::default(),
                &dropped,
                dir.path(),
                Duration::from_millis(1),
                |_| {}
            ),
            ProofOutcome::Stopped
        );
        assert!(calls.lock().unwrap().is_empty());
        // The production slot refuses a stopped watcher the same way.
        let mut state = NativeWatcherState {
            stopped: true,
            ..Default::default()
        };
        assert!(state.live_watcher().is_none());
    }

    fn create(store: &FsStore, title: &str) -> hotsheet_model::Ticket {
        ops::create(
            store,
            Ulid::new(),
            "HS",
            Timestamp::new("2026-11-27T00:00:00Z"),
            NewTicket {
                title: title.into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    /// How long a test on the in-process stream waits for an outcome (HS2-P702Y8). No
    /// `fseventsd` timing is involved: the bound covers the bridge's 250ms poll, the 1s
    /// batch bound and the first 1s and 2s probe waits many times over on a loaded runner.
    const IN_PROCESS_BOUND: Duration = Duration::from_secs(30);

    fn wait_within_bound(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + IN_PROCESS_BOUND;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn indexed(entry: &crate::multistore::StoreEntry, ticket: &hotsheet_model::Ticket) -> bool {
        entry
            .index
            .lock()
            .unwrap()
            .slug_candidates(&ticket.slug)
            .unwrap()
            == vec![ticket.id]
    }

    /// Walks external writes landing before, during and after the native registration and
    /// after its proof, against a stream that reports at once, one that misses its first
    /// probe, and one that misses two and is registered again (HS2-190GDZ). The writes made
    /// around the registration are never reported by the stream, so only the bridge and
    /// the resyncs can index them; the in-process stream keeps this independent of
    /// `fseventsd` (HS2-P702Y8).
    #[test]
    fn hs2_190gdz_writes_around_an_unproven_registration_are_indexed() {
        for dropped_probes in [0, 1, 2] {
            let parent = tempfile::tempdir().unwrap();
            let root = parent.path().join("store");
            let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
            let state = crate::AppState::new(store, "secret".into()).unwrap();
            let target = super::default_watch_target(&state);
            let entry = target.entry.clone();
            let scope = Arc::new(TicketsWatchScope::for_store(&root));
            let stream = InProcessStream::default();
            let written = Arc::new(Mutex::new(Vec::new()));
            let hook = |title: &'static str| -> Option<super::StartupHook> {
                let root = root.clone();
                let written = written.clone();
                Some(Box::new(move || {
                    let store = FsStore::open(&root).unwrap();
                    written.lock().unwrap().push(create(&store, title));
                }))
            };
            let handle = super::spawn_watcher_in_scope_with_startup_hooks(
                target,
                WatcherBackend::Recommended,
                scope,
                super::StartupHooks {
                    before_children: hook("before registration"),
                    after_watch_before_identity: hook("during registration"),
                    after_children: hook("before the proof"),
                    dropped_probes,
                    stream: stream.hooks(),
                    ..Default::default()
                },
            )
            .unwrap();
            wait_within_bound(
                &format!("the proven stream to go live (dropped_probes={dropped_probes})"),
                // A proven stream retires the bridge that covered its unanswered probes.
                || {
                    entry.freshness.in_sync()
                        && written.lock().unwrap().len() == 3
                        && !handle.native_bridge_held()
                },
            );
            // HS2-A236JV: the guarantee is that no write around the unproven registration is
            // lost, so each must reach the index within the same bound. A snapshot right after the
            // stream went live raced the bridge's catch-up of the last pre-proof write under load.
            let tickets = written.lock().unwrap().clone();
            for ticket in &tickets {
                wait_within_bound(
                    &format!(
                        "{} to be indexed, not lost (dropped_probes={dropped_probes})",
                        ticket.title
                    ),
                    || indexed(&entry, ticket),
                );
            }
            // Two unanswered probes register the directory again.
            assert_eq!(
                stream.registrations() > 1,
                dropped_probes == 2,
                "registrations: {}",
                stream.registrations()
            );
            let store = FsStore::open(&root).unwrap();
            let after = create(&store, "after the proof");
            stream.wrote(&store, &after);
            wait_within_bound(
                &format!(
                    "the proven stream to report a later write (dropped_probes={dropped_probes})"
                ),
                || indexed(&entry, &after),
            );
            drop(handle);
        }
    }

    /// HS2-R72NB4: dropping the store watcher never waits for its native stream to stop.
    /// A stop held up by `fseventsd` (up to 46 s measured, HS2-F6F42W) used to hold the
    /// dropping thread, which for a stopping server was its exit path: the process then
    /// outlived its post-drain watchdog. The drop returns while the stop is still blocked,
    /// and the stop itself still runs to completion once the platform lets it.
    #[test]
    fn hs2_r72nb4_dropping_the_store_watcher_never_waits_for_its_stream_to_stop() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("store");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let scope = Arc::new(TicketsWatchScope::for_store(&root));
        let stream = InProcessStream::default();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            scope,
            super::StartupHooks {
                stream: stream.hooks(),
                ..Default::default()
            },
        )
        .unwrap();
        // The proven stream owns the watch (its bridge retired), so the drop must stop it.
        wait_within_bound("the proven stream to go live", || {
            entry.freshness.in_sync() && !handle.native_bridge_held()
        });
        let (release, stop_entered) = stream.block_next_stop();
        let (dropped_tx, dropped) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(handle);
            let _ = dropped_tx.send(());
        });
        dropped
            .recv_timeout(IN_PROCESS_BOUND)
            .expect("the drop returned while the stream's stop was still blocked");
        stop_entered
            .recv_timeout(IN_PROCESS_BOUND)
            .expect("the stream is still stopped, off the dropping thread");
        drop(release);
    }

    /// Announcements received so far, by ticket id; an aggregate invalidation (a reconcile
    /// that changed the index, which makes every client reread it) counts under `""`
    /// (HS2-3YY505).
    fn announced(
        changes: &mut tokio::sync::broadcast::Receiver<crate::ChangeEvent>,
        counts: &mut std::collections::HashMap<String, usize>,
    ) {
        while let Ok(event) = changes.try_recv() {
            *counts.entry(event.id).or_default() += 1;
        }
    }

    /// HS2-3YY505: while the native stream's start is held (a busy `fseventsd` holding
    /// FSEventStreamStart), the bridge window indexes and announces a write, and the index
    /// goes live through it. Which of the bridge's two re-checks gets there first (its
    /// reconcile, announced as an aggregate invalidation, or its poll, announced per
    /// ticket) is timing, so either counts. The ticket is announced per ticket at most once.
    /// Once the start returns, the stream is proven, the bridge retires, and the reconcile
    /// that follows announces nothing again; a write the live stream reports is announced
    /// once.
    #[test]
    fn hs2_3yy505_the_store_bridge_covers_a_slow_stream_start_without_repeating_itself() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("store");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let mut changes = state.events.subscribe();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let freshness = entry.freshness.clone();
        let stream = InProcessStream::default();
        let (release_start, start_entered) = stream.block_next_start();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            Arc::new(TicketsWatchScope::for_store(&root)),
            super::StartupHooks {
                stream: stream.hooks(),
                ..Default::default()
            },
        )
        .unwrap();
        start_entered
            .recv_timeout(IN_PROCESS_BOUND)
            .expect("the watcher starts its stream");
        assert!(handle.native_bridge_held(), "the bridge covers the start");

        let early = create(&store, "written while the stream starts");
        wait_within_bound("the bridge to index the early write", || {
            freshness.in_sync() && indexed(&entry, &early)
        });
        let early_id = early.id.to_string();
        let mut counts = std::collections::HashMap::new();
        wait_within_bound("the bridge window to announce the early write", || {
            announced(&mut changes, &mut counts);
            counts.contains_key(&early_id) || counts.contains_key("")
        });
        assert_eq!(stream.streams(), (0, 0), "no stream has started yet");
        assert!(handle.native_bridge_held());
        let aggregates = counts.get("").copied().unwrap_or(0);
        assert!(
            aggregates <= 1,
            "one reconcile indexed the write: {counts:?}"
        );

        drop(release_start);
        wait_within_bound(
            "the started stream to be proven and retire the bridge",
            || stream.streams() == (1, 1) && !handle.native_bridge_held() && freshness.in_sync(),
        );
        let late = create(&store, "reported by the live stream");
        stream.wrote(&store, &late);
        wait_within_bound("the live stream to index a later write", || {
            indexed(&entry, &late)
        });
        // A verification lands after every resync queued before it, including the one that
        // followed the bridge's retirement.
        assert!(freshness.verify(IN_PROCESS_BOUND));
        announced(&mut changes, &mut counts);
        assert!(
            counts.get(&early_id).copied().unwrap_or(0) <= 1,
            "the early write is announced per ticket at most once: {counts:?}"
        );
        assert_eq!(
            counts.get("").copied().unwrap_or(0),
            aggregates,
            "the live stream's reconcile announced the bridged index again: {counts:?}"
        );
        assert_eq!(
            counts.get(&late.id.to_string()),
            Some(&1),
            "the later write is announced once: {counts:?}"
        );
        drop(handle);
    }

    /// HS2-3YY505: a watcher dropped while its stream's start is held leaks nothing. Once
    /// the start returns, the supervisor discards the stream, and every thread that fed the
    /// index (the supervisor, the bridge's poller and the watch loop) exits.
    #[test]
    fn hs2_3yy505_dropping_the_store_watcher_mid_start_leaks_no_thread_or_watcher() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("store");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let freshness = target.entry.freshness.clone();
        // What holds the store's freshness once the watcher's threads have dropped theirs
        // (the target goes to the watch loop).
        let idle = Arc::strong_count(&freshness) - 1;
        let stream = InProcessStream::default();
        let (release_start, start_entered) = stream.block_next_start();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            Arc::new(TicketsWatchScope::for_store(&root)),
            super::StartupHooks {
                stream: stream.hooks(),
                ..Default::default()
            },
        )
        .unwrap();
        start_entered
            .recv_timeout(IN_PROCESS_BOUND)
            .expect("the watcher starts its stream");
        assert!(handle.native_bridge_held());
        drop(handle);
        drop(release_start);
        wait_within_bound("the late stream to start and stop", || {
            stream.streams() == (1, 0)
        });
        wait_within_bound("every watcher thread to exit", || {
            Arc::strong_count(&freshness) == idle
        });
        assert!(!freshness.has_verifier());
    }

    /// A registration that never reports a probe (an `fseventsd` backlog) is covered by
    /// the polling bridge: the index goes live through it after a full reconcile, indexes
    /// later writes, and keeps the bridge until a probe arrives (HS2-190GDZ).
    #[test]
    fn hs2_190gdz_an_unproven_stream_goes_live_through_the_bridge() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("store");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let scope = Arc::new(TicketsWatchScope::for_store(&root));
        let stream = InProcessStream::default();
        let written = Arc::new(Mutex::new(None));
        let hook_root = root.clone();
        let hook_written = written.clone();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            scope,
            super::StartupHooks {
                after_children: Some(Box::new(move || {
                    let store = FsStore::open(&hook_root).unwrap();
                    *hook_written.lock().unwrap() = Some(create(&store, "before going live"));
                })),
                dropped_probes: usize::MAX,
                stream: stream.hooks(),
                ..Default::default()
            },
        )
        .unwrap();
        wait_within_bound("the bridged index to go live", || {
            entry.freshness.in_sync()
                && written
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|ticket| indexed(&entry, ticket))
        });
        assert!(
            handle.native_bridge_held(),
            "an unproven stream keeps its bridge"
        );
        let later = create(&FsStore::open(&root).unwrap(), "while unproven");
        wait_within_bound("the bridge to index a later write", || {
            indexed(&entry, &later)
        });
        assert!(handle.native_bridge_held());

        // The bridge follows the path: a moved store must not read as deleted tickets. The
        // index stops being trusted while the store is away and reconciles on its return.
        let mut changes = state.events.subscribe();
        std::fs::rename(&root, parent.path().join("away")).unwrap();
        wait_within_bound("the moved store to be marked out of sync", || {
            !entry.freshness.in_sync()
        });
        std::fs::rename(parent.path().join("away"), &root).unwrap();
        let first = written.lock().unwrap().clone().unwrap();
        wait_within_bound("the returned store to reconcile through the bridge", || {
            entry.freshness.in_sync() && indexed(&entry, &first) && indexed(&entry, &later)
        });
        let mut deleted = Vec::new();
        while let Ok(event) = changes.try_recv() {
            if event.kind == "deleted" {
                deleted.push(event.id);
            }
        }
        assert!(
            deleted.is_empty(),
            "a moved store reported deletions: {deleted:?}"
        );
        drop(handle);
    }

    /// HS2-P702Y8: a proven stream that later lags (a backlogged `fseventsd`) is caught by
    /// the next verification. Walks prompt verification → lag → a miss walks instead of
    /// trusting the stale index → the bridge takes over and reconciles → the backlog
    /// clears → the stream is proven again and the bridge retires → prompt again.
    #[test]
    fn hs2_p702y8_a_lagging_proven_stream_falls_back_to_the_bridge_until_it_catches_up() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("store");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let freshness = entry.freshness.clone();
        let stream = InProcessStream::default();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            Arc::new(TicketsWatchScope::for_store(&root)),
            super::StartupHooks {
                stream: stream.hooks(),
                ..Default::default()
            },
        )
        .unwrap();
        wait_within_bound("the stream to be proven", || {
            freshness.in_sync() && !handle.native_bridge_held() && freshness.has_verifier()
        });

        // A prompt stream answers a verification through its own probe, without a bridge.
        assert!(freshness.verify(IN_PROCESS_BOUND));
        assert!(!handle.native_bridge_held());
        let prompt = create(&store, "reported promptly");
        stream.wrote(&store, &prompt);
        wait_within_bound("a prompt write to be indexed", || indexed(&entry, &prompt));

        // The stream lags: its report of this write is stuck in the backlog.
        stream.hold();
        let late = create(&store, "written while the stream lags");
        stream.wrote(&store, &late);
        wait_within_bound("the last verification to age", || {
            !freshness.verified_within(hotsheet_index::VERIFIED_WINDOW)
        });
        assert!(freshness.in_sync(), "nothing tells the index it is behind");
        assert!(!indexed(&entry, &late));
        // The miss is not trusted: its verification cannot land, so the lookup walks.
        assert_eq!(entry.resolve(&late.slug).unwrap().unwrap().id, late.id);

        // That verification's probe is overdue: the bridge takes over and reconciles.
        wait_within_bound("the bridge to cover the lagging stream", || {
            handle.native_bridge_held() && freshness.in_sync() && indexed(&entry, &late)
        });
        let bridged = create(&store, "written while bridged");
        stream.wrote(&store, &bridged);
        wait_within_bound("the bridge to index a later write", || {
            indexed(&entry, &bridged)
        });
        assert!(handle.native_bridge_held());

        // The backlog clears: the queued reports and the pending probe arrive in order.
        stream.release();
        wait_within_bound("the caught-up stream to retire the bridge", || {
            !handle.native_bridge_held() && freshness.in_sync()
        });
        let after = create(&store, "written after the stream caught up");
        stream.wrote(&store, &after);
        wait_within_bound("the caught-up stream to report a write", || {
            indexed(&entry, &after)
        });
        assert!(freshness.verify(IN_PROCESS_BOUND));
        assert!(!handle.native_bridge_held());

        // Dropping the watcher unregisters its verifier: misses follow `in_sync` alone.
        drop(handle);
        wait_within_bound("the verifier to be unregistered", || {
            !freshness.has_verifier()
        });
    }

    /// HS2-BR4TFX, HS2-5FSJYB: the checkout-scoped `tickets` channel asks a stale watcher to
    /// verify only when its socket opens. An idle scoped socket and repeated scoped polls never
    /// do; a reconnected scoped socket replays the held external write's reconciliation.
    #[tokio::test]
    async fn hs2_br4tfx_scoped_tickets_reconnect_recovers_a_write_held_by_the_native_stream() {
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use futures_util::{SinkExt, StreamExt};
        use http_body_util::BodyExt;
        use hyper::server::conn::http1;
        use hyper_util::{rt::TokioIo, service::TowerToHyperService};
        use tokio_tungstenite::{client_async, tungstenite::Message};
        use tower::ServiceExt;

        const SECRET: &str = "synthetic-scoped-reconnect-secret";
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let store = FsStore::init_git(&root, &StoreMetadata::new("HS")).unwrap();
        let state = crate::AppState::new(store.clone(), SECRET.into())
            .unwrap()
            .with_machine_home(dir.path().join("machine-home"));
        let checkout_root = dir.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let checkout = state
            .checkout_registry
            .register(&checkout_root, None, None, vec![root.clone()])
            .unwrap();
        let router = crate::app(state.clone());
        let target = super::default_watch_target(&state);
        let entry = target.entry.clone();
        let stream = InProcessStream::default();
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            target,
            WatcherBackend::Recommended,
            Arc::new(TicketsWatchScope::for_store(&root)),
            super::StartupHooks {
                stream: stream.hooks(),
                ..Default::default()
            },
        )
        .unwrap();
        wait_within_bound("the native stream to be proven", || {
            entry.freshness.in_sync()
                && entry.freshness.has_verifier()
                && !handle.native_bridge_held()
        });
        let source = crate::multistore::store_url_id(&store);
        let topic = format!("store:{source}");

        let connect = || {
            let router = router.clone();
            let checkout = &checkout.id;
            let topic = topic.clone();
            async move {
                let (peer, server) = tokio::io::duplex(64 * 1024);
                tokio::spawn(async move {
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(server), TowerToHyperService::new(router))
                        .with_upgrades()
                        .await;
                });
                let url = format!(
                    "ws://localhost/rt/tickets/ws?secret={SECRET}&scope=checkout&checkout={checkout}&client=tab"
                );
                let (mut socket, response) =
                    tokio::time::timeout(IN_PROCESS_BOUND, client_async(url, peer))
                        .await
                        .expect("the scoped socket handshake to finish")
                        .unwrap();
                assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
                socket
                    .send(Message::Text(
                        serde_json::json!({"type": "hello", "protocol": 1, "topics": [topic]})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .unwrap();
                let welcome = tokio::time::timeout(IN_PROCESS_BOUND, async {
                    loop {
                        if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                            break serde_json::from_str::<serde_json::Value>(&text).unwrap();
                        }
                    }
                })
                .await
                .expect("the scoped welcome");
                assert_eq!(welcome["type"], "welcome", "{welcome}");
                socket
            }
        };
        let mut first = connect().await;
        assert!(entry.freshness.verify(IN_PROCESS_BOUND));
        stream.hold();
        let late = create(&store, "external write while the stream is held");
        stream.wrote(&store, &late);
        wait_within_bound("the last verification to age", || {
            !entry
                .freshness
                .verified_within(hotsheet_index::VERIFIED_WINDOW)
        });

        // Leave the real scoped socket open and retry ordinary scoped polls long enough for a
        // mistakenly requested verification to start the bridge. No route reads the ticket.
        let poll = |query: String| {
            let router = router.clone();
            let uri = format!(
                "/rt/tickets/poll?protocol=1&scope=checkout&checkout={}&client=tab&topic={topic}{query}",
                checkout.id
            );
            async move {
                let response = router
                    .oneshot(
                        Request::builder()
                            .uri(uri)
                            .header("x-hotsheet-secret", SECRET)
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
            }
        };
        let handshake = poll(String::new()).await;
        let cursor = format!(
            "&epoch={}&after={}&wait_ms=200",
            handshake["epoch"].as_str().unwrap(),
            handshake["seq"]
        );
        let idle_until = Instant::now() + super::STREAM_PROBE_WAIT + Duration::from_millis(500);
        while Instant::now() < idle_until {
            let reply = poll(cursor.clone()).await;
            assert_eq!(reply["events"], serde_json::json!([]), "{reply}");
            assert!(!handle.native_bridge_held());
            assert!(!indexed(&entry, &late));
        }

        first.close(None).await.unwrap();
        let mut replacement = connect().await;
        let event = tokio::time::timeout(IN_PROCESS_BOUND, async {
            while let Some(frame) = replacement.next().await {
                if let Message::Text(text) = frame.unwrap() {
                    let message: serde_json::Value = serde_json::from_str(&text).unwrap();
                    // The bridge's reconciliation invalidates this store's ticket lists.
                    if message["type"] == "event"
                        && message["topic"] == topic.as_str()
                        && message["data"]["kind"] == "changed"
                        && message["data"]["id"] == ""
                    {
                        return message;
                    }
                }
            }
            panic!("the replacement scoped socket closed before sending the external write");
        })
        .await
        .expect("the reconnect to verify the held stream and deliver the external write");
        assert_eq!(event["data"]["store"], source.as_str());
        assert!(indexed(&entry, &late));
        replacement.close(None).await.unwrap();
        stream.release();
    }

    /// HS2-P702Y8: a server write asks for a verification only when none landed recently,
    /// so a burst of writes costs at most one probe.
    #[test]
    fn hs2_p702y8_a_local_write_requests_a_verification_unless_one_is_recent() {
        let (_dir, store) = {
            let dir = tempfile::tempdir().unwrap();
            let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
            (dir, store)
        };
        let state = crate::AppState::new(store.clone(), "secret".into()).unwrap();
        let entry = state.default_entry();
        let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = requests.clone();
        entry.freshness.set_verifier(Arc::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        let ticket = create(&store, "local write");
        state.changed_in(&entry, "created", &ticket);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Outstanding: a second write does not ask again.
        state.changed_in(&entry, "updated", &ticket);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Answered just now: a write inside the window does not ask either.
        entry.freshness.mark_verified();
        state.removed_in(&entry, &ticket);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod access_event_tests {
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, ModifyKind};
    use notify::{Event, EventKind};

    /// HS2-P0EHD4: opens and read-closes are not changes; creates, writes and errors still are.
    #[test]
    fn hs2_p0ehd4_access_events_are_not_changes() {
        let access = |kind| Ok(Event::new(EventKind::Access(kind)));
        assert!(super::is_access_event(&access(AccessKind::Open(
            AccessMode::Any
        ))));
        assert!(super::is_access_event(&access(AccessKind::Close(
            AccessMode::Read
        ))));
        assert!(super::is_access_event(&access(AccessKind::Close(
            AccessMode::Write
        ))));
        assert!(!super::is_access_event(&Ok(Event::new(EventKind::Create(
            CreateKind::File
        )))));
        assert!(!super::is_access_event(&Ok(Event::new(EventKind::Modify(
            ModifyKind::Data(DataChange::Any)
        )))));
        assert!(!super::is_access_event(&Err(notify::Error::generic(
            "lost"
        ))));
    }
}

/// HS2-VN96J5: the store-root scope Windows uses, run with the platform's native watcher.
/// On Windows these prove the store can move while watched; on macOS and Linux they pin
/// the scope's filtering and the move, restore and re-arm sequence on the native backends.
#[cfg(test)]
mod store_root_scope_tests {
    use super::in_process_native::InProcessStream;
    use super::{TicketsWatchScope, WatcherBackend};
    use crate::events::ChangeEvent;
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tokio::sync::broadcast;

    fn create(store: &FsStore, title: &str) -> hotsheet_model::Ticket {
        ops::create(
            store,
            Ulid::new(),
            "HS",
            Timestamp::new("2026-11-21T00:00:00Z"),
            NewTicket {
                title: title.into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    /// A native stream can take seconds to start on a loaded machine.
    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // HS2-R6FZ54: a macOS FSEvents root registration took over 40 seconds in an
    // otherwise isolated test. Give native startup and rearm their own deadline;
    // ordinary event assertions keep the shorter wait above. HS2-BN9MMJ: under an
    // `fseventsd` backlog the native proof came minutes late; the shared real-stream bound
    // only fails one that never comes.
    fn wait_for_native_rearm(what: &str, mut done: impl FnMut() -> bool) {
        // HS2-JP9ZBH: a saturated `fseventsd` fails here, named; the deadline starts after.
        crate::require_fsevents_round_trip();
        let deadline = Instant::now()
            + if cfg!(target_os = "macos") {
                hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND
            } else {
                Duration::from_secs(30)
            };
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// HS2-70RN33: how long the real-stream smoke test waits for all of its stages
    /// together. Each wait ends at the state it needs, so a healthy stream ends them in
    /// seconds; under an `fseventsd` backlog the test fails with the stalled stage at half the
    /// runner's ten-minute limit instead of stacking one `REAL_STREAM_TEST_BOUND` per wait.
    const SMOKE_BOUND: Duration = Duration::from_secs(300);

    /// One shared deadline for the smoke test's waits; a stalled stage fails with its name
    /// and the time spent.
    struct SmokeBound {
        started: Instant,
        deadline: Instant,
    }

    impl SmokeBound {
        /// HS2-9GGNQQ: the deadline starts after `fseventsd` has answered one round trip
        /// within its cap ([`crate::require_fsevents_round_trip`]).
        fn new() -> Self {
            crate::require_fsevents_round_trip();
            let started = Instant::now();
            Self {
                started,
                deadline: started + SMOKE_BOUND,
            }
        }

        /// Waits for `done`; on timeout the message names `stage`, the time spent and the
        /// stream's state from `report`, so a silent stream is told apart from one whose
        /// events the scope rejected (HS2-D2MQET).
        fn wait(&self, stage: &str, report: impl Fn() -> String, done: impl FnMut() -> bool) {
            assert!(self.wait_within(stage, SMOKE_BOUND, report, done));
        }

        /// [`Self::wait`], but gives up after `limit` with `false` while the shared
        /// deadline is still ahead (HS2-D2MQET).
        fn wait_within(
            &self,
            stage: &str,
            limit: Duration,
            report: impl Fn() -> String,
            mut done: impl FnMut() -> bool,
        ) -> bool {
            let give_up = Instant::now() + limit;
            while !done() {
                if Instant::now() >= self.deadline {
                    self.stalled(stage, report);
                }
                if Instant::now() >= give_up {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            true
        }

        /// Fails naming `stage`, the time spent and the stream's state, read at the stall.
        /// HS2-QGGGTQ: then times one more `fseventsd` round trip, so a host that stalled
        /// after the pre-flight fails as `fseventsd saturated:` rather than as the product.
        fn stalled(&self, stage: &str, report: impl Fn() -> String) -> ! {
            let failure = format!(
                "{stage}: not reached after {:?} ({})",
                self.started.elapsed(),
                report()
            );
            panic!("{}", crate::fsevents_stalled_stage(&failure));
        }

        /// What is left of the shared deadline.
        fn remaining(&self) -> Duration {
            self.deadline.saturating_duration_since(Instant::now())
        }
    }

    /// HS2-D2MQET: how long the smoke test waits for the stream to report a ticket write
    /// before it asks for a verification, as a lookup would (HS2-P702Y8). A loaded macOS
    /// stream went silent after it was proven: it reported neither the Git churn nor the
    /// write for the whole five-minute bound.
    const SMOKE_SILENT_STREAM: Duration = Duration::from_secs(30);

    /// HS2-70RN33: the stream a behaviour test runs on: the in-process one wherever a root
    /// watch reports the store's moves (macOS, Linux), else the platform's (Windows,
    /// HS2-PR9X5H). The root watch stays real.
    fn behaviour_stream() -> Option<InProcessStream> {
        hotsheet_jobs::watch::RootWatch::supported().then(InProcessStream::default)
    }

    /// Wait for `done`: within [`wait_for`]'s bound on the in-process stream, else within
    /// the native one.
    fn wait_on(stream: Option<&InProcessStream>, what: &str, done: impl FnMut() -> bool) {
        if stream.is_some() {
            wait_for(what, done);
        } else {
            wait_for_native_rearm(what, done);
        }
    }

    /// Every change event received so far.
    fn drain(rx: &mut broadcast::Receiver<ChangeEvent>) -> Vec<(String, String)> {
        let mut seen = Vec::new();
        while let Ok(event) = rx.try_recv() {
            seen.push((event.kind, event.id));
        }
        seen
    }

    /// Waits for the ticket's change event, or the aggregate invalidation a bridged
    /// reconcile emits when the stream lags (HS2-P702Y8).
    fn wait_for_change(rx: &mut broadcast::Receiver<ChangeEvent>, id: Ulid) {
        let id = id.to_string();
        wait_for("the ticket's change event", || {
            drain(rx)
                .iter()
                .any(|(kind, seen)| kind == "changed" && (seen.is_empty() || *seen == id))
        });
    }

    struct Watched {
        state: crate::AppState,
        scope: Arc<TicketsWatchScope>,
        handle: super::WatchHandle,
        events: broadcast::Receiver<ChangeEvent>,
    }

    /// Start the store watcher (on `stream` when given, HS2-70RN33) without waiting.
    fn start_store(root: &Path, watch_root: bool, stream: Option<&InProcessStream>) -> Watched {
        // HS2-JP9ZBH: on the platform stream, a saturated `fseventsd` fails here, named,
        // before the stream starts.
        if stream.is_none() {
            crate::require_fsevents_round_trip();
        }
        let store = FsStore::open(root).unwrap();
        let state = crate::AppState::new(store, "secret".into()).unwrap();
        let events = state.events.subscribe();
        let scope = Arc::new(TicketsWatchScope::new(root, watch_root));
        let handle = super::spawn_watcher_in_scope_with_startup_hooks(
            super::default_watch_target(&state),
            WatcherBackend::Recommended,
            scope.clone(),
            super::StartupHooks {
                stream: stream.and_then(InProcessStream::hooks),
                ..Default::default()
            },
        )
        .unwrap();
        Watched {
            state,
            scope,
            handle,
            events,
        }
    }

    fn watch_store(root: &Path, watch_root: bool, stream: Option<&InProcessStream>) -> Watched {
        let watched = start_store(root, watch_root, stream);
        let entry = watched.state.default_entry();
        wait_on(stream, "the watcher to go live", || {
            entry.freshness.in_sync()
        });
        watched
    }

    fn watch_root(root: &Path, stream: Option<&InProcessStream>) -> Watched {
        watch_store(root, true, stream)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn hs2_c3req1_linux_inotify_drops_moved_store_events_and_rescans_on_return() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let away = dir.path().join("away");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let original = create(&store, "present before the move");
        let mut watched = watch_store(&root, false, None);
        assert_eq!(watched.scope.watch_dir(), root.join("tickets"));
        let entry = watched.state.default_entry();

        std::fs::rename(&root, &away).unwrap();
        let moved = FsStore::open(&away).unwrap();
        let while_away = create(&moved, "written while away");
        wait_for("the old-path event to be dropped", || {
            watched.scope.missed()
        });
        assert_eq!(
            entry
                .index
                .lock()
                .unwrap()
                .slug_candidates(&original.slug)
                .unwrap(),
            vec![original.id],
            "moving the store must not delete an indexed ticket"
        );
        assert!(
            drain(&mut watched.events)
                .iter()
                .all(|(kind, _)| kind != "deleted"),
            "old-path events must not announce deletion"
        );

        std::fs::rename(&away, &root).unwrap();
        let after = create(&store, "written after return");
        let after_id = after.id.to_string();
        let mut saw_invalidation = false;
        wait_for("the returned store to reconcile and notify clients", || {
            // HS2-R6FZ54: a whole-store rearm may emit one aggregate invalidation
            // instead of the ticket-specific event from an uninterrupted watch.
            saw_invalidation |= drain(&mut watched.events)
                .iter()
                .any(|(kind, id)| kind == "changed" && (id.is_empty() || id == &after_id));
            let index = entry.index.lock().unwrap();
            index.slug_candidates(&after.slug).unwrap() == vec![after.id]
                && index.slug_candidates(&while_away.slug).unwrap() == vec![while_away.id]
                && saw_invalidation
        });
        drop(watched.handle);
        drop(watched.state);
    }

    /// An idle store and Git churn beside `tickets/` deliver nothing to the watch loop;
    /// a ticket write is still seen. HS2-70RN33: the store watcher's one real-stream smoke
    /// test; its waits share one [`SmokeBound`] and fail naming the stalled stage and the
    /// stream's state. HS2-D2MQET: under load FSEvents may report the ticket write only
    /// inside a rescan for dropped events, which the scope passes on without counting a
    /// ticket delivery; the change event the reconcile then announces proves it either way.
    /// A stream that goes silent after it was proven is verified as a lookup would verify
    /// it, and must then report a second write natively.
    #[test]
    fn hs2_vn96j5_smoke_root_scope_is_quiet_when_idle_and_ignores_git_churn() {
        let bound = SmokeBound::new();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let store = FsStore::init_git(&root, &StoreMetadata::new("HS")).unwrap();
        let mut watched = start_store(&root, true, None);
        let entry = watched.state.default_entry();
        let report = || {
            let (native, root_watch) = watched.handle.native_deliveries();
            format!(
                "scope delivered {} ({} beyond tickets/), rescans {}; raw native deliveries \
                 {native}, root watch {root_watch}, bridge held {}, index in sync {}; \
                 admitted {:?}",
                watched.scope.delivered(),
                watched.scope.beyond_tickets_dir(),
                watched.scope.rescans(),
                watched.handle.native_bridge_held(),
                entry.freshness.in_sync(),
                watched.scope.admitted()
            )
        };
        bound.wait("the watcher to go live", report, || {
            entry.freshness.in_sync()
        });
        // This is the real-stream smoke test: it needs the native stream itself, not the
        // bridge the index goes live through (HS2-P702Y8). Once a probe written after the
        // registration is reported, the store's own creation has usually been reported too.
        bound.wait("the native stream to be proven", report, || {
            !watched.handle.native_bridge_held()
        });
        std::thread::sleep(Duration::from_millis(500));
        drain(&mut watched.events);
        // HS2-D2MQET: a loaded macOS stream reported the `tickets` directory's own creation
        // (`Create(Folder)` with its `com.apple.provenance` attribute) after it was proven
        // and settled. Quiet means nothing beyond that directory: no shard, ticket file or
        // Git path reaches the watch loop.
        let mut before = watched.scope.beyond_tickets_dir();

        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(
            watched.scope.beyond_tickets_dir(),
            before,
            "an idle store is silent ({})",
            report()
        );

        // Synthetic churn inside the Git directory, which Git itself never reads.
        let objects = root.join(".git").join("hs2-vn96j5-churn");
        std::fs::create_dir_all(&objects).unwrap();
        for index in 0..200 {
            std::fs::write(objects.join(format!("object-{index}")), b"synthetic").unwrap();
        }
        std::fs::write(root.join("notes.txt"), b"synthetic").unwrap();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(
            watched.scope.beyond_tickets_dir(),
            before,
            "Git churn and store metadata never reach the watch loop ({})",
            report()
        );
        assert!(drain(&mut watched.events).is_empty());
        let mut rescans_before = watched.scope.rescans();

        let mut reproven = false;
        loop {
            let ticket = create(
                &store,
                if reproven {
                    "written after the stream was proven again"
                } else {
                    "written by another process"
                },
            );
            // HS2-D2MQET: what the client side saw, so a stalled stage tells a write the
            // stream never reported apart from one indexed without an announcement.
            let seen = std::cell::RefCell::new(Vec::new());
            let report_ticket = || {
                let indexed = entry
                    .index
                    .lock()
                    .unwrap()
                    .slug_candidates(&ticket.slug)
                    .is_ok_and(|ids| ids == vec![ticket.id]);
                format!(
                    "{}; ticket indexed {indexed}, change events {:?}",
                    report(),
                    seen.borrow()
                )
            };
            // The stream delivers in order: once it reports this write, it has reported
            // (and the scope rejected) all the churn before it. HS2-D2MQET: a rescan for
            // dropped events may carry the write instead.
            let reported = bound.wait_within(
                "the native stream to report the ticket write",
                if reproven {
                    SMOKE_BOUND
                } else {
                    SMOKE_SILENT_STREAM
                },
                report_ticket,
                || {
                    watched.scope.beyond_tickets_dir() > before
                        || watched.scope.rescans() > rescans_before
                },
            );
            if !reported {
                // HS2-D2MQET: the stream went silent after it was proven. Ask for a
                // verification as a lookup would (HS2-P702Y8): its probe re-proves the
                // stream, registering it again if needed, and a bridged reconcile indexes
                // and announces the write meanwhile.
                if !entry.freshness.verify(bound.remaining()) {
                    bound.stalled("the silent stream to be verified", report_ticket);
                }
                eprintln!(
                    "HS2-D2MQET smoke stream was silent for {SMOKE_SILENT_STREAM:?} and was \
                     verified again: {}",
                    report_ticket()
                );
            }
            let id = ticket.id.to_string();
            bound.wait("the ticket's change event", report_ticket, || {
                let mut seen = seen.borrow_mut();
                seen.extend(drain(&mut watched.events));
                // After a verification only this ticket's own event proves native
                // delivery; an aggregate one may come from the reconcile.
                seen.iter().any(|(kind, seen)| {
                    kind == "changed" && (*seen == id || (seen.is_empty() && !reproven))
                })
            });
            // Shown with `--success-output`: how a passing run's stream behaved.
            eprintln!("HS2-D2MQET smoke stream: {}", report_ticket());
            if reported {
                break;
            }
            // The smoke test still needs the native stream to report a ticket write:
            // write again on the stream the verification proved.
            reproven = true;
            drain(&mut watched.events);
            (before, rescans_before) =
                (watched.scope.beyond_tickets_dir(), watched.scope.rescans());
        }
        drop(watched.handle);
        drop(watched.state);
    }

    /// The watched store moves away and back twice. The move succeeds while watched (the
    /// Windows failure this fixes), no ticket is reported deleted while it is away, and
    /// writes after it returns are indexed. Where the backend follows the moved directory
    /// (Windows, Linux), a write made while it was away is picked up by the rescan.
    /// HS2-70RN33: on the in-process stream ([`behaviour_stream`]); the root watch that
    /// reports the moves stays real.
    #[test]
    fn hs2_vn96j5_a_watched_store_moves_away_and_back() {
        let stream = behaviour_stream();
        let stream = stream.as_ref();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let away = dir.path().join("away");
        let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let mut watched = watch_root(&root, stream);
        let entry = watched.state.default_entry();
        for round in 0..2 {
            std::fs::rename(&root, &away).expect("a watched store can be moved");
            let moved = FsStore::open(&away).unwrap();
            let while_away = create(&moved, &format!("written while away {round}"));
            std::thread::sleep(Duration::from_millis(800));
            let seen = drain(&mut watched.events);
            assert!(
                seen.iter().all(|(kind, _)| kind != "deleted"),
                "no ticket is reported deleted while the store is away: {seen:?}"
            );
            std::fs::rename(&away, &root).expect("the store moves back");
            let after = create(&store, &format!("written after return {round}"));
            if let Some(stream) = stream {
                stream.wrote(&store, &after);
            }
            // HS2-P702Y8: a lagging stream answers through the bridge instead.
            entry.freshness.request_verification();
            let after_id = after.id.to_string();
            let mut seen_after_return = Vec::new();
            wait_on(
                stream,
                "the returned store to reconcile and notify clients",
                || {
                    seen_after_return.extend(drain(&mut watched.events));
                    let indexed = entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&after.slug)
                        .unwrap()
                        == vec![after.id];
                    indexed
                        && seen_after_return.iter().any(|(kind, id)| {
                            kind == "changed" && (id.is_empty() || *id == after_id)
                        })
                },
            );
            if !cfg!(target_os = "macos") {
                wait_for("the rescan to index the write made while away", || {
                    entry
                        .index
                        .lock()
                        .unwrap()
                        .slug_candidates(&while_away.slug)
                        .unwrap()
                        == vec![while_away.id]
                });
            }
        }
        drop(watched.handle);
    }

    /// Re-arming after a relink: the old watcher is dropped and the moved store is watched
    /// again at its new path, which then sees writes; the old one reports nothing.
    /// HS2-70RN33: each watcher on its own in-process stream ([`behaviour_stream`]).
    #[test]
    fn hs2_vn96j5_a_moved_store_is_watched_again_at_its_new_path() {
        let (old_stream, new_stream) = (behaviour_stream(), behaviour_stream());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("store");
        let moved_root = dir.path().join("moved");
        FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
        let mut old = watch_root(&root, old_stream.as_ref());
        std::fs::rename(&root, &moved_root).expect("a watched store can be moved");
        drop(old.handle);
        let mut new = watch_root(&moved_root, new_stream.as_ref());
        let moved = FsStore::open(&moved_root).unwrap();
        let ticket = create(&moved, "after the relink");
        if let Some(stream) = &new_stream {
            stream.wrote(&moved, &ticket);
        }
        // HS2-P702Y8: a lagging stream answers through the bridge instead.
        new.state.default_entry().freshness.request_verification();
        wait_for_change(&mut new.events, ticket.id);
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            drain(&mut old.events).is_empty(),
            "the dropped watcher reports nothing"
        );
        drop(new.handle);
    }
}
