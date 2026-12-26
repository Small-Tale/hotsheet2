//! HS2-ZMY1FZ: the Windows row builders against synthetic `GetIfTable2`, `DISK_PERFORMANCE` and
//! storage descriptor values.
use super::*;

fn link(index: u32, alias: &str, if_type: u32, flags: u8, up: bool) -> InterfaceEntry {
    InterfaceEntry {
        luid: 0x0006_0000_0100_0000 | u64::from(index),
        index,
        alias: alias.to_owned(),
        if_type,
        flags,
        up,
        received: 1_000 * u64::from(index),
        transmitted: 500 * u64::from(index),
    }
}

const ETHERNET: u32 = 6;
const TUNNEL: u32 = 131;
const PROP_VIRTUAL: u32 = 53;

#[test]
fn hs2_zmy1fz_network_counts_hardware_and_keeps_filters_and_loopback_out() {
    let snapshot = network_rows(&[
        link(4, "Ethernet", ETHERNET, FLAG_HARDWARE_INTERFACE, true),
        // The same adapter again under a lightweight filter, hardware flag and all.
        link(
            5,
            "Ethernet-WFP Native MAC Layer LightWeight Filter-0000",
            ETHERNET,
            FLAG_HARDWARE_INTERFACE | FLAG_FILTER_INTERFACE,
            true,
        ),
        link(
            1,
            "Loopback Pseudo-Interface 1",
            IF_TYPE_SOFTWARE_LOOPBACK,
            0,
            true,
        ),
        link(
            9,
            "Wi-Fi",
            IF_TYPE_IEEE80211,
            FLAG_HARDWARE_INTERFACE,
            false,
        ),
        link(12, "vEthernet (Default Switch)", ETHERNET, 0, true),
        link(14, "WireGuard", PROP_VIRTUAL, 0, true),
        link(15, "Teredo Tunneling Pseudo-Interface", TUNNEL, 0, false),
        link(16, "WAN Miniport (PPPOE)", IF_TYPE_PPP, 0, false),
        link(17, "Dial-up", IF_TYPE_PPP, 0, true),
        link(
            18,
            "Cellular",
            IF_TYPE_WWANPP2,
            FLAG_HARDWARE_INTERFACE,
            true,
        ),
        link(19, "  ", ETHERNET, FLAG_HARDWARE_INTERFACE, true),
    ]);
    assert!(snapshot.aggregate_complete);
    let rows: Vec<_> = snapshot
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.aggregate_member, row.kind))
        .collect();
    assert_eq!(
        rows,
        [
            ("Ethernet", true, Some(InterfaceKind::Ethernet)),
            // A hardware interface keeps its row while down.
            ("Wi-Fi", true, Some(InterfaceKind::Wifi)),
            (
                "vEthernet (Default Switch)",
                false,
                Some(InterfaceKind::Virtual)
            ),
            ("WireGuard", false, Some(InterfaceKind::Virtual)),
            ("Dial-up", false, Some(InterfaceKind::Vpn)),
            ("Cellular", true, Some(InterfaceKind::Cellular)),
            ("if#19", true, Some(InterfaceKind::Ethernet)),
        ]
    );
    let ethernet = &snapshot.rows[0];
    assert_eq!(ethernet.id, "link-0006000001000004-4");
    assert_eq!(ethernet.counters, [Some(4_000), Some(2_000)]);
}

#[test]
fn hs2_zmy1fz_a_replaced_adapter_is_a_new_instance() {
    let before = network_rows(&[link(4, "Ethernet", ETHERNET, FLAG_HARDWARE_INTERFACE, true)]);
    let mut replaced = link(4, "Ethernet", ETHERNET, FLAG_HARDWARE_INTERFACE, true);
    replaced.luid += 0x100;
    let after = network_rows(&[replaced]);
    assert_ne!(before.rows[0].id, after.rows[0].id);
}

#[test]
fn hs2_zmy1fz_interface_kinds_follow_the_interface_type() {
    assert_eq!(interface_kind(ETHERNET, true), InterfaceKind::Ethernet);
    assert_eq!(interface_kind(ETHERNET, false), InterfaceKind::Virtual);
    assert_eq!(interface_kind(IF_TYPE_IEEE80211, true), InterfaceKind::Wifi);
    assert_eq!(
        interface_kind(IF_TYPE_WWANPP, true),
        InterfaceKind::Cellular
    );
    assert_eq!(interface_kind(IF_TYPE_PPP, false), InterfaceKind::Vpn);
    assert_eq!(interface_kind(TUNNEL, false), InterfaceKind::Virtual);
}

