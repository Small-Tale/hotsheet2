//! Shared child-process stdio plumbing for the **stream transports** (codex app-server,
//! claude channel): spawn a process with piped stdio and split it into newline-delimited
//! [`RpcWriter`]/[`RpcReader`] halves. The reader shares the [`Child`] so the process stays
//! alive for the connection's lifetime, and a [`ProcessSignals`] handle can stop it — the
//! Stop action and turn timeout of a per-turn Claude process (HS2-V0SWSM).

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hotsheet_process_journal::{ExitReason, LaunchMeta, ProcessJournal, Purpose};
use hotsheet_sync::LockExt;

use crate::ports::{ProcessSignals, RpcReader, RpcWriter};

/// How a [`stop_process`] call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    /// The process had already exited; nothing was signalled.
    AlreadyExited,
    /// It exited within the grace period after the polite request (SIGTERM).
    Terminated,
    /// It outlived the grace period and was force-killed (SIGKILL).
    Killed,
    /// The root was force-killed, but descendant cleanup could not be confirmed.
    CleanupIncomplete,
}

/// How often [`stop_process`] re-checks a signalled process (a local wait, no I/O).
const STOP_POLL: Duration = Duration::from_millis(20);

/// Stop a process: ask politely (SIGTERM), wait up to `grace` for it to exit, then force it
/// (SIGKILL). Blocks the calling thread for at most about `grace` (HS2-V0SWSM).
pub fn stop_process(signals: &mut dyn ProcessSignals, grace: Duration) -> StopOutcome {
    if signals.has_exited() {
        return StopOutcome::AlreadyExited;
    }
    signals.terminate();
    let deadline = Instant::now() + grace;
    loop {
        if signals.has_exited() {
            return StopOutcome::Terminated;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return if signals.kill() {
                StopOutcome::Killed
            } else {
                StopOutcome::CleanupIncomplete
            };
        }
        std::thread::sleep(remaining.min(STOP_POLL));
    }
}

/// A spawned tool process whose stdio carries newline-delimited JSON.
pub(crate) struct StreamChild {
    /// Shared with the reader half and any [`ProcessSignals`] handle, so the process can be
    /// signalled after the split (HS2-V0SWSM).
    child: Arc<Mutex<Child>>,
    pid: u32,
    stdin: ChildStdin,
    stdout: ChildStdout,
    exit_hint: Arc<std::sync::atomic::AtomicU8>,
    /// The environment variable that marks this child and everything it starts (HS2-0H7QVV).
    stop_scope: String,
    /// The Windows job holding this child and everything it starts, when it could be
    /// assigned (HS2-E1S5C3).
    #[cfg(windows)]
    job: Option<Arc<TurnJob>>,
}

/// HS2-E1S5C3: the job object a Windows [`StreamChild`] runs in, the Windows counterpart of
/// the Unix descendant walk and stop-scope sweep. A forced stop terminates the job, which
/// ends the child, every process it started, and the processes of any job nested inside it
/// (a Hot Sheet launched by a tool makes its own job, which Windows 8 and later nest).
///
/// The job keeps `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` while the stream is live, so the tree
/// also ends if Hot Sheet itself dies. When the last holder drops it without a forced stop,
/// the limit is cleared first: a turn that ended on its own leaves a tool's background
/// process running, as it does on Unix.
#[cfg(windows)]
struct TurnJob {
    job: hotsheet_process_journal::tree_job::TreeJob,
    terminated: std::sync::atomic::AtomicBool,
}

// SAFETY: `TreeJob` wraps a Windows job-object HANDLE, a kernel handle any thread may use.
// Shared references reach only `TerminateJobObject` and `SetInformationJobObject` (thread
// safe kernel calls), and the handle is closed once, in `TreeJob`'s `Drop`.
#[cfg(windows)]
unsafe impl Sync for TurnJob {}

#[cfg(windows)]
impl TurnJob {
    /// End every process in the job (HS2-E1S5C3).
    fn terminate(&self) {
        self.terminated
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.job.terminate();
    }
}

#[cfg(windows)]
impl Drop for TurnJob {
    fn drop(&mut self) {
        if !self.terminated.load(std::sync::atomic::Ordering::Relaxed) {
            // Best effort: if the limit cannot be cleared, closing ends the leftovers.
            let _ = self.job.keep_processes_on_close();
        }
    }
}

/// Prefix of the per-spawn environment variable that tags a child and all of its descendants,
/// so a forced stop can find tool processes that detached (`setsid`, double fork) and were
/// reparented away from the child before the descendant walk (HS2-0H7QVV). Each spawn gets its
/// own variable *name*, so a nested Hot Sheet launch adds its scope instead of overwriting ours.
const STOP_SCOPE_PREFIX: &str = "HOTSHEET_STOP_SCOPE_";

/// A fresh stop-scope variable name, unique among this host's live processes: our pid, a
/// per-process counter and the spawn time (HS2-0H7QVV).
fn new_stop_scope() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{STOP_SCOPE_PREFIX}{}_{n}_{nanos}", std::process::id())
}

#[derive(Clone)]
pub(crate) struct ProcessContext {
    pub journal: ProcessJournal,
    pub project_id: String,
    pub session_id: String,
    pub purpose: Purpose,
}

impl StreamChild {
    /// Spawn `program args…` in `cwd` (with extra env), piping stdin/stdout for JSON.
    pub(crate) fn spawn(
        program: &str,
        args: &[&str],
        cwd: &Path,
        envs: &[(String, String)],
    ) -> std::io::Result<Self> {
        Self::spawn_with_context(program, args, cwd, envs, false, None)
    }

    /// [`StreamChild::spawn`], optionally leading its own process group so a short-lived
    /// probe (and anything it starts) can be killed as one (HS2-BJ7A59).
    pub(crate) fn spawn_with(
        program: &str,
        args: &[&str],
        cwd: &Path,
        envs: &[(String, String)],
        own_group: bool,
    ) -> std::io::Result<Self> {
        Self::spawn_with_context(program, args, cwd, envs, own_group, None)
    }

