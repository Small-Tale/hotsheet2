//! FSEvents round-trip pre-flight for the macOS real-stream watcher tests (HS2-9GGNQQ).
//!
//! A saturated `fseventsd` (HS2-HKT77F, HS2-Y1XJDD) took over 100 s per delivery and
//! sometimes delivered nothing to a fresh stream for 300 s. The real-stream tests then failed
//! at their bound with a stalled-stage message that read like a product regression. Before
//! such a test starts its own stream, [`require_healthy`] times one round trip on a fresh
//! temporary directory: a raw stream from the `notify` crate the caller passes in (never Hot
//! Sheet's own watcher, so a product regression is never labelled as host saturation), a
//! marker written at once and rewritten every second, and the first delivery for it. Over
//! [`PROBE_CAP`] the test fails at once with a message that starts `fseventsd saturated:` and
//! carries the measured time. It never skips the test or lets it pass. The tests' own bounds
//! are unchanged and start after the probe.
//!
//! Other platforms have no `fseventsd`: there [`require_healthy`] returns at once.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// HS2-9GGNQQ: the longest a healthy round trip may take. HS2-HKT77F measured 0.3-1.3 s
/// on a healthy Mac (stream start 0.03-0.10 s), and a saturated one took over 100 s.
pub const PROBE_CAP: Duration = Duration::from_secs(30);

/// How often the probe rewrites its marker while it waits, so a stream that started late
/// still sees a write made after its start (the HS2-BCKGBW pattern).
const REWRITE_EVERY: Duration = Duration::from_secs(1);

/// What one probe saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The first delivery for the marker, timed from the probe's start (including the
    /// stream's own start).
    Delivered(Duration),
    /// No delivery for the marker before the probe gave up after the given time.
    Silent(Duration),
    /// The probe's stream could not be started.
    StartFailed(String),
}

/// The decision for an [`Outcome`]: the round trip when the host is healthy, or the
/// failure message.
pub fn verdict(outcome: &Outcome, cap: Duration) -> Result<Duration, String> {
    let secs = |duration: Duration| format!("{:.1} s", duration.as_secs_f64());
    let cap_text = format!("cap {} s", cap.as_secs());
    let tail = "real-stream watcher results on this host are not product evidence";
    match outcome {
        Outcome::Delivered(took) if *took <= cap => Ok(*took),
        Outcome::Delivered(took) => Err(format!(
            "fseventsd saturated: first delivery took {} ({cap_text}); {tail}",
            secs(*took)
        )),
        Outcome::Silent(waited) => Err(format!(
            "fseventsd saturated: no delivery after {} ({cap_text}); {tail}",
            secs(*waited)
        )),
        Outcome::StartFailed(error) => Err(format!(
            "fseventsd saturated: the probe stream did not start ({error}; {cap_text}); {tail}"
        )),
    }
}

/// Time one round trip. `start` runs on its own thread, so a held-up registration counts
/// against `cap`, and keeps its watcher there until the probe ends. It watches the given
/// directory and sends the paths of each event it receives.
pub fn round_trip<W: 'static>(
    cap: Duration,
    rewrite_every: Duration,
    start: impl FnOnce(&Path, Sender<Vec<PathBuf>>) -> Result<W, String> + Send + 'static,
) -> Outcome {
    let temp = tempfile::tempdir().expect("a temporary directory for the fseventsd probe");
    // Events report canonical paths and the temporary directory is a symlink on macOS, so
    // the marker is matched by its own name and its unique directory's name, not by the
    // whole path (HS2-ECJ188 keeps canonicalization in one shared helper).
    let dir = temp.path().to_path_buf();
    let marker = dir.join("fsevents-probe");
    let (events, received) = mpsc::channel();
    let (failed, start_failure) = mpsc::channel();
    let (done, finished) = mpsc::channel::<()>();
    let watched = dir.clone();
    let began = Instant::now();
    std::thread::spawn(move || match start(&watched, events) {
        // The watcher lives (and is later stopped) on this thread, so a stop that a
        // backlogged service holds up never holds up the test.
        Ok(watcher) => {
            let _ = finished.recv();
            drop(watcher);
        }
        Err(error) => {
            let _ = failed.send(error);
        }
    });
    let outcome = wait(
        &received,
        &start_failure,
        &marker,
        began,
        cap,
        rewrite_every,
    );
    let _ = done.send(());
    outcome
}

