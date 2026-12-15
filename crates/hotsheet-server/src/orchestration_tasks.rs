//! HS2-H1CSSN: the owner of this server's orchestration background work.
//!
//! The server starts orchestration loops (target, gate and scheduler followers) as
//! async tasks and followers (hosted sessions, line push, scheduler wake, settings
//! watches) as threads. A runtime is built per request, so the deadline timers and
//! watches the CLI runtime starts would otherwise belong to no one. One
//! [`OrchestrationTasks`] per server keeps all of them: every runtime the server builds
//! starts its threads under [`OrchestrationTasks::threads`], and the async loops are kept
//! here with the registry that holds one loop per key. `begin_stopping` signals them all;
//! [`OrchestrationTasks::shutdown`] then waits for them, within a bound.
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared, join_all};
use hotsheet_orchestration::{RuntimeTasks, TasksShutdown};
use hotsheet_sync::LockExt;
use std::collections::{HashMap, hash_map::Entry};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::AbortHandle;
use tokio::time::{Instant, timeout_at};

/// How long a stopping server waits for its orchestration work to end. A step already
/// in flight (one bounded long poll on a target) may take longer and remains
/// outstanding until it ends.
pub const ORCHESTRATION_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// This server's orchestration loops and threads.
#[derive(Default)]
pub struct OrchestrationTasks {
    threads: Arc<RuntimeTasks>,
    loops: Mutex<Vec<OwnedLoop>>,
    /// One loop per key; the flag coalesces gate requests since its last step began.
    running: Mutex<HashMap<String, bool>>,
}

/// Keep one completion even if every current shutdown waiter expires or is dropped.
struct OwnedLoop {
    task: AbortHandle,
    completion: Shared<BoxFuture<'static, ()>>,
}

/// How an [`OrchestrationTasks::shutdown`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrchestrationShutdown {
    /// Async loops still running when the grace ran out.
    pub loops_outstanding: usize,
    /// The threads' shutdown.
    pub threads: TasksShutdown,
}

impl OrchestrationShutdown {
    /// Whether everything ended within the grace.
    pub fn is_complete(&self) -> bool {
        self.loops_outstanding == 0 && self.threads.outstanding == 0
    }
}

impl std::fmt::Debug for OrchestrationTasks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrchestrationTasks")
            .field("threads", &self.threads)
            .field("loops", &self.running_loops())
            .finish_non_exhaustive()
    }
}

impl OrchestrationTasks {
    /// The owner every runtime this server builds starts its threads under.
    pub fn threads(&self) -> &Arc<RuntimeTasks> {
        &self.threads
    }

    /// Take the key of a loop about to start; false when one runs for it already.
    pub(crate) fn begin_loop(&self, key: &str) -> bool {
        match self.running.lock_or_recover().entry(key.to_owned()) {
            Entry::Vacant(entry) => {
                entry.insert(false);
                true
            }
            Entry::Occupied(_) => false,
        }
    }

    /// Gate followers remember a request arriving while the current loop owns its key.
    pub(crate) fn begin_or_request_loop(&self, key: &str) -> bool {
        match self.running.lock_or_recover().entry(key.to_owned()) {
            Entry::Vacant(entry) => {
                entry.insert(false);
                true
            }
            Entry::Occupied(mut entry) => {
                *entry.get_mut() = true;
                false
            }
        }
    }

    /// A fresh step will observe everything published before this boundary.
    pub(crate) fn begin_loop_step(&self, key: &str) {
        if let Some(requested) = self.running.lock_or_recover().get_mut(key) {
            *requested = false;
        }
    }

    /// Retire only if no request arrived during the inactive step (HS2-7EA0BZ).
    pub(crate) fn end_loop_if_unrequested(&self, key: &str) -> bool {
        let mut running = self.running.lock_or_recover();
        if running.get(key).copied().unwrap_or(false) {
            false
        } else {
            running.remove(key);
            true
        }
    }

    /// A loop for `key` ended (or never started).
    pub(crate) fn end_loop(&self, key: &str) {
        self.running.lock_or_recover().remove(key);
    }

