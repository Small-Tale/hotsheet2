//! File identity queried from a live Windows handle.

use std::{fs::File, io, mem, os::windows::io::AsRawHandle};

use windows_sys::Win32::Storage::FileSystem::{
    FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
};

pub(crate) fn file_id(file: &File) -> io::Result<FILE_ID_INFO> {
    let mut result = FILE_ID_INFO::default();
    // SAFETY: The handle stays live and FileIdInfo writes an exact FILE_ID_INFO.
    let success = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut result as *mut FILE_ID_INFO).cast(),
            mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if success == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(result)
}
