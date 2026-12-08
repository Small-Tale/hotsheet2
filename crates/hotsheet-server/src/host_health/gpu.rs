//! Driver-reported GPU device activity (HS2-TZBFQN).
//!
//! The macOS IOAccelerator counter has a driver-defined sampling window. Do
//! not treat it as a normalized hardware capacity or sum it across devices.
//!
//! Each device also says whether it has dedicated VRAM and how much is used (HS2-5KN88Q). A
//! device that shares system memory says so, and one whose driver reports neither is
//! `unsupported`: VRAM is never guessed.

#[cfg(any(target_os = "macos", test))]
use super::source::Probe;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GpuStatus {
    Unsupported,
    #[cfg(any(target_os = "macos", test))]
    Unavailable,
    #[cfg(any(target_os = "macos", test))]
    Ready,
}

/// Whether a GPU has its own memory (HS2-5KN88Q).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))] // HS2-5KN88Q: only macOS lists GPU devices.
pub(super) enum VramState {
    /// Dedicated VRAM with used and total bytes.
    Dedicated,
    /// The GPU uses system memory (Apple silicon, integrated graphics).
    Shared,
    /// The driver reports no memory reading.
    Unsupported,
}

/// A GPU's memory reading; the byte counts are present only for dedicated VRAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct GpuVram {
    pub(super) state: VramState,
    pub(super) used_bytes: Option<u64>,
    pub(super) total_bytes: Option<u64>,
}

#[cfg(any(target_os = "macos", test))]
impl GpuVram {
    const fn of(state: VramState) -> Self {
        Self {
            state,
            used_bytes: None,
            total_bytes: None,
        }
    }

