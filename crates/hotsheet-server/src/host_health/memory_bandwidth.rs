//! Measured host DRAM bandwidth (HS2-Z6M1W2), macOS on Apple silicon only.
//!
//! The reader sums the cumulative `DCS RD` and `DCS WR` byte counters of every memory-controller
//! driver in the IOReport `AMC Stats` / `Perf Counters` group. The channels carry the `B` unit
//! label, and a synthetic load on an M5 Pro reconciled to them: a 32 GiB sequential read added
//! about 37 GB to `DCS RD` above the idle rate, and an 8 GiB fill added about 9.3 GB to `DCS WR`.
//! The library is private, so it is opened at run time: a Mac without it, or without the group
//! (Intel Macs), reports `unsupported` instead of failing to start. The counters cover every
//! requester at the controllers, so the frame publishes the host total and its read/write split
//! only; per-requester (CPU/GPU/media) attribution is not verified and is not published.
//! Linux and Windows have no verified reader and report `unsupported` (HS2-Z6M1W2 follow-up).

use super::source::Probe;
use serde::Serialize;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MemoryBandwidthStatus {
    /// No verified reader on this host.
    Unsupported,
    /// The reader failed, the counters reset, or the controller set changed this tick.
    Unavailable,
    /// The first sample: a rate needs two.
    WarmingUp,
    Ready,
}

/// What the counters cover, so the client can label it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MemoryBandwidthScope {
    /// Every memory controller of the host, all requesters together.
    AllMemoryControllers,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct MemoryBandwidthReadings {
    pub(super) status: MemoryBandwidthStatus,
    pub(super) scope: Option<MemoryBandwidthScope>,
    pub(super) read_bytes_per_second: Option<f64>,
    pub(super) write_bytes_per_second: Option<f64>,
    pub(super) total_bytes_per_second: Option<f64>,
}

impl MemoryBandwidthReadings {
    const fn of(status: MemoryBandwidthStatus) -> Self {
        Self {
            status,
            scope: None,
            read_bytes_per_second: None,
            write_bytes_per_second: None,
            total_bytes_per_second: None,
        }
    }

    pub(super) const fn unsupported() -> Self {
        Self::of(MemoryBandwidthStatus::Unsupported)
    }
}

/// Cumulative controller byte counters, summed over `channels` controller channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Totals {
    pub(super) read_bytes: u64,
    pub(super) write_bytes: u64,
    pub(super) channels: usize,
}

/// Turns successive cumulative totals into rates. Any gap (a failed read, a counter that went
/// backwards, a changed controller set or no elapsed time) publishes `unavailable` and restarts
/// from the new totals; it never publishes a guessed or zero rate.
#[derive(Debug, Default)]
pub(super) struct Rates {
    previous: Option<(Instant, Totals)>,
}

impl Rates {
    pub(super) fn advance(
        &mut self,
        now: Instant,
        probe: Probe<Totals>,
    ) -> MemoryBandwidthReadings {
        let current = match probe {
            Probe::Unsupported => {
                self.previous = None;
                return MemoryBandwidthReadings::unsupported();
            }
            Probe::Unavailable => {
                self.previous = None;
                return MemoryBandwidthReadings::of(MemoryBandwidthStatus::Unavailable);
            }
            Probe::Value(current) => current,
        };
        let Some((then, before)) = self.previous.replace((now, current)) else {
            return MemoryBandwidthReadings::of(MemoryBandwidthStatus::WarmingUp);
        };
        let seconds = now.saturating_duration_since(then).as_secs_f64();
        let deltas = (before.channels == current.channels && seconds > 0.0)
            .then(|| {
                Some((
                    current.read_bytes.checked_sub(before.read_bytes)?,
                    current.write_bytes.checked_sub(before.write_bytes)?,
                ))
            })
            .flatten();
        let Some((read, write)) = deltas else {
            return MemoryBandwidthReadings::of(MemoryBandwidthStatus::Unavailable);
        };
        let read = read as f64 / seconds;
        let write = write as f64 / seconds;
        MemoryBandwidthReadings {
            status: MemoryBandwidthStatus::Ready,
            scope: Some(MemoryBandwidthScope::AllMemoryControllers),
            read_bytes_per_second: Some(read),
            write_bytes_per_second: Some(write),
            total_bytes_per_second: Some(read + write),
        }
    }
}

