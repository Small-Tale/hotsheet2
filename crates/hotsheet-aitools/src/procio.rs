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
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn()?;
        let child_id = child.id();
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
                                    eprintln!(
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
                eprintln!(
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
        })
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
            }),
        )
    }
}

/// [`ProcessSignals`] over a spawned [`Child`]. Exit is observed with `try_wait`, which
/// reaps the child, so a later signal can never reach a recycled pid.
struct ChildSignals {
    child: Arc<Mutex<Child>>,
    exit_hint: Arc<std::sync::atomic::AtomicU8>,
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
            #[cfg(not(unix))]
            let cleanup_complete = true;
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

    /// A cooperative child that exits on SIGTERM is never escalated, so its tree is left to it.
    #[cfg(unix)]
    #[test]
    fn a_cooperative_stop_leaves_cleanup_to_the_child() {
        // The PID line is the readiness signal: install the trap first or the parent can send
        // SIGTERM in the gap and leave the sleeper behind (HS2-A179GH).
        let child = shell("sleep 30 & trap 'kill $!; wait $!; exit 0' TERM; echo $!; wait");
        let mut signals = child.signals();
        let (_writer, mut reader) = child.into_halves();
        let sleeper: i32 = reader.recv().unwrap().unwrap().trim().parse().unwrap();
        assert_eq!(
            // HS2-3WDRBW: a full-suite host can defer the shell's trap for more than
            // five seconds. This fixture checks cooperative cleanup, not the caller's
            // production grace policy; keep enough room for process scheduling load.
            stop_process(signals.as_mut(), Duration::from_secs(20)),
            StopOutcome::Terminated
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive(sleeper) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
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
