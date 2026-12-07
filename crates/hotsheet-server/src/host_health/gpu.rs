//! Driver-reported GPU device activity (HS2-TZBFQN).
//!
//! The macOS IOAccelerator counter has a driver-defined sampling window. Do
//! not treat it as a normalized hardware capacity or sum it across devices.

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct GpuDevice {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) percent: Option<u8>,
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

/// One accelerator: its registry id, its model name when the driver reports one, and its percent.
#[cfg(any(target_os = "macos", test))]
type GpuSample = (u64, Option<String>, Probe<u8>);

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
        .any(|(.., probe)| matches!(probe, Probe::Value(_)))
    {
        GpuStatus::Ready
    } else if samples
        .iter()
        .any(|(.., probe)| matches!(probe, Probe::Unavailable))
    {
        GpuStatus::Unavailable
    } else {
        return unsupported();
    };
    let single = match samples.as_slice() {
        [(.., Probe::Value(percent))] => Some(*percent),
        _ => None,
    };
    let devices = samples
        .into_iter()
        .enumerate()
        .map(|(index, (id, model, probe))| GpuDevice {
            id: format!("ioreg-{id:016x}"),
            // HS2-AYR4RY: the driver's model name, or a numbered label when it gives none.
            name: model.unwrap_or_else(|| format!("GPU {}", index + 1)),
            percent: match probe {
                Probe::Value(percent) => Some(percent),
                Probe::Unsupported | Probe::Unavailable => None,
            },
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
    use super::{GpuSample, Probe, model_name};
    use core_foundation::base::{CFAllocatorRef, CFType, TCFType};
    use core_foundation::data::CFData;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use libc::{boolean_t, kern_return_t, mach_port_t};
    use std::{num::NonZeroU32, ptr};

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOServiceMatching(name: *const libc::c_char) -> CFDictionaryRef;
        fn IOServiceGetMatchingServices(
            main_port: mach_port_t,
            matching: CFDictionaryRef,
            existing: *mut mach_port_t,
        ) -> kern_return_t;
        fn IOIteratorNext(iterator: mach_port_t) -> mach_port_t;
        fn IOIteratorIsValid(iterator: mach_port_t) -> boolean_t;
        fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
        fn IORegistryEntryGetRegistryEntryID(
            entry: mach_port_t,
            entry_id: *mut u64,
        ) -> kern_return_t;
        fn IORegistryEntryGetParentEntry(
            entry: mach_port_t,
            plane: *const libc::c_char,
            parent: *mut mach_port_t,
        ) -> kern_return_t;
        fn IORegistryEntryCreateCFProperties(
            entry: mach_port_t,
            properties: *mut CFMutableDictionaryRef,
            allocator: CFAllocatorRef,
            options: u32,
        ) -> kern_return_t;
    }

    struct IoObject(NonZeroU32);

    impl Drop for IoObject {
        fn drop(&mut self) {
            // SAFETY: this wrapper owns one reference to a nonzero IOKit handle.
            unsafe { IOObjectRelease(self.0.get()) };
        }
    }

    fn property(dictionary: &CFDictionary, key: &CFString) -> Option<CFType> {
        let value = dictionary.find(key.as_CFTypeRef())?;
        // SAFETY: IOKit registry properties are CF objects. The live dictionary
        // keeps the borrowed value valid until wrap_under_get_rule retains it.
        Some(unsafe { CFType::wrap_under_get_rule(*value) })
    }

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

    fn entry_properties(entry: &IoObject) -> Option<CFDictionary> {
        let mut properties = ptr::null_mut();
        // SAFETY: the live entry is borrowed, the out-pointer is writable, and
        // a null allocator requests the default. Success transfers ownership.
        let result = unsafe {
            IORegistryEntryCreateCFProperties(entry.0.get(), &mut properties, ptr::null(), 0)
        };
        if result != 0 || properties.is_null() {
            return None;
        }
        // SAFETY: the successful call returned an owned property dictionary.
        Some(unsafe { CFDictionary::wrap_under_create_rule(properties.cast_const()) })
    }

    fn model(properties: &CFDictionary, key: &CFString) -> Option<String> {
        let value = property(properties, key)?;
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
        let mut parent = 0;
        // SAFETY: the live entry and static plane name are borrowed; the out-pointer is writable.
        let result = unsafe {
            IORegistryEntryGetParentEntry(entry.0.get(), c"IOService".as_ptr(), &mut parent)
        };
        if result != 0 {
            return None;
        }
        let parent = IoObject(NonZeroU32::new(parent)?);
        model(&entry_properties(&parent)?, key)
    }

    pub(super) fn sample_devices() -> Option<Vec<GpuSample>> {
        let mut iterator = 0;
        // SAFETY: the service name is static, matching consumes the dictionary,
        // and the out-parameter receives an owned iterator on success.
        let result = unsafe {
            let matching = IOServiceMatching(c"IOAccelerator".as_ptr());
            if matching.is_null() {
                return None;
            }
            IOServiceGetMatchingServices(0, matching, &mut iterator)
        };
        if result != 0 {
            return None;
        }
        let iterator = IoObject(NonZeroU32::new(iterator)?);
        let statistics = CFString::from_static_string("PerformanceStatistics");
        let busy = CFString::from_static_string("Device Utilization %");
        let model_key = CFString::from_static_string("model");
        let mut devices = Vec::new();
        // SAFETY: the iterator remains live; each nonzero handle is an owned entry.
        while let Some(entry) = NonZeroU32::new(unsafe { IOIteratorNext(iterator.0.get()) }) {
            let entry = IoObject(entry);
            let mut id = 0;
            // SAFETY: the live entry is borrowed and the ID out-pointer is writable.
            if unsafe { IORegistryEntryGetRegistryEntryID(entry.0.get(), &mut id) } != 0 || id == 0
            {
                return None;
            }
            let properties = entry_properties(&entry);
            let percent = properties
                .as_ref()
                .map_or(Probe::Unavailable, |properties| {
                    percent(properties, &statistics, &busy)
                });
            devices.push((
                id,
                entry_model(&entry, properties.as_ref(), &model_key),
                percent,
            ));
        }
        // SAFETY: the iterator is live. A topology change can invalidate this
        // traversal, so discard the partial set and try on the next sample.
        (unsafe { IOIteratorIsValid(iterator.0.get()) } != 0).then_some(devices)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_tzbfqn_distinguishes_zero_from_missing_and_does_not_average_devices() {
        assert_eq!(readings(vec![]), unsupported());
        assert_eq!(readings(vec![(2, None, Probe::Unsupported)]), unsupported());
        let lost = readings(vec![(2, None, Probe::Unavailable)]);
        assert_eq!(lost.status, GpuStatus::Unavailable);
        assert_eq!(lost.devices[0].percent, None);
        let idle = readings(vec![(2, None, Probe::Value(0))]);
        assert_eq!(idle.status, GpuStatus::Ready);
        assert_eq!(idle.summary_percent, Some(0));
        let mixed = readings(vec![
            (9, None, Probe::Value(92)),
            (2, None, Probe::Unavailable),
        ]);
        assert_eq!(mixed.status, GpuStatus::Ready);
        assert_eq!(mixed.summary_percent, None);
        assert_eq!(mixed.devices[0].id, idle.devices[0].id);
        assert_eq!(mixed.devices[0].percent, None);
        assert_eq!(mixed.devices[1].percent, Some(92));
        assert_eq!(
            readings(vec![
                (9, None, Probe::Value(10)),
                (9, None, Probe::Value(9))
            ]),
            unavailable()
        );
    }

    #[test]
    fn hs2_ayr4ry_names_devices_by_model_and_numbers_only_unnamed_ones() {
        let named = readings(vec![
            (7, None, Probe::Value(5)),
            (3, Some("Apple M5 Pro".to_owned()), Probe::Value(40)),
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
