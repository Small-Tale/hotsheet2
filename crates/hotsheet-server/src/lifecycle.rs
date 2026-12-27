//! Server **lifecycle** primitives (`docs/04` §4.3.1, HS2-59): the machine-local instance
//! registry, a per-store index-writer lock, discovery, and stop — the pieces that let a
//! client find (and not collide with) a running local server, and let the server outlive
//! whatever launched it.
//!
//! - **Instance file** — `${HOTSHEET_HOME}/instances/<project-id>.json` written on start and
//!   removed on graceful shutdown; [`find_instance`] returns it only if the recorded pid is
//!   still alive (a crashed server leaves a stale file that reads as "none"). Under the
//!   multi-store topology (HS2-87, topology A) the **one** machine server writes one such
//!   file per hosted project, all pointing at itself — so "who serves project X?" resolves
//!   to that single server for every project it hosts.
//! - **Index-writer lock** — a per-store lock so a **second** server on the same store
//!   refuses instead of double-writing the disposable index (join-don't-collide). A stale
//!   lock from a dead server is reclaimed. Acquire / reclaim / release are atomic across
//!   processes under a `<project-id>.lock.mutex` advisory lock (HS2-585JCP).
//! - **Stop** — [`stop_instance`] signals a running server to shut down (explicit shutdown
//!   only, never implicit on a client closing).
//!
//! Deferred to the client work (HS2-4072GM): discovery-driven **auto-start** of a detached
//! server, and **supervise** (restart-on-crash / health) — the client owns those, and no
//! client exists yet.

use std::path::{Path, PathBuf};

use hotsheet_sync::secret::SecretString;
use serde::{Deserialize, Serialize};

/// A running server's coordinates — written on start, removed on graceful shutdown.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstanceInfo {
    pub pid: u32,
    /// The base URL a client attaches to, e.g. `http://127.0.0.1:8787`.
    pub url: String,
    pub secret: SecretString,
    pub store_path: String,
    pub index_path: String,
    pub started_at: String,
    /// The server's embedded build revision, so an inventory can tell which build is
    /// running without an authenticated request (HS2-GWFEAA). Absent in legacy records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_revision: Option<String>,
    /// The executable the server started from (HS2-GWFEAA). Absent in legacy records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
    /// Who launched this server: `cli`, `dev-bridge`, `stable-dev`, `local-host-snapshot`,
    /// or an explicit `--launcher` label (HS2-GWFEAA). Absent in legacy records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher: Option<String>,
    /// HS2-JFE7JJ: the store this server is anchored on (its primary store), so another
    /// server hosting the same store never takes over the record of a server anchored on
    /// it. Absent in legacy records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// HS2-QPJQ7A: the remote (mTLS, HTTPS or off-loopback HTTP) listener's URL when `url`
    /// is the loopback listener beside it. Absent for a local-only server and legacy records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
}

impl InstanceInfo {
    /// HS2-JFE7JJ: whether this record's server is anchored on `store_path` itself (its
    /// primary store), not merely hosting it beside its own anchor.
    #[must_use]
    pub fn anchored_on(&self, store_path: &Path) -> bool {
        let canonical = |path: &Path| {
            hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        };
        self.anchor
            .as_deref()
            .is_some_and(|anchor| canonical(Path::new(anchor)) == canonical(store_path))
    }
}

/// The launcher label of a **pinned** host: the production local host that runs startup
/// snapshots of its binaries (`npm run prod`). Its machine server must survive dev hosts and
/// rebuild scripts on the same machine (HS2-9AWEX5), so an ordinary stop refuses it.
pub const PINNED_LAUNCHER: &str = "local-host-snapshot";

/// Whether a registration was launched by a pinned host (HS2-9AWEX5). Legacy records with no
/// launcher are not pinned, so they keep stopping as before.
pub fn is_pinned_launcher(launcher: Option<&str>) -> bool {
    launcher == Some(PINNED_LAUNCHER)
}

/// HS2-FDTZX3: the pinned production host's owner lease, `pinned-host.json` in the instances
/// directory. The host (`clients/web/src/local-host.ts`) writes it at start, renews it while it
/// runs and removes it on a clean exit; a restarted host that adopts a same-build server writes
/// its own. A pinned server is protected only while some pinned host holds a live lease.
pub const PINNED_HOST_LEASE: &str = "pinned-host.json";

/// The lease's contents (HS2-FDTZX3): the host's pid and when the lease lapses unless renewed,
/// in Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PinnedHostLease {
    pub pid: u32,
    pub expires_at_ms: u64,
}

impl PinnedHostLease {
    /// Live while its host process runs and it has not expired. The expiry bounds pid reuse after
    /// a host crash; the pid check lets a host that exited release protection at once.
    pub fn is_live(&self, now_ms: u64, alive: impl Fn(u32) -> bool) -> bool {
        self.expires_at_ms > now_ms && alive(self.pid)
    }
}

fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// What an explicit `--stop` does with the registered server for a store (HS2-9AWEX5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopDecision {
    /// No live server is registered; nothing to signal.
    NotRunning,
    /// Signal this server.
    Stop(InstanceInfo),
    /// The server belongs to a pinned host that is still running, and `--force` was not
    /// given: leave it running.
    RefusePinned(InstanceInfo),
}

/// Decide an explicit stop. Only a pinned server whose pinned host still holds a live lease
/// (HS2-FDTZX3) is refused without `force`; a forced stop is a deliberate relaunch (for
/// example `npm run prod:rebuild`), and a server its host left behind stops as any other.
pub fn stop_decision(
    running: Option<InstanceInfo>,
    force: bool,
    pinned_host_live: bool,
) -> StopDecision {
    match running {
        None => StopDecision::NotRunning,
        Some(info)
            if !force && pinned_host_live && is_pinned_launcher(info.launcher.as_deref()) =>
        {
            StopDecision::RefusePinned(info)
        }
        Some(info) => StopDecision::Stop(info),
    }
}

