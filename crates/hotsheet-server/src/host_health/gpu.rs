//! Driver-reported GPU device activity (HS2-TZBFQN).
//!
//! The macOS IOAccelerator counter has a driver-defined sampling window. Do
//! not treat it as a normalized hardware capacity or sum it across devices.
//!
//! Each device also says whether it has dedicated VRAM and how much is used (HS2-5KN88Q). A
//! device that shares system memory says so, and one whose driver reports neither is
//! `unsupported`: VRAM is never guessed.
//!
//! Linux reads `amdgpu` cards from sysfs; other Linux drivers list their cards as unsupported
//! (HS2-B7AT4E).

#[cfg(any(target_os = "macos", target_os = "linux", test))]
use super::source::Probe;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GpuStatus {
    Unsupported,
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    Unavailable,
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    Ready,
}

/// Whether a GPU has its own memory (HS2-5KN88Q).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", test)),
    allow(
        dead_code,
        reason = "HS2-5KN88Q, HS2-B7AT4E: only macOS and Linux list GPU devices"
    )
)]
pub(super) enum VramState {
    /// Dedicated VRAM with used and total bytes.
    Dedicated,
    /// The GPU uses system memory (Apple silicon, integrated graphics).
    #[cfg_attr(
        target_os = "linux",
        allow(
            dead_code,
            reason = "HS2-B7AT4E: Linux sysfs gives no shared-memory signal"
        )
    )]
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

#[cfg(any(target_os = "macos", target_os = "linux", test))]
impl GpuVram {
    const fn of(state: VramState) -> Self {
        Self {
            state,
            used_bytes: None,
            total_bytes: None,
        }
    }

    /// A driver's used and total VRAM bytes (HS2-B7AT4E): dedicated only when the total is
    /// positive and covers the used count, so an inconsistent pair is not a reading.
    #[cfg(any(target_os = "linux", all(test, unix)))]
    fn dedicated(used: Option<u64>, total: Option<u64>) -> Self {
        match (used, total) {
            (Some(used), Some(total)) if total > 0 && used <= total => Self {
                state: VramState::Dedicated,
                used_bytes: Some(used),
                total_bytes: Some(total),
            },
            _ => Self::of(VramState::Unsupported),
        }
    }

    /// Classify a driver's statistics: used and free VRAM bytes give dedicated memory; a
    /// system-memory reading without them means the GPU shares system RAM. Negative or
    /// overflowing counts are not a reading.
    #[cfg(any(target_os = "macos", test))]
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

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn unavailable() -> GpuReadings {
    GpuReadings {
        status: GpuStatus::Unavailable,
        ..unsupported()
    }
}

/// One accelerator: its stable id (`ioreg-<registry id>` on macOS, `drm-<PCI address>` on
/// Linux), its model name when the driver reports one, its percent, and its memory.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
type GpuSample = (String, Option<String>, Probe<u8>, GpuVram);

/// A registry `model` value as display text: a string, or C bytes as Intel Macs' PCI
/// display devices store it. Blank or undecodable values give no name.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn model_name(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw.split(|byte| *byte == 0).next()?)
        .ok()?
        .trim();
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn readings(mut samples: Vec<GpuSample>) -> GpuReadings {
    samples.sort_unstable_by(|left, right| left.0.cmp(&right.0));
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
            id,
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
    #[cfg(target_os = "linux")]
    {
        linux::sample_devices(std::path::Path::new("/sys/class/drm"))
            .map_or_else(unavailable, readings)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        unsupported()
    }
}

/// Linux DRM cards (HS2-B7AT4E), read from sysfs without a subprocess.
///
/// `amdgpu` publishes `gpu_busy_percent` and `mem_info_vram_{used,total}` under each card's
/// PCI device. Other drivers (the proprietary `nvidia` driver, `i915`, `xe`, `nouveau`, virtual
/// adapters) publish no comparable counters there, so their cards are listed with no percent and
/// unsupported VRAM; NVIDIA through NVML is HS2-CPEKRN.
#[cfg(any(target_os = "linux", all(test, unix)))]
mod linux {
    use super::{GpuSample, GpuVram, Probe, VramState, model_name};
    use std::io::{ErrorKind, Read};
    use std::path::Path;