    pub(crate) fn spawn_with_context(
        program: &str,
        args: &[&str],
        cwd: &Path,
        envs: &[(String, String)],
        own_group: bool,
        context: Option<ProcessContext>,
    ) -> std::io::Result<Self> {
        // HS2-E5B0K0: resolved for the child's own PATH and directory, so a session
        // whose environment sets PATH starts with posix_spawn, never a fork of this process.
        let search = hotsheet_ticketing::git::child_path(envs.iter().map(|(k, v)| (k, v)));
        let mut cmd =
            hotsheet_ticketing::git::launch_resolved(program, search.as_deref(), Some(cwd));
        #[cfg(unix)]
        if own_group {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(not(unix))]
        let _ = own_group;
        // HS2-E1S5C3: start suspended, so nothing the child starts runs before it is in the job.
        #[cfg(windows)]
        let job = {
            use hotsheet_process_journal::tree_job::TreeJob;
            use std::os::windows::process::CommandExt;
            let job = TreeJob::new();
            if job.is_some() {
                cmd.creation_flags(TreeJob::creation_flags());
            }
            job
        };
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let stop_scope = new_stop_scope();
        cmd.env(&stop_scope, "1");
        let child = cmd.spawn()?;
        let child_id = child.id();
        #[cfg(windows)]
        let (job, child) = {
            let mut child = child;
            (Self::enter_job(job, &mut child)?, child)
        };
        let child = Arc::new(Mutex::new(child));
        let exit_hint = Arc::new(std::sync::atomic::AtomicU8::new(0));
        if let Some(context) = context {
            let record = context.journal.start(LaunchMeta {
                pid: child_id,
                supervisor_pid: std::process::id(),
                supervisor: "hotsheet".into(),
                purpose: context.purpose,
                project_id: Some(context.project_id),
                session_id: Some(context.session_id),
                binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
            });
            if let Ok(record) = record {
                let monitored = child.clone();
                let hint = exit_hint.clone();
                std::thread::spawn(move || {
                    loop {
                        match monitored.with_lock(|child| child.try_wait()) {
                            Ok(Some(status)) => {
                                let reason = match hint.load(std::sync::atomic::Ordering::Relaxed) {
                                    2 => ExitReason::Killed,
                                    1 => ExitReason::Interrupted,
                                    _ if status.success() => ExitReason::Completed,
                                    _ => ExitReason::Failed,
                                };
                                if let Err(error) =
                                    context.journal.finish(&record.launch_id, reason)
                                {
                                    tracing::warn!(
                                        "Hot Sheet stream process journal could not record the exit of {}: {error}",
                                        record.launch_id
                                    );
                                }
                                break;
                            }
                            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                            Err(_) => break,
                        }
                    }
                });
            } else if let Err(error) = record {
                tracing::warn!(
                    "Hot Sheet stream process journal unavailable: {}",
                    hotsheet_process_journal::start_error_summary(&error)
                );
            }
        }
        let mut locked = child.lock_or_recover();
        let stdin = locked.stdin.take().expect("piped stdin");
        let stdout = locked.stdout.take().expect("piped stdout");
        drop(locked);
        Ok(Self {
            pid: child_id,
            child,
            stdin,
            stdout,
            exit_hint,
            stop_scope,
            #[cfg(windows)]
            job,
        })
    }

    /// HS2-E1S5C3: put the suspended `child` in `job` and let it run. A child that cannot be
    /// assigned (a host job that forbids nesting) still runs and is stopped alone, as before;
    /// one that cannot be resumed is killed, since it would never start.
    #[cfg(windows)]
    fn enter_job(
        job: Option<hotsheet_process_journal::tree_job::TreeJob>,
        child: &mut Child,
    ) -> std::io::Result<Option<Arc<TurnJob>>> {
        let Some(job) = job else {
            return Ok(None);
        };
        let held = job.assign(child);
        if !hotsheet_process_journal::tree_job::resume(child.id()) {
            job.terminate();
            let _ = child.kill(); // best-effort: the spawn already failed
            let _ = child.wait(); // best-effort reap after the kill
            return Err(std::io::Error::other(
                "the AI tool process could not be resumed after joining its job object",
            ));
        }
        Ok(held.then(|| {
            Arc::new(TurnJob {
                job,
                terminated: std::sync::atomic::AtomicBool::new(false),
            })
        }))
    }

    /// Whether this child is held by its own job object (Windows tests, HS2-E1S5C3).
    #[cfg(all(test, windows))]
    pub(crate) fn in_job(&self) -> bool {
        self.job.is_some()
    }

    /// The child's process id (Unix tests; a probe registers [`Self::probe_leader`]).
    #[cfg(all(test, unix))]
    pub(crate) fn id(&self) -> u32 {
        self.pid
    }

    /// HS2-9820JG: this child as a probe leader whose handle this stream owns, so a probe
    /// guard signals its group and reaps it only through that handle.
    pub(crate) fn probe_leader(&self) -> crate::probe::Leader {
        crate::probe::Leader {
            pid: self.pid,
            handle: Some(self.child.clone() as Arc<dyn crate::probe::ProbeLeader>),
        }
    }

    /// A handle that can signal this process; it stays valid after [`Self::into_halves`].
    pub(crate) fn signals(&self) -> Box<dyn ProcessSignals> {
        Box::new(ChildSignals {
            child: self.child.clone(),
            exit_hint: self.exit_hint.clone(),
            stop_scope: self.stop_scope.clone(),
            #[cfg(windows)]
            job: self.job.clone(),
        })
    }

    /// Split into the write half and the read half (the latter keeps the [`Child`] alive).
    pub(crate) fn into_halves(self) -> (Box<dyn RpcWriter>, Box<dyn RpcReader>) {
        (
            Box::new(PipeWriter {
                stdin: Some(self.stdin),
            }),
            Box::new(PipeReader {
                lines: BufReader::new(self.stdout),
                _child: self.child,
                #[cfg(windows)]
                _job: self.job,
            }),
        )
    }
}

/// [`ProcessSignals`] over a spawned [`Child`]. Exit is observed with `try_wait`, which
/// reaps the child, so a later signal can never reach a recycled pid.
struct ChildSignals {
    child: Arc<Mutex<Child>>,
    exit_hint: Arc<std::sync::atomic::AtomicU8>,
    stop_scope: String,
    #[cfg(windows)]
    job: Option<Arc<TurnJob>>,
}

impl ProcessSignals for ChildSignals {
    fn terminate(&mut self) {
        let mut child = self.child.lock_or_recover();
        if matches!(child.try_wait(), Ok(None)) {
            self.exit_hint
                .store(1, std::sync::atomic::Ordering::Relaxed);
            #[cfg(unix)]
            // SAFETY: the pid is our own child, still unreaped (checked under the lock).
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
            // Windows has no polite signal for a console-less child, so the request is
            // already forced: end the whole job, then the child if it has none (HS2-E1S5C3).
            #[cfg(windows)]
            if let Some(job) = &self.job {
                job.terminate();
            }
            #[cfg(not(unix))]
            let _ = child.kill(); // best-effort: it may already have exited
        }
    }

    fn kill(&mut self) -> bool {
        let mut child = self.child.lock_or_recover();
        if matches!(child.try_wait(), Ok(None)) {
            self.exit_hint
                .store(2, std::sync::atomic::Ordering::Relaxed);
            // A process that ignored SIGTERM may leave tool subprocesses behind; take its whole
            // descendant tree down with it (HS2-M08WMC). The child keeps sharing our process
            // group, so a foreground CLI's terminal Ctrl-C still reaches it.
            #[cfg(unix)]
            let cleanup_complete = kill_descendants(child.id());
            // Then anything still carrying this child's stop scope: a tool that detached with
            // `setsid` or a double fork before the walk (HS2-0H7QVV). Best effort; the walk
            // above alone decides whether cleanup is confirmed (HS2-9PVHHC).
            #[cfg(unix)]
            kill_scope(&self.stop_scope);
            // Windows: terminating the turn's job ends every descendant, including detached
            // ones and nested jobs (HS2-E1S5C3). A child left outside a job is stopped alone.
            #[cfg(windows)]
            if let Some(job) = &self.job {
                job.terminate();
            }
            #[cfg(not(unix))]
            let cleanup_complete = {
                let _ = &self.stop_scope; // the environment sweep is Unix-only (HS2-0H7QVV)
                true
            };
            let _ = child.kill(); // best-effort: it may already have exited
            let _ = child.wait(); // best-effort reap after the kill
            cleanup_complete
        } else {
            true
        }
    }

