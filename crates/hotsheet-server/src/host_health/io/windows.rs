//! Windows disk and network counters for the host I/O rates (HS2-ZMY1FZ).
//!
//! Disks are the `PhysicalDriveN` devices `QueryDosDeviceW` lists, so volumes and partitions never
//! appear. Each is opened with no access rights and read with `IOCTL_DISK_PERFORMANCE` (cumulative
//! bytes and operations) and `IOCTL_STORAGE_QUERY_PROPERTY` (its bus type and identity strings).
//! Storage Spaces virtual disks, VHDs and other virtual-bus disks keep their own rows but stay out
//! of the total, because their traffic also crosses a physical disk; so does a disk whose bus type
//! is unknown. A disk whose descriptor cannot be read keeps its row too, and leaves the total
//! unknown. A disk's instance id carries a hash of its vendor, product and
//! serial strings, so a disk replaced under the same number starts a new row without exposing the
//! serial. A disk whose counters cannot be read leaves the total unknown; a removable drive with
//! no media has no traffic and is left out.
//!
//! Network interfaces come from `GetIfTable2`'s 64-bit octet counters. Filter interfaces (the
//! same adapter again, under each lightweight filter) and software loopback are left out. Only
//! hardware interfaces (`HardwareInterface`) count toward the total; tunnels and virtual
//! adapters keep their own rows while up, and are left out while down so the many idle miniports
//! Windows lists do not crowd the rows. An interface's instance id carries its LUID and index,
//! so a replaced adapter starts a new row.
//!
//! The row builders are pure and tested on every host; only the Windows sampler reads the system.
#![cfg_attr(not(windows), allow(dead_code))] // HS2-ZMY1FZ: only the Windows sampler reads the host; the fixture tests run everywhere.

use super::{CounterRow, CounterSnapshot, InterfaceKind};

// `IFTYPE` values from ipifcons.h.
const IF_TYPE_PPP: u32 = 23;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_TYPE_WWANPP: u32 = 243;
const IF_TYPE_WWANPP2: u32 = 244;

// `InterfaceAndOperStatusFlags` bits, in declaration order.
const FLAG_HARDWARE_INTERFACE: u8 = 1 << 0;
const FLAG_FILTER_INTERFACE: u8 = 1 << 1;

// `STORAGE_BUS_TYPE` values from ntddstor.h that are not a physical disk.
const BUS_TYPE_UNKNOWN: i32 = 0;
const BUS_TYPE_VIRTUAL: i32 = 14;
const BUS_TYPE_FILE_BACKED_VIRTUAL: i32 = 15;
const BUS_TYPE_SPACES: i32 = 16;
/// The largest bus type the header defines; anything above is reserved and unknown.
const BUS_TYPE_MAX: i32 = 20;

/// One `MIB_IF_ROW2`, reduced to what the rows use.
#[derive(Clone, Debug)]
pub(super) struct InterfaceEntry {
    pub(super) luid: u64,
    pub(super) index: u32,
    pub(super) alias: String,
    pub(super) if_type: u32,
    pub(super) flags: u8,
    pub(super) up: bool,
    pub(super) received: u64,
    pub(super) transmitted: u64,
}

/// Rows for the interfaces in one `GetIfTable2` table; the table is read whole or not at all.
pub(super) fn network_rows(entries: &[InterfaceEntry]) -> CounterSnapshot<2> {
    let rows = entries
        .iter()
        .filter(|entry| entry.flags & FLAG_FILTER_INTERFACE == 0)
        .filter(|entry| entry.if_type != IF_TYPE_SOFTWARE_LOOPBACK)
        .filter_map(|entry| {
            let hardware = entry.flags & FLAG_HARDWARE_INTERFACE != 0;
            if !hardware && !entry.up {
                return None;
            }
            let alias = entry.alias.trim();
            Some(CounterRow {
                id: format!("link-{:016x}-{}", entry.luid, entry.index),
                name: if alias.is_empty() {
                    format!("if#{}", entry.index)
                } else {
                    alias.to_owned()
                },
                counters: [Some(entry.received), Some(entry.transmitted)],
                aggregate_member: hardware,
                kind: Some(interface_kind(entry.if_type, hardware)),
            })
        })
        .collect();
    CounterSnapshot {
        rows,
        aggregate_complete: true,
    }
}

/// A Windows interface's best-guess type from its `IFTYPE`: a hardware interface is a network
/// card (Wi-Fi or cellular by type), a software one is a VPN (PPP) or a virtual adapter.
pub(super) fn interface_kind(if_type: u32, hardware: bool) -> InterfaceKind {
    match if_type {
        IF_TYPE_IEEE80211 => InterfaceKind::Wifi,
        IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => InterfaceKind::Cellular,
        IF_TYPE_PPP => InterfaceKind::Vpn,
        _ if hardware => InterfaceKind::Ethernet,
        _ => InterfaceKind::Virtual,
    }
}