    /// Longest sysfs value read; real values are a few bytes.
    const MAX_VALUE_BYTES: u64 = 256;

    fn read_value(path: &Path) -> std::io::Result<String> {
        let mut text = String::new();
        std::fs::File::open(path)?
            .take(MAX_VALUE_BYTES)
            .read_to_string(&mut text)?;
        Ok(text)
    }

    fn number(path: &Path) -> Option<u64> {
        read_value(path).ok()?.trim().parse().ok()
    }

    /// The busy percent: a missing file means the driver has no counter; an unreadable or
    /// out-of-range value means this tick's reading failed.
    fn busy_percent(device: &Path) -> Probe<u8> {
        match read_value(&device.join("gpu_busy_percent")) {
            Err(error) if error.kind() == ErrorKind::NotFound => Probe::Unsupported,
            Err(_) => Probe::Unavailable,
            Ok(text) => text
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|percent| *percent <= 100)
                .map_or(Probe::Unavailable, Probe::Value),
        }
    }

    fn amdgpu(device: &Path) -> (Probe<u8>, GpuVram) {
        // Reading the busy counter can resume a runtime-suspended GPU, and a suspended GPU is
        // idle. The VRAM counters are memory-manager bookkeeping and do not wake it.
        let suspended = read_value(&device.join("power/runtime_status"))
            .is_ok_and(|status| status.trim() == "suspended");
        let percent = if suspended {
            Probe::Value(0)
        } else {
            busy_percent(device)
        };
        let vram = GpuVram::dedicated(
            number(&device.join("mem_info_vram_used")),
            number(&device.join("mem_info_vram_total")),
        );
        (percent, vram)
    }