    fn has_exited(&mut self) -> bool {
        !matches!(self.child.lock_or_recover().try_wait(), Ok(None))
    }
}

/// Every live `(pid, parent pid)` pair, from `ps` as a fallback on Unix hosts.
#[cfg(unix)]
fn process_table() -> Option<Vec<(u32, u32)>> {
    let Ok(output) = hotsheet_ticketing::git::launch("ps")
        .args(["-A", "-o", "pid=", "-o", "ppid="])
        .stderr(Stdio::null())
        .output()
    else {
        return None;
    };
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
            })
            .collect(),
    )
}

/// macOS can deny launching `ps` in a restricted sandbox while still allowing a process
/// to inspect its own child's descendants through libproc (HS2-CSMC2G).
#[cfg(target_os = "macos")]
fn direct_children(parent: u32) -> Option<Vec<u32>> {
    #[link(name = "proc")]
    unsafe extern "C" {
        fn proc_listchildpids(
            ppid: libc::pid_t,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
    }

    let mut capacity = 32usize;
    loop {
        let mut pids = vec![0 as libc::pid_t; capacity];
        let byte_len = pids.len().checked_mul(std::mem::size_of::<libc::pid_t>())?;
        let byte_len = libc::c_int::try_from(byte_len).ok()?;
        // SAFETY: the buffer has `byte_len` writable bytes and remains live for the call.
        let count = unsafe {
            proc_listchildpids(parent as libc::pid_t, pids.as_mut_ptr().cast(), byte_len)
        };
        if count < 0 {
            return None;
        }
        let count = count as usize;
        if count < capacity {
            pids.truncate(count);
            return Some(
                pids.into_iter()
                    .filter_map(|pid| u32::try_from(pid).ok())
                    .collect(),
            );
        }
        capacity = capacity.checked_mul(2)?;
    }
}

#[cfg(target_os = "macos")]
fn macos_descendants_with(
    root: u32,
    mut list_children: impl FnMut(u32) -> Option<Vec<u32>>,
) -> Option<Vec<u32>> {
    let mut found = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for pid in list_children(parent)? {
            if pid != root && !found.contains(&pid) {
                found.push(pid);
                frontier.push(pid);
            }
        }
    }
    Some(found)
}

#[cfg(target_os = "macos")]
fn macos_descendants(root: u32) -> Option<Vec<u32>> {
    macos_descendants_with(root, direct_children)
}

/// The descendants of `root` in `table`, parents before children.
#[cfg_attr(not(unix), allow(dead_code))] // HS2-M08WMC: only Unix process-tree walks call it.
fn descendants_of(root: u32, table: &[(u32, u32)]) -> Vec<u32> {
    let mut found = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in table {
            if ppid == parent && pid != root && !found.contains(&pid) {
                found.push(pid);
                frontier.push(pid);
            }
        }
    }
    found
}

/// Prefer macOS's native child lookup, with a verified `ps` table as a fallback.
#[cfg(unix)]
fn discover_descendants(root: u32) -> Option<Vec<u32>> {
    #[cfg(target_os = "macos")]
    if let Some(descendants) = macos_descendants(root) {
        return Some(descendants);
    }
    let table = process_table()?;
    table
        .iter()
        .any(|&(pid, _)| pid == root)
        .then(|| descendants_of(root, &table))
}

/// Force-stop every descendant of the still-running, unreaped `root` (HS2-M08WMC). Each
/// discovered process is frozen with SIGSTOP so it cannot start more, and the tree is walked
/// again until no new process appears; then every frozen process gets SIGKILL. While `root`
/// is alive the tree stays parented to it, so no pid here has been reparented or recycled.
/// Report an incomplete cleanup when lookup fails, after killing any already frozen children.
#[cfg(unix)]
fn kill_descendants_with(root: u32, mut discover: impl FnMut(u32) -> Option<Vec<u32>>) -> bool {
    let mut frozen: Vec<u32> = Vec::new();
    let mut complete = true;
    for _ in 0..8 {
        let Some(descendants) = discover(root) else {
            complete = false;
            break;
        };
        let fresh: Vec<u32> = descendants
            .into_iter()
            .filter(|pid| !frozen.contains(pid))
            .collect();
        if fresh.is_empty() {
            break;
        }
        for &pid in &fresh {
            // SAFETY: `pid` was a live descendant of our unreaped child a moment ago.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGSTOP);
            }
        }
        frozen.extend(fresh);
    }
    for &pid in frozen.iter().rev() {
        // SAFETY: as above; SIGKILL also ends a stopped process.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
    }
    complete
}

#[cfg(unix)]
fn kill_descendants(root: u32) -> bool {
    kill_descendants_with(root, discover_descendants)
}

/// Freeze and kill every process whose environment carries `scope` (HS2-0H7QVV), with the
/// same freeze-then-rescan loop as the descendant walk. A process that scrubs its own
/// environment still escapes; hosts without a scanner keep only the walk. macOS hides the
/// environment of Apple platform binaries, so those still escape there: a documented known
/// limit with no supportable unprivileged fix (HS2-X6BBSA, docs/13 Stopping a turn).
#[cfg(unix)]
fn kill_scope(scope: &str) {
    let me = std::process::id();
    // Best effort: completeness belongs to the descendant walk (HS2-9PVHHC).
    kill_descendants_with(0, |_| {
        scoped_processes(scope).map(|pids| pids.into_iter().filter(|&p| p != me).collect())
    });
}

/// Whether a NUL-separated environment block holds a `name=` entry (HS2-0H7QVV).
#[cfg(any(target_os = "linux", target_os = "macos", all(test, unix)))]
fn environment_has(block: &[u8], name: &str) -> bool {
    block.split(|&b| b == 0).any(|entry| {
        entry.len() > name.len() && entry.starts_with(name.as_bytes()) && entry[name.len()] == b'='
    })
}

/// The environment block of a `KERN_PROCARGS2` buffer: `argc`, the executable path, NUL
/// padding, `argc` arguments, then the environment strings. Only the environment is matched,
/// so a scope name that appears in some process's arguments never selects it (HS2-0H7QVV).
#[cfg(any(target_os = "macos", all(test, unix)))]
fn procargs_environment(buf: &[u8]) -> Option<&[u8]> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
    let mut rest = &buf[4..];
    // Executable path, then its NUL padding.
    let end = rest.iter().position(|&b| b == 0)?;
    rest = &rest[end..];
    let start = rest.iter().position(|&b| b != 0)?;
    rest = &rest[start..];
    for _ in 0..argc.max(0) {
        let end = rest.iter().position(|&b| b == 0)?;
        rest = &rest[end + 1..];
    }
    Some(rest)
}

/// Every process (any parent) whose environment holds `scope`, from `/proc` (HS2-0H7QVV).
#[cfg(target_os = "linux")]
fn scoped_processes(scope: &str) -> Option<Vec<u32>> {
    let entries = std::fs::read_dir("/proc").ok()?;
    Some(
        entries
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| {
                // Unreadable (another user's) or vanished processes cannot be ours.
                std::fs::read(format!("/proc/{pid}/environ"))
                    .is_ok_and(|block| environment_has(&block, scope))
            })
            .collect(),
    )
}

