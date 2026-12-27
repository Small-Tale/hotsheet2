//! The Windows process scan for stale-lock recovery (HS2-8D34QV, `docs/02` §2.12.2).
//!
//! Windows has no per-process list of open files to read, so the scan asks the other way
//! round, file by file: for every file under the store's Git directories it asks the file
//! system which processes hold it open (`NtQueryInformationFile` with
//! `FileProcessIdsUsingFileInformation`, the query the Restart Manager's `RmGetList` makes
//! for each registered file). Unlike `RmGetList`, it answers per file, so a process that
//! has only Hot Sheet's own coordination lock open is told apart from one that has the
//! index or a ref open. The answer covers every account's processes.
//!
//! Working directories come from each process's environment block (its PEB's
//! `ProcessParameters.CurrentDirectory`), read for every process this account may open.
//! Other accounts' and elevated processes cannot be opened and are skipped, as the Unix
//! scans skip other accounts' processes; the age threshold covers them.
//!
//! Both halves check themselves: the file query must list this process on its own open
//! coordination lock (checked by `holders`), and this process's own working directory must
//! be readable, or the scan fails and nothing is proven.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};

use windows_sys::Wdk::Storage::FileSystem::{
    FileProcessIdsUsingFileInformation, NtQueryInformationFile,
};
use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessBasicInformation, ProcessWow64Information,
};
use windows_sys::Win32::Foundation::{
    INVALID_HANDLE_VALUE, STATUS_BUFFER_OVERFLOW, STATUS_INFO_LENGTH_MISMATCH,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};

use super::{ProcessFiles, Targets};

/// More files than this under the Git directories and the scan gives up rather than hold
/// the transaction lock for minutes; `git gc` keeps a store far below it.
const MAX_FILES: usize = 200_000;

/// Every process with a file open under the store's Git directories, and every readable
/// process's working directory.
pub(super) fn scan_processes(targets: &Targets) -> Result<Vec<ProcessFiles>, String> {
    let names = process_names()?;
    let mut processes: BTreeMap<u32, ProcessFiles> = BTreeMap::new();
    let self_pid = std::process::id();
    for (&pid, name) in &names {
        match working_directory(pid) {
            Some(cwd) => {
                let cwd = hotsheet_sync::paths::canonicalize(&cwd).unwrap_or(cwd);
                processes.insert(
                    pid,
                    ProcessFiles {
                        pid,
                        command: name.clone(),
                        cwd: Some(cwd),
                        open: Vec::new(),
                    },
                );
            }
            None if pid == self_pid => {
                return Err(
                    "the process check could not read this process's own working \
                            directory, so it cannot prove that no Git process runs in the store"
                        .to_string(),
                );
            }
            None => {}
        }
    }
    for path in files_under(&targets.git_dirs)? {
        for pid in pids_using(&path)? {
            processes
                .entry(pid)
                .or_insert_with(|| ProcessFiles {
                    pid,
                    command: names.get(&pid).cloned().unwrap_or_default(),
                    ..ProcessFiles::default()
                })
                .open
                .push(path.clone());
        }
    }
    Ok(processes.into_values().collect())
}

/// Every file (not directory) under `dirs`, without following links, each once.
fn files_under(dirs: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    let mut pending: Vec<PathBuf> = dirs.to_vec();
    while let Some(dir) = pending.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("could not list {}: {error}", dir.display())),
        };
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("could not list {}: {error}", dir.display()))?;
            let Ok(kind) = entry.file_type() else {
                continue; // removed meanwhile
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
                if files.len() > MAX_FILES {
                    return Err(format!(
                        "the store's Git directory holds more than {MAX_FILES} files, too many \
                         to check which processes have them open"
                    ));
                }
            }
        }
    }
    Ok(files)
}

/// The processes that have `path` open. A file removed meanwhile has none.
fn pids_using(path: &Path) -> Result<Vec<u32>, String> {
    // Attribute-only access never conflicts with the share modes of other opens.
    let file = match std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("could not check {}: {error}", path.display())),
    };
    // FILE_PROCESS_IDS_USING_FILE_INFORMATION: a ULONG count, then ULONG_PTR process ids
    // from the second pointer-sized slot on.
    let mut buffer: Vec<usize> = vec![0; 64];
    loop {
        let mut status_block = IO_STATUS_BLOCK::default();
        let bytes = u32::try_from(std::mem::size_of_val(buffer.as_slice()))
            .map_err(|_| "the process list is too large".to_string())?;
        // SAFETY: the handle is open for the call's duration, and `buffer` is writable for
        // `bytes` bytes and aligned for the structure the call writes.
        let status = unsafe {
            NtQueryInformationFile(
                file.as_raw_handle(),
                &raw mut status_block,
                buffer.as_mut_ptr().cast(),
                bytes,
                FileProcessIdsUsingFileInformation,
            )
        };
        if (status == STATUS_INFO_LENGTH_MISMATCH || status == STATUS_BUFFER_OVERFLOW)
            && buffer.len() < 1 << 20
        {
            buffer.resize(buffer.len() * 4, 0);
            continue;
        }
        if status < 0 {
            return Err(format!(
                "could not list the processes using {}: NTSTATUS {status:#010x}",
                path.display()
            ));
        }
        // The count is the low 32 bits of the first slot (all Windows targets are
        // little-endian); the slot's upper half is padding on 64-bit targets.
        let count = buffer[0] & 0xffff_ffff;
        let Some(ids) = buffer.get(1..=count) else {
            buffer.resize(buffer.len() * 4, 0);
            if buffer.len() > 1 << 20 {
                return Err(format!(
                    "could not list the processes using {}",
                    path.display()
                ));
            }
            continue;
        };
        return Ok(ids
            .iter()
            .filter_map(|&id| u32::try_from(id).ok())
            .collect());
    }
}

