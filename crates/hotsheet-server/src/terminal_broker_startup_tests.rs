//! HS2-C8J6WS: deterministic evidence retention, not a historical startup-cause reproduction.
//! HS2-KCM23W: a live broker that binds after the original 2 s window is still adopted, and
//! one that exited fails without waiting out the window.
#![cfg(unix)] // HS2-8GVYHQ: this out-of-line test module uses Unix sockets and shell fixtures.

use super::startup::{
    BROKER_STARTUP, ContenderState, STARTUP_CEILING, StartupContender, StartupWindow,
};
use super::{
    BlockingStartupAttempt, BrokerResponse, SpawnedBroker, StartupProgress, TerminalBroker,
    child_state_with_stderr, observe_blocking_startup, start_blocking_broker, tracked_child_state,
    wait_for_broker_startup, wait_for_startup,
};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

fn exited_child(home: &Path) -> hotsheet_process_journal::TrackedChild {
    let mut command = hotsheet_ticketing::git::launch("/bin/sh");
    command
        .args(["-c", "exit 17"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = fixture_child(home, &mut command);
    assert_eq!(child.wait().unwrap().code(), Some(17));
    child
}

fn fixture_child(home: &Path, command: &mut Command) -> hotsheet_process_journal::TrackedChild {
    hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(home),
        supervisor: "startup-diagnostic-test",
        purpose: hotsheet_process_journal::Purpose::BrokerSupervisor,
        project_id: Some("synthetic".into()),
        session_id: None,
        binary_revision: None,
    }
    .spawn(command)
    .unwrap()
}

struct HeldChild(hotsheet_process_journal::TrackedChild);

impl Drop for HeldChild {
    fn drop(&mut self) {
        // Only this fixture's /bin/cat, held on its own stdin, is terminated.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Peer {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    probes: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Peer {
    fn bind(path: PathBuf, pong: bool) -> Self {
        let listener = UnixListener::bind(&path).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let probes = Arc::new(AtomicUsize::new(0));
        let stopped = stop.clone();
        let counted = probes.clone();
        let thread = thread::spawn(move || {
            loop {
                let (mut stream, _) = listener.accept().unwrap();
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                stream
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(1)))
                    .unwrap();
                let mut request = String::new();
                BufReader::new(&mut stream).read_line(&mut request).unwrap();
                assert_eq!(request.trim(), r#"{"op":"ping"}"#);
                counted.fetch_add(1, Ordering::SeqCst);
                let response = if pong {
                    BrokerResponse::Pong
                } else {
                    BrokerResponse::Ok
                };
                writeln!(stream, "{}", serde_json::to_string(&response).unwrap()).unwrap();
            }
        });
        Self {
            path,
            stop,
            probes,
            thread: Some(thread),
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.path);
        let result = self.thread.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

#[test]
fn hs2_c8j6ws_exited_child_failure_retains_pid_status_and_absent_probe() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mut child = exited_child(home.path());
    let pid = child.id();
    let error = wait_for_broker_startup(&home.path().join("missing.sock"), &mut child)
        .unwrap_err()
        .to_string();
    assert!(error.contains(&format!("spawned pid {pid}")), "{error}");
    assert!(error.contains("child exited: exit status: 17"), "{error}");
    assert!(error.contains("last probe: absent"), "{error}");
}

#[test]
fn hs2_8gvyhq_detached_broker_failure_includes_child_stderr() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let stderr = tempfile::NamedTempFile::new_in(home.path()).unwrap();
    let stderr_path = stderr.path().to_path_buf();
    let mut command = hotsheet_ticketing::git::launch("/bin/sh");
    command.args(["-c", "printf 'synthetic bind failure\\n' >&2; exit 17"]);
    let child = hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(home.path()),
        supervisor: "startup-diagnostic-test",
        purpose: hotsheet_process_journal::Purpose::BrokerSupervisor,
        project_id: Some("synthetic".into()),
        session_id: None,
        binary_revision: None,
    }
    .spawn_detached_with_stderr_file(&mut command, stderr.path())
    .unwrap();
    let pid = child.id();
    let mut spawned = SpawnedBroker::Direct { child, stderr };
    let error = wait_for_startup(
        &home.path().join("missing.sock"),
        pid,
        "spawned",
        super::BROKER_STARTUP,
        || spawned.state(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("child exited: exit status: 17"), "{error}");
    assert!(
        error.contains("broker stderr: synthetic bind failure"),
        "{error}"
    );
    assert!(error.contains("last probe: absent"), "{error}");
    assert!(stderr_path.exists());
    drop(spawned);
    assert!(!stderr_path.exists(), "failed startup kept its capture");
}

#[test]
fn hs2_8gvyhq_successful_startup_removes_its_capture() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let stderr = tempfile::NamedTempFile::new_in(home.path()).unwrap();
    let stderr_path = stderr.path().to_path_buf();
    let mut command = hotsheet_ticketing::git::launch("/bin/sh");
    command.args(["-c", "exit 0"]);
    let child = hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(home.path()),
        supervisor: "startup-diagnostic-test",
        purpose: hotsheet_process_journal::Purpose::BrokerSupervisor,
        project_id: Some("synthetic".into()),
        session_id: None,
        binary_revision: None,
    }
    .spawn_detached_with_stderr_file(&mut command, stderr.path())
    .unwrap();
    let pid = child.id();
    let mut spawned = SpawnedBroker::Direct { child, stderr };
    let peer = Peer::bind(home.path().join("winner.sock"), true);
    wait_for_startup(&peer.path, pid, "spawned", super::BROKER_STARTUP, || {
        spawned.state()
    })
    .unwrap();
    if let SpawnedBroker::Direct { child, .. } = &mut spawned {
        child.wait().unwrap();
    }
    assert!(stderr_path.exists());
    drop(spawned);
    assert!(!stderr_path.exists(), "healthy startup kept its capture");
}