/// Every process (any parent) whose environment holds `scope`, through libproc and
/// `KERN_PROCARGS2`, which need no `ps` launch under a restricted sandbox (HS2-0H7QVV).
#[cfg(target_os = "macos")]
fn scoped_processes(scope: &str) -> Option<Vec<u32>> {
    Some(
        all_pids()?
            .into_iter()
            .filter(|&pid| {
                // Another user's process is unreadable and cannot be ours.
                procargs(pid).is_some_and(|buf| {
                    procargs_environment(&buf).is_some_and(|env| environment_has(env, scope))
                })
            })
            .collect(),
    )
}

/// Hosts without an environment scanner rely on the descendant walk alone (HS2-0H7QVV).
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn scoped_processes(_scope: &str) -> Option<Vec<u32>> {
    None
}

#[cfg(target_os = "macos")]
fn all_pids() -> Option<Vec<u32>> {
    #[link(name = "proc")]
    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
    }

    let mut capacity = 1024usize;
    loop {
        let mut pids = vec![0 as libc::pid_t; capacity];
        let byte_len = pids.len().checked_mul(std::mem::size_of::<libc::pid_t>())?;
        let byte_len = libc::c_int::try_from(byte_len).ok()?;
        // SAFETY: the buffer has `byte_len` writable bytes and remains live for the call.
        let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), byte_len) };
        if count < 0 {
            return None;
        }
        let count = count as usize;
        if count < capacity {
            pids.truncate(count);
            return Some(
                pids.into_iter()
                    .filter_map(|pid| u32::try_from(pid).ok())
                    .filter(|&pid| pid != 0)
                    .collect(),
            );
        }
        capacity = capacity.checked_mul(2)?;
    }
}

/// A process's `KERN_PROCARGS2` buffer, or `None` when it is unreadable or gone.
#[cfg(target_os = "macos")]
fn procargs(pid: u32) -> Option<Vec<u8>> {
    let mut argmax: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `argmax` is a writable c_int and `size` holds its length.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut argmax).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || argmax <= 0 {
        return None;
    }
    let mut buf = vec![0u8; usize::try_from(argmax).ok()?];
    let mut size = buf.len();
    let mut mib = [
        libc::CTL_KERN,
        libc::KERN_PROCARGS2,
        libc::c_int::try_from(pid).ok()?,
    ];
    // SAFETY: `buf` has `size` writable bytes and remains live for the call.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

struct PipeWriter {
    stdin: Option<ChildStdin>,
}
impl RpcWriter for PipeWriter {
    fn send(&mut self, msg: &str) -> std::io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "RPC closed"))?;
        stdin.write_all(msg.as_bytes())?;
        stdin.write_all(b"\n")?;
        stdin.flush()
    }

    fn close(&mut self) {
        self.stdin.take();
    }
}

