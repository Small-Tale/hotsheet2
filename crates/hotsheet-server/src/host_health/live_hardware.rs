//! One demand-driven long poll for disk, network, GPU and memory-bandwidth readings of the selected host.
//! The sampled values stay off the change stream and the fast sampler goes idle when the
//! sidebar closes. Sources do not open sessions or request elevated OS instrumentation.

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

#[derive(Debug, Default)]
struct Interest {
    last_request: Option<Instant>,
    running: bool,
}

#[derive(Debug)]
pub(crate) struct LiveHardware {
    frame: watch::Sender<HardwareFrame>,
    interest: Mutex<Interest>,
    enabled: AtomicBool,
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
            if interest.running {
                return false;
            }
            interest.running = true;
            self.publish(HardwareStatus::Starting, None);
            true
        })
    }

    fn idle(&self, now: Instant) -> bool {
        self.interest.with_lock(|interest| {
            if interest
                .last_request
                .is_some_and(|last| now.saturating_duration_since(last) < IDLE)
            {
                return false;
            }
            interest.running = false;
            true
        })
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

async fn run(state: AppState) {
    let live = &state.host_health.live_hardware;
    let mut samplers = Samplers::default();
    loop {
        if live.idle(Instant::now()) {
            return;
        }
        let result = tokio::task::spawn_blocking(move || {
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
    if !live.enabled.load(Ordering::Acquire) {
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
        assert!(!live.idle(now + IDLE));
        live.publish(HardwareStatus::Unavailable, None);
        assert!(live.idle(now + IDLE * 2));
        assert!(live.request(now + IDLE * 2));
        let frame = live.frame.borrow();
        assert_eq!(frame.status, HardwareStatus::Starting);
        assert!(frame.readings.is_none());
        assert_eq!(frame.seq, 3);
    }
}