/// The per-tick reader the live hardware loop owns between ticks.
#[derive(Default)]
pub(super) struct MemoryBandwidthSampler {
    rates: Rates,
    #[cfg(target_os = "macos")]
    reader: macos::Reader,
}

impl MemoryBandwidthSampler {
    pub(super) fn sample(&mut self, now: Instant) -> MemoryBandwidthReadings {
        #[cfg(target_os = "macos")]
        let probe = self.reader.totals();
        #[cfg(not(target_os = "macos"))]
        let probe = Probe::Unsupported;
        self.rates.advance(now, probe)
    }
}

/// Which channels count: exactly the controller-level read and write byte counters.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))] // HS2-Z6M1W2: only macOS reads IOReport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Read,
    Write,
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))] // HS2-Z6M1W2: only macOS reads IOReport.
fn channel(name: &str, unit: &str) -> Option<Channel> {
    if unit != "B" {
        return None;
    }
    match name {
        "DCS RD" => Some(Channel::Read),
        "DCS WR" => Some(Channel::Write),
        _ => None,
    }
}

/// Sum the matching channels' cumulative values. No read or no write channel, a negative
/// value or an overflowing sum is not a reading.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))] // HS2-Z6M1W2: only macOS reads IOReport.
fn totals<'a>(channels: impl IntoIterator<Item = (&'a str, &'a str, i64)>) -> Probe<Totals> {
    let (mut reads, mut writes) = (0_usize, 0_usize);
    let mut sum = Totals {
        read_bytes: 0,
        write_bytes: 0,
        channels: 0,
    };
    for (name, unit, value) in channels {
        let Some(kind) = channel(name, unit) else {
            continue;
        };
        let Ok(value) = u64::try_from(value) else {
            return Probe::Unavailable;
        };
        let (count, total) = match kind {
            Channel::Read => (&mut reads, &mut sum.read_bytes),
            Channel::Write => (&mut writes, &mut sum.write_bytes),
        };
        *count += 1;
        let Some(next) = total.checked_add(value) else {
            return Probe::Unavailable;
        };
        *total = next;
    }
    if reads == 0 || reads != writes {
        return Probe::Unavailable;
    }
    sum.channels = reads;
    Probe::Value(sum)
}

#[cfg(target_os = "macos")]
mod macos {
    //! IOReport through `dlopen`: the library is private and may be absent.

    use super::{Probe, Totals, totals};
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use std::ffi::{CStr, c_void};
    use std::ptr;

    type CopyChannelsInGroup =
        unsafe extern "C" fn(CFStringRef, CFStringRef, u64, u64, u64) -> CFDictionaryRef;
    type CreateSubscription = unsafe extern "C" fn(
        *const c_void,
        CFMutableDictionaryRef,
        *mut CFMutableDictionaryRef,
        u64,
        CFTypeRef,
    ) -> CFTypeRef;
    type CreateSamples =
        unsafe extern "C" fn(CFTypeRef, CFMutableDictionaryRef, CFTypeRef) -> CFDictionaryRef;
    type ChannelString = unsafe extern "C" fn(CFDictionaryRef) -> CFStringRef;
    type IntegerValue = unsafe extern "C" fn(CFDictionaryRef, i32) -> i64;
    type ChannelFormat = unsafe extern "C" fn(CFDictionaryRef) -> i32;

    /// IOReport's simple (single integer) channel format.
    const SIMPLE_FORMAT: i32 = 1;

    struct Api {
        copy_channels: CopyChannelsInGroup,
        create_subscription: CreateSubscription,
        create_samples: CreateSamples,
        channel_name: ChannelString,
        unit_label: ChannelString,
        integer_value: IntegerValue,
        format: ChannelFormat,
    }