/// A `STORAGE_DEVICE_DESCRIPTOR` with its strings after the fixed header, as the IOCTL returns.
fn descriptor_bytes(bus_type: i32, vendor: &str, product: &str, serial: &str) -> Vec<u8> {
    let mut bytes = vec![0_u8; 40];
    let mut offsets = [0_u32; 4];
    for (slot, text) in [(0, vendor), (1, product), (2, "1.0"), (3, serial)] {
        if !text.is_empty() {
            offsets[slot] = bytes.len() as u32;
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
    }
    bytes[0..4].copy_from_slice(&1_u32.to_le_bytes());
    let size = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    for (slot, offset) in offsets.iter().enumerate() {
        bytes[12 + slot * 4..16 + slot * 4].copy_from_slice(&offset.to_le_bytes());
    }
    bytes[28..32].copy_from_slice(&bus_type.to_le_bytes());
    bytes
}

const BUS_NVME: i32 = 17;
const BUS_USB: i32 = 7;

#[test]
fn hs2_zmy1fz_storage_descriptors_give_the_bus_and_identity() {
    let bytes = descriptor_bytes(BUS_NVME, "", "SYNTHETIC NVME 1TB", "SN-0001 ");
    assert_eq!(
        parse_storage_descriptor(&bytes),
        Some(DiskDescriptor {
            bus_type: BUS_NVME,
            identity: "SYNTHETIC NVME 1TB/SN-0001".into()
        })
    );
    // The product revision is not identity: firmware updates keep the row.
    let mut revised = bytes.clone();
    let at = revised.windows(3).position(|w| w == b"1.0").unwrap();
    revised[at..at + 3].copy_from_slice(b"2.0");
    assert_eq!(
        parse_storage_descriptor(&revised),
        parse_storage_descriptor(&bytes)
    );
    // An offset past the returned bytes is no string; a short buffer is no descriptor.
    let mut truncated = descriptor_bytes(BUS_USB, "VENDOR", "", "");
    truncated[12..16].copy_from_slice(&999_u32.to_le_bytes());
    assert_eq!(
        parse_storage_descriptor(&truncated),
        Some(DiskDescriptor {
            bus_type: BUS_USB,
            identity: String::new()
        })
    );
    assert_eq!(parse_storage_descriptor(&bytes[..20]), None);
}

fn drive(number: u32, bus_type: Option<i32>, identity: &str, counters: DiskCounters) -> DiskEntry {
    DiskEntry {
        number,
        descriptor: bus_type.map(|bus_type| DiskDescriptor {
            bus_type,
            identity: identity.to_owned(),
        }),
        counters,
    }
}

fn read(bytes_read: i64, bytes_written: i64, reads: u32, writes: u32) -> DiskCounters {
    DiskCounters::Read {
        bytes_read,
        bytes_written,
        reads,
        writes,
    }
}

#[test]
fn hs2_zmy1fz_disks_count_physical_drives_and_keep_virtual_ones_out() {
    let snapshot = disk_rows(&[
        drive(0, Some(BUS_NVME), "NVME/SN-0", read(4_096, 8_192, 3, 5)),
        drive(
            1,
            Some(BUS_TYPE_SPACES),
            "Microsoft/Storage Space",
            read(1, 1, 1, 1),
        ),
        drive(
            2,
            Some(BUS_TYPE_FILE_BACKED_VIRTUAL),
            "Msft/Virtual Disk",
            read(1, 1, 1, 1),
        ),
        drive(3, Some(BUS_TYPE_VIRTUAL), "", read(1, 1, 1, 1)),
        drive(4, Some(BUS_TYPE_UNKNOWN), "", read(1, 1, 1, 1)),
        drive(5, Some(BUS_USB), "Reader", DiskCounters::NoMedia),
        drive(6, Some(99), "", read(1, 1, 1, 1)),
    ]);
    assert!(snapshot.aggregate_complete);
    let rows: Vec<_> = snapshot
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.aggregate_member))
        .collect();
    assert_eq!(
        rows,
        [
            ("Disk 0", true),
            ("Disk 1", false),
            ("Disk 2", false),
            ("Disk 3", false),
            ("Disk 4", false),
            ("Disk 6", false),
        ]
    );
    let nvme = &snapshot.rows[0];
    assert_eq!(nvme.counters, [Some(4_096), Some(8_192), Some(3), Some(5)]);
    assert!(nvme.id.starts_with("disk-0-") && nvme.id.len() == "disk-0-".len() + 16);
    assert!(
        !nvme.id.contains("SN-0"),
        "the serial never appears in the id"
    );
    assert_eq!(snapshot.rows[3].id, "disk-3");
}

