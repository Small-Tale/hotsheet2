//! HS2-EPAEFN: v1 runs the bridge started never outlive it on Unix.
//!
//! The bridge (`hs-claim-backend`) runs each v1 command as its own process group
//! (HS2-CYDK9Z), so a timeout or cancel can end the whole tree. That also means nothing
//! ends a run whose bridge died: killing the bridge, or its whole group as the supervisor
//! does, leaves the v1 run's group alone until the run exits by itself.
//!
//! [`RunGuard`] closes that gap. When the bridge starts it launches a watchdog, itself
//! again with [`WATCHDOG_ARG`], in a process group of its own so a kill of the bridge's
//! group spares it. The watchdog's stdin is a lifeline pipe whose only write end the bridge
//! holds. The bridge sends `+<group>` before a run's output is read and `-<group>` once the
//! run's tree is ended and before its leader is reaped, so a registered group id still
//! names that run. When the lifeline closes, because the bridge exited or was killed, the
//! watchdog kills every group still registered and exits. When its input closes the bridge
//! ends its registered groups itself as well ([`RunGuard::end_all`]).
//!
//! Windows needs none of this: each run is in a kill-on-close job object whose handle the
//! bridge holds, so the system ends the tree when the bridge goes.
//!
//! A run is registered right after it is spawned; a bridge killed in that instant leaves
//! that one run to finish by itself.

/// The argument that makes `hs-claim-backend` the watchdog instead of the bridge.
pub const WATCHDOG_ARG: &str = "--hotsheet-watch-v1-runs";

/// Read lifeline lines from `input` until it closes, then kill every group still
/// registered. Lines are `+<group>` and `-<group>`; anything else is ignored.
#[cfg(unix)]
pub fn watch_runs(input: impl std::io::Read) {
    use std::io::BufRead;
    let mut groups = std::collections::BTreeSet::new();
    for line in std::io::BufReader::new(input).lines() {
        let Ok(line) = line else { break };
        let group = |rest: &str| rest.trim().parse::<libc::pid_t>().ok();
        if let Some(added) = line.strip_prefix('+').and_then(group) {
            groups.insert(added);
        } else if let Some(removed) = line.strip_prefix('-').and_then(group) {
            groups.remove(&removed);
        }
    }
    for group in groups {
        hotsheet_process_journal::group_kill::kill_group(group);
    }
}

#[cfg(unix)]
pub use unix::RunGuard;

#[cfg(unix)]
mod unix {
    use std::collections::BTreeSet;
    use std::io::Write;
    use std::path::Path;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::{Arc, Mutex, PoisonError};

    use super::WATCHDOG_ARG;

    /// The bridge's side of the lifeline: the registered v1 run groups and the watchdog.
    #[derive(Debug)]
    pub struct RunGuard {
        state: Mutex<State>,
    }

    #[derive(Debug)]
    struct State {
        lifeline: Option<ChildStdin>,
        watchdog: Option<Child>,
        groups: BTreeSet<libc::pid_t>,
    }

    impl RunGuard {
        /// Start the watchdog `program` (the bridge's own executable). It gets no stdout
        /// or stderr, so it never holds the bridge's protocol pipes open, and its own
        /// process group, so a kill of the bridge's group does not reach it.
        pub fn start(program: &Path) -> std::io::Result<Arc<Self>> {
            use std::os::unix::process::CommandExt;
            let mut watchdog = Command::new(program)
                .arg(WATCHDOG_ARG)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()?;
            let lifeline = watchdog.stdin.take();
            Ok(Arc::new(Self {
                state: Mutex::new(State {
                    lifeline,
                    watchdog: Some(watchdog),
                    groups: BTreeSet::new(),
                }),
            }))
        }

        fn send(state: &mut State, line: &str) {
            if let Some(lifeline) = state.lifeline.as_mut() {
                // A watchdog that is gone cannot be told; the bridge still ends its runs
                // itself on every path but its own death.
                let _ = lifeline
                    .write_all(line.as_bytes())
                    .and_then(|()| lifeline.flush());
            }
        }

        /// Register the run whose process group `group` leads.
        pub(crate) fn started(&self, group: u32) {
            let Ok(group) = libc::pid_t::try_from(group) else {
                return;
            };
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.groups.insert(group);
            Self::send(&mut state, &format!("+{group}\n"));
        }

        /// The run's tree is ended and its leader is about to be reaped.
        pub(crate) fn ended(&self, group: u32) {
            let Ok(group) = libc::pid_t::try_from(group) else {
                return;
            };
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.groups.remove(&group);
            Self::send(&mut state, &format!("-{group}\n"));
        }

        /// The bridge's input closed: end every registered run's tree, then let the
        /// watchdog go. The run threads still reap their leaders.
        pub fn end_all(&self) {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for group in std::mem::take(&mut state.groups) {
                hotsheet_process_journal::group_kill::kill_group(group);
            }
            state.lifeline = None;
            if let Some(mut watchdog) = state.watchdog.take() {
                // The closed lifeline ends it at once; reaping only.
                let _ = watchdog.wait();
            }
        }
    }
}

/// Stand-in so callers name one type on every platform; Windows ends run trees through
/// their job objects, so there is nothing to register.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct RunGuard;

#[cfg(not(unix))]
impl RunGuard {
    pub(crate) fn started(&self, _group: u32) {}
    pub(crate) fn ended(&self, _group: u32) {}
    pub fn end_all(&self) {}
}

#[cfg(all(test, unix))]
mod tests {
    use super::watch_runs;
    use hotsheet_process_journal::group_kill::{group_drains, kill_group};
    use std::os::unix::process::CommandExt;
    use std::time::Duration;

    fn sleeper_group() -> (std::process::Child, libc::pid_t) {
        let child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 41 & wait"])
            .process_group(0)
            .spawn()
            .unwrap();
        let group = libc::pid_t::try_from(child.id()).unwrap();
        (child, group)
    }

    /// HS2-EPAEFN: when the lifeline closes, the watchdog kills each group still
    /// registered and leaves alone one registered and then ended.
    #[test]
    fn hs2_epaefn_the_watchdog_kills_only_groups_still_registered() {
        let (mut live, live_group) = sleeper_group();
        let (mut ended, ended_group) = sleeper_group();
        let input = format!("+{live_group}\n+{ended_group}\n-{ended_group}\nnoise\n+x\n");
        watch_runs(input.as_bytes());
        let _ = live.wait();
        assert!(
            group_drains(live_group, Duration::from_secs(5)),
            "the registered group was killed"
        );
        let still = ended.try_wait().unwrap().is_none();
        kill_group(ended_group);
        let _ = ended.wait();
        assert!(still, "an ended group is left alone");
    }
}