/// The refusal a stop prints for a pinned server: who owns it and the deliberate alternatives.
pub fn pinned_stop_refusal(info: &InstanceInfo, store_path: &Path) -> String {
    format!(
        "refusing to stop the Hot Sheet server for {store}: it belongs to the pinned production \
         host (launcher={launcher} pid={pid} build={build}). Stopping it would let another host \
         replace it with a different build. Stop the production host first (an ordinary stop \
         works once it has exited), relaunch it deliberately with `npm run prod:rebuild`, or \
         rerun with --force.",
        store = store_path.display(),
        launcher = info.launcher.as_deref().unwrap_or("unknown"),
        pid = info.pid,
        build = info.build_revision.as_deref().unwrap_or("unknown"),
    )
}

/// A stable per-store id (hash of the canonical store path) — the same key the index uses.
fn project_id(store_path: &Path) -> String {
    let root =
        hotsheet_sync::paths::canonicalize(store_path).unwrap_or_else(|_| store_path.to_path_buf());
    hotsheet_index::hash_bytes(root.to_string_lossy().as_bytes())[..16].to_string()
}

/// `${HOTSHEET_HOME:-~/.hotsheet2}/instances` — machine-local, disposable (NOT `~/.hotsheet`,
/// which a separately-installed Hot Sheet 1 owns; HS2-104).
fn machine_instances_dir() -> PathBuf {
    hotsheet_plugins::hotsheet_home().join("instances")
}

/// The directory that holds instance files and index-writer locks.
///
/// The registry resolves its directory **once**, when constructed, so a caller that must
/// not depend on process-global state (a test, or a client given an explicit home) can
/// inject it with [`InstanceRegistry::at`]. Production code uses
/// [`InstanceRegistry::machine`] (or the free-function wrappers below), which reads
/// `${HOTSHEET_HOME}` at construction time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceRegistry {
    instances_dir: PathBuf,
}

impl InstanceRegistry {
    /// The machine registry: `${HOTSHEET_HOME:-~/.hotsheet2}/instances`, resolved now.
    pub fn machine() -> Self {
        Self::at(machine_instances_dir())
    }

    /// A registry rooted at an explicit directory (created lazily on first write).
    pub fn at(instances_dir: impl Into<PathBuf>) -> Self {
        Self {
            instances_dir: instances_dir.into(),
        }
    }

    /// The directory this registry reads and writes.
    pub fn dir(&self) -> &Path {
        &self.instances_dir
    }

    /// The instance file path for a store.
    pub fn instance_path(&self, store_path: &Path) -> PathBuf {
        self.instances_dir
            .join(format!("{}.json", project_id(store_path)))
    }

    fn lock_path(&self, store_path: &Path) -> PathBuf {
        self.instances_dir
            .join(format!("{}.lock", project_id(store_path)))
    }

    /// The pinned host's owner lease, when one is recorded and readable (HS2-FDTZX3).
    pub fn pinned_host_lease(&self) -> Option<PinnedHostLease> {
        let text = std::fs::read_to_string(self.instances_dir.join(PINNED_HOST_LEASE)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Whether a pinned host still protects its server (HS2-FDTZX3). A missing, unreadable,
    /// expired or dead-host lease does not.
    pub fn pinned_host_live(&self) -> bool {
        self.pinned_host_lease()
            .is_some_and(|lease| lease.is_live(unix_now_ms(), pid_alive))
    }

    /// Find a **live** server serving `store_path`, if any. A stale file left by a crashed
    /// server (its pid no longer alive) returns `None`.
    pub fn find_instance(&self, store_path: &Path) -> Option<InstanceInfo> {
        let text = std::fs::read_to_string(self.instance_path(store_path)).ok()?;
        let info: InstanceInfo = serde_json::from_str(&text).ok()?;
        pid_alive(info.pid).then_some(info)
    }

    /// Write the instance file for a starting server; the returned guard removes it on
    /// drop (so a graceful shutdown leaves no stale file).
    pub fn register_instance(
        &self,
        info: &InstanceInfo,
        store_path: &Path,
    ) -> std::io::Result<InstanceGuard> {
        std::fs::create_dir_all(&self.instances_dir)?;
        let path = self.instance_path(store_path);
        std::fs::write(&path, serde_json::to_string_pretty(info)? + "\n")?;
        // Unlike checkout/store ids, this file contains an actual bearer credential.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(InstanceGuard {
            path,
            registration: info.clone(),
        })
    }

    /// Stop the server serving `store_path` (SIGTERM → graceful shutdown). Returns whether
    /// a live server was found and signalled. Unconditional: an explicit user-facing stop
    /// goes through [`InstanceRegistry::request_stop`], which protects pinned servers.
    pub fn stop_instance(&self, store_path: &Path) -> bool {
        match self.find_instance(store_path) {
            Some(info) => {
                let signalled = signal(info.pid, "TERM");
                if signalled {
                    self.retire_exited(store_path, &info);
                }
                signalled
            }
            None => false,
        }
    }

    /// An explicit stop that honours [`stop_decision`] (HS2-9AWEX5): a pinned server is
    /// left running unless `force`. Returns the decision; only [`StopDecision::Stop`]
    /// signals, and only the exact pid that was decided on.
    pub fn request_stop(&self, store_path: &Path, force: bool) -> StopDecision {
        let decision = stop_decision(
            self.find_instance(store_path),
            force,
            self.pinned_host_live(),
        );
        if let StopDecision::Stop(info) = &decision {
            if !signal(info.pid, "TERM") {
                return StopDecision::NotRunning;
            }
            self.retire_exited(store_path, info);
        }
        decision
    }

    /// Remove what a stopped server could not remove itself (HS2-K0T4GR). A Windows stop
    /// terminates the process, so its [`InstanceGuard`] and [`WriterLock`] never drop: the
    /// instance file and the writer lock stayed behind naming a dead pid, and Windows soon
    /// reuses that pid for an unrelated process, which then read as this store's live
    /// server. Only an exited server is retired, and only a registration that still names
    /// it, under the same rules as those guards' drops, so a successor's is kept. A server
    /// that is still shutting down (SIGTERM on Unix) removes its own on exit.
    fn retire_exited(&self, store_path: &Path, stopped: &InstanceInfo) {
        if pid_alive(stopped.pid) {
            return;
        }
        remove_registration_if_current(&self.instance_path(store_path), stopped);
        if let Ok(_mutex) = self.lock_mutex(store_path) {
            let lock = self.lock_path(store_path);
            if read_lock_holder(&lock) == LockHolder::Pid(stopped.pid) {
                let _ = std::fs::remove_file(&lock); // best-effort cleanup
            }
        }
    }