/// One physical drive's storage descriptor: its bus type and identity strings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DiskDescriptor {
    pub(super) bus_type: i32,
    /// Vendor, product and serial joined; empty when the device reports none.
    pub(super) identity: String,
}

/// What reading one drive's `DISK_PERFORMANCE` gave.
#[derive(Clone, Debug)]
pub(super) enum DiskCounters {
    Read {
        bytes_read: i64,
        bytes_written: i64,
        reads: u32,
        writes: u32,
    },
    /// A removable drive without media: no traffic, and not a failed read.
    NoMedia,
    Failed,
}

#[derive(Clone, Debug)]
pub(super) struct DiskEntry {
    pub(super) number: u32,
    pub(super) descriptor: Option<DiskDescriptor>,
    pub(super) counters: DiskCounters,
}

/// Rows for the physical drives.
pub(super) fn disk_rows(entries: &[DiskEntry]) -> CounterSnapshot<4> {
    let mut aggregate_complete = true;
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        let (bytes_read, bytes_written, reads, writes) = match entry.counters {
            DiskCounters::Read {
                bytes_read,
                bytes_written,
                reads,
                writes,
            } => (bytes_read, bytes_written, reads, writes),
            DiskCounters::NoMedia => continue,
            DiskCounters::Failed => {
                aggregate_complete = false;
                continue;
            }
        };
        // Without a descriptor nothing says whether the disk is physical, so the total is unknown.
        let physical = match &entry.descriptor {
            Some(descriptor) => physical_bus(descriptor.bus_type),
            None => {
                aggregate_complete = false;
                false
            }
        };
        let id = match entry
            .descriptor
            .as_ref()
            .filter(|descriptor| !descriptor.identity.is_empty())
        {
            Some(descriptor) => {
                format!("disk-{}-{:016x}", entry.number, fnv1a(&descriptor.identity))
            }
            None => format!("disk-{}", entry.number),
        };
        rows.push(CounterRow {
            id,
            name: format!("Disk {}", entry.number),
            counters: [
                u64::try_from(bytes_read).ok(),
                u64::try_from(bytes_written).ok(),
                Some(u64::from(reads)),
                Some(u64::from(writes)),
            ],
            aggregate_member: physical,
            kind: None,
        });
    }
    CounterSnapshot {
        rows,
        aggregate_complete,
    }
}

/// Whether a bus type names a physical disk: known, and neither virtual, a VHD nor a Storage
/// Spaces virtual disk.
fn physical_bus(bus_type: i32) -> bool {
    !matches!(
        bus_type,
        BUS_TYPE_UNKNOWN | BUS_TYPE_VIRTUAL | BUS_TYPE_FILE_BACKED_VIRTUAL | BUS_TYPE_SPACES
    ) && (0..=BUS_TYPE_MAX).contains(&bus_type)
}

