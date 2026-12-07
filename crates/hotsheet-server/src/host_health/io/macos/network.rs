use super::{
    super::{CounterRow, kind::classify},
    CounterSnapshot, ports, registry,
};
use core_foundation::string::CFString;
use std::{
    collections::{HashMap, HashSet},
    ffi::CStr,
    io::Error,
    mem::{offset_of, size_of},
    ptr,
};

const MAX_SNAPSHOT_BYTES: usize = 1024 * 1024;
const RECORD_SIZE: usize = size_of::<libc::ifmibdata>();
const DATA: usize = offset_of!(libc::ifmibdata, ifmd_data);

struct LinkCounters<'a> {
    name: &'a CStr,
    link_type: u8,
    received: u64,
    transmitted: u64,
}

pub(super) fn snapshot() -> Option<CounterSnapshot<2>> {
    let hardware = hardware_interfaces();
    let mut port_types = ports::PortTypes::lock();
    let buffer = mib_snapshot()?;
    let records = buffer.chunks_exact(RECORD_SIZE);
    if !records.remainder().is_empty() {
        return None;
    }

    let mut names = HashSet::new();
    let mut indices = HashSet::new();
    let mut rows = Vec::new();
    for record in records {
        let Some(link) = read_link(record)? else {
            continue;
        };
        // SAFETY: the CStr guarantees a NUL-terminated name while the kernel looks it up.
        let index = unsafe { libc::if_nametoindex(link.name.as_ptr()) };
        // An interface disappearing between the MIB read and this lookup leaves a gap.
        if index == 0 {
            continue;
        }
        let name = link.name.to_str().ok()?;
        if !names.insert(name) || !indices.insert(index) {
            return None;
        }
        let registry_id = hardware.as_ref().and_then(|hardware| hardware.get(name));
        rows.push(CounterRow {
            id: registry_id.map_or_else(
                || format!("link-{index}-{}-{name}", link.link_type),
                |id| format!("link-{id:x}"),
            ),
            name: name.to_owned(),
            counters: [Some(link.received), Some(link.transmitted)],
            aggregate_member: registry_id.is_some(),
            kind: Some(classify(
                name,
                Some(link.link_type),
                port_types.get(name).as_deref(),
                registry_id.is_some(),
            )),
        });
    }
    let aggregate_complete = hardware
        .as_ref()
        .is_some_and(|hardware| hardware.keys().all(|name| names.contains(name.as_str())));
    Some(CounterSnapshot {
        rows,
        aggregate_complete,
    })
}

fn hardware_interfaces() -> Option<HashMap<String, u64>> {
    let mut hardware = HashMap::new();
    // IOKit Ethernet controllers include physical Wi-Fi/Ethernet interfaces.
    // Routing-only bridges, VLANs and tunnels can still expose per-interface rates.
    for entry in registry::matching(c"IOEthernetInterface")? {
        let Some(name) = entry.property::<CFString>("BSD Name") else {
            continue;
        };
        if hardware.insert(name.to_string(), entry.id()?).is_some() {
            return None;
        }
    }
    Some(hardware)
}

fn mib_snapshot() -> Option<Vec<u8>> {
    // The interface statistics MIB returns if_data64 directly. Darwin's routing
    // table messages may carry narrowed counters for ordinary applications.
    let mut mib = [
        libc::CTL_NET,
        libc::PF_LINK,
        libc::NETLINK_GENERIC,
        libc::IFMIB_IFALLDATA,
        0,
        libc::IFDATA_GENERAL,
    ];
    // Interface changes can enlarge the message set between sizing and collection.
    for _ in 0..2 {
        let mut size = 0;
        // SAFETY: the MIB array and size output are live. A null result buffer asks for its size.
        let result = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                ptr::null_mut(),
                &mut size,
                ptr::null_mut(),
                0,
            )
        };
        if result != 0 || size == 0 || size > MAX_SNAPSHOT_BYTES {
            return None;
        }

        let mut buffer = vec![0_u8; size];
        // SAFETY: the result buffer has exactly size writable bytes and the MIB remains live.
        let result = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                buffer.as_mut_ptr().cast(),
                &mut size,
                ptr::null_mut(),
                0,
            )
        };
        if result == 0 && size <= buffer.len() {
            buffer.truncate(size);
            return Some(buffer);
        }
        if result == 0
            || !matches!(
                Error::last_os_error().raw_os_error(),
                Some(libc::ENOMEM | libc::ENOBUFS)
            )
        {
            return None;
        }
    }
    None
}

fn read_link(record: &[u8]) -> Option<Option<LinkCounters<'_>>> {
    if record.len() != RECORD_SIZE {
        return None;
    }
    let name = CStr::from_bytes_until_nul(record.get(..libc::IF_NAMESIZE)?).ok()?;
    let flags = i32::from_ne_bytes(read(record, offset_of!(libc::ifmibdata, ifmd_flags))?);
    if name.is_empty() || flags & libc::IFF_LOOPBACK != 0 {
        return Some(None);
    }
    if !name
        .to_bytes()
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(Some(LinkCounters {
        name,
        link_type: record[DATA + offset_of!(libc::if_data64, ifi_type)],
        received: u64::from_ne_bytes(read(
            record,
            DATA + offset_of!(libc::if_data64, ifi_ibytes),
        )?),
        transmitted: u64::from_ne_bytes(read(
            record,
            DATA + offset_of!(libc::if_data64, ifi_obytes),
        )?),
    }))
}

fn read<const N: usize>(bytes: &[u8], offset: usize) -> Option<[u8; N]> {
    bytes.get(offset..offset + N)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_y85wkb_darwin_reads_full_width_counters_and_rejects_bad_records() {
        let mut record = vec![0; RECORD_SIZE];
        record[..3].copy_from_slice(b"en0");
        let rx = DATA + offset_of!(libc::if_data64, ifi_ibytes);
        let tx = DATA + offset_of!(libc::if_data64, ifi_obytes);
        let received = u64::from(u32::MAX) + 60;
        let transmitted = received * 2;
        record[rx..rx + 8].copy_from_slice(&received.to_ne_bytes());
        record[tx..tx + 8].copy_from_slice(&transmitted.to_ne_bytes());
        let link = read_link(&record).unwrap().unwrap();
        assert_eq!(link.name, c"en0");
        assert_eq!((link.received, link.transmitted), (received, transmitted));
        assert!(read_link(&record[..RECORD_SIZE - 1]).is_none());

        let flags = offset_of!(libc::ifmibdata, ifmd_flags);
        record[flags..flags + 4].copy_from_slice(&libc::IFF_LOOPBACK.to_ne_bytes());
        assert!(read_link(&record).unwrap().is_none());
        record[..libc::IF_NAMESIZE].fill(b'x');
        assert!(read_link(&record).is_none());
    }
}
