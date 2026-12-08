//! HS2-SHHGC6: announce orchestration settings a CLI process changed without a server
//! request.
//!
//! The server publishes `orchestration_changed` after its own owner mutations. A
//! `hotsheet-cli` process can write the project type, the target declaration, this
//! machine's bindings or the policy directly, which announced nothing. Once a client
//! reads an owner's orchestration settings, this server watches the files they come
//! from, natively and without recursion: the owner's `.hotsheet2` directory and the
//! machine home. A file event wakes the watcher; after a short quiet period it
//! compares the owner's settings fingerprint with the last one seen and publishes the
//! same `orchestration_changed` event when it differs. HS2-WD475E: when no event
//! arrives for a second it compares too, as every change waiter re-checks
//! (`hotsheet_jobs::ChangeWaiter`), and it compares before it watches a directory that
//! appeared (a restart of the platform's event stream that took up to twenty seconds on
//! a loaded machine). The re-check reads local files only and never makes a request.
use crate::AppState;
use hotsheet_jobs::watch::{BackgroundWatcher, Delivery, RecursiveMode, rescan_event};
use hotsheet_orchestration::{OrchestrationRuntime, best_effort, record_best_effort_failure};
use hotsheet_sync::LockExt;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Settings watchers, one per `(server, machine home, owner)`. These three registries
/// stay global (HS2-H1CSSN): their key names the server instance, and the change
/// bookkeeping below is pure over the key so it is tested without a server.
static WATCHERS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
/// The fingerprint each watched owner's settings had when last announced or read.
static SEEN: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
static FAILURES: AtomicU64 = AtomicU64::new(0);

/// HS2-2EKDSM: changes this server is making to an owner's settings right now. The
/// watcher compares only while none is in flight, so the server's own change, which it
/// announces itself, is not announced a second time.
static IN_FLIGHT: OnceLock<Mutex<HashMap<String, Changes>>> = OnceLock::new();

/// HS2-N8VRFC: the server's own changes of one owner: how many are in flight, and how
/// many ever began. The watcher reads the count of begun changes before it reads the
/// settings and records what it read only if no change began since, under the same
/// lock, so a change that starts between its quiet check and its read is left to the
/// server, which records and announces it.
#[derive(Default)]
struct Changes {
    in_flight: usize,
    begun: u64,
}
/// The longest the watcher defers to a change in flight before comparing anyway.
const IN_FLIGHT_LIMIT: Duration = Duration::from_secs(30);

/// Writes land as several events (a temporary file, a rename); wait for them to pause.
const QUIET: Duration = Duration::from_millis(150);
/// HS2-WD475E: how long an idle watcher waits for an event before it compares the
/// settings anyway (local files only), and checks whether the server is stopping.
const SAFETY_RECHECK: Duration = Duration::from_secs(1);

/// HS2-S2TB62: count unexpected watcher exits without exposing the internal loop key.
fn record_failure(state: &AppState, owner: &str, operation: &'static str, code: &'static str) {
    if state.is_stopping() {
        return;
    }
    let failure_count = FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    tracing::warn!(
        checkout_id = %owner,
        operation = %operation,
        code = %code,
        failure_count,
        "orchestration settings watcher failed"
    );
}

/// The owner whose orchestration settings a request reads, so its files are watched.
pub(super) fn settings_owner(method: &axum::http::Method, path: &str) -> Option<String> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        (
            "GET",
            [
                "checkouts",
                owner,
                "orchestration",
                "project-type" | "targets" | "policy",
            ],
        ) => Some((*owner).to_owned()),
        _ => None,
    }
}

/// Remember the owner's current settings as seen, so a change this server just made
/// and announced itself is not announced again by the watcher. Best effort.
pub(super) fn note_seen(state: &AppState, runtime: &OrchestrationRuntime, owner: &str) {
    let key = super::orchestration::loop_key(state, owner);
    if let Some(fingerprint) = best_effort(
        "settings_watcher_remember_fingerprint",
        Some(owner),
        None,
        runtime.orchestration_fingerprint(owner),
    ) {
        SEEN.get_or_init(Default::default)
            .lock_or_recover()
            .insert(key, fingerprint);
    }
}