    /// Start an async loop this server keeps. Call inside the runtime. Refused (false)
    /// once stopping, so nothing new starts during a shutdown. Handles of loops that
    /// already ended are dropped here, so the list stays as long as the running set.
    pub(crate) fn spawn_loop<F>(&self, work: F) -> bool
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut loops = self.loops.lock_or_recover();
        if self.threads.is_stopping() {
            return false;
        }
        loops.retain(|work| !work.task.is_finished());
        let handle = tokio::spawn(work);
        loops.push(OwnedLoop {
            task: handle.abort_handle(),
            completion: async move {
                let _ = handle.await;
            }
            .boxed()
            .shared(),
        });
        true
    }

    /// [`Self::spawn_loop`] for the loop that took `key` with [`Self::begin_loop`]; a
    /// refused start frees the key again.
    pub(crate) fn spawn_keyed_loop<F>(&self, key: &str, work: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        if !self.spawn_loop(work) {
            self.end_loop(key);
        }
    }

    /// Async loops not yet ended.
    pub fn running_loops(&self) -> usize {
        self.loops
            .lock_or_recover()
            .iter()
            .filter(|work| !work.task.is_finished())
            .count()
    }

    /// Tell every loop and thread to stop at its next check. Idempotent.
    pub fn stop(&self) {
        self.threads.stop();
    }

    /// Stop everything and wait at most `grace` for it to end: the async loops first,
    /// then the threads, within what is left. Call after `begin_stopping`, which is what
    /// the async loops race their waits against.
    pub async fn shutdown(&self, grace: Duration) -> OrchestrationShutdown {
        self.stop();
        let deadline = Instant::now() + grace;
        let completions: Vec<_> = self
            .loops
            .lock_or_recover()
            .iter()
            .map(|work| work.completion.clone())
            .collect();
        let _ = timeout_at(deadline, join_all(completions)).await;
        let loops_outstanding = {
            let mut loops = self.loops.lock_or_recover();
            loops.retain(|work| !work.task.is_finished());
            loops.len()
        };

        // This helper can itself wait for a blocking-pool slot. It must not extend
        // the deadline, even when it starts late or a caller drops its wait.
        let mut threads = TasksShutdown {
            joined: 0,
            outstanding: self.threads.running(),
        };
        if Instant::now() < deadline {
            let owner = self.threads.clone();
            let mut join = tokio::task::spawn_blocking(move || {
                owner.shutdown(deadline.saturating_duration_since(Instant::now()))
            });
            match timeout_at(deadline, &mut join).await {
                Ok(Ok(report)) => threads = report,
                _ => {
                    join.abort();
                    threads.outstanding = self.threads.running();
                }
            }
        }
        OrchestrationShutdown {
            loops_outstanding,
            threads,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn hs2_h1cssn_shutdown_ends_loops_and_threads_together() {
        let tasks = Arc::new(OrchestrationTasks::default());
        let (stop, stopped) = tokio::sync::watch::channel(false);
        for _ in 0..3 {
            let mut stopped = stopped.clone();
            tasks.spawn_loop(async move {
                let _ = stopped.wait_for(|stop| *stop).await;
            });
        }
        let threads = tasks.threads().clone();
        tasks
            .threads()
            .spawn("hs2-h1cssn-server-thread", move || {
                while !threads.wait_stop(Duration::from_secs(3600)) {}
            })
            .unwrap();
        assert_eq!(tasks.running_loops(), 3);
        assert_eq!(tasks.threads().running(), 1);
        // The loops race the server's stopping signal; this stands in for it.
        stop.send(true).unwrap();
        let report = tasks.shutdown(Duration::from_secs(10)).await;
        assert!(report.is_complete(), "{report:?}");
        assert_eq!(report.threads.joined, 1);
        assert_eq!(tasks.running_loops(), 0);
        assert_eq!(tasks.threads().running(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn hs2_h1cssn_a_loop_that_ignores_the_stop_is_reported_after_the_grace() {
        let tasks = OrchestrationTasks::default();
        let (_keep, mut never) = tokio::sync::watch::channel(false);
        tasks.spawn_loop(async move {
            let _ = never.wait_for(|stop| *stop).await;
        });
        let report = tasks.shutdown(Duration::from_millis(20)).await;
        assert_eq!(report.loops_outstanding, 1);
        assert!(!report.is_complete());
    }

    #[tokio::test]
    async fn hs2_h1cssn_no_loop_starts_once_stopping() {
        let tasks = OrchestrationTasks::default();
        tasks.stop();
        assert!(!tasks.spawn_loop(async {}));
        assert_eq!(tasks.running_loops(), 0);
        // A refused keyed loop frees its key.
        assert!(tasks.begin_loop("home|owner"));
        tasks.spawn_keyed_loop("home|owner", async {});
        assert!(tasks.begin_loop("home|owner"));
        assert!(tasks.begin_or_request_loop("home|gate"));
        assert!(!tasks.begin_or_request_loop("home|gate"));
        tasks.spawn_keyed_loop("home|gate", async {});
        assert!(tasks.begin_or_request_loop("home|gate"));
        tasks.end_loop("home|gate");
        assert!(tasks.shutdown(Duration::from_secs(1)).await.is_complete());
    }

    #[test]
    fn hs2_h1cssn_one_loop_per_key_and_a_key_is_free_again_once_it_ends() {
        let tasks = OrchestrationTasks::default();
        assert!(tasks.begin_loop("home|owner"));
        assert!(!tasks.begin_loop("home|owner"));
        assert!(tasks.begin_loop("home|other"));
        tasks.end_loop("home|owner");
        tasks.end_loop("home|owner");
        assert!(tasks.begin_loop("home|owner"));
    }

    #[test]
    fn hs2_7ea0bz_an_ensure_during_inactive_observation_survives_retirement() {
        use std::sync::Barrier;

        let tasks = OrchestrationTasks::default();
        let observed_inactive = Barrier::new(2);
        let request_published = Barrier::new(2);
        assert!(tasks.begin_or_request_loop("owner|gates"));
        tasks.begin_loop_step("owner|gates");
        std::thread::scope(|scope| {
            let current = scope.spawn(|| {
                // The real follower has read no waiting gates, but still owns its key.
                observed_inactive.wait();
                request_published.wait();
                tasks.end_loop_if_unrequested("owner|gates")
            });
            observed_inactive.wait();
            let first_started = tasks.begin_or_request_loop("owner|gates");
            let second_started = tasks.begin_or_request_loop("owner|gates");
            request_published.wait();
            let retired = current.join().unwrap();
            assert!(!first_started && !second_started);
            assert!(
                !retired,
                "a new gate request must keep the existing follower alive"
            );
        });
        // One fresh step absorbs both requests and keeps exclusive ownership.
        assert!(!tasks.begin_loop("owner|gates"));
        tasks.begin_loop_step("owner|gates");
        assert!(tasks.end_loop_if_unrequested("owner|gates"));
        assert!(tasks.begin_or_request_loop("owner|gates"));
        tasks.end_loop("owner|gates");
    }

    #[test]
    fn hs2_7ea0bz_requests_before_a_step_and_after_retirement_have_one_owner() {
        let tasks = OrchestrationTasks::default();
        for _ in 0..2 {
            assert!(tasks.begin_or_request_loop("owner|gates"));
            assert!(!tasks.begin_or_request_loop("owner|gates"));
            assert!(tasks.begin_or_request_loop("other|gates"));
            // The request preceded the fresh read, so no extra pass is necessary.
            tasks.begin_loop_step("owner|gates");
            assert!(tasks.end_loop_if_unrequested("owner|gates"));
            assert!(!tasks.begin_loop("other|gates"));
            tasks.end_loop("other|gates");
        }
        // A replacement can acquire immediately after retirement. The retiring
        // gate task returns directly and must not call end_loop a second time.
        assert!(tasks.begin_or_request_loop("owner|gates"));
        assert!(!tasks.begin_loop("owner|gates"));
        tasks.end_loop("owner|gates");
    }
}
