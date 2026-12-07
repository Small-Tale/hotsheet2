//! HS2-257Y7D: the Linux readers against synthetic sysfs and procfs trees.
use super::*;
use std::path::PathBuf;

struct Tree(tempfile::TempDir);

impl Tree {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn root(&self) -> &Path {
        self.0.path()
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn dir(&self, path: &str) -> PathBuf {
        let path = self.root().join(path);
        fs::create_dir_all(&path).unwrap();
        path
    }
    /// A whole block device; `hardware` adds the `device` link a real disk has.
    fn block(&self, name: &str, hardware: bool, diskseq: Option<&str>) {
        self.dir(&format!("sys/block/{name}"));
        if hardware {
            self.dir(&format!("sys/block/{name}/device"));
        }
        if let Some(seq) = diskseq {
            self.write(&format!("sys/block/{name}/diskseq"), &format!("{seq}\n"));
        }
    }
    fn link(&self, name: &str, card: bool, rx: Option<&str>, tx: Option<&str>, markers: &[&str]) {
        let base = format!("sys/class/net/{name}");
        self.dir(&base);
        self.write(&format!("{base}/ifindex"), "7\n");
        self.write(&format!("{base}/type"), "1\n");
        if card {
            self.dir(&format!("{base}/device"));
        }
        if let Some(rx) = rx {
            self.write(&format!("{base}/statistics/rx_bytes"), &format!("{rx}\n"));
        }
        if let Some(tx) = tx {
            self.write(&format!("{base}/statistics/tx_bytes"), &format!("{tx}\n"));
        }
        for marker in markers {
            self.dir(&format!("{base}/{marker}"));
        }
    }
}

/// `/proc/diskstats` line: reads, merged, sectors read, ms, writes, merged, sectors written, …
fn diskstat(
    major: u32,
    minor: u32,
    name: &str,
    reads: u64,
    read: u64,
    writes: u64,
    written: u64,
) -> String {
    format!(
        "{major:>4} {minor:>7} {name} {reads} 0 {read} 10 {writes} 0 {written} 20 0 30 30 0 0 0 0 0 0\n"
    )
}

#[test]
fn hs2_257y7d_disks_count_whole_hardware_devices_in_512_byte_sectors() {
    let tree = Tree::new();
    let stats = [
        diskstat(259, 0, "nvme0n1", 100, 2_000, 50, 4_000),
        diskstat(259, 1, "nvme0n1p1", 90, 1_800, 40, 3_000),
        diskstat(8, 0, "sda", 7, 16, 3, 8),
        diskstat(7, 0, "loop0", 5, 10, 0, 0),
        diskstat(253, 0, "dm-0", 60, 1_000, 30, 2_000),
        diskstat(9, 0, "md0", 1, 2, 3, 4),
        diskstat(252, 0, "zram0", 1, 8, 1, 8),
    ]
    .concat();
    tree.write("proc/diskstats", &stats);
    tree.block("nvme0n1", true, Some("9"));
    tree.block("sda", true, None);
    // Software storage layers are whole devices without hardware behind them.
    for name in ["loop0", "dm-0", "md0", "zram0"] {
        tree.block(name, false, None);
    }
    let snapshot = disk_at(tree.root()).unwrap();
    assert!(snapshot.aggregate_complete);
    let rows: Vec<_> = snapshot
        .rows
        .iter()
        .map(|row| {
            (
                row.id.as_str(),
                row.name.as_str(),
                row.counters,
                row.aggregate_member,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                "disk-259-0-9",
                "nvme0n1",
                [Some(1_024_000), Some(2_048_000), Some(100), Some(50)],
                true
            ),
            (
                "disk-8-0",
                "sda",
                [Some(8_192), Some(4_096), Some(7), Some(3)],
                true
            ),
        ]
    );
}

#[test]
fn hs2_257y7d_a_replaced_disk_is_a_new_instance_and_bad_lines_leave_the_total_unknown() {
    let tree = Tree::new();
    tree.write("proc/diskstats", &diskstat(8, 16, "sdb", 1, 2, 3, 4));
    tree.block("sdb", true, Some("12"));
    let first = disk_at(tree.root()).unwrap().rows.remove(0).id;
    // Detach and attach under the same name and numbers: the kernel's sequence moves on.
    tree.write("sys/block/sdb/diskseq", "13\n");
    let second = disk_at(tree.root()).unwrap().rows.remove(0).id;
    assert_ne!(first, second);

    // A truncated line for a hardware disk keeps its siblings but not the total.
    tree.write(
        "proc/diskstats",
        &format!(
            "{}   8      32 sdc 1 0\n",
            diskstat(8, 16, "sdb", 1, 2, 3, 4)
        ),
    );
    tree.block("sdc", true, None);
    let snapshot = disk_at(tree.root()).unwrap();
    assert!(!snapshot.aggregate_complete);
    assert_eq!(snapshot.rows.len(), 1);

    // No diskstats at all: unreadable, not an empty success.
    assert!(disk_at(Tree::new().root()).is_none());
    // A duplicated device name is an inconsistent read.
    tree.write(
        "proc/diskstats",
        &[
            diskstat(8, 16, "sdb", 1, 2, 3, 4),
            diskstat(8, 16, "sdb", 1, 2, 3, 4),
        ]
        .concat(),
    );
    assert!(disk_at(tree.root()).is_none());
}

#[test]
fn hs2_257y7d_network_counts_cards_and_keeps_virtual_links_out_of_the_total() {
    let tree = Tree::new();
    tree.link("eth0", true, Some("1000"), Some("2000"), &[]);
    tree.link("wlan0", true, Some("30"), Some("40"), &["wireless"]);
    tree.link("docker0", false, Some("5"), Some("6"), &["bridge"]);
    tree.link("br0", false, Some("5"), Some("6"), &["bridge"]);
    tree.link("bond0", false, Some("5"), Some("6"), &["bonding"]);
    tree.link("tun0", false, Some("7"), Some("8"), &["tun_flags"]);
    tree.link("wg0", false, Some("9"), Some("10"), &[]);
    tree.link("veth1a2b", false, Some("11"), Some("12"), &[]);
    tree.link("wwan0", false, Some("1"), Some("1"), &[]);
    tree.link("mystery0", false, Some("1"), Some("1"), &[]);
    tree.link("lo", false, Some("99"), Some("99"), &[]);
    tree.write("sys/class/net/lo/type", "772\n");
    let snapshot = network_at(tree.root()).unwrap();
    assert!(snapshot.aggregate_complete);
    let rows: Vec<_> = snapshot
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.aggregate_member, row.kind.unwrap()))
        .collect();
    use InterfaceKind::*;
    assert_eq!(
        rows,
        [
            ("bond0", false, Virtual),
            ("br0", false, Virtual),
            ("docker0", false, Virtual),
            ("eth0", true, Ethernet),
            ("mystery0", false, Other),
            ("tun0", false, Vpn),
            ("veth1a2b", false, Virtual),
            ("wg0", false, Vpn),
            ("wlan0", true, Wifi),
            ("wwan0", false, Cellular),
        ]
    );
    let eth = &snapshot.rows[3];
    assert_eq!(eth.id, "link-7-eth0");
    assert_eq!(eth.counters, [Some(1000), Some(2000)]);
}