/// Start watching the owner's settings files unless this server already does. Call
/// inside the runtime, off the async executor.
pub(super) fn ensure_settings_watcher(state: &AppState, owner: &str) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        record_failure(state, owner, "runtime", "runtime_handle_unavailable");
        return;
    };
    let key = super::orchestration::loop_key(state, owner);
    if !WATCHERS
        .get_or_init(Default::default)
        .lock_or_recover()
        .insert(key.clone())
    {
        return;
    }
    let started = super::orchestration::runtime(state, handle)
        .map_err(|error| ("runtime", error))
        .and_then(|runtime| {
            let paths = runtime
                .orchestration_watch_paths(owner)
                .map_err(|error| ("watch_paths", error))?;
            Ok((runtime, paths))
        });
    let (runtime, paths) = match started {
        Ok(started) => started,
        Err((operation, error)) => {
            forget(&key);
            record_failure(state, owner, operation, error.code());
            return;
        }
    };
    // HS2-F6F42W: the shared background watcher starts the stream on its own thread, so
    // the reader's answer never waits for it. The settings are read now, compared at each
    // safety re-check, and compared again when the stream goes live (or while a refused
    // start is retried), so no change between the two is missed.
    let (tx, rx) = std::sync::mpsc::channel();
    let status = tx.clone();
    // HS2-654VBY: every directory is registered before the watcher starts once.
    let mut watched = Vec::new();
    let initial = targets(&paths, &watched);
    let initial: Vec<(&std::path::Path, RecursiveMode)> = initial
        .iter()
        .map(|target| (target.as_path(), RecursiveMode::NonRecursive))
        .collect();
    let watcher = BackgroundWatcher::start(
        &initial,
        move |event| {
            let _ = tx.send(event); // the receiver may be gone; nothing to tell
        },
        move |_| {
            let _ = status.send(Ok(rescan_event())); // the receiver may be gone; nothing to tell
        },
    );
    watched.extend(initial.iter().map(|(target, _)| target.to_path_buf()));
    note_seen(state, &runtime, owner);
    // HS2-H1CSSN: kept by this server's orchestration tasks and joined at shutdown; it
    // sees the stop within one safety re-check.
    let tasks = state.orchestration_tasks().threads().clone();
    let spawned = tasks.spawn(&format!("hotsheet-orchestration-settings-{owner}"), {
        let (state, owner) = (state.clone(), owner.to_owned());
        let key = key.clone();
        move || {
            follow(
                &state,
                &runtime,
                &owner,
                &key,
                &paths,
                (watcher, watched),
                &rx,
            );
            forget(&key);
        }
    });
    if spawned.is_err() {
        forget(&key);
        record_failure(state, owner, "spawn", "watcher_thread_spawn_failed");
    }
}

/// HS2-2EKDSM: before this server changes the owner's settings. Pair with
/// [`seen_after_change`] or [`change_failed`].
pub(super) fn begin_change(state: &AppState, owner: &str) {
    let key = super::orchestration::loop_key(state, owner);
    begin(&key);
}

fn begin(key: &str) {
    let mut changes = IN_FLIGHT.get_or_init(Default::default).lock_or_recover();
    let changes = changes.entry(key.to_owned()).or_default();
    changes.in_flight += 1;
    changes.begun += 1;
}

fn end_change(key: &str) {
    let mut changes = IN_FLIGHT.get_or_init(Default::default).lock_or_recover();
    if let Some(changes) = changes.get_mut(key) {
        changes.in_flight = changes.in_flight.saturating_sub(1);
    }
}

fn in_flight(key: &str) -> bool {
    IN_FLIGHT
        .get_or_init(Default::default)
        .lock_or_recover()
        .get(key)
        .is_some_and(|changes| changes.in_flight > 0)
}

/// How many of the server's own changes of this owner ever began.
fn begun(key: &str) -> u64 {
    IN_FLIGHT
        .get_or_init(Default::default)
        .lock_or_recover()
        .get(key)
        .map_or(0, |changes| changes.begun)
}

/// Record `fingerprint` as seen unless a change of the server's own began after
/// `since` (or is in flight); whether it differs from the last one seen. One lock
/// orders this against [`begin_change`], so the server's change is not announced here
/// too (HS2-N8VRFC).
fn record_unless_changing(key: &str, since: u64, fingerprint: u64) -> bool {
    let changes = IN_FLIGHT.get_or_init(Default::default).lock_or_recover();
    if changes
        .get(key)
        .is_some_and(|changes| changes.in_flight > 0 || changes.begun != since)
    {
        return false;
    }
    SEEN.get_or_init(Default::default)
        .lock_or_recover()
        .insert(key.to_owned(), fingerprint)
        .is_none_or(|before| before != fingerprint)
}