/// The drive numbers among DOS device names (`PhysicalDrive0`, `PhysicalDrive12`), ascending.
pub(super) fn physical_drive_numbers<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<u32> {
    let mut numbers: Vec<u32> = names
        .into_iter()
        .filter_map(|name| {
            let digits = name.strip_prefix("PhysicalDrive")?;
            (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| digits.parse().ok())
                .flatten()
        })
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

/// The names in a `REG_MULTI_SZ`-style UTF-16 list: NUL-separated, ending at an empty name.
pub(super) fn multi_sz(buffer: &[u16]) -> Vec<String> {
    buffer
        .split(|unit| *unit == 0)
        .take_while(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// A `STORAGE_DEVICE_DESCRIPTOR` read from the bytes `IOCTL_STORAGE_QUERY_PROPERTY` returned.
/// Offsets that point outside the returned bytes are no string, and a buffer too short for the
/// fixed header is no descriptor.
pub(super) fn parse_storage_descriptor(bytes: &[u8]) -> Option<DiskDescriptor> {
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    // Version, Size, four one-byte fields, then four string offsets and the bus type.
    let bus_type = i32::from_le_bytes(bytes.get(28..32)?.try_into().ok()?);
    let size = (word(4)? as usize).min(bytes.len());
    let text = |offset: u32| -> Option<String> {
        let start = offset as usize;
        if start == 0 || start >= size {
            return None;
        }
        let rest = &bytes[start..size];
        let end = rest
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(rest.len());
        let value = String::from_utf8_lossy(&rest[..end]).trim().to_owned();
        (!value.is_empty()).then_some(value)
    };
    // Vendor, product and serial; the product revision changes with firmware updates.
    let identity = [word(12)?, word(16)?, word(24)?]
        .into_iter()
        .filter_map(text)
        .collect::<Vec<_>>()
        .join("/");
    Some(DiskDescriptor { bus_type, identity })
}

/// FNV-1a: a stable key for the identity strings that does not show them.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MEDIA_IN_DRIVE, ERROR_NOT_READY,
        GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, QueryDosDeviceW,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE, IOCTL_STORAGE_QUERY_PROPERTY,
        PropertyStandardQuery, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    };

    pub(in super::super) fn network() -> Option<CounterSnapshot<2>> {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        // SAFETY: `table` is a writable out pointer; on success it owns a table freed below.
        if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
            return None;
        }
        // SAFETY: on success the table holds `NumEntries` rows starting at `Table`.
        let rows = unsafe {
            std::slice::from_raw_parts(
                std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            )
        };
        let entries: Vec<InterfaceEntry> = rows
            .iter()
            .map(|row| InterfaceEntry {
                // SAFETY: every bit pattern of the LUID union is a valid u64.
                luid: unsafe { row.InterfaceLuid.Value },
                index: row.InterfaceIndex,
                alias: {
                    let end = row
                        .Alias
                        .iter()
                        .position(|unit| *unit == 0)
                        .unwrap_or(row.Alias.len());
                    String::from_utf16_lossy(&row.Alias[..end])
                },
                if_type: row.Type,
                flags: row.InterfaceAndOperStatusFlags._bitfield,
                up: row.OperStatus == IfOperStatusUp,
                received: row.InOctets,
                transmitted: row.OutOctets,
            })
            .collect();
        // SAFETY: `table` came from GetIfTable2 and is freed once.
        unsafe { FreeMibTable(table.cast()) };
        Some(network_rows(&entries))
    }

    pub(in super::super) fn disk() -> Option<CounterSnapshot<4>> {
        let numbers = physical_drive_numbers(dos_devices()?.iter().map(String::as_str));
        let entries: Vec<DiskEntry> = numbers.into_iter().map(read_drive).collect();
        Some(disk_rows(&entries))
    }

    /// Every DOS device name, growing the buffer until the list fits.
    fn dos_devices() -> Option<Vec<String>> {
        let mut buffer = vec![0_u16; 64 * 1024];
        for _ in 0..6 {
            // SAFETY: the buffer is writable for its stated length; a null name lists every device.
            let written = unsafe {
                QueryDosDeviceW(std::ptr::null(), buffer.as_mut_ptr(), buffer.len() as u32)
            };
            if written != 0 {
                return Some(multi_sz(&buffer[..written as usize]));
            }
            // SAFETY: GetLastError has no preconditions.
            if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
                return None;
            }
            buffer.resize(buffer.len() * 2, 0);
        }
        None
    }

    fn read_drive(number: u32) -> DiskEntry {
        let path: Vec<u16> = std::ffi::OsStr::new(&format!(r"\\.\PhysicalDrive{number}"))
            .encode_wide()
            .chain(Some(0))
            .collect();
        // SAFETY: the path is NUL-terminated; no access rights are asked, so only queries work.
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return DiskEntry {
                number,
                descriptor: None,
                counters: DiskCounters::Failed,
            };
        }
        let counters = performance(handle);
        let descriptor = descriptor(handle);
        // SAFETY: the handle came from CreateFileW and is closed once.
        unsafe { CloseHandle(handle) };
        DiskEntry {
            number,
            descriptor,
            counters,
        }
    }

    fn performance(handle: windows_sys::Win32::Foundation::HANDLE) -> DiskCounters {
        let mut counters = DISK_PERFORMANCE::default();
        let mut returned = 0_u32;
        // SAFETY: the output buffer is a writable DISK_PERFORMANCE of the stated size.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_DISK_PERFORMANCE,
                std::ptr::null(),
                0,
                std::ptr::addr_of_mut!(counters).cast(),
                std::mem::size_of::<DISK_PERFORMANCE>() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            // SAFETY: GetLastError has no preconditions.
            return match unsafe { GetLastError() } {
                ERROR_NOT_READY | ERROR_NO_MEDIA_IN_DRIVE => DiskCounters::NoMedia,
                _ => DiskCounters::Failed,
            };
        }
        if (returned as usize) < std::mem::size_of::<DISK_PERFORMANCE>() {
            return DiskCounters::Failed;
        }
        DiskCounters::Read {
            bytes_read: counters.BytesRead,
            bytes_written: counters.BytesWritten,
            reads: counters.ReadCount,
            writes: counters.WriteCount,
        }
    }

    fn descriptor(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<DiskDescriptor> {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        // Descriptors with their strings fit in a page.
        let mut buffer = vec![0_u8; 4096];
        let mut returned = 0_u32;
        // SAFETY: the query and the output buffer are valid for their stated sizes.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                std::ptr::addr_of!(query).cast(),
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        buffer.truncate(returned as usize);
        parse_storage_descriptor(&buffer)
    }
}

#[cfg(windows)]
pub(super) use system::{disk, network};

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
