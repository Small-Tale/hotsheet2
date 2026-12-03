use core_foundation::{
    ConcreteCFType,
    base::{CFAllocatorRef, CFType, CFTypeRef, TCFType},
    dictionary::{CFDictionary, CFDictionaryRef},
    string::{CFString, CFStringRef},
};
use libc::{boolean_t, kern_return_t, mach_port_t};
use std::{ffi::CStr, num::NonZeroU32, ptr};

const MAX_ENTRIES: usize = 1_024;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(class: *const libc::c_char) -> CFDictionaryRef;
    fn IOServiceGetMatchingServices(
        main_port: mach_port_t,
        matching: CFDictionaryRef,
        existing: *mut mach_port_t,
    ) -> kern_return_t;
    fn IOIteratorNext(iterator: mach_port_t) -> mach_port_t;
    fn IOIteratorIsValid(iterator: mach_port_t) -> boolean_t;
    fn IOObjectRelease(object: mach_port_t) -> kern_return_t;
    fn IOObjectConformsTo(object: mach_port_t, class: *const libc::c_char) -> boolean_t;
    fn IORegistryEntryGetRegistryEntryID(entry: mach_port_t, id: *mut u64) -> kern_return_t;
    fn IORegistryEntryGetParentEntry(
        entry: mach_port_t,
        plane: *const libc::c_char,
        parent: *mut mach_port_t,
    ) -> kern_return_t;
    fn IORegistryEntryGetChildIterator(
        entry: mach_port_t,
        plane: *const libc::c_char,
        iterator: *mut mach_port_t,
    ) -> kern_return_t;
    fn IORegistryEntryCreateCFProperty(
        entry: mach_port_t,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
}

/// One owned IOKit registry entry or iterator.
pub(super) struct Object(NonZeroU32);

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns one reference to a nonzero IOKit handle.
        unsafe { IOObjectRelease(self.0.get()) };
    }
}

pub(super) fn matching(class: &CStr) -> Option<Vec<Object>> {
    let mut iterator = 0;
    // SAFETY: the class string is live and terminated. Matching consumes the
    // dictionary on all paths. The zero port selects the default IOKit main port.
    let result = unsafe {
        let dictionary = IOServiceMatching(class.as_ptr());
        if dictionary.is_null() {
            return None;
        }
        IOServiceGetMatchingServices(0, dictionary, &mut iterator)
    };
    Object::from_result(result, iterator)?.entries()
}

impl Object {
    fn from_result(result: kern_return_t, handle: mach_port_t) -> Option<Self> {
        (result == 0).then_some(())?;
        Some(Self(NonZeroU32::new(handle)?))
    }

    fn entries(&self) -> Option<Vec<Self>> {
        let mut entries = Vec::new();
        // SAFETY: the live iterator is borrowed, and each returned handle is owned.
        while let Some(entry) = NonZeroU32::new(unsafe { IOIteratorNext(self.0.get()) }) {
            if entries.len() == MAX_ENTRIES {
                drop(Self(entry));
                return None;
            }
            entries.push(Self(entry));
        }
        // SAFETY: the iterator remains live after exhaustion.
        (unsafe { IOIteratorIsValid(self.0.get()) } != 0).then_some(entries)
    }

    pub(super) fn conforms_to(&self, class: &CStr) -> bool {
        // SAFETY: the handle and NUL-terminated class string remain live for the call.
        unsafe { IOObjectConformsTo(self.0.get(), class.as_ptr()) != 0 }
    }

    pub(super) fn id(&self) -> Option<u64> {
        let mut id = 0;
        // SAFETY: the handle is live and id points to writable u64 storage.
        (unsafe { IORegistryEntryGetRegistryEntryID(self.0.get(), &mut id) } == 0).then_some(id)
    }

    pub(super) fn parent(&self) -> Option<Self> {
        let mut parent = 0;
        // SAFETY: the handle and plane string are live and the output is writable.
        let result = unsafe {
            IORegistryEntryGetParentEntry(self.0.get(), c"IOService".as_ptr(), &mut parent)
        };
        Self::from_result(result, parent)
    }

    pub(super) fn children(&self) -> Option<Vec<Self>> {
        let mut iterator = 0;
        // SAFETY: the handle and plane string are live and the output is writable.
        let result = unsafe {
            IORegistryEntryGetChildIterator(self.0.get(), c"IOService".as_ptr(), &mut iterator)
        };
        Self::from_result(result, iterator)?.entries()
    }

    pub(super) fn property<T: ConcreteCFType>(&self, key: &str) -> Option<T> {
        let key = CFString::new(key);
        // SAFETY: the handle and key stay live and null requests the default allocator.
        let raw = unsafe {
            IORegistryEntryCreateCFProperty(self.0.get(), key.as_concrete_TypeRef(), ptr::null(), 0)
        };
        if raw.is_null() {
            return None;
        }
        // SAFETY: a non-null result from the create function transfers one reference.
        unsafe { CFType::wrap_under_create_rule(raw) }.downcast_into()
    }
}

pub(super) fn field<T: ConcreteCFType>(dictionary: &CFDictionary, key: &str) -> Option<T> {
    let key = CFString::new(key);
    let value = *dictionary.find(key.as_CFTypeRef())?;
    if value.is_null() {
        return None;
    }
    // SAFETY: this IOKit property dictionary retains its CF values throughout the call.
    unsafe { CFType::wrap_under_get_rule(value) }.downcast_into()
}
