//! One demand-driven long poll for disk, network, GPU and memory-bandwidth readings of the selected host.
//! The sampled values stay off the change stream and the fast sampler goes idle when the
//! sidebar closes. Sources do not open sessions or request elevated OS instrumentation.
//!
//! HS2-5K3XFW: the `host` channel's [`HOST_HARDWARE_TOPIC`] carries the newest frame as its latest
//! value. A channel client following it starts the sampler and keeps it running, like a long poll
//! within its idle window.

use super::{gpu, io, memory_bandwidth};
use crate::AppState;
use hotsheet_sync::LockExt;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const INTERVAL: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_secs(15);
const POLL_DEFAULT_MS: u64 = 10_000;
const POLL_MAX_MS: u64 = 25_000;
/// The `host` channel topic whose latest value is the newest hardware frame (HS2-5K3XFW).
pub(crate) const HOST_HARDWARE_TOPIC: &str = "host_hardware";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum HardwareStatus {
    Unsupported,
    Starting,
    Live,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
struct HardwareReadings {
    #[serde(flatten)]
    io: io::IoReadings,
    gpu: gpu::GpuReadings,
    /// Measured host DRAM traffic (HS2-Z6M1W2).
    memory_bandwidth: memory_bandwidth::MemoryBandwidthReadings,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct HardwareFrame {
    seq: u64,
    status: HardwareStatus,
    sampled_at: Option<String>,
    interval_ms: u64,
    readings: Option<HardwareReadings>,
}

#[derive(Debug)]
struct Interest {
    last_request: Option<Instant>,
    running: bool,
    /// How long the sampler keeps going after the last long-poll request.
    idle: Duration,
}

impl Default for Interest {
    fn default() -> Self {
        Self {
            last_request: None,
            running: false,
            idle: IDLE,
        }
    }
}

#[derive(Debug)]
pub(crate) struct LiveHardware {
    frame: watch::Sender<HardwareFrame>,
    interest: Mutex<Interest>,
    enabled: AtomicBool,
    /// Tests sample instantly instead of reading the host's counters.
    synthetic: AtomicBool,
}

impl Default for LiveHardware {
    fn default() -> Self {
        Self {
            frame: watch::Sender::new(HardwareFrame {
                seq: 0,
                status: HardwareStatus::Unsupported,
                sampled_at: None,
                interval_ms: INTERVAL.as_millis() as u64,
                readings: Some(HardwareReadings {
                    io: io::IoReadings::unsupported(),
                    gpu: gpu::unsupported(),
                    memory_bandwidth: memory_bandwidth::MemoryBandwidthReadings::unsupported(),
                }),
            }),
            interest: Mutex::default(),
            enabled: AtomicBool::new(false),
            synthetic: AtomicBool::new(false),
        }
    }
}

impl LiveHardware {
    pub(crate) fn enable(&self) {
        self.enabled
            .store(cfg!(target_os = "macos"), Ordering::Release);
    }

    fn request(&self, now: Instant) -> bool {
        self.interest.with_lock(|interest| {
            interest.last_request = Some(now);
            self.start_locked(interest)
        })
    }

    /// Mark the sampler running for a channel follower; true when the caller must spawn it.
    fn follow(&self) -> bool {
        self.interest
            .with_lock(|interest| self.start_locked(interest))
    }

    fn start_locked(&self, interest: &mut Interest) -> bool {
        if interest.running {
            return false;
        }
        interest.running = true;
        self.publish(HardwareStatus::Starting, None);
        true
    }

    /// Stop unless a long poll asked within the idle window or `followed()` says a channel client
    /// follows the topic. `followed` runs under the interest lock, so a follower that arrives
    /// while the sampler stops either keeps it or finds it stopped and starts a new one.
    fn idle(&self, now: Instant, followed: impl FnOnce() -> bool) -> bool {
        self.interest.with_lock(|interest| {
            if interest
                .last_request
                .is_some_and(|last| now.saturating_duration_since(last) < interest.idle)
                || followed()
            {
                return false;
            }
            interest.running = false;
            true
        })
    }

    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        self.interest.with_lock(|interest| interest.running)
    }

    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// Enable sampling with synthetic readings and a short idle window, for tests.
    #[cfg(test)]
    pub(crate) fn set_test_sampling(&self, idle: Duration) {
        self.synthetic.store(true, Ordering::Release);
        self.enabled.store(true, Ordering::Release);
        self.interest.with_lock(|interest| interest.idle = idle);
    }

    fn publish(&self, status: HardwareStatus, readings: Option<HardwareReadings>) {
        let sampled_at = readings
            .as_ref()
            .and_then(|_| super::rfc3339(crate::client_drive::now_ms()));
        self.frame.send_modify(|frame| {
            frame.seq += 1;
            frame.status = status;
            frame.sampled_at = sampled_at;
            frame.readings = readings;
        });
    }
}

/// The counter state carried between ticks.
#[derive(Default)]
struct Samplers {
    io: io::IoSampler,
    memory_bandwidth: memory_bandwidth::MemoryBandwidthSampler,
}

/// Whether a `host` channel client follows [`HOST_HARDWARE_TOPIC`].
fn followed(state: &AppState) -> bool {
    state
        .realtime()
        .wanted(crate::realtime::ChannelName::Host, HOST_HARDWARE_TOPIC)
}

/// Publish the current frame as the topic's latest value if it is newer than the last one.
fn mirror_frame(state: &AppState, mirrored: &mut Option<u64>) {
    let frame = state.host_health.live_hardware.frame.borrow().clone();
    if *mirrored == Some(frame.seq) {
        return;
    }
    *mirrored = Some(frame.seq);
    match serde_json::to_value(&frame) {
        Ok(value) => {
            state.realtime().publish_latest(
                crate::realtime::ChannelName::Host,
                HOST_HARDWARE_TOPIC,
                value,
            );
        }
        Err(error) => tracing::warn!(%error, "a hardware frame could not be published"),
    }
}

/// Start the sampler whenever a `host` channel client starts following [`HOST_HARDWARE_TOPIC`]
/// (HS2-5K3XFW). It waits on the channel's demand changes; nothing polls. A host that cannot
/// sample gives a new follower its `unsupported` frame once.
pub(crate) fn follow_channel_demand(state: AppState) {
    tokio::spawn(async move {
        let mut demand = state
            .realtime()
            .subscribe_demand(crate::realtime::ChannelName::Host);
        let mut mirrored = None;
        loop {
            if followed(&state) {
                let live = &state.host_health.live_hardware;
                if !live.enabled() {
                    mirror_frame(&state, &mut mirrored);
                } else if live.follow() {
                    tokio::spawn(run(state.clone()));
                }
            }
            tokio::select! {
                changed = demand.changed() => if changed.is_err() { return },
                () = state.stopping() => return,
            }
        }
    });
}

async fn run(state: AppState) {
    let live = &state.host_health.live_hardware;
    let mut samplers = Samplers::default();
    let mut mirrored = None;
    loop {
        mirror_frame(&state, &mut mirrored);
        if live.idle(Instant::now(), || followed(&state)) {
            return;
        }
        let synthetic = live.synthetic.load(Ordering::Acquire);
        let result = tokio::task::spawn_blocking(move || {
            if synthetic {
                return (
                    samplers,
                    HardwareReadings {
                        io: io::IoReadings::unsupported(),
                        gpu: gpu::unsupported(),
                        memory_bandwidth: memory_bandwidth::MemoryBandwidthReadings::unsupported(),
                    },
                );
            }
            let io = samplers.io.sample(Instant::now());
            let gpu = gpu::sample();
            let memory_bandwidth = samplers.memory_bandwidth.sample(Instant::now());
            (
                samplers,
                HardwareReadings {
                    io,
                    gpu,
                    memory_bandwidth,
                },
            )
        })
        .await;
        samplers = match result {
            Ok((samplers, readings)) => {
                live.publish(HardwareStatus::Live, Some(readings));
                samplers
            }
            Err(_) => {
                live.publish(HardwareStatus::Unavailable, None);
                Samplers::default()
            }
        };
        mirror_frame(&state, &mut mirrored);
        tokio::select! {
            () = tokio::time::sleep(INTERVAL) => {}
            () = state.stopping() => {
                live.interest.with_lock(|interest| interest.running = false);
                return;
            }
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct HardwareParams {
    after: Option<u64>,
    timeout_ms: Option<u64>,
}

pub(crate) async fn get_live_hardware(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Query(params): axum::extract::Query<HardwareParams>,
) -> axum::Json<HardwareFrame> {
    let live = &state.host_health.live_hardware;
    if !live.enabled() {
        return axum::Json(live.frame.borrow().clone());
    }
    if live.request(Instant::now()) {
        tokio::spawn(run(state.clone()));
    }
    let mut receiver = live.frame.subscribe();
    let current = receiver.borrow().seq;
    if let Some(after) = params.after.filter(|after| *after == current) {
        let timeout = Duration::from_millis(
            params
                .timeout_ms
                .unwrap_or(POLL_DEFAULT_MS)
                .min(POLL_MAX_MS),
        );
        // HS2-7FRKK0: a new frame, timeout or closed watch all lead to the current frame.
        let _ = tokio::time::timeout(timeout, receiver.wait_for(|frame| frame.seq > after)).await;
    }
    let frame = receiver.borrow().clone();
    axum::Json(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_once_between_requests_and_resets_the_frame_after_idle() {
        let live = LiveHardware::default();
        let now = Instant::now();
        assert_eq!(live.frame.borrow().status, HardwareStatus::Unsupported);
        assert!(live.request(now));
        assert_eq!(live.frame.borrow().status, HardwareStatus::Starting);
        assert!(!live.request(now + IDLE / 2));
        assert!(!live.idle(now + IDLE, || false));
        live.publish(HardwareStatus::Unavailable, None);
        // HS2-5K3XFW: a channel follower keeps it past the long poll's idle window.
        assert!(!live.idle(now + IDLE * 2, || true));
        assert!(!live.follow(), "a running sampler is not started twice");
        assert!(live.idle(now + IDLE * 2, || false));
        assert!(live.request(now + IDLE * 2));
        let frame = live.frame.borrow();
        assert_eq!(frame.status, HardwareStatus::Starting);
        assert!(frame.readings.is_none());
        assert_eq!(frame.seq, 3);
    }
}