#[test]
fn hs2_257y7d_an_unreadable_card_leaves_the_total_unknown_but_a_virtual_link_does_not() {
    let tree = Tree::new();
    tree.link("eth0", true, Some("1"), Some("2"), &[]);
    tree.link("veth0", false, None, None, &[]);
    let snapshot = network_at(tree.root()).unwrap();
    assert!(
        snapshot.aggregate_complete,
        "a vanished virtual link is only a gap"
    );
    assert_eq!(snapshot.rows.len(), 1);

    tree.link("eth1", true, Some("3"), None, &[]);
    let snapshot = network_at(tree.root()).unwrap();
    assert!(!snapshot.aggregate_complete, "a half-read card");
    assert_eq!(snapshot.rows.len(), 2);
    assert_eq!(snapshot.rows[1].counters, [Some(3), None]);

    tree.link("eth2", true, None, None, &[]);
    assert!(!network_at(tree.root()).unwrap().aggregate_complete);
    // No sysfs at all: unreadable.
    assert!(network_at(Tree::new().root()).is_none());
}

/// The readers on the real host: two samples a moment apart make rates for at least one
/// disk and one interface. Numbers only; nothing is recorded.
#[cfg(target_os = "linux")]
#[test]
fn hs2_257y7d_the_real_linux_host_reports_disk_and_network_rates() {
    use super::super::{CounterSampler, IoStatus, Rates};
    use std::time::{Duration, Instant};
    let mut disks = CounterSampler::<4>::default();
    let mut links = CounterSampler::<2>::default();
    let start = Instant::now();
    disks.sample::<Rates<4>>(start, Some(disk()));
    links.sample::<Rates<2>>(start, Some(network()));
    std::thread::sleep(Duration::from_millis(200));
    let later = start + Duration::from_millis(200);
    let (disk_status, _, disk_rows) = disks.sample::<Rates<4>>(later, Some(disk()));
    let (link_status, _, link_rows) = links.sample::<Rates<2>>(later, Some(network()));
    assert!(
        !disk_rows.is_empty(),
        "a Linux host has a whole hardware disk"
    );
    assert_eq!(disk_status, IoStatus::Ready);
    assert!(
        !link_rows.is_empty(),
        "a Linux host has a network interface"
    );
    assert_eq!(link_status, IoStatus::Ready);
}