/// Every process's id and executable name (`git.exe`), from a Toolhelp snapshot.
fn process_names() -> Result<BTreeMap<u32, String>, String> {
    // SAFETY: no pointer arguments; the result is checked before use.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return Err(format!(
            "could not list processes: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: a valid handle this function owns; closed once on drop.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(u32::MAX),
        ..PROCESSENTRY32W::default()
    };
    let mut names = BTreeMap::new();
    // SAFETY: `entry` is a writable PROCESSENTRY32W with `dwSize` set.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        let exe = &entry.szExeFile;
        let len = exe.iter().position(|&unit| unit == 0).unwrap_or(exe.len());
        names.insert(entry.th32ProcessID, String::from_utf16_lossy(&exe[..len]));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    Ok(names)
}

/// `pid`'s current working directory, or `None` when the process cannot be opened or read
/// (another account's, elevated, or exited).
fn working_directory(pid: u32) -> Option<PathBuf> {
    if pid == 0 {
        return None;
    }
    // SAFETY: no pointer arguments; the result is checked before use.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: a valid handle this function owns; closed once on drop.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let handle = process.as_raw_handle();
    let units = match wow64_peb(handle) {
        // A 32-bit process on 64-bit Windows keeps its live directory in its 32-bit PEB:
        // PEB32.ProcessParameters at 0x10, its CurrentDirectory.DosPath at 0x24.
        Some(peb32) => {
            let params = read::<u32>(handle, peb32.checked_add(0x10)?)?;
            let string =
                read::<UnicodeString32>(handle, usize::try_from(params).ok()?.checked_add(0x24)?)?;
            read_units(handle, usize::try_from(string.buffer).ok()?, string.length)?
        }
        // PEB.ProcessParameters at 0x20, its CurrentDirectory.DosPath at 0x38.
        None => {
            let peb = basic_peb(handle)?;
            let params = read::<usize>(handle, peb.checked_add(0x20)?)?;
            let string = read::<UnicodeString64>(handle, params.checked_add(0x38)?)?;
            read_units(handle, usize::try_from(string.buffer).ok()?, string.length)?
        }
    };
    (!units.is_empty()).then(|| PathBuf::from(OsString::from_wide(&units)))
}

/// `UNICODE_STRING` as a 64-bit process lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UnicodeString64 {
    length: u16,
    _maximum_length: u16,
    _padding: u32,
    buffer: u64,
}

/// `UNICODE_STRING` as a 32-bit process lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UnicodeString32 {
    length: u16,
    _maximum_length: u16,
    buffer: u32,
}

/// `PROCESS_BASIC_INFORMATION` (declared here to avoid the PEB type's feature set).
#[repr(C)]
#[derive(Default)]
struct BasicInformation {
    _exit_status: i32,
    peb_base_address: usize,
    _affinity_mask: usize,
    _base_priority: i32,
    _unique_process_id: usize,
    _inherited_from_unique_process_id: usize,
}

/// The 32-bit PEB's address of a WOW64 process; `None` for a native one.
fn wow64_peb(process: RawHandle) -> Option<usize> {
    let mut peb32: usize = 0;
    // SAFETY: `peb32` is writable for the pointer-sized answer this class returns.
    let status = unsafe {
        NtQueryInformationProcess(
            process,
            ProcessWow64Information,
            (&raw mut peb32).cast(),
            u32::try_from(std::mem::size_of::<usize>()).ok()?,
            std::ptr::null_mut(),
        )
    };
    (status >= 0 && peb32 != 0).then_some(peb32)
}

/// The native PEB's address.
fn basic_peb(process: RawHandle) -> Option<usize> {
    let mut info = BasicInformation::default();
    // SAFETY: `info` is writable for the structure this class returns.
    let status = unsafe {
        NtQueryInformationProcess(
            process,
            ProcessBasicInformation,
            (&raw mut info).cast(),
            u32::try_from(std::mem::size_of::<BasicInformation>()).ok()?,
            std::ptr::null_mut(),
        )
    };
    (status >= 0 && info.peb_base_address != 0).then_some(info.peb_base_address)
}

/// One plain value read from another process's memory.
fn read<T: Copy + Default>(process: RawHandle, address: usize) -> Option<T> {
    let mut value = T::default();
    let mut copied = 0usize;
    // SAFETY: `value` is writable for `size_of::<T>()` bytes; the remote address is only
    // read by the kernel, which fails the call when it is not readable.
    let ok = unsafe {
        ReadProcessMemory(
            process,
            std::ptr::with_exposed_provenance::<core::ffi::c_void>(address),
            (&raw mut value).cast(),
            std::mem::size_of::<T>(),
            &raw mut copied,
        )
    };
    (ok != 0 && copied == std::mem::size_of::<T>()).then_some(value)
}

/// `bytes` bytes of UTF-16 at `address` in another process.
fn read_units(process: RawHandle, address: usize, bytes: u16) -> Option<Vec<u16>> {
    if address == 0 || !bytes.is_multiple_of(2) {
        return None;
    }
    let mut units = vec![0u16; usize::from(bytes / 2)];
    let mut copied = 0usize;
    // SAFETY: `units` is writable for `bytes` bytes; see `read`.
    let ok = unsafe {
        ReadProcessMemory(
            process,
            std::ptr::with_exposed_provenance::<core::ffi::c_void>(address),
            units.as_mut_ptr().cast(),
            usize::from(bytes),
            &raw mut copied,
        )
    };
    (ok != 0 && copied == usize::from(bytes)).then_some(units)
}