#[test]
fn hs2_zmy1fz_a_replaced_disk_is_a_new_instance_and_failed_reads_leave_the_total_unknown() {
    let first = disk_rows(&[drive(0, Some(BUS_NVME), "NVME/SN-0", read(1, 1, 1, 1))]);
    let swapped = disk_rows(&[drive(0, Some(BUS_NVME), "NVME/SN-9", read(1, 1, 1, 1))]);
    assert_ne!(first.rows[0].id, swapped.rows[0].id);

    let failed = disk_rows(&[
        drive(0, Some(BUS_NVME), "NVME/SN-0", read(1, 1, 1, 1)),
        drive(1, Some(BUS_NVME), "NVME/SN-1", DiskCounters::Failed),
    ]);
    assert!(!failed.aggregate_complete);
    assert_eq!(failed.rows.len(), 1);

    // Counters without a descriptor keep a row, but nothing says whether it is physical.
    let undescribed = disk_rows(&[drive(2, None, "", read(1, 1, 1, 1))]);
    assert!(!undescribed.aggregate_complete);
    assert_eq!(undescribed.rows[0].id, "disk-2");
    assert!(!undescribed.rows[0].aggregate_member);

    // A negative byte count is no value, never a wrapped one.
    let negative = disk_rows(&[drive(0, Some(BUS_NVME), "NVME/SN-0", read(-1, 1, 1, 1))]);
    assert_eq!(negative.rows[0].counters[0], None);
}

#[test]
fn hs2_zmy1fz_dos_device_names_list_physical_drives() {
    let units: Vec<u16> = "C:\0PhysicalDrive1\0Volume{x}\0PhysicalDrive0\0PhysicalDriveX\0PhysicalDrive\0PhysicalDrive10\0PhysicalDrive1\0\0ignored\0"
        .encode_utf16()
        .collect();
    let names = multi_sz(&units);
    assert_eq!(names.len(), 8);
    assert_eq!(
        physical_drive_numbers(names.iter().map(String::as_str)),
        [0, 1, 10]
    );
    assert!(multi_sz(&[0, 0]).is_empty());
}

/// The readers on the real host: two samples a moment apart give rates for at least one disk
/// and one interface. Runs natively on the Platforms Windows targets. Numbers only.
#[cfg(windows)]
#[test]
fn hs2_zmy1fz_the_real_windows_host_reports_disk_and_network_rates() {
    use super::super::{CounterSampler, IoStatus, Rates};
    use std::collections::HashSet;
    use std::time::{Duration, Instant};
    let mut disks = CounterSampler::<4>::default();
    let mut links = CounterSampler::<2>::default();
    let start = Instant::now();
    let first_disks = disk().expect("the physical drive list");
    let first_links = network().expect("the interface table");
    eprintln!(
        "disks: {:?} complete={}; links: {:?}",
        first_disks
            .rows
            .iter()
            .map(|row| (&row.name, row.aggregate_member))
            .collect::<Vec<_>>(),
        first_disks.aggregate_complete,
        first_links
            .rows
            .iter()
            .map(|row| (&row.name, row.aggregate_member, row.kind))
            .collect::<Vec<_>>(),
    );
    let disk_ids: HashSet<_> = first_disks.rows.iter().map(|row| &row.id).collect();
    assert_eq!(
        disk_ids.len(),
        first_disks.rows.len(),
        "disk ids are unique"
    );
    let link_ids: HashSet<_> = first_links.rows.iter().map(|row| &row.id).collect();
    assert_eq!(
        link_ids.len(),
        first_links.rows.len(),
        "interface ids are unique"
    );
    assert!(
        first_disks
            .rows
            .iter()
            .all(|row| row.counters.iter().all(Option::is_some))
    );
    disks.sample::<Rates<4>>(start, Some(Some(first_disks)));
    links.sample::<Rates<2>>(start, Some(Some(first_links)));
    // Rates need real elapsed time between two readings, as the live sampler's do.
    std::thread::sleep(Duration::from_millis(200));
    let later = start + Duration::from_millis(200);
    let (disk_status, _, disk_rows) = disks.sample::<Rates<4>>(later, Some(disk()));
    let (link_status, _, link_rows) = links.sample::<Rates<2>>(later, Some(network()));
    assert!(!disk_rows.is_empty(), "a Windows host has a physical drive");
    assert_eq!(disk_status, IoStatus::Ready);
    assert!(
        !link_rows.is_empty(),
        "a Windows host has a network interface"
    );
    assert_eq!(link_status, IoStatus::Ready);
    let rates = disk_rows
        .iter()
        .flat_map(|row| row.rates)
        .chain(link_rows.iter().flat_map(|row| row.rates));
    assert!(rates.flatten().all(|rate| rate.is_finite() && rate >= 0.0));
}