fn wait(
    received: &Receiver<Vec<PathBuf>>,
    start_failure: &Receiver<String>,
    marker: &Path,
    began: Instant,
    cap: Duration,
    rewrite_every: Duration,
) -> Outcome {
    let deadline = began + cap;
    let mut rewritten = began;
    std::fs::write(marker, b"probe").expect("the fseventsd probe's marker");
    loop {
        if let Ok(error) = start_failure.try_recv() {
            return Outcome::StartFailed(error);
        }
        let now = Instant::now();
        if now >= deadline {
            return Outcome::Silent(began.elapsed());
        }
        if now.duration_since(rewritten) >= rewrite_every {
            std::fs::write(marker, b"probe").expect("the fseventsd probe's marker");
            rewritten = now;
        }
        let next_rewrite = (rewritten + rewrite_every).saturating_duration_since(now);
        let slice = deadline
            .saturating_duration_since(now)
            .min(next_rewrite)
            .min(Duration::from_millis(100));
        match received.recv_timeout(slice) {
            Ok(paths) if paths.iter().any(|path| same_marker(path, marker)) => {
                return Outcome::Delivered(began.elapsed());
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            // The stream's sender is gone: its start failed (reported above on the next
            // turn) or its handler was dropped. Wait out the slice without spinning.
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(slice),
        }
    }
}

/// Whether a reported path is the probe's marker: the same file name in a directory with the
/// same (unique, temporary) name, so a symlinked and a canonical spelling both match.
fn same_marker(path: &Path, marker: &Path) -> bool {
    path.file_name() == marker.file_name()
        && path.parent().and_then(Path::file_name) == marker.parent().and_then(Path::file_name)
}

/// Fail the calling test with the `fseventsd saturated:` message when one round trip on
/// this host takes over [`PROBE_CAP`]. Measured once per test process; returns at once off
/// macOS. Call it before the test starts its own stream or its own deadline.
pub fn require_healthy<W: 'static>(
    start: impl FnOnce(&Path, Sender<Vec<PathBuf>>) -> Result<W, String> + Send + 'static,
) {
    if !cfg!(target_os = "macos") {
        return;
    }
    static VERDICT: OnceLock<Result<Duration, String>> = OnceLock::new();
    let result = VERDICT.get_or_init(|| fresh_verdict(start));
    if let Err(message) = result {
        panic!("{message}");
    }
}

/// One round trip timed now, never cached.
fn fresh_verdict<W: 'static>(
    start: impl FnOnce(&Path, Sender<Vec<PathBuf>>) -> Result<W, String> + Send + 'static,
) -> Result<Duration, String> {
    verdict(&round_trip(PROBE_CAP, REWRITE_EVERY, start), PROBE_CAP)
}

/// HS2-QGGGTQ: the failure message of a real-stream stage that reached its bound. The
/// pre-flight runs once, when the test starts, and `fseventsd` can stall after it passed: a
/// loaded host whose `hotsheet-cli doctor host` reported `fsevents: timed_out` failed a
/// smoke stage at 300 s that hosted macOS passes in about 6 s. So the round trip is timed
/// once more, on a fresh stream, when a stage stalls. A saturated host yields the
/// `fseventsd saturated:` message (still a failure, never a skip); a healthy one says the
/// stall is product evidence. Off macOS the failure is returned unchanged.
pub fn stalled_stage<W: 'static>(
    failure: &str,
    start: impl FnOnce(&Path, Sender<Vec<PathBuf>>) -> Result<W, String> + Send + 'static,
) -> String {
    let recheck = cfg!(target_os = "macos").then(|| fresh_verdict(start));
    stalled_message(failure, recheck.as_ref())
}