    /// Whether a **live** server currently holds this store's index-writer lock. A stale
    /// lock (its holder pid no longer alive) reads as not-locked, matching what
    /// [`InstanceRegistry::acquire_writer_lock`] would reclaim.
    pub fn is_writer_locked(&self, store_path: &Path) -> bool {
        std::fs::read_to_string(self.lock_path(store_path))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .is_some_and(pid_alive)
    }

    /// Take the exclusive index-writer lock for a store. Fails with [`LockError::Held`]
    /// when a **live** server already holds it (the second server should attach, not
    /// duplicate); a stale lock left by a dead server is reclaimed.
    ///
    /// Atomic across processes (HS2-585JCP): the whole check-and-take runs under an OS
    /// advisory lock on a persistent `<project-id>.lock.mutex` file, and the lock contents
    /// are published with write-temp + rename, so concurrent starters can never both win
    /// and a lock-free reader never sees a half-written (empty) lock file.
    pub fn acquire_writer_lock(&self, store_path: &Path) -> Result<WriterLock, LockError> {
        self.acquire_writer_lock_as(store_path, std::process::id())
    }

    /// [`Self::acquire_writer_lock`] on behalf of `me` (tests race distinct live pids).
    fn acquire_writer_lock_as(&self, store_path: &Path, me: u32) -> Result<WriterLock, LockError> {
        std::fs::create_dir_all(&self.instances_dir)?;
        let path = self.lock_path(store_path);
        let _mutex = self.lock_mutex(store_path)?;
        match read_lock_holder(&path) {
            LockHolder::Absent | LockHolder::Stale => {}
            LockHolder::Pid(pid) if pid == me || !pid_alive(pid) => {}
            LockHolder::Pid(pid) => return Err(LockError::Held(pid)),
            LockHolder::Unreadable => return Err(LockError::Starting),
        }
        publish_lock(&path, me)?;
        Ok(WriterLock {
            path,
            mutex: self.mutex_path(store_path),
            pid: me,
        })
    }

    fn mutex_path(&self, store_path: &Path) -> PathBuf {
        self.instances_dir
            .join(format!("{}.lock.mutex", project_id(store_path)))
    }

    /// Hold the per-store registry mutex until the returned file is dropped. The file is
    /// never deleted, so every process locks the same inode; the kernel releases the lock
    /// if its holder dies.
    fn lock_mutex(&self, store_path: &Path) -> std::io::Result<std::fs::File> {
        open_locked_mutex(&self.mutex_path(store_path))
    }
}

fn open_locked_mutex(path: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        loop {
            // SAFETY: `file` owns a valid open descriptor for the whole call.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
    // Windows needs the same cross-process mutex (HS2-AMAQSV): without it, concurrent
    // starters there could all publish themselves as the writer.
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{LOCKFILE_EXCLUSIVE_LOCK, LockFileEx};
        use windows_sys::Win32::System::IO::OVERLAPPED;
        // SAFETY: an all-zero OVERLAPPED describes a synchronous lock from offset 0.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        // SAFETY: `file` owns a live handle for the whole call; the OS releases the lock
        // when the handle closes, including when the holder exits.
        let locked = unsafe {
            LockFileEx(
                file.as_raw_handle(),
                LOCKFILE_EXCLUSIVE_LOCK,
                0,
                u32::MAX,
                u32::MAX,
                &mut overlapped,
            )
        };
        if locked == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(file)
}

/// How long an empty / unparseable lock file is presumed to be another starter mid-write
/// (an older binary that creates the file before writing its pid) rather than debris.
const UNREADABLE_LOCK_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// What a lock file currently says.
#[derive(Debug, PartialEq, Eq)]
enum LockHolder {
    Absent,
    Pid(u32),
    /// Empty or garbage but recent: possibly a concurrent (older) writer mid-write.
    Unreadable,
    /// Empty or garbage and old: leftover debris, safe to reclaim.
    Stale,
}

fn read_lock_holder(path: &Path) -> LockHolder {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LockHolder::Absent,
        Err(_) => String::new(),
    };
    if let Ok(pid) = text.trim().parse::<u32>() {
        return LockHolder::Pid(pid);
    }
    let fresh = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_none_or(|age| age < UNREADABLE_LOCK_GRACE);
    if fresh {
        LockHolder::Unreadable
    } else {
        LockHolder::Stale
    }
}

/// Atomically replace the lock file with `pid` (write a private temp file, then rename).
fn publish_lock(path: &Path, pid: u32) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("lock.{pid}.{}.tmp", ulid::Ulid::new()));
    std::fs::write(&tmp, pid.to_string())?;
    hotsheet_sync::files::replace(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp); // best-effort cleanup
    })
}

// ---- machine-registry convenience wrappers -----------------------------------------
//
// Each wrapper resolves `${HOTSHEET_HOME}` at call time via `InstanceRegistry::machine()`.
// Code that needs a stable directory across several calls (or a test) should hold one
// `InstanceRegistry` instead.

/// The instance file path for a store under the machine registry.
pub fn instance_path(store_path: &Path) -> PathBuf {
    InstanceRegistry::machine().instance_path(store_path)
}

/// [`InstanceRegistry::find_instance`] on the machine registry.
pub fn find_instance(store_path: &Path) -> Option<InstanceInfo> {
    InstanceRegistry::machine().find_instance(store_path)
}

/// [`InstanceRegistry::register_instance`] on the machine registry.
pub fn register_instance(info: &InstanceInfo, store_path: &Path) -> std::io::Result<InstanceGuard> {
    InstanceRegistry::machine().register_instance(info, store_path)
}

