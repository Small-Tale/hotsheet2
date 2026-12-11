//! HS2-37Y34R: keep the window's local bridge alive.
//!
//! The release window loads its client from the Node local bridge. If that process dies, the
//! window would sit on a dead loopback origin until the app is relaunched. The supervisor
//! notices the exit and relaunches the bridge on the same port, so the origin, the close
//! capability and the navigation rules stay valid, then reloads the window. Each start of the
//! bridge retires a crashed predecessor's host snapshot and rewrites client discovery.
//!
//! Restarts are budgeted: a few quick retries with a growing delay, then a slow retry while the
//! window title says the bridge stopped. A successful relaunch clears that notice.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How often the supervisor checks whether the bridge is still running.
pub const POLL: Duration = Duration::from_millis(500);
/// Quick retries within [`WINDOW`], with these delays before each.
const FAST: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(2),
    Duration::from_secs(5),
];
/// Exits older than this no longer count against the quick retries.
const WINDOW: Duration = Duration::from_secs(60);
/// Delay between retries once the quick ones are spent.
const SLOW: Duration = Duration::from_secs(30);

/// When to try the next relaunch, and whether the window should say the bridge stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    Fast(Duration),
    Degraded(Duration),
}

impl Restart {
    pub fn delay(self) -> Duration {
        match self {
            Self::Fast(delay) | Self::Degraded(delay) => delay,
        }
    }
}

/// Counts recent relaunch attempts so a bridge that keeps failing backs off.
#[derive(Debug, Default)]
pub struct RestartBudget {
    recent: VecDeque<Instant>,
}

impl RestartBudget {
    pub fn next(&mut self, now: Instant) -> Restart {
        while self
            .recent
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= WINDOW)
        {
            self.recent.pop_front();
        }
        let attempt = self.recent.len();
        self.recent.push_back(now);
        FAST.get(attempt)
            .map_or(Restart::Degraded(SLOW), |delay| Restart::Fast(*delay))
    }
}

/// The supervisor's view of the bridge, so the loop can run against fakes in tests.
pub trait Bridge {
    /// Whether the current bridge process has exited.
    fn exited(&mut self) -> bool;
    /// Start a replacement on the same origin.
    fn relaunch(&mut self) -> Result<(), String>;
    /// Reload the window through the current bridge.
    fn reload(&mut self) -> Result<(), String>;
    /// Show or clear the visible notice that the bridge stopped.
    fn degraded(&mut self, degraded: bool);
    fn sleep(&mut self, duration: Duration);
    fn now(&self) -> Instant;
}