#[test]
fn hs2_8gvyhq_failure_includes_at_most_four_kib_of_stderr() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let stderr = tempfile::NamedTempFile::new_in(home.path()).unwrap();
    std::fs::write(stderr.path(), format!("{}TAIL", "x".repeat(4_096))).unwrap();
    let mut child = exited_child(home.path());
    let state = child_state_with_stderr(&mut child, stderr.path());
    let captured = state.describe().split("broker stderr: ").nth(1).unwrap();
    assert_eq!(captured.len(), 4_096);
    assert!(!captured.contains("TAIL"));
}

#[test]
fn hs2_c8j6ws_exited_contender_still_adopts_a_healthy_winner() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mut child = exited_child(home.path());
    let peer = Peer::bind(home.path().join("winner.sock"), true);
    wait_for_broker_startup(&peer.path, &mut child).unwrap();
    assert_eq!(peer.probes.load(Ordering::SeqCst), 1);
}

#[test]
fn hs2_c8j6ws_accepting_non_pong_retains_probe_kind_and_all_attempts() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let peer = Peer::bind(home.path().join("non-pong.sock"), false);
    // Let a dead contender use the original grace probes against a listening non-Pong peer.
    let mut child = exited_child(home.path());
    let window = StartupWindow {
        grace_attempts: 40,
        ceiling: Duration::from_secs(10),
    };
    let pid = child.id();
    let error = wait_for_startup(&peer.path, pid, "spawned", window, || {
        tracked_child_state(&mut child)
    })
    .unwrap_err()
    .to_string();
    assert!(error.contains("last probe: InvalidData"), "{error}");
    assert!(error.contains("os error None"), "{error}");
    assert!(error.contains("child exited: exit status: 17"), "{error}");
    assert_eq!(peer.probes.load(Ordering::SeqCst), 40);
}

fn private_owner_lock(socket: &Path) -> File {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(socket.with_extension("lock"))
        .unwrap();
    // SAFETY: this fixture owns the descriptor and keeps it alive until it releases the lock.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    lock
}

fn contended_child(home: &Path) -> SpawnedBroker {
    let stderr = tempfile::NamedTempFile::new_in(home).unwrap();
    let mut command = hotsheet_ticketing::git::launch("/bin/sh");
    command.args([
        "-c",
        &format!("exit {}", super::BROKER_OWNERSHIP_CONTENDED_EXIT),
    ]);
    let mut child = hotsheet_process_journal::LaunchContext {
        journal: hotsheet_process_journal::ProcessJournal::at(home),
        supervisor: "startup-diagnostic-test",
        purpose: hotsheet_process_journal::Purpose::BrokerSupervisor,
        project_id: Some("synthetic".into()),
        session_id: None,
        binary_revision: None,
    }
    .spawn_detached_with_stderr_file(&mut command, stderr.path())
    .unwrap();
    assert_eq!(
        child.wait().unwrap().code(),
        Some(super::BROKER_OWNERSHIP_CONTENDED_EXIT)
    );
    SpawnedBroker::Direct { child, stderr }
}