/// [`InstanceRegistry::stop_instance`] on the machine registry.
pub fn stop_instance(store_path: &Path) -> bool {
    InstanceRegistry::machine().stop_instance(store_path)
}

/// [`InstanceRegistry::request_stop`] on the machine registry.
pub fn request_stop(store_path: &Path, force: bool) -> StopDecision {
    InstanceRegistry::machine().request_stop(store_path, force)
}

/// Removes the instance file when the server stops.
pub struct InstanceGuard {
    path: PathBuf,
    registration: InstanceInfo,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // An upgrading replacement may publish this same store before the old process has
        // finished dropping its state. Never let the old guard erase the new registration.
        remove_registration_if_current(&self.path, &self.registration);
    }
}

/// Remove the instance file at `path` only while it still holds exactly `registration`.
fn remove_registration_if_current(path: &Path, registration: &InstanceInfo) {
    let current = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<InstanceInfo>(&text).ok())
        .is_some_and(|current| current == *registration);
    if current {
        let _ = std::fs::remove_file(path); // best-effort cleanup
    }
}

/// Whether a process is alive (`kill -0`). The CLI and the server share one native probe
/// (HS2-W7E2MJ); MCP presence sweeps call it on every heartbeat, so it never spawns a process
/// (HS2-7RRAA8).
pub fn pid_alive(pid: u32) -> bool {
    hotsheet_process_journal::process_liveness::pid_alive(pid)
}

/// Native Windows stop (HS2-AMAQSV); liveness is the shared probe in [`pid_alive`]. Without
/// these, every registration read as a dead server on Windows: a second starter reclaimed a
/// live writer lock, discovery never found a running server, and `stop` signalled nothing.
#[cfg(windows)]
mod windows_process {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };

    /// How long a stop waits for a terminated server to finish exiting (HS2-K0T4GR).
    const EXIT_WAIT_MS: u32 = 10_000;

    /// An owned process handle, closed on drop.
    struct Process(HANDLE);

    impl Process {
        fn open(pid: u32, access: u32) -> Option<Self> {
            // Pid 0 is the System Idle Process, never a server.
            if pid == 0 {
                return None;
            }
            // SAFETY: OpenProcess takes plain values and returns null on failure.
            let handle = unsafe { OpenProcess(access, 0, pid) };
            (!handle.is_null()).then_some(Self(handle))
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful OpenProcess and is closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// Windows has no SIGTERM for a windowless server, so a stop terminates the process.
    /// `TerminateProcess` only starts the termination, so the stop then waits on the
    /// process handle (bounded) until the process has exited; the caller then retires the
    /// registration the server could not remove itself (HS2-K0T4GR).
    pub(super) fn terminate(pid: u32) -> bool {
        if !super::pid_alive(pid) {
            return false;
        }
        let Some(process) = Process::open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) else {
            return false;
        };
        // SAFETY: the handle was opened with PROCESS_TERMINATE access.
        if unsafe { TerminateProcess(process.0, 1) } == 0 {
            return false;
        }
        // SAFETY: the handle was opened with PROCESS_SYNCHRONIZE access. A timeout leaves
        // the process registered; liveness readers still see it until it exits.
        let _ = unsafe { WaitForSingleObject(process.0, EXIT_WAIT_MS) };
        true
    }
}

#[cfg(unix)]
fn signal(pid: u32, sig: &str) -> bool {
    // Guard against `kill` targeting a process GROUP / everything: a stringified pid that
    // wraps past `pid_t` (i32) — e.g. a garbage lock file holding `u32::MAX` — parses to a
    // negative number, and `kill -0 -1` signals every reachable process and *succeeds*,
    // wrongly reading as "alive" (so a corrupt lock would block forever). Only a real,
    // positive, single-process pid is a valid target.
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    std::process::Command::new("kill")
        .arg(format!("-{sig}"))
        .arg(pid.to_string())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn signal(pid: u32, sig: &str) -> bool {
    match sig {
        "0" => pid_alive(pid),
        _ => windows_process::terminate(pid),
    }
}

#[cfg(not(any(unix, windows)))]
fn signal(_pid: u32, _sig: &str) -> bool {
    false
}

// ---- index-writer lock (join-don't-collide) --------------------------------------

/// Why a writer lock couldn't be taken.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("another server (pid {0}) is already serving this store")]
    Held(u32),
    /// Another server is part-way through taking the lock (HS2-585JCP).
    #[error("another server is starting for this store")]
    Starting,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Holds the per-store index-writer lock; releases it on drop.
#[derive(Debug)]
pub struct WriterLock {
    path: PathBuf,
    mutex: PathBuf,
    pid: u32,
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        // Release only a lock that is still ours (HS2-585JCP): if another process has since
        // reclaimed it, deleting the file would hand the store to a third server.
        let _mutex = open_locked_mutex(&self.mutex);
        if read_lock_holder(&self.path) == LockHolder::Pid(self.pid) {
            let _ = std::fs::remove_file(&self.path); // best-effort cleanup
        }
    }
}

/// [`InstanceRegistry::is_writer_locked`] on the machine registry.
pub fn is_writer_locked(store_path: &Path) -> bool {
    InstanceRegistry::machine().is_writer_locked(store_path)
}

