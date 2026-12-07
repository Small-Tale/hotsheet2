//! HS2-RMHAJR: one isolated `HOTSHEET_HOME` per test process that does not outlive it.
//!
//! `cargo nextest` runs each test in its own process, so a per-process home made under the
//! system temp directory and never removed left one directory per test run. The home is
//! removed when the process exits (on Unix through `atexit`), and homes of the same prefix
//! older than [`STALE_AFTER`] are swept when a new one is made, which also covers a process
//! that was killed. Nextest stops a test after ten minutes, so no live home is that old.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// A home this old belongs to a process that is gone.
pub const STALE_AFTER: Duration = Duration::from_secs(2 * 60 * 60);

static REMOVE_AT_EXIT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The process's home under `<temp>/<prefix><pid>`, created empty now and removed at exit.
pub fn process_home(prefix: &str) -> PathBuf {
    let temp = std::env::temp_dir();
    sweep_stale(&temp, prefix, SystemTime::now());
    let mut pending = REMOVE_AT_EXIT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = temp.join(format!("{prefix}{}", std::process::id()));
    if pending.contains(&path) {
        return path;
    }
    let path = fresh_home(&temp, prefix, std::process::id());
    if pending.is_empty() {
        register_exit_hook();
    }
    pending.push(path.clone());
    path
}

/// HS2-AFV7BN: `<temp>/<prefix><pid>`, empty. A directory already there belongs to an
/// earlier process with the same (reused) pid that was killed before its exit hook ran,
/// since no live process shares this one's pid. Its leftovers, such as the machine's
/// provider registry, would leak into this process's tests, so it is removed first.
pub fn fresh_home(temp: &Path, prefix: &str, pid: u32) -> PathBuf {
    let path = temp.join(format!("{prefix}{pid}"));
    match std::fs::remove_dir_all(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("remove the leftover test home {}: {error}", path.display()),
    }
    std::fs::create_dir_all(&path).expect("create the test process home");
    path
}

/// Remove `<prefix>*` directories in `temp` last modified before `now - STALE_AFTER`.
pub fn sweep_stale(temp: &Path, prefix: &str, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(pid) = name.strip_prefix(prefix) else {
            continue;
        };
        if pid.is_empty() || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_AFTER);
        if stale {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(unix)]
fn register_exit_hook() {
    extern "C" fn remove_homes() {
        let pending = REMOVE_AT_EXIT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for path in pending.iter() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    // SAFETY: `remove_homes` is a plain `extern "C"` function with no arguments; registering it
    // once only asks libc to call it during normal process exit.
    unsafe {
        libc::atexit(remove_homes);
    }
}

#[cfg(not(unix))]
fn register_exit_hook() {
    // Windows relies on the stale sweep.
}
