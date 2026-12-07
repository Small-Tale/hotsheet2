//! The system's hardware-port type for each BSD interface name (HS2-R5W6CP), the same
//! source as `networksetup -listallhardwareports`. Wi-Fi and wired Ethernet share a link
//! type, so this is what tells them apart. The list is read again only when the sampler
//! meets a name it has not looked up before, not on every two-second sample.

use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, CFTypeRef, TCFType},
    string::{CFString, CFStringRef},
};
use hotsheet_sync::LockExt;
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, MutexGuard},
};

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCNetworkInterfaceCopyAll() -> CFArrayRef;
    fn SCNetworkInterfaceGetBSDName(interface: CFTypeRef) -> CFStringRef;
    fn SCNetworkInterfaceGetInterfaceType(interface: CFTypeRef) -> CFStringRef;
}

#[derive(Default)]
struct Cache {
    types: HashMap<String, String>,
    looked_up: HashSet<String>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

pub(super) struct PortTypes {
    cache: MutexGuard<'static, Option<Cache>>,
    refreshed: bool,
}

impl PortTypes {
    pub(super) fn lock() -> Self {
        Self {
            cache: CACHE.lock_or_recover(),
            refreshed: false,
        }
    }

    /// The port type for `name`, re-reading the system list at most once per sample.
    pub(super) fn get(&mut self, name: &str) -> Option<String> {
        let cache = self.cache.get_or_insert_with(Cache::default);
        if !cache.looked_up.contains(name) {
            if !self.refreshed {
                cache.types = read_all();
                self.refreshed = true;
            }
            cache.looked_up.insert(name.to_owned());
        }
        cache.types.get(name).cloned()
    }
}

fn string(raw: CFStringRef) -> Option<String> {
    // SAFETY: a non-null Get-rule string stays valid while its interface is retained;
    // wrap_under_get_rule takes its own reference.
    (!raw.is_null()).then(|| unsafe { CFString::wrap_under_get_rule(raw) }.to_string())
}

fn read_all() -> HashMap<String, String> {
    // SAFETY: the Copy function returns an owned array or null.
    let raw = unsafe { SCNetworkInterfaceCopyAll() };
    if raw.is_null() {
        return HashMap::new();
    }
    // SAFETY: the non-null array came from a Copy function, so this takes its reference.
    let interfaces = unsafe { CFArray::<CFType>::wrap_under_create_rule(raw) };
    interfaces
        .iter()
        .filter_map(|interface| {
            let interface = interface.as_CFTypeRef();
            // SAFETY: each array item is a live SCNetworkInterface while the array is retained.
            let name = string(unsafe { SCNetworkInterfaceGetBSDName(interface) })?;
            // SAFETY: as above.
            let kind = string(unsafe { SCNetworkInterfaceGetInterfaceType(interface) })?;
            Some((name, kind))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_r5w6cp_reads_hardware_ports_once_per_new_name() {
        let mut ports = PortTypes::lock();
        // Any Mac lists at least one hardware port with a BSD name and a type.
        let first = read_all();
        assert!(first.values().all(|kind| !kind.is_empty()));
        let unknown = "hs2-r5w6cp-absent0";
        assert_eq!(ports.get(unknown), None);
        assert!(ports.refreshed);
        ports.refreshed = false;
        assert_eq!(ports.get(unknown), None);
        assert!(
            !ports.refreshed,
            "a name already looked up does not re-read the list"
        );
    }
}