/// [`InstanceRegistry::acquire_writer_lock`] on the machine registry.
pub fn acquire_writer_lock(store_path: &Path) -> Result<WriterLock, LockError> {
    InstanceRegistry::machine().acquire_writer_lock(store_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A registry under a private temp dir. No process-global state is touched: under
    /// `cargo test` (libtest) every unit test in this crate shares one process, so a
    /// fixture that set `HOTSHEET_HOME` re-pointed *every* concurrently running test at a
    /// different — possibly already-deleted — directory (HS2-NPFAS1).
    fn isolated_registry() -> (tempfile::TempDir, InstanceRegistry) {
        let home = tempfile::tempdir().unwrap();
        let registry = InstanceRegistry::at(home.path().join("instances"));
        (home, registry)
    }

    fn info(pid: u32, store: &Path) -> InstanceInfo {
        InstanceInfo {
            pid,
            url: "http://127.0.0.1:8787".into(),
            secret: "s".into(),
            store_path: store.display().to_string(),
            index_path: "/idx".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            build_revision: None,
            executable: None,
            launcher: None,
            anchor: None,
            remote_url: None,
        }
    }

    /// HS2-9ZMC7N: the bearer secret is redacted under `Debug`, and the instance record keeps
    /// the exact plain-string JSON shape it had before the field was retyped.
    #[test]
    fn hs2_9zmc7n_instance_secret_is_redacted_and_the_record_format_is_unchanged() {
        let record = InstanceInfo {
            secret: "synthetic-bearer".into(),
            ..info(42, Path::new("/store.hs2"))
        };
        let printed = format!("{record:?} {record:#?}");
        assert!(!printed.contains("synthetic-bearer"), "{printed}");
        assert!(printed.contains("secret: <redacted>"), "{printed}");

        let json = r#"{"pid":42,"url":"http://127.0.0.1:8787","secret":"synthetic-bearer","store_path":"/store.hs2","index_path":"/idx","started_at":"2026-01-01T00:00:00Z"}"#;
        assert_eq!(serde_json::to_string(&record).unwrap(), json);
        let parsed: InstanceInfo = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.secret.expose(), "synthetic-bearer");
        assert_eq!(parsed, record);
    }

    /// HS2-GWFEAA: a registration records who launched the server and which build it is,
    /// and a legacy record without those fields still parses.
    #[test]
    fn registrations_carry_launcher_and_build_identity_and_legacy_records_still_parse() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let described = InstanceInfo {
            build_revision: Some("source-sha256:abc".into()),
            executable: Some("/opt/hotsheet/bin/hotsheet-server".into()),
            launcher: Some("local-host-snapshot".into()),
            ..info(std::process::id(), store.path())
        };
        let _guard = registry
            .register_instance(&described, store.path())
            .unwrap();
        let text = std::fs::read_to_string(registry.instance_path(store.path())).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["launcher"], "local-host-snapshot");
        assert_eq!(json["build_revision"], "source-sha256:abc");
        assert_eq!(json["executable"], "/opt/hotsheet/bin/hotsheet-server");
        assert_eq!(registry.find_instance(store.path()), Some(described));

        let legacy = r#"{"pid":1,"url":"http://127.0.0.1:1","secret":"s","store_path":"/s","index_path":"/i","started_at":"2026-01-01T00:00:00Z"}"#;
        let parsed: InstanceInfo = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.launcher, None);
        assert_eq!(parsed.build_revision, None);
        assert_eq!(parsed.executable, None);
        // Unknown fields never appear when absent, so older readers see the same shape.
        let bare = serde_json::to_value(info(1, Path::new("/s"))).unwrap();
        assert!(bare.get("launcher").is_none());
    }

    /// HS2-K0T4GR: a stop retires the registration and writer lock of a server that has
    /// exited without removing them (a terminated Windows server), but never a live
    /// server's, nor a successor's registration or lock.
    #[test]
    fn hs2_k0t4gr_a_stop_retires_only_an_exited_servers_own_registration() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let instance = registry.instance_path(store.path());
        let lock = registry.lock_path(store.path());
        // u32::MAX is never a live pid: the server is gone, its files are left behind.
        let exited = info(u32::MAX, store.path());
        std::mem::forget(registry.register_instance(&exited, store.path()).unwrap());
        publish_lock(&lock, u32::MAX).unwrap();
        registry.retire_exited(store.path(), &exited);
        assert!(
            !instance.exists(),
            "the exited server's registration is retired"
        );
        assert!(!lock.exists(), "the exited server's writer lock is retired");

        // A successor already registered and locked the store: both are kept.
        let successor = InstanceInfo {
            url: "http://127.0.0.1:9999".into(),
            ..info(u32::MAX, store.path())
        };
        std::mem::forget(
            registry
                .register_instance(&successor, store.path())
                .unwrap(),
        );
        publish_lock(&lock, std::process::id()).unwrap();
        registry.retire_exited(store.path(), &exited);
        assert!(instance.exists(), "a successor's registration is kept");
        assert_eq!(read_lock_holder(&lock), LockHolder::Pid(std::process::id()));

        // A live server (still shutting down) removes its own files: nothing is retired.
        let live = info(std::process::id(), store.path());
        std::mem::forget(registry.register_instance(&live, store.path()).unwrap());
        registry.retire_exited(store.path(), &live);
        assert_eq!(registry.find_instance(store.path()), Some(live));
        assert!(lock.exists());
    }

    #[test]
    fn find_instance_ignores_a_stale_file() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        // u32::MAX is never a real pid, so this registration reads as a dead server.
        registry
            .register_instance(&info(u32::MAX, store.path()), store.path())
            .unwrap();
        assert!(
            registry.find_instance(store.path()).is_none(),
            "a dead-pid instance file reads as no running server"
        );
    }

    #[test]
    fn find_instance_returns_a_live_server() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let me = std::process::id(); // this test process is certainly alive
        let _g = registry
            .register_instance(&info(me, store.path()), store.path())
            .unwrap();
        let found = registry
            .find_instance(store.path())
            .expect("live instance found");
        assert_eq!(found.pid, me);
    }

    #[test]
    fn instance_guard_removes_the_file_on_drop() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        {
            let _g = registry
                .register_instance(&info(std::process::id(), store.path()), store.path())
                .unwrap();
            assert!(registry.instance_path(store.path()).exists());
        }
        assert!(
            !registry.instance_path(store.path()).exists(),
            "guard cleaned up on drop"
        );
    }

    #[test]
    fn old_instance_guard_preserves_a_replacement_registration() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let old = info(std::process::id(), store.path());
        let old_guard = registry.register_instance(&old, store.path()).unwrap();
        let mut replacement = old.clone();
        replacement.started_at = "2026-01-02T00:00:00Z".into();
        let replacement_guard = registry
            .register_instance(&replacement, store.path())
            .unwrap();

        drop(old_guard);
        assert_eq!(registry.find_instance(store.path()), Some(replacement));
        drop(replacement_guard);
        assert!(!registry.instance_path(store.path()).exists());
    }

    #[test]
    fn stop_instance_signals_only_a_live_registration() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        assert!(!registry.stop_instance(store.path()), "nothing registered");

        // A live foreign holder we can safely TERM.
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let _g = registry
            .register_instance(&info(child.id(), store.path()), store.path())
            .unwrap();
        assert!(registry.stop_instance(store.path()), "live child signalled");
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert!(
                child.wait().unwrap().signal().is_some(),
                "child died by signal"
            );
        }
        #[cfg(not(unix))]
        child.wait().unwrap();
        // Dead now: the same file reads as no live server.
        assert!(!registry.stop_instance(store.path()));
    }

    /// HS2-9AWEX5 transition matrix: (no server | unlabelled | dev launchers | pinned) ×
    /// (force off | on) × (pinned host live | gone, HS2-FDTZX3). Only a pinned server whose
    /// host still runs, without force, is refused.
    #[test]
    fn stop_decision_refuses_only_an_unforced_pinned_server() {
        let store = Path::new("/stores/bootstrap.hs2");
        let labelled = |launcher: Option<&str>| InstanceInfo {
            launcher: launcher.map(str::to_owned),
            build_revision: Some("source-sha256:abc".into()),
            ..info(4242, store)
        };
        for (force, host_live) in [(false, true), (true, true), (false, false), (true, false)] {
            assert_eq!(
                stop_decision(None, force, host_live),
                StopDecision::NotRunning
            );
            for launcher in [
                None,
                Some("cli"),
                Some("dev-bridge"),
                Some("stable-dev"),
                Some("unspecified"),
                Some("local-host-snapshot-but-not-really"),
            ] {
                let running = labelled(launcher);
                assert_eq!(
                    stop_decision(Some(running.clone()), force, host_live),
                    StopDecision::Stop(running),
                    "{launcher:?} force={force} host_live={host_live}"
                );
            }
            let pinned = labelled(Some(PINNED_LAUNCHER));
            let expected = if force || !host_live {
                StopDecision::Stop(pinned.clone())
            } else {
                StopDecision::RefusePinned(pinned.clone())
            };
            assert_eq!(
                stop_decision(Some(pinned), force, host_live),
                expected,
                "force={force} host_live={host_live}"
            );
        }
        let refusal = pinned_stop_refusal(&labelled(Some(PINNED_LAUNCHER)), store);
        for expected in [
            "/stores/bootstrap.hs2",
            "launcher=local-host-snapshot",
            "pid=4242",
            "build=source-sha256:abc",
            "--force",
            "npm run prod:rebuild",
        ] {
            assert!(refusal.contains(expected), "{expected} in {refusal}");
        }
        assert!(
            !refusal.contains("server:rebuild "),
            "never suggests the shared-server stop"
        );
    }

    /// HS2-FDTZX3: a lease is live only while unexpired and its host process runs.
    #[test]
    fn pinned_host_lease_is_live_only_unexpired_with_a_running_host() {
        let lease = PinnedHostLease {
            pid: 7,
            expires_at_ms: 1_000,
        };
        assert!(lease.is_live(999, |pid| pid == 7));
        assert!(!lease.is_live(1_000, |_| true), "expired at its instant");
        assert!(!lease.is_live(5_000, |_| true), "expired");
        assert!(!lease.is_live(999, |_| false), "its host exited");
    }

    fn write_lease(registry: &InstanceRegistry, text: &str) {
        std::fs::create_dir_all(registry.dir()).unwrap();
        std::fs::write(registry.dir().join(PINNED_HOST_LEASE), text).unwrap();
    }

    fn lease_json(pid: u32, expires_at_ms: u64) -> String {
        serde_json::to_string(&PinnedHostLease { pid, expires_at_ms }).unwrap()
    }

    /// HS2-FDTZX3: the registry reads the host's lease file; anything but a live lease leaves
    /// the pinned server unprotected.
    #[test]
    fn pinned_host_live_reads_the_lease_file() {
        let (_home, registry) = isolated_registry();
        assert!(!registry.pinned_host_live(), "no lease");
        let future = unix_now_ms() + 60_000;
        write_lease(&registry, &lease_json(std::process::id(), future));
        assert!(registry.pinned_host_live());
        assert_eq!(
            registry.pinned_host_lease(),
            Some(PinnedHostLease {
                pid: std::process::id(),
                expires_at_ms: future
            })
        );
        write_lease(
            &registry,
            &lease_json(std::process::id(), unix_now_ms() - 1),
        );
        assert!(!registry.pinned_host_live(), "expired");
        let mut exited = std::process::Command::new("true").spawn().unwrap();
        let gone = exited.id();
        exited.wait().unwrap();
        write_lease(&registry, &lease_json(gone, future));
        assert!(!registry.pinned_host_live(), "host exited");
        write_lease(&registry, "{not json");
        assert!(!registry.pinned_host_live(), "unreadable");
        write_lease(&registry, &lease_json(std::process::id(), future));
        assert!(registry.pinned_host_live(), "a new lease protects again");
    }

    /// HS2-FDTZX3: once the pinned host is gone (its lease lapsed), an ordinary stop signals
    /// the server it left behind; a new host's lease protects the next one again.
    #[test]
    fn request_stop_signals_a_pinned_server_whose_host_is_gone() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let start = || {
            std::process::Command::new("sleep")
                .arg("30")
                .spawn()
                .unwrap()
        };
        let mut host = start();
        write_lease(&registry, &lease_json(host.id(), unix_now_ms() + 600_000));
        let mut child = start();
        let pinned = InstanceInfo {
            launcher: Some(PINNED_LAUNCHER.into()),
            ..info(child.id(), store.path())
        };
        let _g = registry.register_instance(&pinned, store.path()).unwrap();
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::RefusePinned(pinned.clone())
        );
        // The host exits without removing its lease (a crash): protection lapses anyway.
        host.kill().unwrap();
        host.wait().unwrap();
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::Stop(pinned)
        );
        child.wait().unwrap();

        // A restarted host's own lease protects the server it adopts.
        let mut adopted = start();
        let next = InstanceInfo {
            launcher: Some(PINNED_LAUNCHER.into()),
            ..info(adopted.id(), store.path())
        };
        let _g2 = registry.register_instance(&next, store.path()).unwrap();
        write_lease(
            &registry,
            &lease_json(std::process::id(), unix_now_ms() + 600_000),
        );
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::RefusePinned(next.clone())
        );
        assert_eq!(
            registry.request_stop(store.path(), true),
            StopDecision::Stop(next)
        );
        adopted.wait().unwrap();
    }

    /// HS2-9AWEX5: `request_stop` leaves a live pinned server running without force, then
    /// signals it with force; an unlabelled live server stops on an ordinary request.
    #[test]
    fn request_stop_protects_a_live_pinned_server_until_forced() {
        let (_home, registry) = isolated_registry();
        // This test process stands in for the running pinned host (HS2-FDTZX3).
        write_lease(
            &registry,
            &lease_json(std::process::id(), unix_now_ms() + 600_000),
        );
        let store = tempfile::tempdir().unwrap();
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::NotRunning
        );
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pinned = InstanceInfo {
            launcher: Some(PINNED_LAUNCHER.into()),
            ..info(child.id(), store.path())
        };
        let _g = registry.register_instance(&pinned, store.path()).unwrap();
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::RefusePinned(pinned.clone())
        );
        // Refused twice in a row: still alive, still the same registration.
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::RefusePinned(pinned.clone())
        );
        assert!(pid_alive(child.id()), "a refused stop never signals");
        assert_eq!(
            registry.request_stop(store.path(), true),
            StopDecision::Stop(pinned)
        );
        child.wait().unwrap();
        assert_eq!(
            registry.request_stop(store.path(), true),
            StopDecision::NotRunning,
            "the dead registration reads as no server"
        );

        let mut plain = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let unlabelled = info(plain.id(), store.path());
        let _g2 = registry
            .register_instance(&unlabelled, store.path())
            .unwrap();
        assert_eq!(
            registry.request_stop(store.path(), false),
            StopDecision::Stop(unlabelled)
        );
        plain.wait().unwrap();
    }

    #[test]
    fn writer_lock_blocks_a_second_live_holder_but_reclaims_a_stale_one() {
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let lock_path = registry.lock_path(store.path());

        // A live foreign holder (a child process we can signal) blocks a second acquire.
        std::fs::create_dir_all(registry.dir()).unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let live_pid = child.id();
        std::fs::write(&lock_path, live_pid.to_string()).unwrap();
        assert!(registry.is_writer_locked(store.path()));
        match registry.acquire_writer_lock(store.path()) {
            Err(LockError::Held(p)) if p == live_pid => {}
            other => panic!("expected Held({live_pid}), got {other:?}"),
        }
        child.kill().ok();
        child.wait().ok();

        // A stale holder (dead pid) is reclaimed.
        std::fs::write(&lock_path, u32::MAX.to_string()).unwrap();
        assert!(!registry.is_writer_locked(store.path()));
        let lock = registry
            .acquire_writer_lock(store.path())
            .expect("stale lock reclaimed");
        assert!(
            registry.is_writer_locked(store.path()),
            "our own live pid holds it"
        );
        drop(lock);
        assert!(!lock_path.exists(), "lock released on drop");
    }

    /// Live, distinct, signalable pids for tests that race several "servers".
    struct LivePids(Vec<std::process::Child>);

    impl LivePids {
        fn spawn(n: usize) -> Self {
            Self(
                (0..n)
                    .map(|_| {
                        std::process::Command::new("sleep")
                            .arg("60")
                            .spawn()
                            .unwrap()
                    })
                    .collect(),
            )
        }

        fn pid(&self, i: usize) -> u32 {
            self.0[i].id()
        }

        fn kill(&mut self, i: usize) {
            self.0[i].kill().ok();
            self.0[i].wait().ok();
        }
    }

    impl Drop for LivePids {
        fn drop(&mut self) {
            for child in &mut self.0 {
                child.kill().ok();
                child.wait().ok();
            }
        }
    }

    fn age(path: &Path, by: std::time::Duration) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - by)
            .unwrap();
    }

    #[test]
    fn writer_lock_transition_matrix() {
        // HS2-585JCP: every lock-file state crossed with acquire, then drop.
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let path = registry.lock_path(store.path());
        std::fs::create_dir_all(registry.dir()).unwrap();
        let mut pids = LivePids::spawn(2);
        let (a, b) = (pids.pid(0), pids.pid(1));

        // Absent -> acquired, published with the full pid (never an empty file).
        let lock = registry.acquire_writer_lock_as(store.path(), a).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), a.to_string());
        // Live other holder -> Held; own pid -> re-acquire succeeds.
        assert!(matches!(
            registry.acquire_writer_lock_as(store.path(), b),
            Err(LockError::Held(p)) if p == a
        ));
        let again = registry.acquire_writer_lock_as(store.path(), a).unwrap();
        drop(again);
        assert!(!path.exists(), "own drop releases");
        drop(lock); // already gone: dropping again is harmless
        assert!(!path.exists());

        // Fresh empty file (an older starter mid-write) -> Starting, file untouched.
        std::fs::write(&path, "").unwrap();
        assert!(matches!(
            registry.acquire_writer_lock_as(store.path(), a),
            Err(LockError::Starting)
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        // Old empty file -> debris, reclaimed.
        age(&path, UNREADABLE_LOCK_GRACE * 2);
        let lock = registry.acquire_writer_lock_as(store.path(), a).unwrap();
        drop(lock);

        // Fresh garbage -> Starting; old garbage -> reclaimed.
        std::fs::write(&path, "not-a-pid").unwrap();
        assert!(matches!(
            registry.acquire_writer_lock_as(store.path(), b),
            Err(LockError::Starting)
        ));
        age(&path, UNREADABLE_LOCK_GRACE * 2);
        let lock_b = registry.acquire_writer_lock_as(store.path(), b).unwrap();

        // Dead holder -> reclaimed by another; the dead holder's late drop must not
        // delete the new owner's lock.
        pids.kill(1);
        let lock_a = registry.acquire_writer_lock_as(store.path(), a).unwrap();
        drop(lock_b);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            a.to_string(),
            "a replaced holder's drop leaves the new owner's lock"
        );
        drop(lock_a);
        assert!(!path.exists());

        // No stray temp files are left behind.
        let leftovers: Vec<_> = std::fs::read_dir(registry.dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
    }

    #[test]
    fn concurrent_starters_never_both_take_the_writer_lock() {
        // HS2-585JCP adversarial: many distinct live "servers" race for one store, over
        // repeated rounds that cross empty -> held -> released -> refill.
        let (_home, registry) = isolated_registry();
        let store = tempfile::tempdir().unwrap();
        let pids = LivePids::spawn(8);
        for round in 0..20 {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
            let results: Vec<_> = (0..8)
                .map(|i| {
                    let registry = registry.clone();
                    let store = store.path().to_path_buf();
                    let barrier = barrier.clone();
                    let pid = pids.pid(i);
                    std::thread::spawn(move || {
                        barrier.wait();
                        registry.acquire_writer_lock_as(&store, pid)
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|t| t.join().unwrap())
                .collect();
            let winners: Vec<_> = results.iter().filter(|r| r.is_ok()).collect();
            assert_eq!(winners.len(), 1, "round {round}: {results:?}");
            assert!(
                results
                    .iter()
                    .filter_map(|r| r.as_ref().err())
                    .all(|e| matches!(e, LockError::Held(_))),
                "round {round}: losers must see a live holder, got {results:?}"
            );
            assert!(registry.is_writer_locked(store.path()));
            drop(results);
            assert!(
                !registry.lock_path(store.path()).exists(),
                "round {round}: winner released on drop"
            );
        }
    }

    #[test]
    fn out_of_range_pids_never_read_as_alive() {
        // Regression: `u32::MAX` stringified and handed to `kill` wraps to -1 on Linux,
        // signalling every process and reporting "alive" — so a corrupt lock file would
        // block forever. Pid 0 (the caller's own group) is the same hazard. Both must be
        // treated as dead so the stale lock is reclaimable.
        assert!(!pid_alive(u32::MAX), "u32::MAX pid is not a live process");
        assert!(!pid_alive(0), "pid 0 is not a single live process");
        // Sanity: this test's own process IS alive.
        assert!(pid_alive(std::process::id()));
    }

    /// Regression for HS2-NPFAS1: pins the exact interleaving that made
    /// `find_instance_returns_a_live_server` fail with `NotFound` under `cargo test`.
    ///
    /// Thread A registers an instance; between its write and its read, thread B sets up
    /// **and tears down** its own isolated home (what a concurrently finishing sibling test
    /// does). With the old `HOTSHEET_HOME` fixture, B's `set_var` re-pointed A's directory
    /// lookups at B's home, whose TempDir was then deleted — so A's `register`/`find`/guard
    /// drop hit a missing directory. With an injected registry each thread keeps its own
    /// directory, so the sequence is deterministic and must pass.
    #[test]
    fn concurrent_isolated_homes_do_not_interfere() {
        use std::sync::{Arc, Barrier};

        let store = tempfile::tempdir().unwrap();
        let store_path = store.path().to_path_buf();
        // Two rendezvous points: (1) B starts after A registered, (2) A resumes after B's
        // home is gone.
        let after_register = Arc::new(Barrier::new(2));
        let after_teardown = Arc::new(Barrier::new(2));

        let a = {
            let store_path = store_path.clone();
            let after_register = after_register.clone();
            let after_teardown = after_teardown.clone();
            std::thread::spawn(move || {
                let (home, registry) = isolated_registry();
                let me = std::process::id();
                let guard = registry
                    .register_instance(&info(me, &store_path), &store_path)
                    .unwrap();
                after_register.wait();
                after_teardown.wait();
                let found = registry
                    .find_instance(&store_path)
                    .expect("A's live instance is still found after B tore down its home");
                assert_eq!(found.pid, me);
                drop(guard);
                assert!(
                    !registry.instance_path(&store_path).exists(),
                    "A's guard removed A's file"
                );
                drop(home);
            })
        };
        let b = {
            let after_register = after_register.clone();
            let after_teardown = after_teardown.clone();
            std::thread::spawn(move || {
                after_register.wait();
                let (home, registry) = isolated_registry();
                let g = registry
                    .register_instance(&info(std::process::id(), &store_path), &store_path)
                    .unwrap();
                drop(g);
                drop(home); // B's TempDir is deleted while A is mid-test.
                after_teardown.wait();
            })
        };
        a.join().expect("thread A");
        b.join().expect("thread B");
    }

    /// Adversarial: many threads run the full register → find → drop sequence at once on
    /// the same store path, each with its own registry. None may observe another's files.
    #[test]
    fn many_parallel_registries_stay_independent() {
        let store = tempfile::tempdir().unwrap();
        let store_path = store.path().to_path_buf();
        let threads: Vec<_> = (0..16)
            .map(|i| {
                let store_path = store_path.clone();
                std::thread::spawn(move || {
                    for _ in 0..8 {
                        let (_home, registry) = isolated_registry();
                        let mut mine = info(std::process::id(), &store_path);
                        mine.url = format!("http://127.0.0.1:{}", 9000 + i);
                        let guard = registry.register_instance(&mine, &store_path).unwrap();
                        let lock = registry.acquire_writer_lock(&store_path).unwrap();
                        assert_eq!(registry.find_instance(&store_path), Some(mine));
                        assert!(registry.is_writer_locked(&store_path));
                        drop(lock);
                        drop(guard);
                        assert!(registry.find_instance(&store_path).is_none());
                        assert!(!registry.is_writer_locked(&store_path));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().expect("worker thread");
        }
    }
}