/// HS2-2EKDSM: the change [`begin_change`] announced failed; nothing to record.
pub(super) fn change_failed(state: &AppState, owner: &str) {
    end_change(&super::orchestration::loop_key(state, owner));
}

/// After this server changed the owner's settings and before it announces that: mark
/// the change as seen when a watcher follows the owner, so it is announced once, and
/// end the change [`begin_change`] started.
pub(super) fn seen_after_change(state: &AppState, owner: &str) {
    let key = super::orchestration::loop_key(state, owner);
    let watched = WATCHERS
        .get_or_init(Default::default)
        .lock_or_recover()
        .contains(&key);
    if watched {
        let runtime = match tokio::runtime::Handle::try_current() {
            Ok(handle) => best_effort(
                "settings_watcher_remember_runtime",
                Some(owner),
                None,
                super::orchestration::runtime(state, handle),
            ),
            Err(_) => {
                if !state.is_stopping() {
                    record_best_effort_failure(
                        "settings_watcher_remember_runtime",
                        Some(owner),
                        None,
                        "runtime_handle_unavailable",
                    );
                }
                None
            }
        };
        if let Some(runtime) = runtime {
            note_seen(state, &runtime, owner);
        }
    }
    end_change(&key);
}

fn forget(key: &str) {
    WATCHERS
        .get_or_init(Default::default)
        .lock_or_recover()
        .remove(key);
}

