//! Linux disk and network counters for the host I/O rates (HS2-257Y7D).
//!
//! Disks come from `/proc/diskstats`, kept only for whole devices a hardware device backs:
//! `/sys/block/<name>` lists whole devices (never partitions), and its `device` link exists
//! only for real or paravirtual hardware, so loop, device-mapper, md, zram and other software
//! storage layers stay out. The kernel always counts sectors of 512 bytes there. A device's
//! instance id carries its `diskseq` when the kernel has one, so a disk replaced under the same
//! name starts a new row instead of a negative rate.
//!
//! Network interfaces come from `/sys/class/net/<name>/statistics`, 64-bit on 64-bit kernels.
//! An interface with a `device` link is a network card and counts toward the total; bridges,
//! tunnels, VPNs, containers and loopback keep their own rows (loopback is left out) but stay
//! out of it, because their traffic also crosses a counted card. The total is reported only
//! when every counted card was read.
//!
//! Every reader takes the file-system root, so the parsers are tested on any host against a
//! fixture tree; only the Linux sampler reads `/`.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))] // HS2-257Y7D: only the Linux sampler reads the host; the fixture tests run everywhere.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::{CounterRow, CounterSnapshot, InterfaceKind, kind::classify};

/// Name prefixes of Linux container and VM links, whatever follows them.
const LINUX_VIRTUAL_PREFIXES: &[&str] = &["veth", "cni", "flannel", "cali", "vnet", "lxc", "virbr"];

/// Bytes in one `/proc/diskstats` sector, whatever the device's own sector size.
const SECTOR_BYTES: u64 = 512;

pub(super) fn disk() -> Option<CounterSnapshot<4>> {
    disk_at(Path::new("/"))
}

pub(super) fn network() -> Option<CounterSnapshot<2>> {
    network_at(Path::new("/"))
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

/// Physical whole-disk counters under `root`.
pub(super) fn disk_at(root: &Path) -> Option<CounterSnapshot<4>> {
    let stats = fs::read_to_string(root.join("proc/diskstats")).ok()?;
    let block = root.join("sys/block");
    let mut rows = Vec::new();
    let mut names = HashSet::new();
    let mut aggregate_complete = true;
    for line in stats.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [major, minor, name, ..] = fields.as_slice() else {
            continue;
        };
        let device = block.join(name);
        // Partitions are not listed in /sys/block; software layers have no hardware device.
        if !device.is_dir() || !device.join("device").exists() {
            continue;
        }
        // reads completed, sectors read, writes completed, sectors written.
        let counter = |index: usize| fields.get(index).and_then(|f| f.parse::<u64>().ok());
        let (Some(reads), Some(read_sectors), Some(writes), Some(written_sectors)) =
            (counter(3), counter(5), counter(7), counter(9))
        else {
            aggregate_complete = false;
            continue;
        };
        if !names.insert((*name).to_owned()) {
            return None;
        }
        let sequence = read_trimmed(&device.join("diskseq"))
            .filter(|seq| !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()));
        rows.push(CounterRow {
            id: match sequence {
                Some(seq) => format!("disk-{major}-{minor}-{seq}"),
                None => format!("disk-{major}-{minor}"),
            },
            name: (*name).to_owned(),
            counters: [
                read_sectors.checked_mul(SECTOR_BYTES),
                written_sectors.checked_mul(SECTOR_BYTES),
                Some(reads),
                Some(writes),
            ],
            aggregate_member: true,
            kind: None,
        });
    }
    Some(CounterSnapshot {
        rows,
        aggregate_complete,
    })
}

/// Interface counters under `root`; network cards are the total's members.
pub(super) fn network_at(root: &Path) -> Option<CounterSnapshot<2>> {
    let class = root.join("sys/class/net");
    let mut entries: Vec<_> = fs::read_dir(&class)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    entries.sort();
    let mut rows = Vec::new();
    let mut aggregate_complete = true;
    for name in entries {
        let interface = class.join(&name);
        // ARPHRD_LOOPBACK: loopback traffic never leaves the host.
        let link_type = read_trimmed(&interface.join("type")).and_then(|t| t.parse::<u16>().ok());
        if link_type == Some(772) || name == "lo" {
            continue;
        }
        let card = interface.join("device").exists();
        let counter = |file: &str| {
            read_trimmed(&interface.join("statistics").join(file)).and_then(|v| v.parse().ok())
        };
        let (received, transmitted) = (counter("rx_bytes"), counter("tx_bytes"));
        if received.is_none() && transmitted.is_none() {
            // An interface that vanished between the listing and the read leaves a gap; a card
            // that cannot be read leaves the total unknown.
            if card {
                aggregate_complete = false;
            }
            continue;
        }
        if card && (received.is_none() || transmitted.is_none()) {
            aggregate_complete = false;
        }
        let index = read_trimmed(&interface.join("ifindex")).unwrap_or_default();
        rows.push(CounterRow {
            id: format!("link-{index}-{name}"),
            kind: Some(interface_kind(&interface, &name, card)),
            name,
            counters: [received, transmitted],
            aggregate_member: card,
        });
    }
    Some(CounterSnapshot {
        rows,
        aggregate_complete,
    })
}

/// A Linux interface's best-guess type from its sysfs markers, then its name.
fn interface_kind(interface: &Path, name: &str, card: bool) -> InterfaceKind {
    if interface.join("wireless").exists() || interface.join("phy80211").exists() {
        return InterfaceKind::Wifi;
    }
    if card {
        return InterfaceKind::Ethernet;
    }
    if interface.join("tun_flags").exists() {
        return InterfaceKind::Vpn;
    }
    // Container and VM links carry generated suffixes (`veth1a2b3c`, `cali8f0e…`).
    if interface.join("bridge").exists()
        || interface.join("bonding").exists()
        || LINUX_VIRTUAL_PREFIXES
            .iter()
            .any(|prefix| name.len() > prefix.len() && name.starts_with(prefix))
    {
        return InterfaceKind::Virtual;
    }
    classify(name, None, None, false)
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
