//! HS2-THBS8K: SIGKILL a whole Unix process group, including a member that one of its
//! members is starting at that moment.
//!
//! On macOS one `killpg(group, SIGKILL)` misses a process whose `posix_spawn` or `fork`
//! is in flight: it joins the group after the signal has walked it and runs on. A
//! standalone experiment missed a member in 223 of 300 rounds with one pass and in none
//! of 60 with repeated passes (HS2-DRTT7E). So outside Linux the group is signalled
//! again until no live member answers. Once every member is dead nothing more can join.
//!
//! Linux needs no further pass: `copy_process` restarts a fork when a signal arrives
//! before the new process is in its group, so the new process is either signalled with
//! its parent or never created. It needs none for another reason too: there a group whose
//! only member is an unreaped zombie still accepts the signal, so the passes would run
//! until their bound whenever a caller reaps the leader after the stop.

/// How long [`kill_group`] keeps signalling members that joined after its first pass.
/// Only a fork already in flight at the first pass can add one, so the passes normally
/// end within milliseconds.
#[cfg(all(unix, not(target_os = "linux")))]
const PASS_BOUND: std::time::Duration = std::time::Duration::from_secs(2);

/// SIGKILL every member of process group `group`, including one a member is starting at
/// this moment. Returns whether the first pass reached a member.
///
/// The caller must have established that `group` is its own child's group, for example
/// because that child leads it (`process_group(0)` at spawn) and is not reaped yet. A
/// group whose only members are unreaped zombies answers `EPERM` on macOS and an empty
/// one `ESRCH`; either ends the passes, so a caller that reaps the leader afterwards is
/// never held up. The passes check this machine's process table only; no request is made.
#[cfg(unix)]
pub fn kill_group(group: libc::pid_t) -> bool {
    // `killpg` with a group id of 0 or below would signal the caller's own group or
    // every process this user may signal.
    if group <= 0 {
        return false;
    }
    // SAFETY: `killpg` takes plain integers and touches no memory; the group is the
    // caller's, as documented above.
    let signal = || unsafe { libc::killpg(group, libc::SIGKILL) == 0 };
    let reached = signal();
    #[cfg(not(target_os = "linux"))]
    if reached {
        let deadline = std::time::Instant::now() + PASS_BOUND;
        while std::time::Instant::now() < deadline && signal() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    reached
}

/// Whether process group `group` still has a member that is not an unreaped zombie
/// (on Linux, a zombie counts as a member). Test support for callers' regressions.
#[cfg(unix)]
pub fn group_has_member(group: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks that a member exists and may be signalled.
    group > 0 && unsafe { libc::killpg(group, 0) == 0 }
}

/// The holder command [`spawning_leader_script`] starts; regressions look for leftovers
/// by it with `pgrep -f`.
pub const SPAWNED_HOLDER: &str = "sleep 41";

/// Test support (HS2-THBS8K): the shell script a regression runs as a group leader. It
/// starts `count` 41 s holders back to back and runs the shell command `mark` after the
/// fourth (for example `printf s`), so a stop issued as soon as the mark is seen meets a
/// spawn in flight. Synthetic processes only.
pub fn spawning_leader_script(count: u32, mark: &str) -> String {
    format!(
        "i=0; while [ $i -lt {count} ]; do {SPAWNED_HOLDER} & i=$((i+1)); \
         [ $i -eq 4 ] && {mark}; done; wait"
    )
}

/// Test support (HS2-THBS8K): wait up to `bound` for group `group` to have no member
/// left, as [`group_has_member`] answers. The caller reaps the leader first on Linux.
#[cfg(unix)]
pub fn group_drains(group: libc::pid_t, bound: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + bound;
    loop {
        if !group_has_member(group) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::time::Duration;

    /// HS2-THBS8K: stopping a group while its leader is starting members ends every
    /// member. Each round stops a leader just as it is spawning holders (its first
    /// output byte comes between two spawns), reaps it, and requires the
    /// group to drain. With a single `killpg` pass macOS left holders running.
    #[test]
    fn hs2_thbs8k_a_group_kill_ends_members_its_leader_is_starting() {
        for round in 0..12 {
            let mut leader = std::process::Command::new("/bin/sh")
                .args(["-c", &spawning_leader_script(64, "printf s")])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .process_group(0)
                .spawn()
                .unwrap();
            let mut first = [0u8; 1];
            leader
                .stdout
                .take()
                .unwrap()
                .read_exact(&mut first)
                .unwrap();
            let group = libc::pid_t::try_from(leader.id()).unwrap();
            assert!(kill_group(group));
            leader.wait().unwrap();
            let drained = group_drains(group, Duration::from_secs(5));
            if !drained {
                // Leave nothing running even when the regression fails.
                kill_group(group);
            }
            assert!(
                drained,
                "round {round}: a member started during the stop outlived it"
            );
        }
    }

    /// A group id of 0 or below is never signalled: it would name the caller's own group
    /// or every process this user may signal.
    #[test]
    fn hs2_thbs8k_a_group_kill_refuses_ids_that_name_no_single_group() {
        assert!(!kill_group(0));
        assert!(!kill_group(-1));
        assert!(!group_has_member(0));
        assert!(!group_has_member(-1));
    }
}
