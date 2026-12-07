use super::{super::CounterRow, CounterSnapshot, registry};
use core_foundation::{
    boolean::CFBoolean, dictionary::CFDictionary, number::CFNumber, string::CFString,
};
use std::collections::HashSet;

const COUNTERS: [&str; 4] = [
    "Bytes (Read)",
    "Bytes (Write)",
    "Operations (Read)",
    "Operations (Write)",
];

pub(super) fn snapshot() -> Option<CounterSnapshot<4>> {
    let mut aggregate_complete = true;
    let mut rows = Vec::new();
    let mut providers = HashSet::new();
    let mut names = HashSet::new();
    for driver in registry::matching(c"IOBlockStorageDriver")? {
        match disk_row(&driver) {
            Some(None) => {}
            Some(Some((provider, row)))
                if providers.insert(provider) && names.insert(row.name.clone()) =>
            {
                rows.push(row);
            }
            _ => aggregate_complete = false,
        }
    }
    Some(CounterSnapshot {
        rows,
        aggregate_complete,
    })
}

fn disk_row(driver: &registry::Object) -> Option<Option<(u64, CounterRow<4>)>> {
    // A real block-storage provider owns the counters beneath its whole BSD media.
    // Synthesized APFS and virtual disk-image layers do not qualify for the total.
    let provider = driver.parent()?;
    let protocol = provider.property::<CFDictionary>("Protocol Characteristics")?;
    let interconnect = registry::field::<CFString>(&protocol, "Physical Interconnect")?.to_string();
    match interconnect.as_str() {
        "Virtual Interface" => return Some(None),
        "ATA"
        | "SATA"
        | "SAS"
        | "ATAPI"
        | "USB"
        | "FireWire"
        | "Secure Digital"
        | "SCSI Parallel Interface"
        | "Fibre Channel Interface"
        | "PCI"
        | "PCI-Express"
        | "Apple Fabric" => {}
        _ => return None,
    }

    let mut media = driver.children()?.into_iter().filter(|child| {
        child.conforms_to(c"IOMedia")
            && child.property::<CFBoolean>("Whole").is_some_and(bool::from)
    });
    let whole = media.next()?;
    if media.next().is_some() {
        return None;
    }
    let name = whole.property::<CFString>("BSD Name")?.to_string();
    let suffix = name.strip_prefix("disk")?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let statistics = driver.property::<CFDictionary>("Statistics")?;
    let counters = COUNTERS
        .map(|key| u64::try_from(registry::field::<CFNumber>(&statistics, key)?.to_i64()?).ok());
    if counters[0].is_none() && counters[1].is_none() {
        return None;
    }
    let row = CounterRow {
        id: format!("disk-{:x}", whole.id()?),
        name,
        counters,
        aggregate_member: true,
        kind: None,
    };
    Some(Some((provider.id()?, row)))
}