/// [`stalled_stage`]'s message for the round trip timed after the stall (`None`: no
/// `fseventsd` on this platform).
fn stalled_message(failure: &str, recheck: Option<&Result<Duration, String>>) -> String {
    match recheck {
        None => failure.to_owned(),
        Some(Err(saturated)) => format!(
            "{saturated}; it was timed again after this stage stalled, so the stall is a host \
             condition: {failure}"
        ),
        Some(Ok(took)) => format!(
            "{failure}; a fresh FSEvents round trip took {:.1} s (cap {} s) after the stall, so \
             the host stream is healthy and this stall is product evidence",
            took.as_secs_f64(),
            PROBE_CAP.as_secs()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: Duration = Duration::from_secs(30);

    #[test]
    fn hs2_9ggnqq_a_round_trip_within_the_cap_is_healthy() {
        assert_eq!(
            verdict(&Outcome::Delivered(Duration::from_millis(300)), CAP),
            Ok(Duration::from_millis(300))
        );
        assert_eq!(verdict(&Outcome::Delivered(CAP), CAP), Ok(CAP));
    }

    #[test]
    fn hs2_9ggnqq_a_slow_silent_or_unstarted_probe_reports_saturation_with_its_numbers() {
        let slow = verdict(&Outcome::Delivered(Duration::from_millis(41_260)), CAP).unwrap_err();
        assert_eq!(
            slow,
            "fseventsd saturated: first delivery took 41.3 s (cap 30 s); real-stream watcher \
             results on this host are not product evidence"
        );
        let silent = verdict(&Outcome::Silent(Duration::from_millis(30_020)), CAP).unwrap_err();
        assert_eq!(
            silent,
            "fseventsd saturated: no delivery after 30.0 s (cap 30 s); real-stream watcher \
             results on this host are not product evidence"
        );
        let unstarted = verdict(&Outcome::StartFailed("refused".into()), CAP).unwrap_err();
        assert!(unstarted.starts_with("fseventsd saturated: the probe stream did not start"));
        assert!(unstarted.contains("refused") && unstarted.contains("cap 30 s"));
        assert!(unstarted.ends_with("are not product evidence"));
    }

    /// A fake stream (no real one) that starts `late` and, like a real stream, reports
    /// only a marker write made after its start.
    fn fake(
        late: Duration,
    ) -> impl FnOnce(&Path, Sender<Vec<PathBuf>>) -> Result<(), String> + Send {
        move |dir, events| {
            let marker = dir.join("fsevents-probe");
            std::thread::spawn(move || {
                std::thread::sleep(late);
                let started = std::time::SystemTime::now();
                while events.send(Vec::new()).is_ok() {
                    let modified = std::fs::metadata(&marker).and_then(|m| m.modified());
                    if modified.is_ok_and(|modified| modified >= started) {
                        let _ = events.send(vec![marker.clone()]); // the probe may have finished
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            Ok(())
        }
    }

    #[test]
    fn hs2_qgggtq_a_stall_on_a_saturated_host_is_reported_as_the_host() {
        let saturated = verdict(&Outcome::Silent(Duration::from_millis(30_020)), CAP);
        let stage = "ticket write: not reached after 300 s (state)";
        let message = stalled_message(stage, Some(&saturated));
        assert!(
            message.starts_with("fseventsd saturated: no delivery after 30.0 s"),
            "{message}"
        );
        assert!(
            message.contains("timed again after this stage stalled"),
            "{message}"
        );
        assert!(message.ends_with(stage), "{message}");
    }

    #[test]
    fn hs2_qgggtq_a_stall_on_a_healthy_host_is_product_evidence() {
        let message = stalled_message(
            "ticket write: not reached after 300 s (state)",
            Some(&Ok(Duration::from_millis(1_250))),
        );
        assert_eq!(
            message,
            "ticket write: not reached after 300 s (state); a fresh FSEvents round trip took \
             1.2 s (cap 30 s) after the stall, so the host stream is healthy and this stall is \
             product evidence"
        );
        assert_eq!(stalled_message("stage", None), "stage");
    }

    /// The recheck is timed afresh (not the cached pre-flight verdict) and only on macOS.
    #[test]
    fn hs2_qgggtq_a_stalled_stage_times_a_fresh_round_trip_on_macos() {
        let message = stalled_stage("stage: not reached", fake(Duration::ZERO));
        if cfg!(target_os = "macos") {
            assert!(
                message.starts_with("stage: not reached; a fresh FSEvents round trip took"),
                "{message}"
            );
            assert!(
                message.ends_with("this stall is product evidence"),
                "{message}"
            );
        } else {
            assert_eq!(message, "stage: not reached");
        }
    }

    #[test]
    fn hs2_9ggnqq_the_probe_times_the_first_delivery_of_its_marker() {
        let outcome = round_trip(
            Duration::from_secs(10),
            Duration::from_millis(50),
            fake(Duration::ZERO),
        );
        let Outcome::Delivered(took) = outcome else {
            panic!("expected a delivery, got {outcome:?}");
        };
        assert!(took < Duration::from_secs(10));
    }

    #[test]
    fn hs2_9ggnqq_the_probe_rewrites_its_marker_until_a_late_stream_reports_it() {
        // The first write comes before the stream's start, so only a rewrite is reported.
        let late = Duration::from_millis(300);
        let outcome = round_trip(
            Duration::from_secs(10),
            Duration::from_millis(50),
            fake(late),
        );
        assert!(
            matches!(outcome, Outcome::Delivered(took) if took >= late),
            "{outcome:?}"
        );
    }

    #[test]
    fn hs2_9ggnqq_a_stream_that_never_reports_the_marker_is_silent_at_the_cap() {
        let cap = Duration::from_millis(400);
        let started = Instant::now();
        let outcome = round_trip(cap, Duration::from_millis(50), |dir, events| {
            // Reports only other paths.
            let other = dir.join("other");
            std::thread::spawn(move || {
                while events.send(vec![other.clone()]).is_ok() {
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            Ok(())
        });
        assert!(
            matches!(outcome, Outcome::Silent(waited) if waited >= cap),
            "{outcome:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            verdict(&outcome, cap)
                .unwrap_err()
                .starts_with("fseventsd saturated: no delivery")
        );
    }

    #[test]
    fn hs2_9ggnqq_a_stream_that_cannot_start_is_reported() {
        let outcome = round_trip::<()>(
            Duration::from_secs(10),
            Duration::from_millis(50),
            |_, _| Err("registration refused".into()),
        );
        assert_eq!(outcome, Outcome::StartFailed("registration refused".into()));
    }

    #[test]
    fn hs2_9ggnqq_a_start_held_up_past_the_cap_is_silent() {
        let cap = Duration::from_millis(300);
        let outcome = round_trip::<()>(cap, Duration::from_millis(50), |_, events| {
            std::thread::sleep(Duration::from_secs(2));
            drop(events);
            Ok(())
        });
        assert!(matches!(outcome, Outcome::Silent(_)), "{outcome:?}");
    }
}