/// Watch the bridge until `stopping` is set (the app is quitting). A deliberate stop is never
/// treated as a crash.
pub fn supervise(stopping: &AtomicBool, bridge: &mut impl Bridge) {
    let mut budget = RestartBudget::default();
    let mut degraded = false;
    while !stopping.load(Ordering::SeqCst) {
        if !bridge.exited() {
            bridge.sleep(POLL);
            continue;
        }
        loop {
            let restart = budget.next(bridge.now());
            let notice = matches!(restart, Restart::Degraded(_));
            if notice != degraded {
                degraded = notice;
                bridge.degraded(degraded);
            }
            bridge.sleep(restart.delay());
            if stopping.load(Ordering::SeqCst) {
                return;
            }
            // A failed reload can leave a replacement healthy. Re-check after
            // the delay so we also recover if that process exited meanwhile.
            if bridge.exited()
                && let Err(error) = bridge.relaunch()
            {
                eprintln!("Hot Sheet local bridge relaunch failed: {error}");
                continue;
            }
            if stopping.load(Ordering::SeqCst) {
                return;
            }
            match bridge.reload() {
                Ok(()) => {
                    if degraded {
                        degraded = false;
                        bridge.degraded(false);
                    }
                    break;
                }
                Err(error) => eprintln!("Hot Sheet local bridge window reload failed: {error}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_37y34r_budget_backs_off_then_degrades_and_recovers_after_the_window() {
        let start = Instant::now();
        let mut budget = RestartBudget::default();
        assert_eq!(budget.next(start), Restart::Fast(FAST[0]));
        assert_eq!(
            budget.next(start + Duration::from_secs(1)),
            Restart::Fast(FAST[1])
        );
        assert_eq!(
            budget.next(start + Duration::from_secs(3)),
            Restart::Fast(FAST[2])
        );
        assert_eq!(
            budget.next(start + Duration::from_secs(8)),
            Restart::Degraded(SLOW)
        );
        assert_eq!(
            budget.next(start + Duration::from_secs(38)),
            Restart::Degraded(SLOW)
        );
        // Once the earlier exits age out of the window, quick retries are available again.
        let later = start + Duration::from_secs(38) + WINDOW;
        assert_eq!(budget.next(later), Restart::Fast(FAST[0]));
    }

    /// A scripted bridge: `exits` says when the process is found dead; `launches` answers each
    /// relaunch in turn.
    struct Fake<'a> {
        clock: Instant,
        polls: usize,
        exits: Vec<bool>,
        launches: Vec<Result<(), String>>,
        relaunched: usize,
        reloaded: usize,
        fail_next_reload: bool,
        notices: Vec<bool>,
        slept: Vec<Duration>,
        quit_after_sleeps: Option<usize>,
        stopping: &'a AtomicBool,
    }

    impl Bridge for Fake<'_> {
        fn exited(&mut self) -> bool {
            let exited = self.exits.get(self.polls).copied();
            self.polls += 1;
            // After the script, the app quits.
            exited.unwrap_or_else(|| {
                self.stopping.store(true, Ordering::SeqCst);
                false
            })
        }
        fn relaunch(&mut self) -> Result<(), String> {
            self.relaunched += 1;
            if self.launches.is_empty() {
                Ok(())
            } else {
                self.launches.remove(0)
            }
        }
        fn reload(&mut self) -> Result<(), String> {
            self.reloaded += 1;
            if std::mem::take(&mut self.fail_next_reload) {
                return Err("navigation failed once".into());
            }
            Ok(())
        }
        fn degraded(&mut self, degraded: bool) {
            self.notices.push(degraded);
        }
        fn sleep(&mut self, duration: Duration) {
            self.slept.push(duration);
            self.clock += duration;
            if self.quit_after_sleeps == Some(self.slept.len()) {
                self.stopping.store(true, Ordering::SeqCst);
            }
        }
        fn now(&self) -> Instant {
            self.clock
        }
    }

    fn fake(
        stopping: &AtomicBool,
        exits: Vec<bool>,
        launches: Vec<Result<(), String>>,
    ) -> Fake<'_> {
        Fake {
            clock: Instant::now(),
            polls: 0,
            exits,
            launches,
            relaunched: 0,
            reloaded: 0,
            fail_next_reload: false,
            notices: Vec::new(),
            slept: Vec::new(),
            quit_after_sleeps: None,
            stopping,
        }
    }

    #[test]
    fn hs2_37y34r_a_live_bridge_is_only_polled() {
        let stopping = AtomicBool::new(false);
        let mut bridge = fake(&stopping, vec![false, false], Vec::new());
        supervise(&stopping, &mut bridge);
        assert_eq!(bridge.relaunched, 0);
        assert_eq!(bridge.reloaded, 0);
        assert!(bridge.slept.iter().all(|slept| *slept == POLL));
        assert!(bridge.slept.len() >= 2);
        assert!(bridge.notices.is_empty());
    }

    #[test]
    fn hs2_37y34r_a_crash_relaunches_once_and_later_crashes_relaunch_again() {
        let stopping = AtomicBool::new(false);
        let mut bridge = fake(
            &stopping,
            vec![false, true, true, false, true, true],
            Vec::new(),
        );
        supervise(&stopping, &mut bridge);
        assert_eq!(bridge.relaunched, 2);
        assert_eq!(bridge.reloaded, 2);
        assert!(bridge.notices.is_empty(), "quick recoveries show no notice");
    }

    #[test]
    fn hs2_37y34r_repeated_failures_show_the_notice_until_a_relaunch_succeeds() {
        let stopping = AtomicBool::new(false);
        let failures = (0..4).map(|n| Err(format!("bind failed {n}"))).collect();
        let mut bridge = fake(&stopping, vec![true; 6], failures);
        supervise(&stopping, &mut bridge);
        // Three quick attempts and one slow one fail; the next slow one succeeds.
        assert_eq!(bridge.relaunched, 5);
        assert_eq!(bridge.reloaded, 1);
        assert_eq!(bridge.slept[..5], [FAST[0], FAST[1], FAST[2], SLOW, SLOW]);
        assert_eq!(bridge.notices, vec![true, false]);
    }

    #[test]
    fn hs2_37y34r_quitting_during_a_retry_delay_never_relaunches() {
        let stopping = AtomicBool::new(false);
        let mut bridge = fake(&stopping, vec![true], Vec::new());
        bridge.quit_after_sleeps = Some(1);
        supervise(&stopping, &mut bridge);
        assert_eq!(bridge.relaunched, 0);
        assert_eq!(bridge.reloaded, 0);
    }

    #[test]
    fn hs2_j12pxa_retries_navigation_on_the_live_replacement() {
        let stopping = AtomicBool::new(false);
        let mut bridge = fake(&stopping, vec![true, true, false], Vec::new());
        bridge.fail_next_reload = true;
        supervise(&stopping, &mut bridge);
        assert_eq!(bridge.relaunched, 1);
        assert_eq!(bridge.reloaded, 2);
        assert_eq!(bridge.slept[..2], FAST[..2]);
    }

    #[test]
    fn hs2_j12pxa_replaces_a_bridge_that_exits_during_navigation_backoff() {
        let stopping = AtomicBool::new(false);
        let mut bridge = fake(&stopping, vec![true, true, true], Vec::new());
        bridge.fail_next_reload = true;
        supervise(&stopping, &mut bridge);
        assert_eq!(bridge.relaunched, 2);
        assert_eq!(bridge.reloaded, 2);
        assert_eq!(bridge.slept[..2], FAST[..2]);
    }

    #[test]
    fn hs2_j12pxa_quitting_during_navigation_backoff_does_not_reload_again() {
        let stopping = AtomicBool::new(false);
        let mut bridge = fake(&stopping, vec![true, true], Vec::new());
        bridge.fail_next_reload = true;
        bridge.quit_after_sleeps = Some(2);
        supervise(&stopping, &mut bridge);
        assert_eq!(bridge.relaunched, 1);
        assert_eq!(bridge.reloaded, 1);
        assert_eq!(bridge.slept, FAST[..2]);
    }
}