/// The directories to watch that are not watched yet: each path that exists, or for a
/// missing `.hotsheet2` its parent until it appears.
fn targets(paths: &[PathBuf], watched: &[PathBuf]) -> Vec<PathBuf> {
    let mut targets: Vec<PathBuf> = Vec::new();
    for path in paths {
        let target = if path.is_dir() {
            path.clone()
        } else {
            match path.parent() {
                Some(parent) if parent.is_dir() => parent.to_path_buf(),
                _ => continue,
            }
        };
        if !watched.contains(&target) && !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

/// Watch the directories that appeared since the last look, in one change. A directory
/// already watched is not registered again: on macOS each registration restarted the
/// event stream (HS2-654VBY).
fn add_watches(watcher: &BackgroundWatcher, watched: &mut Vec<PathBuf>, paths: &[PathBuf]) {
    let added = targets(paths, watched);
    if added.is_empty() {
        return;
    }
    let pairs: Vec<(&std::path::Path, RecursiveMode)> = added
        .iter()
        .map(|target| (target.as_path(), RecursiveMode::NonRecursive))
        .collect();
    // HS2-F6F42W: queued; the restart (and a retry, if refused) happens on the watcher's
    // own thread, and going live wakes the follower to compare again.
    watcher.change(&[], &pairs);
    watched.extend(added);
}

/// Announce each change of the owner's settings fingerprint the watched files show.
fn follow(
    state: &AppState,
    runtime: &Arc<OrchestrationRuntime>,
    owner: &str,
    key: &str,
    paths: &[PathBuf],
    (watcher, mut watched): (BackgroundWatcher, Vec<PathBuf>),
    rx: &std::sync::mpsc::Receiver<Delivery>,
) {
    let mut last_fingerprint_error = None;
    while !state.is_stopping() {
        let evented = match rx.recv_timeout(SAFETY_RECHECK) {
            Ok(_) => true,
            // HS2-WD475E: no event for a while: compare anyway, unless the server is
            // making a change itself, which it records and announces.
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => false,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                record_failure(state, owner, "follow", "watcher_channel_disconnected");
                return;
            }
        };
        if evented {
            // Let the rest of this write arrive, then read once. HS2-2EKDSM: while the
            // server is making a change itself, wait for it to record what it announces.
            let deferred = std::time::Instant::now();
            while rx.recv_timeout(QUIET).is_ok()
                || (in_flight(key) && deferred.elapsed() < IN_FLIGHT_LIMIT)
            {}
        } else if in_flight(key) {
            continue;
        }
        // HS2-WD475E: compare and announce here, and watch any directory that appeared
        // on the watcher's own thread. Watching one more restarts the platform's event
        // stream, which took up to twenty seconds on a loaded machine; done here, it held
        // back the announcement of the change that created `.hotsheet2` and of every
        // change made while it restarted. Those are found at the next safety re-check.
        // HS2-F6F42W: the shared background watcher owns that thread.
        let since = begun(key);
        match runtime.orchestration_fingerprint(owner) {
            Ok(fingerprint) => {
                last_fingerprint_error = None;
                if record_unless_changing(key, since, fingerprint) {
                    super::orchestration::note_orchestration_change(state, owner);
                }
            }
            Err(error) if !state.is_stopping() && last_fingerprint_error != Some(error.code()) => {
                last_fingerprint_error = Some(error.code());
                record_best_effort_failure(
                    "settings_watcher_read_fingerprint",
                    Some(owner),
                    None,
                    error.code(),
                );
            }
            // The same failure is reported once until the read recovers or changes.
            Err(_) => {}
        }
        add_watches(&watcher, &mut watched, paths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_s2tb62_settings_watcher_setup_failure_is_counted_and_shutdown_is_quiet() {
        let root = tempfile::tempdir().unwrap();
        let store = hotsheet_ticketing::FsStore::init(
            root.path().join("synthetic-store"),
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap();
        let home = root.path().join("synthetic-home");
        let state = AppState::new(store, "synthetic-token".into())
            .unwrap()
            .with_machine_home(&home);
        let captured = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(captured.reopen().unwrap())
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            ensure_settings_watcher(&state, "synthetic-checkout-012345");
            state.begin_stopping();
            ensure_settings_watcher(&state, "stopped-checkout-012345");
        });

        let log = std::fs::read_to_string(captured.path()).unwrap();
        let warnings: Vec<_> = log
            .lines()
            .filter(|line| line.contains("orchestration settings watcher failed"))
            .collect();
        assert_eq!(warnings.len(), 1, "{log}");
        assert!(warnings[0].contains("checkout_id=synthetic-checkout-012345"));
        assert!(warnings[0].contains("operation=runtime"));
        assert!(warnings[0].contains("code=runtime_handle_unavailable"));
        assert!(warnings[0].contains("failure_count="));
        assert!(!log.contains(&*home.to_string_lossy()));
        assert!(!log.contains("synthetic-token"));
        assert!(!log.contains("stopped-checkout-012345"));
    }

    /// HS2-N8VRFC: a change of the server's own that begins between the watcher's quiet
    /// check and its read keeps the watcher from recording or announcing what it read;
    /// with no change since, it records once and reports a difference only once.
    #[test]
    fn hs2_n8vrfc_a_change_begun_after_the_check_is_left_to_the_server() {
        let key = "hs2-n8vrfc-test|1";
        let since = begun(key);
        begin(key);
        assert!(
            !record_unless_changing(key, since, 7),
            "a change is in flight"
        );
        end_change(key);
        assert!(
            !record_unless_changing(key, since, 7),
            "a change began since the check"
        );
        assert!(
            !SEEN
                .get_or_init(Default::default)
                .lock_or_recover()
                .contains_key(key),
            "nothing was recorded"
        );
        let since = begun(key);
        assert!(record_unless_changing(key, since, 7), "a new fingerprint");
        assert!(!record_unless_changing(key, since, 7), "the same one again");
        assert!(record_unless_changing(key, since, 8));
    }

    /// HS2-2EKDSM: changes in flight are counted per owner key, so two overlapping
    /// changes keep the watcher deferring until both are recorded, an end without a
    /// begin changes nothing, and other owners are unaffected.
    #[test]
    fn hs2_2ekdsm_in_flight_changes_are_counted_per_owner() {
        let key = |n: u8| format!("hs2-2ekdsm-test|{n}");
        assert!(!in_flight(&key(1)));
        begin(&key(1));
        begin(&key(1));
        assert!(in_flight(&key(1)) && !in_flight(&key(2)));
        end_change(&key(1));
        assert!(in_flight(&key(1)), "one change is still in flight");
        end_change(&key(1));
        assert!(!in_flight(&key(1)));
        // Repeated and out-of-order ends are harmless.
        end_change(&key(1));
        end_change(&key(2));
        assert!(!in_flight(&key(1)) && !in_flight(&key(2)));
        // Empty, then refilled.
        begin(&key(1));
        assert!(in_flight(&key(1)));
        end_change(&key(1));
        assert!(!in_flight(&key(1)));
    }
}
