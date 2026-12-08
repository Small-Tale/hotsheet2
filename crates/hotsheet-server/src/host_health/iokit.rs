//! The small IOKit registry surface the macOS host readers share (HS2-TZBFQN GPU activity,
//! HS2-MS8V19 core kinds, HS2-5KN88Q GPU memory): owned registry handles, property
//! dictionaries, and plane traversal. Values are metrics only.

use core_foundation::base::{CFAllocatorRef, CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef};
use core_foundation::string::CFString;
use libc::{boolean_t, kern_return_t, mach_port_t};
use std::{ffi::CStr, num::NonZeroU32, ptr};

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
    fn IORegistryEntryGetRegistryEntryID(entry: mach_port_t, entry_id: *mut u64) -> kern_return_t;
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
    fn IORegistryEntryFromPath(main_port: mach_port_t, path: *const libc::c_char) -> mach_port_t;
    fn IORegistryEntryGetChildIterator(
        entry: mach_port_t,
        plane: *const libc::c_char,
        iterator: *mut mach_port_t,
    ) -> kern_return_t;
}

/// One owned reference to a nonzero IOKit handle (entry or iterator).
pub(super) struct IoObject(NonZeroU32);

impl Drop for IoObject {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference to a nonzero IOKit handle.
        unsafe { IOObjectRelease(self.0.get()) };
    }
}

impl IoObject {
    /// The registry entry id, unique for the entry's lifetime.
    pub(super) fn registry_id(&self) -> Option<u64> {
        let mut id = 0;
        // SAFETY: the live entry is borrowed and the ID out-pointer is writable.
        let result = unsafe { IORegistryEntryGetRegistryEntryID(self.0.get(), &mut id) };
        (result == 0 && id != 0).then_some(id)
    }

    /// The entry's parent in `plane`.
    pub(super) fn parent(&self, plane: &CStr) -> Option<Self> {
        let mut parent = 0;
        // SAFETY: the live entry and plane name are borrowed; the out-pointer is writable.
        let result =
            unsafe { IORegistryEntryGetParentEntry(self.0.get(), plane.as_ptr(), &mut parent) };
        if result != 0 {
            return None;
        }
        NonZeroU32::new(parent).map(Self)
    }

    /// A copy of the entry's property table.
    pub(super) fn properties(&self) -> Option<CFDictionary> {
        let mut properties = ptr::null_mut();
        // SAFETY: the live entry is borrowed, the out-pointer is writable, and
        // a null allocator requests the default. Success transfers ownership.
        let result = unsafe {
            IORegistryEntryCreateCFProperties(self.0.get(), &mut properties, ptr::null(), 0)
        };
        if result != 0 || properties.is_null() {
            return None;
        }
        // SAFETY: the successful call returned an owned property dictionary.
        Some(unsafe { CFDictionary::wrap_under_create_rule(properties.cast_const()) })
    }

    /// The entry's children in `plane`, or `None` when the traversal was invalidated.
    pub(super) fn children(&self, plane: &CStr) -> Option<Vec<Self>> {
        let mut iterator = 0;
        // SAFETY: the live entry and plane name are borrowed; on success the out-parameter
        // receives an owned iterator.
        let result =
            unsafe { IORegistryEntryGetChildIterator(self.0.get(), plane.as_ptr(), &mut iterator) };
        if result != 0 {
            return None;
        }
        drain(Self(NonZeroU32::new(iterator)?))
    }
}

/// Every entry an iterator yields; `None` when a topology change invalidated the traversal.
fn drain(iterator: IoObject) -> Option<Vec<IoObject>> {
    let mut entries = Vec::new();
    // SAFETY: the iterator remains live; each nonzero handle is an owned entry.
    while let Some(entry) = NonZeroU32::new(unsafe { IOIteratorNext(iterator.0.get()) }) {
        entries.push(IoObject(entry));
    }
    // SAFETY: the iterator is live.
    (unsafe { IOIteratorIsValid(iterator.0.get()) } != 0).then_some(entries)
}

/// The registry entry at `path` (for example `IODeviceTree:/cpus`).
pub(super) fn entry_from_path(path: &CStr) -> Option<IoObject> {
    // SAFETY: the path is a borrowed C string; a nonzero result is an owned entry.
    NonZeroU32::new(unsafe { IORegistryEntryFromPath(0, path.as_ptr()) }).map(IoObject)
}

/// Every registered service of `class`, or `None` when the lookup or traversal failed.
pub(super) fn matching_services(class: &CStr) -> Option<Vec<IoObject>> {
    let mut iterator = 0;
    // SAFETY: the class name is borrowed, matching consumes the dictionary, and the
    // out-parameter receives an owned iterator on success.
    let result = unsafe {
        let matching = IOServiceMatching(class.as_ptr());
        if matching.is_null() {
            return None;
        }
        IOServiceGetMatchingServices(0, matching, &mut iterator)
    };
    if result != 0 {
        return None;
    }
    drain(IoObject(NonZeroU32::new(iterator)?))
}

/// One property of a registry dictionary, retained.
pub(super) fn property(dictionary: &CFDictionary, key: &CFString) -> Option<CFType> {
    let value = dictionary.find(key.as_CFTypeRef())?;
    // SAFETY: IOKit registry properties are CF objects. The live dictionary
    // keeps the borrowed value valid until wrap_under_get_rule retains it.
    Some(unsafe { CFType::wrap_under_get_rule(*value) })
}