struct PipeReader {
    lines: BufReader<ChildStdout>,
    _child: Arc<Mutex<Child>>,
    /// Keeps the turn's job open for the connection's lifetime (HS2-E1S5C3).
    #[cfg(windows)]
    _job: Option<Arc<TurnJob>>,
}
impl RpcReader for PipeReader {
    fn recv(&mut self) -> std::io::Result<Option<String>> {
        let mut line = String::new();
        match self.lines.read_line(&mut line)? {
            0 => Ok(None), // EOF
            _ => Ok(Some(line.trim_end().to_string())),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn shell(script: &str) -> StreamChild {
        StreamChild::spawn("sh", &["-c", script], Path::new("."), &[]).expect("spawn sh")
    }

    #[test]
    fn hs2_gdcmxe_channel_launch_records_session_and_exit() {
        let home = tempfile::tempdir().unwrap();
        let journal = ProcessJournal::at(home.path());
        let child = StreamChild::spawn_with_context(
            "sh",
            &["-c", "exit 0"],
            home.path(),
            &[],
            false,
            Some(ProcessContext {
                journal: journal.clone(),
                project_id: "project-1".into(),
                session_id: "session-1".into(),
                purpose: Purpose::AiChannel,
            }),
        )
        .unwrap();
        let pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let records = journal.list().unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].pid, pid);
            assert_eq!(records[0].session_id.as_deref(), Some("session-1"));
            if records[0].exit_reason == Some(ExitReason::Completed) {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn stop_process_terminates_a_cooperative_child_and_closes_its_stream() {
        let child = shell("echo ready; exec sleep 30");
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        assert_eq!(reader.recv().unwrap().as_deref(), Some("ready"));
        assert!(!signals.has_exited());
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_secs(5)),
            StopOutcome::Terminated
        );
        assert!(signals.has_exited());
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_secs(5)),
            StopOutcome::AlreadyExited,
            "a repeated stop signals nothing"
        );
    }

    #[test]
    fn descendants_of_walks_the_whole_tree_and_ignores_other_processes() {
        let table = [
            (10, 1),
            (11, 10),
            (12, 11),
            (13, 10),
            (20, 1),
            (21, 20),
            (14, 13),
        ];
        let mut found = descendants_of(10, &table);
        found.sort_unstable();
        assert_eq!(found, vec![11, 12, 13, 14]);
        assert!(descendants_of(12, &table).is_empty());
        assert!(descendants_of(99, &table).is_empty());
    }

    /// HS2-9PVHHC: a denied descendant lookup is not an empty tree or a completed stop.
    #[test]
    fn failed_descendant_discovery_reports_incomplete_cleanup() {
        assert!(!kill_descendants_with(10, |_| None));

        struct FailedCleanup(bool);
        impl ProcessSignals for FailedCleanup {
            fn terminate(&mut self) {}
            fn kill(&mut self) -> bool {
                self.0 = true;
                false
            }
            fn has_exited(&mut self) -> bool {
                self.0
            }
        }
        let mut signals = FailedCleanup(false);
        assert_eq!(
            stop_process(&mut signals, Duration::ZERO),
            StopOutcome::CleanupIncomplete
        );
        assert_eq!(
            stop_process(&mut signals, Duration::ZERO),
            StopOutcome::AlreadyExited
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_child_lookup_error_is_not_treated_as_empty_tree() {
        assert!(
            macos_descendants_with(10, |parent| {
                if parent == 10 { Some(vec![11]) } else { None }
            })
            .is_none()
        );
    }

    /// HS2-CSMC2G: macOS child discovery does not need the sandbox-denied `ps` executable.
    #[cfg(target_os = "macos")]
    #[test]
    fn native_child_lookup_tracks_an_owned_child_across_repeated_reads() {
        let child = shell("echo ready; exec sleep 5");
        let pid = child.id();
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        assert_eq!(reader.recv().unwrap().as_deref(), Some("ready"));
        for _ in 0..2 {
            assert!(direct_children(std::process::id()).unwrap().contains(&pid));
        }
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_secs(1)),
            StopOutcome::Terminated
        );
        assert!(!direct_children(std::process::id()).unwrap().contains(&pid));

        let next = shell("echo next; exec sleep 5");
        let next_pid = next.id();
        let mut next_signals = next.signals();
        let (_writer, mut next_reader) = next.into_halves();
        assert_eq!(next_reader.recv().unwrap().as_deref(), Some("next"));
        assert!(
            direct_children(std::process::id())
                .unwrap()
                .contains(&next_pid)
        );
        assert_eq!(
            stop_process(next_signals.as_mut(), Duration::from_secs(1)),
            StopOutcome::Terminated
        );
    }

    #[cfg(unix)]
    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks that the pid exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// HS2-M08WMC: a stand-in `claude` that ignores SIGTERM and has started a tool process
    /// (itself with a child) loses its whole tree when it is force-killed, not just itself.
    #[cfg(unix)]
    #[test]
    fn a_forced_stop_also_kills_the_tool_processes_the_child_started() {
        struct KillGroupOnDrop(Option<i32>);
        impl Drop for KillGroupOnDrop {
            fn drop(&mut self) {
                if let Some(group) = self.0 {
                    // SAFETY: this test spawned its child as the leader of a private process group.
                    // The guard is disarmed after the fixture descendants are confirmed gone.
                    unsafe {
                        libc::kill(-group, libc::SIGKILL);
                    }
                }
            }
        }

        let child = StreamChild::spawn_with(
            "sh",
            &[
                "-c",
                "trap '' TERM; sh -c 'sleep 30 & echo $!; trap \"\" TERM; wait' & \
                 echo $!; wait",
            ],
            Path::new("."),
            &[],
            true,
        )
        .expect("spawn isolated process tree");
        let mut cleanup = KillGroupOnDrop(Some(child.id() as i32));
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        let mut pids: Vec<i32> = (0..2)
            .map(|_| reader.recv().unwrap().unwrap().trim().parse().unwrap())
            .collect();
        pids.sort_unstable();
        assert!(
            pids.iter().all(|pid| alive(*pid)),
            "the tool tree is running"
        );
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_millis(200)),
            StopOutcome::Killed
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while pids.iter().any(|pid| alive(*pid)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            pids.iter().all(|pid| !alive(*pid)),
            "orphaned tool processes survived the forced stop: {pids:?}"
        );
        cleanup.0 = None;
    }

    /// HS2-0H7QVV: only `name=` entries of the environment block match, never a longer name
    /// sharing the prefix, a bare name or a value.
    #[test]
    fn environment_has_matches_exact_variable_names_only() {
        let block = b"PATH=/bin\0HOTSHEET_STOP_SCOPE_1_2_3=1\0OTHER=HOTSHEET_STOP_SCOPE_9=1\0";
        assert!(environment_has(block, "HOTSHEET_STOP_SCOPE_1_2_3"));
        assert!(environment_has(block, "PATH"));
        assert!(!environment_has(block, "HOTSHEET_STOP_SCOPE_1_2"));
        assert!(!environment_has(block, "HOTSHEET_STOP_SCOPE_9"));
        assert!(!environment_has(
            b"HOTSHEET_STOP_SCOPE_1\0",
            "HOTSHEET_STOP_SCOPE_1"
        ));
        assert!(!environment_has(b"", "PATH"));
    }

    /// HS2-0H7QVV: a `KERN_PROCARGS2` buffer is split so arguments never count as environment.
    #[test]
    fn procargs_environment_skips_the_path_padding_and_arguments() {
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend_from_slice(b"/bin/sh\0\0\0\0sh\0HOTSHEET_STOP_SCOPE_A=1\0");
        buf.extend_from_slice(b"HOME=/Users/synthetic\0HOTSHEET_STOP_SCOPE_B=1\0\0");
        let env = procargs_environment(&buf).expect("well-formed buffer");
        assert!(environment_has(env, "HOTSHEET_STOP_SCOPE_B"));
        assert!(environment_has(env, "HOME"));
        assert!(
            !environment_has(env, "HOTSHEET_STOP_SCOPE_A"),
            "an argument is not an environment entry"
        );
        assert!(procargs_environment(&[1, 0]).is_none(), "truncated argc");
        let mut short = 3i32.to_ne_bytes().to_vec();
        short.extend_from_slice(b"/bin/sh\0sh\0");
        assert!(procargs_environment(&short).is_none(), "missing arguments");
    }

    /// HS2-0H7QVV: each spawn gets its own scope variable name, and the child sees it.
    #[test]
    fn every_spawn_carries_a_distinct_stop_scope() {
        let first = new_stop_scope();
        let second = new_stop_scope();
        assert_ne!(first, second);
        assert!(first.starts_with(STOP_SCOPE_PREFIX));
        let child = shell("env");
        let scope = child.stop_scope.clone();
        let (_writer, mut reader) = child.into_halves();
        let mut seen = false;
        while let Some(line) = reader.recv().unwrap() {
            seen |= line == format!("{scope}=1");
        }
        assert!(seen, "the child environment holds {scope}");
    }

    /// Set only for the detached sleeper that the setsid test starts (HS2-0H7QVV).
    const SLEEPER_FIXTURE: &str = "HOTSHEET_TEST_0H7QVV_SLEEPER";

    /// HS2-0H7QVV fixture: a no-op in the suite; the detached tool of the setsid test when
    /// [`SLEEPER_FIXTURE`] is set (bounded so a failed run cannot leave it forever).
    #[test]
    fn stop_scope_sleeper_fixture() {
        if std::env::var_os(SLEEPER_FIXTURE).is_some() {
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    /// HS2-R50Y9D: SIGKILLs a stand-in's processes when dropped, so a failing or panicking
    /// test leaves none of them behind: the stand-in root (it ignores TERM) and the detached
    /// tool, which leads its own session and so is killed as a group too.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    struct KillOnDrop(Vec<i32>);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            for &pid in &self.0 {
                // SAFETY: each pid is a fixture process this test started and recorded while
                // it was alive; the guard is disarmed once they are confirmed gone. A detached
                // tool leads its own session, so its group id is its pid.
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }

    /// The setsid test's running stand-in: its stream and signals, the two fixture pids and
    /// the guard that kills them on drop (HS2-R50Y9D).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    struct DetachedStandIn {
        root: i32,
        detached: i32,
        signals: Box<dyn ProcessSignals>,
        _writer: Box<dyn RpcWriter>,
        guard: KillOnDrop,
    }

    /// HS2-0H7QVV: start a stand-in `claude` that ignores SIGTERM and starts a tool that forks,
    /// calls `setsid` and is reparented away. The detached tool is this test binary running
    /// the sleeper fixture: macOS hides the environment of Apple platform binaries such as
    /// /bin/sleep from other processes.
    ///
    /// HS2-PX5SSJ: the forking parent exits only once the detached child has printed its pid
    /// line and exec'd (the pipe's write end closes on exec), so the shell's `ready` always
    /// comes second.
    ///
    /// HS2-R50Y9D: every fixture process is bounded. The root's loop ends once the test
    /// process that started it is gone, or after two minutes, and the detached sleeper ends
    /// after 30 s. The returned guard kills both as soon as their pids are known, including
    /// when the test panics.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn start_detached_stand_in() -> DetachedStandIn {
        let exe = std::env::current_exe().expect("test binary path");
        let child = StreamChild::spawn(
            "sh",
            &[
                "-c",
                "trap '' TERM; parent=$PPID; end=$(( $(date +%s) + 120 )); \
                 perl -MPOSIX -e 'pipe(my $done, my $told) or die; \
                   if (fork) { close $told; <$done>; exit 0 } close $done; \
                   my $sid = POSIX::setsid() or die; \
                   print qq($$ $sid\\n); open STDOUT, q(>), q(/dev/null); exec @ARGV' \
                   \"$FIXTURE_EXE\" --exact procio::tests::stop_scope_sleeper_fixture; \
                 echo ready; \
                 while kill -0 \"$parent\" 2>/dev/null && [ \"$(date +%s)\" -lt \"$end\" ]; do \
                   sleep 1; \
                 done",
            ],
            Path::new("."),
            &[
                ("FIXTURE_EXE".into(), exe.display().to_string()),
                (SLEEPER_FIXTURE.into(), "1".into()),
            ],
        )
        .expect("spawn stand-in turn");
        let root = child.id() as i32;
        let mut guard = KillOnDrop(vec![root]);
        let signals = child.signals();
        let (writer, mut reader) = child.into_halves();
        let line = reader.recv().unwrap().expect("detached pid line");
        let fields: Vec<i32> = line
            .split_whitespace()
            .map(|f| {
                f.parse()
                    .unwrap_or_else(|_| panic!("expected `<pid> <sid>`, got {line:?}"))
            })
            .collect();
        assert_eq!(fields.len(), 2, "expected `<pid> <sid>`, got {line:?}");
        let (detached, session) = (fields[0], fields[1]);
        guard.0.push(detached);
        assert_eq!(detached, session, "the tool leads its own session");
        assert_eq!(reader.recv().unwrap().as_deref(), Some("ready"));
        DetachedStandIn {
            root,
            detached,
            signals,
            _writer: writer,
            guard,
        }
    }

    /// HS2-0H7QVV: a stand-in `claude` that ignores SIGTERM starts a tool that forks, calls
    /// `setsid` and is reparented away before the forced stop. The descendant walk cannot see
    /// it, so only the stop-scope sweep stops it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_forced_stop_also_kills_a_tool_that_detached_with_setsid() {
        let mut stand_in = start_detached_stand_in();
        let (root, detached) = (stand_in.root, stand_in.detached);
        assert!(alive(detached), "the detached tool is running");
        // Its forking parent has exited, so the detached tool is no longer in the tree.
        let walked = discover_descendants(root as u32).expect("descendant lookup");
        assert!(
            !walked.contains(&(detached as u32)),
            "fixture must escape the walk: {walked:?}"
        );
        assert_eq!(
            stop_process(stand_in.signals.as_mut(), Duration::from_millis(200)),
            StopOutcome::Killed
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(detached) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !alive(detached),
            "the setsid-detached tool {detached} survived the forced stop"
        );
        stand_in.guard.0.clear();
    }

    /// Set only when the panic fixture below runs as its own test process (HS2-R50Y9D): the
    /// file it records its fixture pids in.
    const PANIC_FIXTURE: &str = "HOTSHEET_TEST_R50Y9D_PANIC_PIDS";

    /// HS2-R50Y9D fixture: a no-op in the suite. Run alone with [`PANIC_FIXTURE`] set, it
    /// starts the stand-in, records both fixture pids, and panics with them still running.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn stand_in_panic_fixture() {
        let Some(path) = std::env::var_os(PANIC_FIXTURE) else {
            return;
        };
        let stand_in = start_detached_stand_in();
        std::fs::write(&path, format!("{} {}", stand_in.root, stand_in.detached)).unwrap();
        panic!("synthetic failure while the fixture is running");
    }

    /// HS2-R50Y9D: a test that panics while its stand-in and detached tool run leaves neither
    /// behind; the guard kills them as the panic unwinds. Before the guard, the TERM-ignoring
    /// root lived forever under launchd.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn hs2_r50y9d_a_panicking_test_leaves_no_fixture_process() {
        let dir = tempfile::tempdir().unwrap();
        let pids_file = dir.path().join("pids");
        let exe = std::env::current_exe().expect("test binary path");
        let status = std::process::Command::new(&exe)
            .args(["--exact", "procio::tests::stand_in_panic_fixture"])
            .env(PANIC_FIXTURE, &pids_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run the panic fixture");
        assert!(!status.success(), "the fixture test panicked");
        let recorded = std::fs::read_to_string(&pids_file).expect("fixture pids");
        let pids: Vec<i32> = recorded
            .split_whitespace()
            .map(|pid| pid.parse().unwrap())
            .collect();
        assert_eq!(pids.len(), 2, "{recorded}");
        let deadline = Instant::now() + Duration::from_secs(5);
        while pids.iter().any(|pid| alive(*pid)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let survivors: Vec<i32> = pids.iter().copied().filter(|pid| alive(*pid)).collect();
        // A survivor must not outlive this test either.
        drop(KillOnDrop(survivors.clone()));
        assert!(
            survivors.is_empty(),
            "fixture processes survived a panicking test: {survivors:?}"
        );
    }

    /// What `csrutil status` reports for System Integrity Protection (HS2-PX5SSJ).
    #[cfg(target_os = "macos")]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Sip {
        Enabled,
        /// Disabled, or reported `unknown` (a custom configuration), as on GitHub's hosted
        /// macOS runner images.
        Relaxed,
        /// `csrutil` could not be run or said something else.
        Unreadable,
    }

    /// HS2-PX5SSJ: the SIP state from `csrutil status` output: `Some(true)` when enabled.
    fn sip_from_status(output: &str) -> Option<bool> {
        let state = output
            .lines()
            .find_map(|line| line.strip_prefix("System Integrity Protection status:"))?
            .trim()
            .trim_end_matches('.');
        match state {
            "enabled" => Some(true),
            "disabled" => Some(false),
            // A custom configuration reports `unknown` and lists what is off.
            other if other.starts_with("unknown") => Some(false),
            _ => None,
        }
    }

    #[test]
    fn hs2_px5ssj_sip_status_parses_enabled_disabled_and_custom() {
        assert_eq!(
            sip_from_status("System Integrity Protection status: enabled.\n"),
            Some(true)
        );
        assert_eq!(
            sip_from_status("System Integrity Protection status: disabled.\n"),
            Some(false)
        );
        assert_eq!(
            sip_from_status(
                "System Integrity Protection status: unknown (Custom Configuration).\n\n\
                 Configuration:\n\tDebugging Restrictions: disabled\n"
            ),
            Some(false)
        );
        assert_eq!(sip_from_status("csrutil: failed to read\n"), None);
        assert_eq!(sip_from_status(""), None);
    }

    #[cfg(target_os = "macos")]
    fn sip() -> Sip {
        std::process::Command::new("/usr/bin/csrutil")
            .arg("status")
            .output()
            .ok()
            .and_then(|out| sip_from_status(&String::from_utf8_lossy(&out.stdout)))
            .map_or(Sip::Unreadable, |on| {
                if on { Sip::Enabled } else { Sip::Relaxed }
            })
    }

    /// HS2-X6BBSA: pins the known macOS limit of the stop-scope sweep. With System Integrity
    /// Protection on, `KERN_PROCARGS2` hides the environment of Apple platform binaries, so
    /// the scanner sees a third-party process (this test binary) carrying the scope but not
    /// `/bin/sleep` carrying the same scope. No unprivileged, public API recovers a reparented
    /// process's turn (docs/13, Stopping a turn). If this fails because the sleeper is found
    /// with SIP on, macOS exposes the environment and the documented limit can be lifted.
    ///
    /// HS2-PX5SSJ: GitHub's hosted macOS runner (macos-26-arm64, macOS 26.7.2) shows
    /// `/bin/sleep`'s environment: its image does not run with SIP enabled. There the sweep
    /// must find the platform binary, so both sides of the limit stay pinned. A host whose
    /// SIP state cannot be read asserts only the third-party half.
    #[cfg(target_os = "macos")]
    #[test]
    fn hs2_x6bbsa_platform_binary_environment_is_hidden_from_the_sweep() {
        struct KillOnDrop(Vec<std::process::Child>);
        impl Drop for KillOnDrop {
            fn drop(&mut self) {
                for child in &mut self.0 {
                    let _ = child.kill(); // best-effort: the fixture may already be gone
                    let _ = child.wait(); // best-effort reap
                }
            }
        }

        let scope = new_stop_scope();
        let exe = std::env::current_exe().expect("test binary path");
        let spawn = |program: &Path, args: &[&str]| {
            std::process::Command::new(program)
                .args(args)
                .env(&scope, "1")
                .env(SLEEPER_FIXTURE, "1")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn fixture")
        };
        let fixtures = KillOnDrop(vec![
            spawn(
                &exe,
                &["--exact", "procio::tests::stop_scope_sleeper_fixture"],
            ),
            spawn(Path::new("/bin/sleep"), &["30"]),
        ]);
        let third_party = fixtures.0[0].id();
        let platform = fixtures.0[1].id();
        // Wait for the third-party fixture's exec to publish its environment.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut found = scoped_processes(&scope).expect("scope scan");
        while !found.contains(&third_party) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            found = scoped_processes(&scope).expect("scope scan");
        }
        assert!(
            found.contains(&third_party),
            "the scanner sees a third-party process's scope: {found:?}"
        );
        assert!(
            alive(platform as i32),
            "the platform-binary fixture is running"
        );
        let sip = sip();
        match sip {
            Sip::Enabled => assert!(
                !found.contains(&platform),
                "/bin/sleep's environment is now visible with SIP enabled; lift the \
                 HS2-X6BBSA limit in docs/13"
            ),
            Sip::Relaxed => {
                // The environment is readable, so the scanner must find the sleeper; give its
                // exec a moment to publish it, as for the third-party fixture above.
                while !found.contains(&platform) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                    found = scoped_processes(&scope).expect("scope scan");
                }
                assert!(
                    found.contains(&platform),
                    "with SIP not enabled the sweep must see /bin/sleep's scope: {found:?}"
                );
            }
            Sip::Unreadable => {}
        }
        drop(fixtures); // kills and reaps both fixtures
    }

    /// Set only in the copy of this test binary that plays the cooperative child
    /// (HS2-6QTW89).
    const COOPERATIVE_FIXTURE: &str = "HOTSHEET_TEST_6QTW89_COOPERATIVE";
    /// The prefix of that fixture's sleeper-pid line, so libtest's own output is skipped.
    const COOPERATIVE_MARKER: &str = "6QTW89 sleeper ";
    /// The write end of the cooperative fixture's SIGTERM pipe (HS2-6QTW89).
    static TERM_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

    /// The cooperative fixture's SIGTERM handler: one async-signal-safe write that wakes the
    /// fixture's `poll` (HS2-6QTW89).
    #[cfg(unix)]
    extern "C" fn cooperative_on_term(_signal: libc::c_int) {
        let byte = 1u8;
        // SAFETY: `write` is async-signal-safe; the fd is the pipe the fixture opened before it
        // installed this handler, and the byte outlives the call.
        unsafe {
            libc::write(
                TERM_PIPE.load(std::sync::atomic::Ordering::Relaxed),
                (&raw const byte).cast(),
                1,
            );
        }
    }

    /// HS2-6QTW89 fixture: a no-op in the suite. With [`COOPERATIVE_FIXTURE`] set it is a
    /// cooperative child: it starts a tool (`sleep 30`), arms a SIGTERM handler, reports the
    /// tool's pid, and on SIGTERM stops and reaps the tool and exits.
    ///
    /// It replaces a `sh` script whose trap ran from the `wait` builtin. macOS `/bin/sh`
    /// (bash 3.2) loses that race about once in two thousand stops: a SIGTERM that lands as
    /// `wait` blocks runs the trap only when the 30 s sleeper ends, past the test's grace. A
    /// signal handler that writes to a pipe cannot be deferred. The wait is bounded: it also
    /// ends when the test closes stdin or after a minute, so a failed run leaves no process.
    #[cfg(unix)]
    #[test]
    fn cooperative_child_fixture() {
        if std::env::var_os(COOPERATIVE_FIXTURE).is_none() {
            return;
        }
        let mut fds: [libc::c_int; 2] = [0; 2];
        // SAFETY: `fds` has room for the two descriptors `pipe` writes.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0, "signal pipe");
        TERM_PIPE.store(fds[1], std::sync::atomic::Ordering::Relaxed);
        let handler = cooperative_on_term as extern "C" fn(libc::c_int);
        // SAFETY: the handler only calls `write` on a descriptor that stays open.
        let previous = unsafe { libc::signal(libc::SIGTERM, handler as libc::sighandler_t) };
        assert_ne!(previous, libc::SIG_ERR, "install the SIGTERM handler");
        let mut tool = hotsheet_ticketing::git::launch("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the tool");
        {
            let mut out = std::io::stdout().lock();
            writeln!(out, "{COOPERATIVE_MARKER}{}", tool.id()).expect("report to the test");
            out.flush().expect("flush the report");
        }
        let mut polled = [
            libc::pollfd {
                fd: fds[0],
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let timeout = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
            // SAFETY: `polled` is a live array of two initialised `pollfd`s.
            let ready = unsafe { libc::poll(polled.as_mut_ptr(), 2, timeout) };
            // A signal interrupts `poll` with EINTR; the handler's byte is then pending.
            if ready > 0 && polled.iter().any(|p| p.revents != 0) {
                break;
            }
        }
        let _ = tool.kill(); // best effort: the tool may already have ended
        let _ = tool.wait();
        std::process::exit(0);
    }

    /// A cooperative child that exits on SIGTERM is never escalated, so its tree is left to it.
    #[cfg(unix)]
    #[test]
    fn a_cooperative_stop_leaves_cleanup_to_the_child() {
        let exe = std::env::current_exe().expect("test binary path");
        let child = StreamChild::spawn(
            exe.to_str().expect("UTF-8 test binary path"),
            &[
                "--exact",
                "procio::tests::cooperative_child_fixture",
                "--nocapture",
            ],
            Path::new("."),
            &[(COOPERATIVE_FIXTURE.into(), "1".into())],
        )
        .expect("spawn the cooperative child");
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        // The pid line is the readiness signal: the fixture arms its handler first, so the
        // SIGTERM below cannot land before it (HS2-A179GH, HS2-6QTW89).
        let sleeper: i32 = loop {
            let line = reader
                .recv()
                .expect("read the fixture")
                .expect("the fixture reports before it ends");
            if let Some(pid) = line.strip_prefix(COOPERATIVE_MARKER) {
                break pid.trim().parse().expect("sleeper pid");
            }
        };
        assert!(alive(sleeper), "the child's tool is running");
        assert_eq!(
            // HS2-3WDRBW: room for process scheduling load. This fixture checks cooperative
            // cleanup, not the caller's production grace policy.
            stop_process(signals.as_mut(), Duration::from_secs(20)),
            StopOutcome::Terminated
        );
        assert!(!alive(sleeper), "the child cleaned up its own tool process");
    }

    #[test]
    fn stop_process_kills_a_child_that_ignores_sigterm_after_the_grace_period() {
        let child = shell("trap '' TERM; echo ready; exec sleep 30");
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        assert_eq!(reader.recv().unwrap().as_deref(), Some("ready"));
        let started = Instant::now();
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_millis(300)),
            StopOutcome::Killed
        );
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(signals.has_exited());
    }

    #[test]
    fn stop_process_reports_an_already_exited_child() {
        let child = shell("exit 0");
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        assert_eq!(reader.recv().unwrap(), None);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !signals.has_exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_secs(1)),
            StopOutcome::AlreadyExited
        );
        // Signalling an exited (reaped) child is a no-op.
        signals.terminate();
        signals.kill();
    }
}