    /// Classify a driver's statistics: used and free VRAM bytes give dedicated memory; a
    /// system-memory reading without them means the GPU shares system RAM. Negative or
    /// overflowing counts are not a reading.
    fn classify(used: Option<i64>, free: Option<i64>, system_in_use: bool) -> Self {
        let bytes = |value: Option<i64>| value.and_then(|value| u64::try_from(value).ok());
        match (bytes(used), bytes(free)) {
            (Some(used), Some(free)) => match used.checked_add(free) {
                Some(total) if total > 0 => Self {
                    state: VramState::Dedicated,
                    used_bytes: Some(used),
                    total_bytes: Some(total),
                },
                _ => Self::of(VramState::Unsupported),
            },
            _ if system_in_use => Self::of(VramState::Shared),
            _ => Self::of(VramState::Unsupported),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GpuDevice {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) percent: Option<u8>,
    pub(super) vram: GpuVram,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GpuReadings {
    pub(super) status: GpuStatus,
    pub(super) summary_percent: Option<u8>,
    pub(super) devices: Vec<GpuDevice>,
}

pub(super) fn unsupported() -> GpuReadings {
    GpuReadings {
        status: GpuStatus::Unsupported,
        summary_percent: None,
        devices: Vec::new(),
    }
}

#[cfg(any(target_os = "macos", test))]
fn unavailable() -> GpuReadings {
    GpuReadings {
        status: GpuStatus::Unavailable,
        ..unsupported()
    }
}

/// One accelerator: its registry id, its model name when the driver reports one, its percent,
/// and its memory.
#[cfg(any(target_os = "macos", test))]
type GpuSample = (u64, Option<String>, Probe<u8>, GpuVram);

/// A registry `model` value as display text: a string, or C bytes as Intel Macs' PCI
/// display devices store it. Blank or undecodable values give no name.
#[cfg(any(target_os = "macos", test))]
fn model_name(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw.split(|byte| *byte == 0).next()?)
        .ok()?
        .trim();
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

#[cfg(any(target_os = "macos", test))]
fn readings(mut samples: Vec<GpuSample>) -> GpuReadings {
    samples.sort_unstable_by_key(|(id, ..)| *id);
    if samples.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return unavailable();
    }
    let status = if samples
        .iter()
        .any(|(_, _, probe, _)| matches!(probe, Probe::Value(_)))
    {
        GpuStatus::Ready
    } else if samples
        .iter()
        .any(|(_, _, probe, _)| matches!(probe, Probe::Unavailable))
    {
        GpuStatus::Unavailable
    } else {
        return unsupported();
    };
    let single = match samples.as_slice() {
        [(_, _, Probe::Value(percent), _)] => Some(*percent),
        _ => None,
    };
    let devices = samples
        .into_iter()
        .enumerate()
        .map(|(index, (id, model, probe, vram))| GpuDevice {
            id: format!("ioreg-{id:016x}"),
            // HS2-AYR4RY: the driver's model name, or a numbered label when it gives none.
            name: model.unwrap_or_else(|| format!("GPU {}", index + 1)),
            percent: match probe {
                Probe::Value(percent) => Some(percent),
                Probe::Unsupported | Probe::Unavailable => None,
            },
            vram,
        })
        .collect();
    GpuReadings {
        status,
        summary_percent: single,
        devices,
    }
}

pub(super) fn sample() -> GpuReadings {
    #[cfg(target_os = "macos")]
    {
        macos::sample_devices().map_or_else(unavailable, readings)
    }
    #[cfg(not(target_os = "macos"))]
    {
        unsupported()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::super::iokit::{self, IoObject, property};
    use super::{GpuSample, GpuVram, Probe, model_name};
    use core_foundation::base::CFType;
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;

    fn percent(properties: &CFDictionary, statistics: &CFString, busy: &CFString) -> Probe<u8> {
        let Some(statistics) = property(properties, statistics) else {
            return Probe::Unsupported;
        };
        let Some(statistics) = statistics.downcast_into::<CFDictionary>() else {
            return Probe::Unavailable;
        };
        let Some(busy) = property(&statistics, busy) else {
            return Probe::Unsupported;
        };
        busy.downcast_into::<CFNumber>()
            .and_then(|value| value.to_i64())
            .filter(|value| (0..=100).contains(value))
            .map_or(Probe::Unavailable, |value| Probe::Value(value as u8))
    }

    /// The device's memory from its `PerformanceStatistics` (HS2-5KN88Q). Discrete Mac drivers
    /// publish `vramUsedBytes` and `vramFreeBytes`; Apple silicon and integrated graphics publish
    /// `In use system memory` instead.
    fn vram(properties: &CFDictionary, statistics: &CFString) -> GpuVram {
        let statistics = property(properties, statistics)
            .and_then(|value| value.downcast_into::<CFDictionary>());
        let number = |key: &'static str| {
            statistics
                .as_ref()
                .and_then(|statistics| property(statistics, &CFString::from_static_string(key)))
                .and_then(|value| value.downcast_into::<CFNumber>())
                .and_then(|value| value.to_i64())
        };
        GpuVram::classify(
            number("vramUsedBytes"),
            number("vramFreeBytes"),
            number("In use system memory").is_some(),
        )
    }

    fn model(properties: &CFDictionary, key: &CFString) -> Option<String> {
        let value: CFType = property(properties, key)?;
        if let Some(text) = value.downcast::<CFString>() {
            return model_name(text.to_string().as_bytes());
        }
        model_name(value.downcast_into::<CFData>()?.bytes())
    }

    /// Apple silicon names the accelerator itself; an Intel Mac's PCI display device, its
    /// parent, carries the name instead.
    fn entry_model(
        entry: &IoObject,
        properties: Option<&CFDictionary>,
        key: &CFString,
    ) -> Option<String> {
        if let Some(name) = properties.and_then(|properties| model(properties, key)) {
            return Some(name);
        }
        let parent = entry.parent(c"IOService")?;
        model(&parent.properties()?, key)
    }

    pub(super) fn sample_devices() -> Option<Vec<GpuSample>> {
        let entries = iokit::matching_services(c"IOAccelerator")?;
        let statistics = CFString::from_static_string("PerformanceStatistics");
        let busy = CFString::from_static_string("Device Utilization %");
        let model_key = CFString::from_static_string("model");
        let mut devices = Vec::new();
        for entry in entries {
            // A missing id discards the partial set; the next sample tries again.
            let id = entry.registry_id()?;
            let properties = entry.properties();
            let percent = properties
                .as_ref()
                .map_or(Probe::Unavailable, |properties| {
                    percent(properties, &statistics, &busy)
                });
            let memory = properties
                .as_ref()
                .map_or(GpuVram::of(super::VramState::Unsupported), |properties| {
                    vram(properties, &statistics)
                });
            devices.push((
                id,
                entry_model(&entry, properties.as_ref(), &model_key),
                percent,
                memory,
            ));
        }
        Some(devices)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use core_foundation::base::TCFType;

        fn statistics(properties: &[(CFString, CFType)]) -> CFDictionary {
            CFDictionary::from_CFType_pairs(properties).into_untyped()
        }

        #[test]
        fn hs2_tzbfqn_reads_only_the_integer_device_percent() {
            let group = CFString::from_static_string("PerformanceStatistics");
            let busy = CFString::from_static_string("Device Utilization %");
            let renderer = CFString::from_static_string("Renderer Utilization %");
            let only_renderer = statistics(&[(renderer, CFNumber::from(100).into_CFType())]);
            let make_properties =
                |inner: CFDictionary| statistics(&[(group.clone(), inner.into_CFType())]);
            assert_eq!(percent(&statistics(&[]), &group, &busy), Probe::Unsupported);
            assert_eq!(
                percent(&make_properties(only_renderer), &group, &busy),
                Probe::Unsupported
            );
            for (raw, expected) in [
                (0, Probe::Value(0)),
                (100, Probe::Value(100)),
                (-1, Probe::Unavailable),
                (101, Probe::Unavailable),
            ] {
                let properties = make_properties(statistics(&[(
                    busy.clone(),
                    CFNumber::from(raw).into_CFType(),
                )]));
                assert_eq!(percent(&properties, &group, &busy), expected);
            }
            let wrong_shape = statistics(&[(group.clone(), CFNumber::from(20).into_CFType())]);
            assert_eq!(percent(&wrong_shape, &group, &busy), Probe::Unavailable);
            let wrong_type = make_properties(statistics(&[(
                busy.clone(),
                CFString::new("0").into_CFType(),
            )]));
            assert_eq!(percent(&wrong_type, &group, &busy), Probe::Unavailable);
        }

        #[test]
        fn hs2_5kn88q_reads_dedicated_vram_or_shared_memory_from_statistics() {
            let group = CFString::from_static_string("PerformanceStatistics");
            let with = |pairs: &[(&'static str, i64)]| {
                let inner = statistics(
                    &pairs
                        .iter()
                        .map(|(key, value)| {
                            (
                                CFString::from_static_string(key),
                                CFNumber::from(*value).into_CFType(),
                            )
                        })
                        .collect::<Vec<_>>(),
                );
                statistics(&[(group.clone(), inner.into_CFType())])
            };
            // A discrete driver's counters (synthetic values).
            let discrete = vram(
                &with(&[("vramUsedBytes", 3 << 30), ("vramFreeBytes", 5 << 30)]),
                &group,
            );
            assert_eq!(discrete.state, super::super::VramState::Dedicated);
            assert_eq!(discrete.used_bytes, Some(3 << 30));
            assert_eq!(discrete.total_bytes, Some(8 << 30));
            // Apple silicon's shape, as read on the M5 Pro dev machine.
            let unified = vram(
                &with(&[
                    ("In use system memory", 541_523_968),
                    ("Device Utilization %", 9),
                ]),
                &group,
            );
            assert_eq!(unified.state, super::super::VramState::Shared);
            assert_eq!(unified.total_bytes, None);
            assert_eq!(
                vram(&with(&[("Device Utilization %", 9)]), &group).state,
                super::super::VramState::Unsupported
            );
            assert_eq!(
                vram(&statistics(&[]), &group).state,
                super::super::VramState::Unsupported
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: GpuVram = GpuVram::of(VramState::Unsupported);

    #[test]
    fn hs2_5kn88q_classifies_vram_without_guessing() {
        let dedicated = GpuVram::classify(Some(19 << 30), Some(5 << 30), false);
        assert_eq!(dedicated.state, VramState::Dedicated);
        assert_eq!(dedicated.used_bytes, Some(19 << 30));
        assert_eq!(dedicated.total_bytes, Some(24 << 30));
        // Dedicated counters win over a system-memory reading some drivers also publish.
        assert_eq!(
            GpuVram::classify(Some(1), Some(1), true).state,
            VramState::Dedicated
        );
        assert_eq!(
            GpuVram::classify(None, None, true),
            GpuVram::of(VramState::Shared)
        );
        for (used, free) in [
            (Some(1), None),
            (None, Some(1)),
            (Some(-1), Some(4)),
            (Some(0), Some(0)),
        ] {
            assert_eq!(
                GpuVram::classify(used, free, false),
                NONE,
                "{used:?} {free:?}"
            );
        }
        // The wire shape: the byte counts are null unless dedicated.
        let device = readings(vec![
            (
                4,
                Some("Synthetic dGPU".to_owned()),
                Probe::Value(87),
                dedicated,
            ),
            (5, None, Probe::Value(3), GpuVram::of(VramState::Shared)),
        ]);
        let json = serde_json::to_value(&device.devices).unwrap();
        assert_eq!(
            json[0]["vram"],
            serde_json::json!({"state": "dedicated", "used_bytes": 19_u64 << 30, "total_bytes": 24_u64 << 30})
        );
        assert_eq!(
            json[1]["vram"],
            serde_json::json!({"state": "shared", "used_bytes": null, "total_bytes": null})
        );
    }

    #[test]
    fn hs2_tzbfqn_distinguishes_zero_from_missing_and_does_not_average_devices() {
        assert_eq!(readings(vec![]), unsupported());
        assert_eq!(
            readings(vec![(2, None, Probe::Unsupported, NONE)]),
            unsupported()
        );
        let lost = readings(vec![(2, None, Probe::Unavailable, NONE)]);
        assert_eq!(lost.status, GpuStatus::Unavailable);
        assert_eq!(lost.devices[0].percent, None);
        let idle = readings(vec![(2, None, Probe::Value(0), NONE)]);
        assert_eq!(idle.status, GpuStatus::Ready);
        assert_eq!(idle.summary_percent, Some(0));
        let mixed = readings(vec![
            (9, None, Probe::Value(92), NONE),
            (2, None, Probe::Unavailable, NONE),
        ]);
        assert_eq!(mixed.status, GpuStatus::Ready);
        assert_eq!(mixed.summary_percent, None);
        assert_eq!(mixed.devices[0].id, idle.devices[0].id);
        assert_eq!(mixed.devices[0].percent, None);
        assert_eq!(mixed.devices[1].percent, Some(92));
        assert_eq!(
            readings(vec![
                (9, None, Probe::Value(10), NONE),
                (9, None, Probe::Value(9), NONE)
            ]),
            unavailable()
        );
    }

    #[test]
    fn hs2_ayr4ry_names_devices_by_model_and_numbers_only_unnamed_ones() {
        let named = readings(vec![
            (7, None, Probe::Value(5), NONE),
            (3, Some("Apple M5 Pro".to_owned()), Probe::Value(40), NONE),
        ]);
        let names: Vec<_> = named
            .devices
            .iter()
            .map(|device| device.name.as_str())
            .collect();
        assert_eq!(names, ["Apple M5 Pro", "GPU 2"]);
        assert_eq!(
            model_name(b"AMD Radeon Pro 5500M\0"),
            Some("AMD Radeon Pro 5500M".to_owned())
        );
        assert_eq!(
            model_name(b"  Apple M1 Pro  "),
            Some("Apple M1 Pro".to_owned())
        );
        assert_eq!(model_name(b"\0junk"), None);
        assert_eq!(model_name(b"   "), None);
        assert_eq!(model_name(&[0xff, 0xfe]), None);
        assert_eq!(model_name(b"bad\tname"), None);
    }
}
