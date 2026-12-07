//! HS2-RHJ221: the headless `hotsheet-cli terminal-brokers prune` maintenance path. The
//! namespace directory is a private temporary one, so the real per-user directory is never
//! touched, and every namespace here is synthetic.
#![cfg(unix)]

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use assert_cmd::Command;

const STALE: &str = "0123456789abcdef0123456789abcdef";
const LIVE: &str = "fedcba9876543210fedcba9876543210";

fn lock_file(path: &Path) -> fs::File {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .unwrap()
}

fn prune(directory: &Path, min_age_hours: &str) -> serde_json::Value {
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(directory)
        .args(["terminal-brokers", "prune", "--json", "--min-age-hours"])
        .arg(min_age_hours)
        .arg("--directory")
        .arg(directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn hs2_rhj221_prune_removes_stale_namespaces_and_keeps_live_owners() {
    let root = tempfile::Builder::new()
        .prefix("hs-prune-")
        .tempdir_in("/tmp")
        .unwrap();
    let directory = root.path();
    fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();

    // A broker that exited without cleanup: its socket inode and both persistent locks.
    let stale = directory.join(format!("{STALE}.sock"));
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    drop(lock_file(&directory.join(format!("{STALE}.lock"))));
    drop(lock_file(
        &directory.join(format!("{STALE}.namespace.lock")),
    ));

    // A live owner: this test holds its ownership lock and accepts on its socket.
    let live = directory.join(format!("{LIVE}.sock"));
    let _listener = std::os::unix::net::UnixListener::bind(&live).unwrap();
    let owner = lock_file(&directory.join(format!("{LIVE}.lock")));
    // SAFETY: owner owns a valid descriptor until the end of the test.
    assert_eq!(
        unsafe {
            libc::flock(
                std::os::fd::AsRawFd::as_raw_fd(&owner),
                libc::LOCK_EX | libc::LOCK_NB,
            )
        },
        0
    );

    let recent = prune(directory, "24");
    assert_eq!(recent["recent"], 2, "{recent}");
    assert_eq!(recent["removed"], 0, "{recent}");
    assert!(stale.exists());

    let report = prune(directory, "0");
    assert_eq!(report["supported"], true, "{report}");
    assert_eq!(report["removed"], 1, "{report}");
    assert_eq!(report["live"], 1, "{report}");
    assert!(!stale.exists());
    assert!(!directory.join(format!("{STALE}.lock")).exists());
    assert!(!directory.join(format!("{STALE}.namespace.lock")).exists());
    assert!(live.exists());
    assert!(directory.join(format!("{LIVE}.lock")).exists());

    // Repeating is safe and changes nothing further.
    let again = prune(directory, "0");
    assert_eq!(again["removed"], 0, "{again}");
    assert_eq!(again["live"], 1, "{again}");
    drop(owner);
}