    impl Api {
        fn load() -> Option<Self> {
            const PATH: &CStr = c"/usr/lib/libIOReport.dylib";
            // SAFETY: a constant, NUL-terminated path; the handle is never closed, so the
            // resolved functions stay valid for the process.
            let handle = unsafe { libc::dlopen(PATH.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if handle.is_null() {
                return None;
            }
            let symbol = |name: &CStr| {
                // SAFETY: a live handle and a NUL-terminated symbol name.
                let found = unsafe { libc::dlsym(handle, name.as_ptr()) };
                (!found.is_null()).then_some(found)
            };
            // SAFETY: each symbol is the IOReport function of the declared signature, as used by
            // the system's own tools; a missing one leaves the reader unsupported.
            unsafe {
                Some(Self {
                    copy_channels: std::mem::transmute::<*mut c_void, CopyChannelsInGroup>(symbol(
                        c"IOReportCopyChannelsInGroup",
                    )?),
                    create_subscription: std::mem::transmute::<*mut c_void, CreateSubscription>(
                        symbol(c"IOReportCreateSubscription")?,
                    ),
                    create_samples: std::mem::transmute::<*mut c_void, CreateSamples>(symbol(
                        c"IOReportCreateSamples",
                    )?),
                    channel_name: std::mem::transmute::<*mut c_void, ChannelString>(symbol(
                        c"IOReportChannelGetChannelName",
                    )?),
                    unit_label: std::mem::transmute::<*mut c_void, ChannelString>(symbol(
                        c"IOReportChannelGetUnitLabel",
                    )?),
                    integer_value: std::mem::transmute::<*mut c_void, IntegerValue>(symbol(
                        c"IOReportSimpleGetIntegerValue",
                    )?),
                    format: std::mem::transmute::<*mut c_void, ChannelFormat>(symbol(
                        c"IOReportChannelGetFormat",
                    )?),
                })
            }
        }
    }

    /// An open subscription to the controller counters.
    struct Subscription {
        api: Api,
        /// The opaque subscription object (a CF type).
        handle: CFType,
        /// The subscribed channel dictionary the samples are taken over.
        channels: CFDictionary,
    }

    // SAFETY: the subscription is only used by the one sampling task that owns the reader, one
    // tick at a time; the CF objects are not shared.
    unsafe impl Send for Subscription {}

    #[derive(Default)]
    enum State {
        #[default]
        Closed,
        Open(Subscription),
        Unsupported,
    }

    #[derive(Default)]
    pub(super) struct Reader(State);

    fn owned_string(raw: CFStringRef) -> String {
        if raw.is_null() {
            return String::new();
        }
        // SAFETY: IOReport's channel getters return a non-owned string valid while the channel is.
        unsafe { CFString::wrap_under_get_rule(raw) }.to_string()
    }

    impl Reader {
        fn open() -> State {
            let Some(api) = Api::load() else {
                return State::Unsupported;
            };
            let group = CFString::from_static_string("AMC Stats");
            let subgroup = CFString::from_static_string("Perf Counters");
            // SAFETY: valid CF strings; the copy rule hands over the returned dictionary.
            let raw = unsafe {
                (api.copy_channels)(
                    group.as_concrete_TypeRef(),
                    subgroup.as_concrete_TypeRef(),
                    0,
                    0,
                    0,
                )
            };
            if raw.is_null() {
                return State::Unsupported;
            }
            // SAFETY: a non-null dictionary owned under the create rule.
            let available = unsafe { CFDictionary::<CFType, CFType>::wrap_under_create_rule(raw) };
            if available.is_empty() {
                return State::Unsupported;
            }
            let mut subscribed: CFMutableDictionaryRef = ptr::null_mut();
            // SAFETY: a mutable copy of the channel dictionary is what IOReport expects; it fills
            // `subscribed` with a dictionary owned by the caller.
            let handle = unsafe {
                let wanted = core_foundation::dictionary::CFDictionaryCreateMutableCopy(
                    ptr::null(),
                    0,
                    available.as_concrete_TypeRef(),
                );
                let handle =
                    (api.create_subscription)(ptr::null(), wanted, &mut subscribed, 0, ptr::null());
                core_foundation::base::CFRelease(wanted.cast());
                handle
            };
            if handle.is_null() || subscribed.is_null() {
                // The group exists but this process may not sample it now (a sandbox, for
                // example): try again next tick.
                return State::Closed;
            }
            // SAFETY: both objects are owned under the create rule.
            let (handle, channels) = unsafe {
                (
                    CFType::wrap_under_create_rule(handle),
                    CFDictionary::wrap_under_create_rule(subscribed.cast_const()),
                )
            };
            State::Open(Subscription {
                api,
                handle,
                channels,
            })
        }

        pub(super) fn totals(&mut self) -> Probe<Totals> {
            if matches!(self.0, State::Closed) {
                self.0 = Self::open();
            }
            let subscription = match &self.0 {
                State::Open(subscription) => subscription,
                State::Unsupported => return Probe::Unsupported,
                State::Closed => return Probe::Unavailable,
            };
            let api = &subscription.api;
            // SAFETY: a live subscription and its channel dictionary; the result is owned.
            let raw = unsafe {
                (api.create_samples)(
                    subscription.handle.as_CFTypeRef(),
                    subscription.channels.as_concrete_TypeRef().cast_mut(),
                    ptr::null(),
                )
            };
            if raw.is_null() {
                self.0 = State::Closed;
                return Probe::Unavailable;
            }
            // SAFETY: a non-null dictionary owned under the create rule.
            let samples = unsafe { CFDictionary::<CFString, CFType>::wrap_under_create_rule(raw) };
            let key = CFString::from_static_string("IOReportChannels");
            let Some(list) = samples
                .find(&key)
                .and_then(|value| value.downcast::<CFArray>())
            else {
                return Probe::Unavailable;
            };
            let channels: Vec<(String, String, i64)> = list
                .iter()
                .filter_map(|item| {
                    let channel = (*item).cast::<core_foundation::dictionary::__CFDictionary>();
                    // SAFETY: each array item is a channel dictionary alive as long as `samples`.
                    unsafe {
                        ((api.format)(channel) == SIMPLE_FORMAT).then(|| {
                            (
                                owned_string((api.channel_name)(channel)),
                                owned_string((api.unit_label)(channel)),
                                (api.integer_value)(channel, 0),
                            )
                        })
                    }
                })
                .collect();
            totals(
                channels
                    .iter()
                    .map(|(name, unit, value)| (name.as_str(), unit.as_str(), *value)),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn totals_of(read_bytes: u64, write_bytes: u64) -> Probe<Totals> {
        Probe::Value(Totals {
            read_bytes,
            write_bytes,
            channels: 1,
        })
    }

    #[test]
    fn hs2_z6m1w2_sums_only_controller_byte_channels() {
        let sampled = totals([
            ("DCS RD", "B", 300),
            ("DCS WR", "B", 100),
            ("DCS", "B", 400),
            ("PCPU0 DCS RD", "B", 50),
            ("DCS CAS", "", 7),
            ("DCS RD", "B", 30),
            ("DCS WR", "B", 10),
        ]);
        assert_eq!(
            sampled,
            Probe::Value(Totals {
                read_bytes: 330,
                write_bytes: 110,
                channels: 2,
            })
        );
    }

    #[test]
    fn hs2_z6m1w2_rejects_incomplete_negative_unitless_and_overflowing_counters() {
        assert_eq!(totals([]), Probe::Unavailable);
        assert_eq!(totals([("DCS RD", "B", 1)]), Probe::Unavailable);
        assert_eq!(
            totals([("DCS RD", "", 1), ("DCS WR", "", 1)]),
            Probe::Unavailable
        );
        assert_eq!(
            totals([("DCS RD", "B", -1), ("DCS WR", "B", 1)]),
            Probe::Unavailable
        );
        assert_eq!(
            totals([
                ("DCS RD", "B", i64::MAX),
                ("DCS RD", "B", i64::MAX),
                ("DCS RD", "B", i64::MAX),
                ("DCS WR", "B", 0),
                ("DCS WR", "B", 0),
                ("DCS WR", "B", 0),
            ]),
            Probe::Unavailable
        );
    }

    #[test]
    fn hs2_z6m1w2_rates_warm_up_then_measure_and_keep_a_real_zero() {
        let mut rates = Rates::default();
        let start = Instant::now();
        assert_eq!(
            rates.advance(start, totals_of(1_000, 500)).status,
            MemoryBandwidthStatus::WarmingUp
        );
        let ready = rates.advance(start + Duration::from_secs(2), totals_of(9_000, 2_500));
        assert_eq!(ready.status, MemoryBandwidthStatus::Ready);
        assert_eq!(
            ready.scope,
            Some(MemoryBandwidthScope::AllMemoryControllers)
        );
        assert_eq!(ready.read_bytes_per_second, Some(4_000.0));
        assert_eq!(ready.write_bytes_per_second, Some(1_000.0));
        assert_eq!(ready.total_bytes_per_second, Some(5_000.0));
        let idle = rates.advance(start + Duration::from_secs(4), totals_of(9_000, 2_500));
        assert_eq!(idle.status, MemoryBandwidthStatus::Ready);
        assert_eq!(idle.total_bytes_per_second, Some(0.0));
    }

    #[test]
    fn hs2_z6m1w2_reset_lost_access_and_changed_controllers_are_unavailable_then_recover() {
        let mut rates = Rates::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        rates.advance(at(0), totals_of(1_000, 1_000));
        // A counter that goes backwards (a reset) is not a negative or zero rate.
        let reset = rates.advance(at(2), totals_of(10, 1_200));
        assert_eq!(reset.status, MemoryBandwidthStatus::Unavailable);
        assert_eq!(reset.total_bytes_per_second, None);
        assert_eq!(
            rates
                .advance(at(4), totals_of(210, 1_400))
                .total_bytes_per_second,
            Some(200.0)
        );
        // Lost access drops the baseline, so the next reading warms up again.
        assert_eq!(
            rates.advance(at(6), Probe::Unavailable).status,
            MemoryBandwidthStatus::Unavailable
        );
        assert_eq!(
            rates.advance(at(8), totals_of(500, 1_500)).status,
            MemoryBandwidthStatus::WarmingUp
        );
        // A controller that disappears changes the sum's meaning.
        let missing = rates.advance(
            at(10),
            Probe::Value(Totals {
                read_bytes: 600,
                write_bytes: 1_600,
                channels: 2,
            }),
        );
        assert_eq!(missing.status, MemoryBandwidthStatus::Unavailable);
        // No elapsed time gives no rate.
        let same = rates.advance(
            at(10),
            Probe::Value(Totals {
                read_bytes: 700,
                write_bytes: 1_700,
                channels: 2,
            }),
        );
        assert_eq!(same.status, MemoryBandwidthStatus::Unavailable);
        assert_eq!(
            rates.advance(at(12), Probe::Unsupported),
            MemoryBandwidthReadings::unsupported()
        );
    }

    #[test]
    fn hs2_z6m1w2_serializes_unsupported_without_values() {
        assert_eq!(
            serde_json::to_value(MemoryBandwidthReadings::unsupported()).unwrap(),
            serde_json::json!({
                "status": "unsupported",
                "scope": null,
                "read_bytes_per_second": null,
                "write_bytes_per_second": null,
                "total_bytes_per_second": null,
            })
        );
    }

    /// The live reader on the build host: an Apple silicon Mac whose process may sample the
    /// controllers reads cumulative totals; elsewhere it reports `unsupported` or `unavailable`,
    /// never a value.
    #[test]
    fn hs2_z6m1w2_live_reader_reports_a_reading_or_a_status() {
        let mut sampler = MemoryBandwidthSampler::default();
        let start = Instant::now();
        let first = sampler.sample(start);
        let second = sampler.sample(start + Duration::from_millis(50));
        for reading in [&first, &second] {
            if reading.status != MemoryBandwidthStatus::Ready {
                assert_eq!(reading.total_bytes_per_second, None);
            }
        }
        if cfg!(not(target_os = "macos")) {
            assert_eq!(second, MemoryBandwidthReadings::unsupported());
        }
    }
}
