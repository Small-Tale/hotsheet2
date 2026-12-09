//! Per-step server startup timing (HS2-RSRATT). `main` marks each step between opening the
//! primary store and binding the listener, so a slow start names the step that took the time
//! in the server log instead of leaving a silent gap before the first served request.

use std::time::{Duration, Instant};

/// Elapsed time of each named startup step and the total since the process began starting.
#[derive(Debug)]
pub struct StartupSteps {
    started: Instant,
    last: Instant,
}

impl StartupSteps {
    /// Begin timing at `now` (the process's start of startup).
    pub fn starting_at(now: Instant) -> Self {
        Self {
            started: now,
            last: now,
        }
    }

    /// Begin timing now.
    pub fn start() -> Self {
        Self::starting_at(Instant::now())
    }

    /// The time since the previous mark (or the start) at `now`, which becomes the new mark.
    pub fn split_at(&mut self, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.last);
        self.last = now;
        elapsed
    }

    /// The time since the start at `now`.
    pub fn total_at(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started)
    }

    /// Log the step that just finished, with its own elapsed time, at INFO.
    pub fn step(&mut self, step: &'static str) {
        let elapsed = self.split_at(Instant::now());
        tracing::info!(
            step,
            elapsed_ms = elapsed.as_millis() as u64,
            "server startup step finished"
        );
    }

    /// Log the time from the start to the listener's bind, at INFO.
    pub fn bound(&mut self) {
        let now = Instant::now();
        let elapsed = self.split_at(now);
        tracing::info!(
            step = "listener bind",
            elapsed_ms = elapsed.as_millis() as u64,
            total_ms = self.total_at(now).as_millis() as u64,
            "server listener bound"
        );
    }
}

#[cfg(test)]
#[path = "startup_timing_tests.rs"]
mod tests;
