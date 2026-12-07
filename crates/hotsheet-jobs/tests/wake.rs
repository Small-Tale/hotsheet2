//! HS2-6YGPF9: a producer wake crosses processes, as a CLI writer wakes a waiting
//! dispatcher or server. The test re-runs its own binary as the writer.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_jobs::wake::WakeChannel;

const CHILD_BASE: &str = "HS2_6YGPF9_WAKE_CHILD_BASE";
const CHILD_IDENTITY: &str = "HS2_6YGPF9_WAKE_CHILD_IDENTITY";
const TEST: &str = "hs2_6ygpf9_a_notify_from_another_process_wakes_this_listener";

#[test]
fn hs2_6ygpf9_a_notify_from_another_process_wakes_this_listener() {
    if let (Ok(base), Ok(identity)) = (std::env::var(CHILD_BASE), std::env::var(CHILD_IDENTITY)) {
        // The writer process: announce one durable write and report what it reached.
        let report = WakeChannel::in_base(base.as_ref(), identity.as_ref()).notify("state.json");
        println!("delivered={} pruned={}", report.delivered, report.pruned);
        return;
    }
    let root = tempfile::Builder::new()
        .prefix("hs2-wake-")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let identity = root.path().join("coordination");
    std::fs::create_dir(&identity).unwrap();
    let base = root.path().join("wake");
    let (sender, received) = mpsc::channel();
    let _listener = WakeChannel::in_base(&base, &identity)
        .listen(move |name| {
            let _ = sender.send(name.to_owned());
        })
        .unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_BASE, &base)
        .env(CHILD_IDENTITY, &identity)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("delivered=1 pruned=0"),
        "{output:?}"
    );
    // Only a delivery that never comes fails; nothing waits for a quiet window.
    assert_eq!(
        received.recv_timeout(Duration::from_secs(30)).unwrap(),
        "state.json"
    );
}