    /// `card0`, not a connector such as `card0-DP-1` or a render node.
    fn is_card(name: &str) -> bool {
        name.strip_prefix("card")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    fn link_name(path: &Path) -> Option<String> {
        Some(path.file_name()?.to_str()?.to_owned())
    }

    /// The cards under `drm` (`/sys/class/drm` in production). No DRM directory means no GPU
    /// (containers, headless servers); another listing error discards this sample.
    pub(super) fn sample_devices(drm: &Path) -> Option<Vec<GpuSample>> {
        let entries = match std::fs::read_dir(drm) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(Vec::new()),
            Err(_) => return None,
        };
        let mut devices = Vec::new();
        for entry in entries {
            let entry = entry.ok()?;
            if !entry.file_name().to_str().is_some_and(is_card) {
                continue;
            }
            // A card whose device or driver link is gone was unplugged during the listing.
            let device = entry.path().join("device");
            let Some(address) = hotsheet_sync::paths::canonicalize(&device)
                .ok()
                .and_then(|path| link_name(&path))
            else {
                continue;
            };
            let Some(driver) = std::fs::read_link(device.join("driver"))
                .ok()
                .and_then(|path| link_name(&path))
            else {
                continue;
            };
            let (percent, vram) = if driver == "amdgpu" {
                amdgpu(&device)
            } else {
                (Probe::Unsupported, GpuVram::of(VramState::Unsupported))
            };
            let name = read_value(&device.join("product_name"))
                .ok()
                .and_then(|text| model_name(text.as_bytes()));
            devices.push((format!("drm-{address}"), name, percent, vram));
        }
        Some(devices)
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
                format!("ioreg-{id:016x}"),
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

    fn id(registry: u64) -> String {
        format!("ioreg-{registry:016x}")
    }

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
                id(4),
                Some("Synthetic dGPU".to_owned()),
                Probe::Value(87),
                dedicated,
            ),
            (id(5), None, Probe::Value(3), GpuVram::of(VramState::Shared)),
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
            readings(vec![(id(2), None, Probe::Unsupported, NONE)]),
            unsupported()
        );
        let lost = readings(vec![(id(2), None, Probe::Unavailable, NONE)]);
        assert_eq!(lost.status, GpuStatus::Unavailable);
        assert_eq!(lost.devices[0].percent, None);
        let idle = readings(vec![(id(2), None, Probe::Value(0), NONE)]);
        assert_eq!(idle.status, GpuStatus::Ready);
        assert_eq!(idle.summary_percent, Some(0));
        let mixed = readings(vec![
            (id(9), None, Probe::Value(92), NONE),
            (id(2), None, Probe::Unavailable, NONE),
        ]);
        assert_eq!(mixed.status, GpuStatus::Ready);
        assert_eq!(mixed.summary_percent, None);
        assert_eq!(mixed.devices[0].id, idle.devices[0].id);
        assert_eq!(mixed.devices[0].percent, None);
        assert_eq!(mixed.devices[1].percent, Some(92));
        assert_eq!(
            readings(vec![
                (id(9), None, Probe::Value(10), NONE),
                (id(9), None, Probe::Value(9), NONE)
            ]),
            unavailable()
        );
    }

    #[test]
    fn hs2_ayr4ry_names_devices_by_model_and_numbers_only_unnamed_ones() {
        let named = readings(vec![
            (id(7), None, Probe::Value(5), NONE),
            (
                id(3),
                Some("Apple M5 Pro".to_owned()),
                Probe::Value(40),
                NONE,
            ),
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

    /// Synthetic `/sys` trees shaped like the kernel's (HS2-B7AT4E): `class/drm/cardN/device`
    /// links to a PCI device directory whose `driver` links to the bound driver.
    #[cfg(unix)]
    mod linux_sysfs {
        use super::super::Probe;
        use super::super::{GpuStatus, VramState, linux, readings};
        use std::os::unix::fs::symlink;
        use std::path::{Path, PathBuf};

        struct Sysfs {
            root: tempfile::TempDir,
        }

        impl Sysfs {
            fn new() -> Self {
                let sysfs = Self {
                    root: tempfile::tempdir().unwrap(),
                };
                std::fs::create_dir_all(sysfs.drm()).unwrap();
                sysfs
            }

            fn drm(&self) -> PathBuf {
                self.root.path().join("class/drm")
            }

            /// A card bound to `driver` at PCI `address`, with `files` in its device directory.
            fn card(&self, card: &str, address: &str, driver: &str, files: &[(&str, &str)]) {
                let device = self.root.path().join("devices/pci0000:00").join(address);
                std::fs::create_dir_all(device.join("power")).unwrap();
                let drivers = self.root.path().join("bus/pci/drivers").join(driver);
                std::fs::create_dir_all(&drivers).unwrap();
                symlink(&drivers, device.join("driver")).unwrap();
                for (name, value) in files {
                    std::fs::write(device.join(name), value).unwrap();
                }
                let card = self.drm().join(card);
                std::fs::create_dir_all(&card).unwrap();
                symlink(&device, card.join("device")).unwrap();
            }

            fn device(&self, address: &str) -> PathBuf {
                self.root.path().join("devices/pci0000:00").join(address)
            }

            fn sample(&self) -> super::super::GpuReadings {
                readings(linux::sample_devices(&self.drm()).unwrap())
            }
        }

        const RX: [(&str, &str); 3] = [
            ("gpu_busy_percent", "37\n"),
            ("mem_info_vram_used", "1073741824\n"),
            ("mem_info_vram_total", "8589934592\n"),
        ];

        #[test]
        fn hs2_b7at4e_reads_one_amdgpu_card_percent_and_dedicated_vram() {
            let sysfs = Sysfs::new();
            sysfs.card("card0", "0000:03:00.0", "amdgpu", &RX);
            // Connectors and render nodes are not cards.
            std::fs::create_dir_all(sysfs.drm().join("card0-DP-1")).unwrap();
            std::fs::create_dir_all(sysfs.drm().join("renderD128")).unwrap();
            std::fs::write(sysfs.drm().join("version"), "drm 1.1.0\n").unwrap();
            let gpu = sysfs.sample();
            assert_eq!(gpu.status, GpuStatus::Ready);
            assert_eq!(gpu.summary_percent, Some(37));
            assert_eq!(gpu.devices.len(), 1);
            let device = &gpu.devices[0];
            assert_eq!(device.id, "drm-0000:03:00.0");
            assert_eq!(device.name, "GPU 1");
            assert_eq!(device.percent, Some(37));
            assert_eq!(device.vram.state, VramState::Dedicated);
            assert_eq!(device.vram.used_bytes, Some(1 << 30));
            assert_eq!(device.vram.total_bytes, Some(8 << 30));
        }

        #[test]
        fn hs2_b7at4e_lists_several_cards_by_pci_address_without_averaging() {
            let sysfs = Sysfs::new();
            // Card numbers do not decide the order or the id; the PCI address does.
            sysfs.card(
                "card1",
                "0000:03:00.0",
                "amdgpu",
                &[
                    ("gpu_busy_percent", "90"),
                    ("product_name", "Synthetic Radeon Pro\n"),
                    ("mem_info_vram_used", "2048"),
                    ("mem_info_vram_total", "4096"),
                ],
            );
            sysfs.card(
                "card0",
                "0000:0c:00.0",
                "amdgpu",
                &[("gpu_busy_percent", "0")],
            );
            sysfs.card("card2", "0000:01:00.0", "nvidia", &[]);
            sysfs.card("card3", "0000:00:02.0", "i915", &[]);
            let gpu = sysfs.sample();
            assert_eq!(gpu.status, GpuStatus::Ready);
            assert_eq!(gpu.summary_percent, None);
            let rows: Vec<_> = gpu
                .devices
                .iter()
                .map(|device| (device.id.as_str(), device.name.as_str(), device.percent))
                .collect();
            assert_eq!(
                rows,
                [
                    ("drm-0000:00:02.0", "GPU 1", None),
                    ("drm-0000:01:00.0", "GPU 2", None),
                    ("drm-0000:03:00.0", "Synthetic Radeon Pro", Some(90)),
                    ("drm-0000:0c:00.0", "GPU 4", Some(0)),
                ]
            );
            let states: Vec<_> = gpu.devices.iter().map(|device| device.vram.state).collect();
            assert_eq!(
                states,
                [
                    VramState::Unsupported,
                    VramState::Unsupported,
                    VramState::Dedicated,
                    // Busy percent without memory counters is not a VRAM reading.
                    VramState::Unsupported,
                ]
            );
        }

        #[test]
        fn hs2_b7at4e_other_drivers_and_missing_drm_are_unsupported_not_guessed() {
            let missing = tempfile::tempdir().unwrap();
            assert_eq!(
                linux::sample_devices(&missing.path().join("class/drm")),
                Some(Vec::new())
            );
            let sysfs = Sysfs::new();
            assert_eq!(sysfs.sample(), super::super::unsupported());
            // Counter files under another driver are not read: only amdgpu's meaning is known.
            sysfs.card("card0", "0000:01:00.0", "nvidia", &RX);
            sysfs.card("card1", "0000:00:02.0", "virtio-pci", &[]);
            assert_eq!(sysfs.sample(), super::super::unsupported());
            let devices = linux::sample_devices(&sysfs.drm()).unwrap();
            assert_eq!(devices.len(), 2);
            assert!(devices.iter().all(|(_, _, percent, vram)| {
                *percent == Probe::Unsupported && vram.state == VramState::Unsupported
            }));
        }

        #[test]
        fn hs2_b7at4e_missing_and_garbage_values_never_become_readings() {
            let sysfs = Sysfs::new();
            // An older kernel without the busy file: no counter, not a failure.
            sysfs.card(
                "card0",
                "0000:03:00.0",
                "amdgpu",
                &[("mem_info_vram_used", "1"), ("mem_info_vram_total", "2")],
            );
            let devices = linux::sample_devices(&sysfs.drm()).unwrap();
            assert_eq!(devices[0].2, Probe::Unsupported);
            assert_eq!(devices[0].3.state, VramState::Dedicated);
            let device = sysfs.device("0000:03:00.0");
            for (raw, expected) in [
                ("0\n", Probe::Value(0)),
                ("100", Probe::Value(100)),
                ("101", Probe::Unavailable),
                ("-1", Probe::Unavailable),
                ("12.5", Probe::Unavailable),
                ("", Probe::Unavailable),
                ("busy", Probe::Unavailable),
            ] {
                std::fs::write(device.join("gpu_busy_percent"), raw).unwrap();
                let devices = linux::sample_devices(&sysfs.drm()).unwrap();
                assert_eq!(devices[0].2, expected, "{raw:?}");
            }
            // An unreadable busy file (a directory here) is a failed tick.
            std::fs::remove_file(device.join("gpu_busy_percent")).unwrap();
            std::fs::create_dir(device.join("gpu_busy_percent")).unwrap();
            let lost = sysfs.sample();
            assert_eq!(lost.status, GpuStatus::Unavailable);
            assert_eq!(lost.devices[0].percent, None);
            for (used, total) in [
                ("5", "4"),
                ("0", "0"),
                ("-1", "4"),
                ("x", "4"),
                ("1", ""),
                ("1", "18446744073709551616"),
            ] {
                std::fs::write(device.join("mem_info_vram_used"), used).unwrap();
                std::fs::write(device.join("mem_info_vram_total"), total).unwrap();
                let devices = linux::sample_devices(&sysfs.drm()).unwrap();
                assert_eq!(
                    devices[0].3.state,
                    VramState::Unsupported,
                    "{used:?} {total:?}"
                );
            }
            std::fs::remove_file(device.join("mem_info_vram_total")).unwrap();
            let devices = linux::sample_devices(&sysfs.drm()).unwrap();
            assert_eq!(devices[0].3.state, VramState::Unsupported);
            // A blank or control-character product name falls back to the numbered label.
            std::fs::write(device.join("product_name"), "  \n").unwrap();
            assert_eq!(sysfs.sample().devices[0].name, "GPU 1");
        }

        #[test]
        fn hs2_b7at4e_runtime_suspended_card_is_idle_without_reading_its_counter() {
            let sysfs = Sysfs::new();
            sysfs.card(
                "card0",
                "0000:03:00.0",
                "amdgpu",
                &[
                    // A value the reader must not see while the card is suspended.
                    ("gpu_busy_percent", "garbage"),
                    ("power/runtime_status", "suspended\n"),
                    ("mem_info_vram_used", "0"),
                    ("mem_info_vram_total", "4096"),
                ],
            );
            let gpu = sysfs.sample();
            assert_eq!(gpu.summary_percent, Some(0));
            assert_eq!(gpu.devices[0].vram.state, VramState::Dedicated);
            assert_eq!(gpu.devices[0].vram.used_bytes, Some(0));
            std::fs::write(
                sysfs.device("0000:03:00.0").join("power/runtime_status"),
                "active\n",
            )
            .unwrap();
            assert_eq!(sysfs.sample().status, GpuStatus::Unavailable);
        }

        fn unplug(path: &Path) {
            std::fs::remove_file(path).unwrap();
        }

        #[test]
        fn hs2_b7at4e_skips_cards_unplugged_during_the_listing_and_refills() {
            let sysfs = Sysfs::new();
            sysfs.card("card0", "0000:03:00.0", "amdgpu", &RX);
            sysfs.card("card1", "0000:0c:00.0", "amdgpu", &RX);
            assert_eq!(sysfs.sample().devices.len(), 2);
            // The device link dangles once the PCI device is gone.
            std::fs::remove_dir_all(sysfs.device("0000:0c:00.0")).unwrap();
            let gpu = sysfs.sample();
            assert_eq!(gpu.devices.len(), 1);
            assert_eq!(gpu.summary_percent, Some(37));
            // A card whose driver unbound is skipped too.
            unplug(&sysfs.device("0000:03:00.0").join("driver"));
            assert_eq!(sysfs.sample(), super::super::unsupported());
            // A card that comes back is read again under its stable id.
            std::fs::remove_dir_all(sysfs.drm().join("card1")).unwrap();
            sysfs.card("card1", "0000:0c:00.0", "amdgpu", &RX);
            let gpu = sysfs.sample();
            assert_eq!(gpu.devices.len(), 1);
            assert_eq!(gpu.devices[0].id, "drm-0000:0c:00.0");
            assert_eq!(gpu.devices[0].percent, Some(37));
        }
    }
}