#[test]
fn hs2_2etggc_a_lost_bind_retries_once_when_the_lock_is_free_and_socket_absent() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("retry.sock");
    drop(private_owner_lock(&socket));
    let mut launches = 0;
    let mut winning_peer = None;
    start_blocking_broker(&socket, Instant::now(), || {
        launches += 1;
        if launches == 2 {
            winning_peer = Some(Peer::bind(socket.clone(), true));
        }
        Ok(contended_child(home.path()))
    })
    .unwrap();
    assert_eq!(launches, 2);
    assert_eq!(winning_peer.unwrap().probes.load(Ordering::SeqCst), 1);
}

#[test]
fn hs2_2etggc_an_exited_contender_adopts_the_delayed_lock_holder() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("winner.sock");
    let _owner = private_owner_lock(&socket);
    let mut probes = 0;
    let mut peer = None;
    let attempt = BlockingStartupAttempt {
        started: Instant::now(),
        window: StartupWindow {
            grace_attempts: 1,
            ceiling: Duration::from_secs(4),
        },
        pid: 123,
        relayed: false,
        successor_allowed: true,
    };
    let outcome = observe_blocking_startup(&socket, attempt, || {
        probes += 1;
        if probes == 2 {
            peer = Some(Peer::bind(socket.clone(), true));
        }
        ContenderState::OwnershipContended("synthetic contention".into())
    })
    .unwrap();
    assert_eq!(outcome, StartupProgress::Ready);
    assert_eq!(probes, 2);
    assert_eq!(peer.unwrap().probes.load(Ordering::SeqCst), 1);
}

#[test]
fn hs2_2etggc_a_second_lost_bind_and_an_expired_attempt_do_not_start_another_broker() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("never.sock");
    let mut launches = 0;
    let error = start_blocking_broker(&socket, Instant::now(), || {
        launches += 1;
        Ok(contended_child(home.path()))
    })
    .unwrap_err()
    .to_string();
    assert_eq!(launches, 2);
    assert!(error.contains("child lost broker ownership"), "{error}");
    assert!(error.contains("last probe: absent"), "{error}");

    start_blocking_broker(
        &socket,
        Instant::now() - super::BROKER_STARTUP.ceiling,
        || panic!("expired startup attempted to spawn a broker"),
    )
    .unwrap_err();
}

fn live_child(home: &Path) -> HeldChild {
    // /bin/cat on a held stdin pipe stays alive until the fixture drops it.
    let mut command = hotsheet_ticketing::git::launch("/bin/cat");
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    HeldChild(fixture_child(home, &mut command))
}

impl StartupContender for HeldChild {
    fn state(&mut self) -> ContenderState {
        tracked_child_state(&mut self.0)
    }
}

/// Past the original 40 x 50 ms window, as a first macOS launch can be (HS2-04D6DW: 3.6 s).
const SLOW_BIND: Duration = Duration::from_millis(2_500);

#[test]
fn hs2_kcm23w_a_live_broker_that_binds_after_two_seconds_is_adopted() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mut child = live_child(home.path());
    let socket = home.path().join("slow.sock");
    let bind_at = socket.clone();
    let binder = thread::spawn(move || {
        thread::sleep(SLOW_BIND);
        Peer::bind(bind_at, true)
    });
    let started = Instant::now();
    let result = wait_for_broker_startup(&socket, &mut child.0);
    let peer = binder.join().unwrap();
    result.unwrap();
    assert!(started.elapsed() >= SLOW_BIND);
    assert!(peer.probes.load(Ordering::SeqCst) >= 1);
}

/// A contender that counts how often the startup wait read its state: once per probe.
/// HS2-V32W0E: "fails fast" is one probe, not a wall-clock bound a loaded machine can miss.
struct Counted<C> {
    inner: C,
    probes: Arc<AtomicUsize>,
}

impl<C: StartupContender> StartupContender for Counted<C> {
    fn state(&mut self) -> ContenderState {
        self.probes.fetch_add(1, Ordering::SeqCst);
        self.inner.state()
    }
}

#[test]
fn hs2_kcm23w_an_exited_broker_fails_without_waiting_out_the_window() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mut child = exited_child(home.path());
    let pid = child.id();
    let mut probes = 0;
    let error = wait_for_startup(
        &home.path().join("missing.sock"),
        pid,
        "spawned",
        BROKER_STARTUP,
        || {
            probes += 1;
            tracked_child_state(&mut child)
        },
    )
    .unwrap_err()
    .to_string();
    // One probe of the 40-probe grace window: it never waited the window out.
    assert_eq!(probes, 1, "{error}");
    assert!(error.contains("child exited: exit status: 17"), "{error}");
}