/// HS2-E1S5C3: the Windows job object of a [`StreamChild`]. These run only on a Windows host
/// (main CI's Windows and Platforms runs); other hosts compile them through
/// `scripts/windows-cfg-check.mjs`.
#[cfg(all(test, windows))]
mod windows_tests {
    use std::io::Write as _;

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        TerminateProcess,
    };

    use super::*;

    /// Selects what [`e1s5_role_fixture`] does in a spawned copy of this test binary.
    const ROLE: &str = "HOTSHEET_TEST_E1S5C3_ROLE";
    /// The libtest filter that runs only [`e1s5_role_fixture`].
    const FIXTURE: &str = "procio::windows_tests::e1s5_role_fixture";
    /// The prefix of the fixture's report line, so libtest's own output is skipped.
    const MARKER: &str = "E1S5C3 ";
    /// `GetExitCodeProcess` reports this while the process runs.
    const STILL_ACTIVE: u32 = 259;

    /// The arguments that make a copy of this test binary run only the fixture.
    fn fixture_args() -> [&'static str; 3] {
        ["--exact", FIXTURE, "--nocapture"]
    }

    fn report(tool: u32, nested: bool) {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{MARKER}{tool} {}", u8::from(nested)).expect("report to the test");
        out.flush().expect("flush the report");
    }

    /// HS2-E1S5C3 fixture: a no-op in the suite. With [`ROLE`] set it is a stand-in turn
    /// (`turn`: starts its tool as a nested `StreamChild` with its own job and stays up;
    /// `leave`: starts its tool as a plain child and exits) or that tool (`tool`). Every
    /// sleep is bounded, so a failed run cannot leave a process forever.
    #[test]
    fn e1s5_role_fixture() {
        let exe = std::env::current_exe().expect("test binary path");
        let exe = exe.to_str().expect("UTF-8 test binary path");
        match std::env::var(ROLE).as_deref() {
            Ok("tool") => std::thread::sleep(Duration::from_secs(30)),
            Ok("turn") => {
                let tool = StreamChild::spawn(
                    exe,
                    &fixture_args(),
                    Path::new("."),
                    &[(ROLE.into(), "tool".into())],
                )
                .expect("spawn the nested tool");
                report(tool.pid, tool.in_job());
                std::thread::sleep(Duration::from_secs(30));
            }
            Ok("leave") => {
                let tool = hotsheet_ticketing::git::launch(exe)
                    .args(fixture_args())
                    .env(ROLE, "tool")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("spawn the leftover tool");
                report(tool.id(), false);
                // Windows has no zombies: dropping the handle leaves the tool running, which
                // is the leftover this fixture exists to leave.
                drop(tool);
            }
            _ => {}
        }
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: OpenProcess takes no pointers; a null handle is checked.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        // SAFETY: the handle is open and `code` is writable.
        let read = unsafe { GetExitCodeProcess(handle, &mut code) } != 0;
        // SAFETY: the handle is owned here and closed once.
        unsafe {
            CloseHandle(handle);
        }
        read && code == STILL_ACTIVE
    }

    /// Ends the recorded fixture processes if an assertion fails first.
    struct TerminateOnDrop(Vec<u32>);
    impl Drop for TerminateOnDrop {
        fn drop(&mut self) {
            for &pid in &self.0 {
                // SAFETY: the pid is this test's fixture, recorded while it ran; the handle
                // is checked and closed once.
                unsafe {
                    let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
                    if !handle.is_null() {
                        TerminateProcess(handle, 1);
                        CloseHandle(handle);
                    }
                }
            }
        }
    }

    /// Spawn a stand-in turn in `role`; returns it and its pid.
    fn stand_in_turn(role: &str) -> (StreamChild, u32) {
        let exe = std::env::current_exe().expect("test binary path");
        let child = StreamChild::spawn(
            exe.to_str().expect("UTF-8 test binary path"),
            &fixture_args(),
            Path::new("."),
            &[(ROLE.into(), role.into())],
        )
        .expect("spawn the stand-in turn");
        let pid = child.pid;
        (child, pid)
    }

    /// The tool pid and nested-job flag the fixture reports, skipping libtest's own lines.
    fn read_report(reader: &mut dyn RpcReader) -> (u32, bool) {
        loop {
            let line = reader
                .recv()
                .expect("read the fixture")
                .expect("the fixture reports before it ends");
            if let Some(rest) = line.strip_prefix(MARKER) {
                let mut fields = rest.split_whitespace();
                let tool = fields.next().expect("tool pid").parse().expect("pid");
                let nested = fields.next() == Some("1");
                return (tool, nested);
            }
        }
    }

    /// HS2-E1S5C3: a forced stop ends the turn's tool, even one that runs in a job of its own
    /// nested inside the turn's job (a Hot Sheet launched by the turn), not just the turn.
    #[test]
    fn a_forced_stop_ends_the_turns_tools_including_a_nested_job() {
        let (child, turn) = stand_in_turn("turn");
        assert!(child.in_job(), "the turn runs in its own job");
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        let (tool, nested) = read_report(reader.as_mut());
        let mut cleanup = TerminateOnDrop(vec![tool, turn]);
        assert!(nested, "the tool's job nests inside the turn's job");
        assert!(alive(tool), "the tool is running");
        // Windows has no polite signal, so the first request already ends the job.
        assert_eq!(
            stop_process(signals.as_mut(), Duration::from_millis(200)),
            StopOutcome::Terminated
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(tool) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(tool), "the tool {tool} survived the forced stop");
        cleanup.0.clear();
    }

    /// HS2-E1S5C3: a turn that ends on its own leaves a tool's background process running
    /// once its stream is dropped, as on Unix: the job's kill-on-close limit is cleared.
    #[test]
    fn a_turn_that_ends_on_its_own_leaves_its_tools_background_process() {
        let (child, _turn) = stand_in_turn("leave");
        assert!(child.in_job(), "the turn runs in its own job");
        let mut signals = child.signals();
        let (writer, mut reader) = child.into_halves();
        let (tool, _) = read_report(reader.as_mut());
        let cleanup = TerminateOnDrop(vec![tool]);
        // Wait for the turn's exit, not its stdout's end: Windows children inherit every
        // inheritable handle, so the leftover tool may hold the pipe open.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !signals.has_exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(signals.has_exited(), "the stand-in turn ended");
        drop((writer, reader, signals));
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            alive(tool),
            "closing the turn's job ended the leftover tool"
        );
        drop(cleanup);
    }
}