#[test]
fn hs2_kcm23w_a_live_broker_that_never_binds_fails_at_the_ceiling() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mut child = live_child(home.path());
    let pid = child.0.id();
    let window = StartupWindow {
        grace_attempts: 2,
        ceiling: Duration::from_millis(400),
    };
    let started = Instant::now();
    let error = wait_for_startup(
        &home.path().join("never.sock"),
        pid,
        "spawned",
        window,
        || tracked_child_state(&mut child.0),
    )
    .unwrap_err()
    .to_string();
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_millis(400), "{elapsed:?}");
    // HS2-V32W0E: the injected ceiling ended it, never the production one (a loaded
    // machine may stretch the 400 ms, so no tighter wall-clock bound is asserted).
    assert!(elapsed < STARTUP_CEILING, "{elapsed:?}");
    assert!(error.contains("child still running"), "{error}");
    assert!(error.contains("last probe: absent"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_kcm23w_a_restart_adopts_a_live_broker_that_binds_after_two_seconds() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("restart.sock");
    let broker = TerminalBroker::at(&socket, "proj");
    let bind_at = socket.clone();
    let contender_home = home.path().to_owned();
    let started = Instant::now();
    let mut client = broker
        .connect_or_restart(move || {
            let bind_at = bind_at.clone();
            tokio::spawn(async move {
                tokio::time::sleep(SLOW_BIND).await;
                let listener = tokio::net::UnixListener::bind(&bind_at).unwrap();
                hotsheet_terminals::serve_broker(
                    listener,
                    "proj".into(),
                    Arc::new(hotsheet_terminals::TerminalManager::new()),
                )
                .await;
            });
            Ok(live_child(&contender_home))
        })
        .await
        .unwrap();
    assert!(started.elapsed() >= SLOW_BIND);
    assert!(matches!(
        client
            .request(&hotsheet_terminals::BrokerRequest::Ping)
            .await
            .unwrap(),
        BrokerResponse::Pong
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_kcm23w_a_restart_whose_broker_exited_fails_fast() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let broker = TerminalBroker::at(home.path().join("gone.sock"), "proj");
    let contender_home = home.path().to_owned();
    let probes = Arc::new(AtomicUsize::new(0));
    let counted = probes.clone();
    let error = broker
        .connect_or_restart(move || {
            Ok(Counted {
                inner: HeldChild(exited_child(&contender_home)),
                probes: counted.clone(),
            })
        })
        .await
        .err()
        .expect("an exited broker never comes up")
        .to_string();
    // HS2-V32W0E: one probe, not the 40-probe grace window.
    assert_eq!(probes.load(Ordering::SeqCst), 1, "{error}");
    assert!(error.contains("child exited: exit status: 17"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_2etggc_an_exited_contender_follows_a_lock_holder_that_binds_late() {
    // Main CI saw the spawned broker exit with WouldBlock while another process held the broker
    // lock. That holder may still bind after the 2 s grace window, so it is adopted, not refused.
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("held.sock");
    let lock = private_owner_lock(&socket);
    let broker = TerminalBroker::at(&socket, "proj");
    let bind_at = socket.clone();
    let contender_home = home.path().to_owned();
    let started = Instant::now();
    let mut client = broker
        .connect_or_restart(move || {
            let bind_at = bind_at.clone();
            tokio::spawn(async move {
                tokio::time::sleep(SLOW_BIND).await;
                let listener = tokio::net::UnixListener::bind(&bind_at).unwrap();
                hotsheet_terminals::serve_broker(
                    listener,
                    "proj".into(),
                    Arc::new(hotsheet_terminals::TerminalManager::new()),
                )
                .await;
            });
            Ok(HeldChild(exited_child(&contender_home)))
        })
        .await
        .unwrap();
    assert!(started.elapsed() >= SLOW_BIND);
    assert!(matches!(
        client
            .request(&hotsheet_terminals::BrokerRequest::Ping)
            .await
            .unwrap(),
        BrokerResponse::Pong
    ));
    drop(lock);
}

struct ContenderWithGraceSignal {
    child: SpawnedBroker,
    probes: u32,
    grace: Option<tokio::sync::oneshot::Sender<()>>,
}

impl StartupContender for ContenderWithGraceSignal {
    fn state(&mut self) -> ContenderState {
        self.probes += 1;
        if self.probes == super::startup::GRACE_ATTEMPTS {
            self.grace.take().unwrap().send(()).unwrap();
        }
        self.child.state()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_2etggc_async_restart_adopts_a_late_owner_after_a_typed_contention_exit() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("typed-held.sock");
    let _owner = private_owner_lock(&socket);
    let broker = TerminalBroker::at(&socket, "proj");
    let (grace, elapsed) = tokio::sync::oneshot::channel();
    let mut grace = Some(grace);
    let holder = tokio::spawn(async move {
        // Bind only after the actual async loop has failed all its grace probes.
        elapsed.await.unwrap();
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        hotsheet_terminals::serve_broker(
            listener,
            "proj".into(),
            Arc::new(hotsheet_terminals::TerminalManager::new()),
        )
        .await;
    });
    let mut client = broker
        .connect_or_restart(|| {
            Ok(ContenderWithGraceSignal {
                child: contended_child(home.path()),
                probes: 0,
                grace: grace.take(),
            })
        })
        .await
        .unwrap();
    assert!(matches!(
        client
            .request(&hotsheet_terminals::BrokerRequest::Ping)
            .await
            .unwrap(),
        BrokerResponse::Pong
    ));
    holder.abort();
}

// HS2-V8M8YB: the async request restart (`connect_or_restart`) against the same ownership
// transitions as the synchronous startup path. Each fixture is private to its temp directory.

/// Count launches and bind a serving broker on the `serve_on`-th one.
fn counted_spawn<C>(
    socket: &Path,
    serve_on: Option<usize>,
    launches: &Arc<AtomicUsize>,
    mut contender: impl FnMut() -> C,
) -> impl FnMut() -> std::io::Result<C> {
    let socket = socket.to_owned();
    let launches = launches.clone();
    move || {
        let launch = launches.fetch_add(1, Ordering::SeqCst) + 1;
        if Some(launch) == serve_on {
            let _ = std::fs::remove_file(&socket);
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            tokio::spawn(hotsheet_terminals::serve_broker(
                listener,
                "proj".into(),
                Arc::new(hotsheet_terminals::TerminalManager::new()),
            ));
        }
        Ok(contender())
    }
}

/// HS2-KC6XTN, HS2-V32W0E: a fixture's owner-lock hold that lasts until a probe has witnessed
/// it. The restart path reads the lock and then the contender's state in each probe, so the
/// hold is released once the first contender's state has been read: by then that probe has
/// seen the lock held, however slowly a loaded machine spawned or scheduled it. A timer (300
/// ms after the spawn, before that 300 ms after the test began) could end before any probe.
fn release_after_first_probe<T: Send + 'static>(
    owner: T,
    probed: &Arc<tokio::sync::Notify>,
) -> tokio::task::JoinHandle<()> {
    let probed = probed.clone();
    tokio::spawn(async move {
        probed.notified().await;
        drop(owner);
    })
}

/// A contender that announces on `probed` after the startup wait first reads its state.
struct Probed<C> {
    inner: C,
    probed: Arc<tokio::sync::Notify>,
}

impl<C: StartupContender> StartupContender for Probed<C> {
    fn state(&mut self) -> ContenderState {
        let state = self.inner.state();
        self.probed.notify_one();
        state
    }
}

/// `contender`, announcing on `probed` once it has been probed (see
/// [`release_after_first_probe`]).
fn announced<C>(
    probed: &Arc<tokio::sync::Notify>,
    mut contender: impl FnMut() -> C,
) -> impl FnMut() -> Probed<C> {
    let probed = probed.clone();
    move || Probed {
        inner: contender(),
        probed: probed.clone(),
    }
}

async fn pong(client: &mut hotsheet_terminals::BrokerClient) -> bool {
    matches!(
        client
            .request(&hotsheet_terminals::BrokerRequest::Ping)
            .await
            .unwrap(),
        BrokerResponse::Pong
    )
}

/// A relayed contender whose process is gone: only its reaped PID is known, and no relay can
/// report its outcome.
fn relayed_exited(home: &Path) -> SpawnedBroker {
    SpawnedBroker::Relayed {
        pid: exited_child(home).id(),
        relay: None,
        exit: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_v8m8yb_async_restart_after_an_idle_exit_starts_one_broker() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("idle.sock");
    // The previous broker idles out: its listener closes and leaves a refused socket path.
    let idle = tokio::spawn(hotsheet_terminals::serve_broker_with_idle(
        tokio::net::UnixListener::bind(&socket).unwrap(),
        "proj".into(),
        Arc::new(hotsheet_terminals::TerminalManager::new()),
        Some(Duration::from_millis(50)),
    ));
    tokio::time::timeout(Duration::from_secs(10), idle)
        .await
        .unwrap()
        .unwrap();
    let broker = TerminalBroker::at(&socket, "proj");
    let launches = Arc::new(AtomicUsize::new(0));
    let mut client = broker
        .connect_or_restart(counted_spawn(&socket, Some(1), &launches, || ()))
        .await
        .unwrap();
    assert!(pong(&mut client).await);
    assert_eq!(launches.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_v8m8yb_a_witnessed_held_to_free_transition_starts_one_successor() {
    // The idle-exit race: the old owner still holds the lock when the new broker binds (typed
    // exit 86), then releases it without serving. One successor recovers the request.
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("handoff.sock");
    let spawned = Arc::new(tokio::sync::Notify::new());
    let release = release_after_first_probe(private_owner_lock(&socket), &spawned);
    let launches = Arc::new(AtomicUsize::new(0));
    let contender_home = home.path().to_owned();
    let mut client = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(
            &socket,
            Some(2),
            &launches,
            announced(&spawned, || contended_child(&contender_home)),
        ))
        .await
        .unwrap();
    assert!(pong(&mut client).await);
    assert_eq!(launches.load(Ordering::SeqCst), 2);
    release.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_v8m8yb_a_typed_contention_on_a_free_lock_starts_one_successor() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("free.sock");
    let launches = Arc::new(AtomicUsize::new(0));
    let contender_home = home.path().to_owned();
    let mut client = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(&socket, Some(2), &launches, || {
            contended_child(&contender_home)
        }))
        .await
        .unwrap();
    assert!(pong(&mut client).await);
    assert_eq!(launches.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_v8m8yb_a_second_contention_never_starts_a_third_broker() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let socket = home.path().join("twice.sock");
    let launches = Arc::new(AtomicUsize::new(0));
    let contender_home = home.path().to_owned();
    let probes = Arc::new(AtomicUsize::new(0));
    let counted = probes.clone();
    let error = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(&socket, None, &launches, move || Counted {
            inner: contended_child(&contender_home),
            probes: counted.clone(),
        }))
        .await
        .err()
        .expect("two lost binds do not come up")
        .to_string();
    assert_eq!(launches.load(Ordering::SeqCst), 2);
    // HS2-V32W0E: one probe per contender, so neither waited out a window.
    assert_eq!(probes.load(Ordering::SeqCst), 2, "{error}");
    assert!(error.contains("exit status: 86"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_v8m8yb_unrelated_or_uncertain_failures_never_start_a_successor() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    // An unrelated direct exit, even after a witnessed hold, fails without a successor.
    for witnessed in [false, true] {
        let socket = home.path().join(format!("unrelated-{witnessed}.sock"));
        let spawned = Arc::new(tokio::sync::Notify::new());
        let release =
            release_after_first_probe(witnessed.then(|| private_owner_lock(&socket)), &spawned);
        let launches = Arc::new(AtomicUsize::new(0));
        let contender_home = home.path().to_owned();
        let error = TerminalBroker::at(&socket, "proj")
            .connect_or_restart(counted_spawn(
                &socket,
                Some(2),
                &launches,
                announced(&spawned, || HeldChild(exited_child(&contender_home))),
            ))
            .await
            .err()
            .expect("an unrelated exit is terminal")
            .to_string();
        assert_eq!(launches.load(Ordering::SeqCst), 1, "{error}");
        assert!(error.contains("exit status: 17"), "{error}");
        release.await.unwrap();
    }
    // A contender whose state cannot be read gets the grace window only.
    let socket = home.path().join("unknown.sock");
    let launches = Arc::new(AtomicUsize::new(0));
    TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(&socket, Some(2), &launches, || ()))
        .await
        .err()
        .expect("an unobservable contender is not retried");
    assert_eq!(launches.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_v8m8yb_a_relayed_exit_recovers_only_a_witnessed_hold() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    // Witnessed: the lock was held while the relayed PID ran, then freed with no socket.
    let socket = home.path().join("relayed-held.sock");
    let spawned = Arc::new(tokio::sync::Notify::new());
    let release = release_after_first_probe(private_owner_lock(&socket), &spawned);
    let launches = Arc::new(AtomicUsize::new(0));
    let contender_home = home.path().to_owned();
    let mut client = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(
            &socket,
            Some(2),
            &launches,
            announced(&spawned, || relayed_exited(&contender_home)),
        ))
        .await
        .unwrap();
    assert!(pong(&mut client).await);
    assert_eq!(launches.load(Ordering::SeqCst), 2);
    release.await.unwrap();
    // Unwitnessed: the relay reports only a PID, so a short contention that ended before the
    // first probe is indistinguishable from an unrelated exit and stays terminal.
    let socket = home.path().join("relayed-free.sock");
    let launches = Arc::new(AtomicUsize::new(0));
    let contender_home = home.path().to_owned();
    let error = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(&socket, Some(2), &launches, || {
            relayed_exited(&contender_home)
        }))
        .await
        .err()
        .expect("an unwitnessed relayed exit is terminal")
        .to_string();
    assert_eq!(launches.load(Ordering::SeqCst), 1, "{error}");
    assert!(error.contains("relayed broker exited"), "{error}");
}

// HS2-97MJXR: a typed relay exit outcome. The real relay launcher starts a synthetic broker
// executable that exits with a chosen status; the relay reaps it, records the status, and the
// shipped restart paths ask for it once the PID is gone.

/// A private 0700 directory: the relay client refuses a socket in a shared one.
fn private_relay_dir() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    directory
}

/// A synthetic broker executable that exits with `code` without touching its arguments.
fn exiting_broker(directory: &Path, code: i32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = directory.join(format!("broker-exit-{code}"));
    std::fs::write(&path, format!("#!/bin/sh\nexit {code}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Serve the real relay launcher for `broker` on its own runtime thread. The thread ends with
/// the test process.
fn serve_real_relay(directory: &Path, broker: &Path) -> PathBuf {
    let socket = directory.join("relay.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let launcher = Arc::new(super::launch_relay::RelayBrokerLauncher::new(
        broker.to_owned(),
        false,
    ));
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let listener = tokio::net::UnixListener::from_std(listener).unwrap();
            hotsheet_terminals::launch_relay::serve_relay(listener, launcher).await;
        });
    });
    socket
}

/// An older relay: it refuses the `outcome` query with `bad request`, exactly as a relay that
/// predates HS2-97MJXR does.
fn serve_older_relay(directory: &Path) -> PathBuf {
    let socket = directory.join("old-relay.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let reply =
                    r#"{"result":"err","message":"bad request: unknown variant `outcome`"}"#;
                if writeln!(writer, "{reply}").is_err() {
                    break;
                }
                line.clear();
            }
        }
    });
    socket
}

/// Launch one synthetic broker through the relay and wait until its PID is gone, so the
/// server's first probe already sees a vanished process.
fn relayed_launch(relay: &Path, broker: &Path, socket: &Path, journal: &Path) -> SpawnedBroker {
    let pid = hotsheet_terminals::launch_relay::relay_launch(
        relay,
        broker,
        hotsheet_terminals::launch_relay::LaunchRequest {
            socket: socket.to_owned(),
            project: "proj".into(),
            journal_home: journal.to_owned(),
            cwd: None,
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    // SAFETY: signal 0 only checks whether the relay has reaped its synthetic child.
    while unsafe { libc::kill(pid as i32, 0) } == 0 {
        assert!(
            Instant::now() < deadline,
            "synthetic relayed broker did not exit"
        );
        thread::sleep(Duration::from_millis(5));
    }
    SpawnedBroker::Relayed {
        pid,
        relay: Some(relay.to_owned()),
        exit: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_97mjxr_a_relayed_contention_released_before_the_first_probe_starts_one_successor() {
    let relay_dir = private_relay_dir();
    let broker = exiting_broker(relay_dir.path(), super::BROKER_OWNERSHIP_CONTENDED_EXIT);
    let relay = serve_real_relay(relay_dir.path(), &broker);
    let home = private_relay_dir();
    let socket = home.path().join("short-holder.sock");
    let launches = Arc::new(AtomicUsize::new(0));
    let (contender_socket, journal) = (socket.clone(), home.path().to_owned());
    let mut client = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(&socket, Some(2), &launches, || {
            // The short-lived holder owns the lock only while the first relayed broker runs,
            // and releases it before the server's first probe: no probe witnesses the hold.
            let holder = (!contender_socket.with_extension("lock").exists())
                .then(|| private_owner_lock(&contender_socket));
            let contender = relayed_launch(&relay, &broker, &contender_socket, &journal);
            drop(holder);
            contender
        }))
        .await
        .unwrap();
    assert!(pong(&mut client).await);
    assert_eq!(launches.load(Ordering::SeqCst), 2);
}

#[test]
fn hs2_97mjxr_synchronous_startup_recovers_a_typed_relayed_contention_once() {
    let relay_dir = private_relay_dir();
    let broker = exiting_broker(relay_dir.path(), super::BROKER_OWNERSHIP_CONTENDED_EXIT);
    let relay = serve_real_relay(relay_dir.path(), &broker);
    let home = private_relay_dir();
    // One typed contention on a free lock: the successor binds and is adopted.
    let socket = home.path().join("sync-typed.sock");
    let mut launches = 0;
    let mut winner = None;
    start_blocking_broker(&socket, Instant::now(), || {
        launches += 1;
        if launches == 2 {
            winner = Some(Peer::bind(socket.clone(), true));
        }
        Ok(relayed_launch(&relay, &broker, &socket, home.path()))
    })
    .unwrap();
    assert_eq!(launches, 2);
    assert_eq!(winner.unwrap().probes.load(Ordering::SeqCst), 1);
    // Two typed contentions: the one-successor cap holds and the relay's report is named.
    let socket = home.path().join("sync-twice.sock");
    let mut launches = 0;
    let error = start_blocking_broker(&socket, Instant::now(), || {
        launches += 1;
        Ok(relayed_launch(&relay, &broker, &socket, home.path()))
    })
    .unwrap_err()
    .to_string();
    assert_eq!(launches, 2, "{error}");
    assert!(error.contains("relayed pid"), "{error}");
    assert!(
        error.contains("exit status: 86 (reported by the launch relay)"),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_97mjxr_a_typed_unrelated_relayed_exit_is_terminal_even_after_a_witnessed_hold() {
    let relay_dir = private_relay_dir();
    let broker = exiting_broker(relay_dir.path(), 17);
    let relay = serve_real_relay(relay_dir.path(), &broker);
    let home = private_relay_dir();
    let socket = home.path().join("typed-unrelated.sock");
    let spawned = Arc::new(tokio::sync::Notify::new());
    let release = release_after_first_probe(private_owner_lock(&socket), &spawned);
    let launches = Arc::new(AtomicUsize::new(0));
    let (contender_socket, journal) = (socket.clone(), home.path().to_owned());
    let error = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(
            &socket,
            Some(2),
            &launches,
            announced(&spawned, || {
                relayed_launch(&relay, &broker, &contender_socket, &journal)
            }),
        ))
        .await
        .err()
        .expect("a reported unrelated exit is terminal")
        .to_string();
    assert_eq!(launches.load(Ordering::SeqCst), 1, "{error}");
    assert!(
        error.contains("exit status: 17 (reported by the launch relay)"),
        "{error}"
    );
    release.await.unwrap();
}

/// HS2-V32W0E: a relay whose reaper has not recorded a vanished broker yet (it answers
/// `running` after its settle wait, as a loaded machine can make it) is asked again at the
/// next probe; the contender is never fixed as an untyped exit. Its later answer is typed.
#[test]
fn hs2_v32w0e_a_relay_still_recording_the_exit_is_asked_again() {
    use hotsheet_terminals::launch_relay::LaunchOutcome;
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let pid = exited_child(home.path()).id();
    let settling = super::relayed_state(pid, |_| Ok(LaunchOutcome::Running));
    assert!(
        matches!(settling, ContenderState::Running(ref text) if text.contains("not recorded")),
        "{settling:?}"
    );
    let typed = super::relayed_state(pid, |_| {
        Ok(LaunchOutcome::Exited {
            code: Some(super::BROKER_OWNERSHIP_CONTENDED_EXIT),
            signal: None,
        })
    });
    assert!(
        matches!(typed, ContenderState::OwnershipContended(_)),
        "{typed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_97mjxr_an_older_relay_keeps_the_unwitnessed_exit_terminal() {
    let relay_dir = private_relay_dir();
    let relay = serve_older_relay(relay_dir.path());
    let home = private_relay_dir();
    let socket = home.path().join("older-relay.sock");
    let launches = Arc::new(AtomicUsize::new(0));
    let contender_home = home.path().to_owned();
    let error = TerminalBroker::at(&socket, "proj")
        .connect_or_restart(counted_spawn(&socket, Some(2), &launches, || {
            SpawnedBroker::Relayed {
                pid: exited_child(&contender_home).id(),
                relay: Some(relay.clone()),
                exit: None,
            }
        }))
        .await
        .err()
        .expect("an untyped, unwitnessed relayed exit is terminal")
        .to_string();
    assert_eq!(launches.load(Ordering::SeqCst), 1, "{error}");
    assert!(error.contains("no typed outcome"), "{error}");
    assert!(error.contains("unknown variant"), "{error}");
}
