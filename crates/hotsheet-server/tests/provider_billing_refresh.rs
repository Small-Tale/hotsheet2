#![cfg(unix)] // Unix process-group fixture.

//! HS2-CAJY7Q: a real `hotsheet-server` reads the configured billing shares at startup and
//! again when `hotsheet-cli provider-usage refresh` asks, and the shared provider-usage read
//! reports them beside the subscription accounts. Native secrets are denied, so the share's
//! Admin reference never resolves and no provider is contacted. Synthetic data only.

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::Value;

#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: a negative pid targets exactly the group this fixture created.
        unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn cli(home: &Path, store: &Path, args: &[&str]) -> Value {
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .arg("-C")
        .arg(store)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn wait_for_instance(server: &mut Server, home: &Path, store: &Path, log: &Path) {
    let instance = home
        .join("instances")
        .join(format!("{}.json", hotsheet_tls::project_id(store)));
    let deadline = Instant::now() + Duration::from_secs(30);
    while !instance.is_file() {
        assert!(
            server.0.try_wait().unwrap().is_none(),
            "server exited: {}",
            fs::read_to_string(log).unwrap_or_default()
        );
        assert!(Instant::now() < deadline, "server did not start");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The provider-usage read once it lists `count` billing entries.
fn billing_after(home: &Path, store: &Path, count: usize) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let snapshot = cli(home, store, &["provider-usage"]);
        let listed = snapshot["api_billing_accounts"]
            .as_array()
            .map_or(0, Vec::len);
        if listed == count {
            return snapshot;
        }
        assert!(
            Instant::now() < deadline,
            "billing never listed: {snapshot}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn hs2_cajy7q_server_reads_billing_shares_at_startup_and_on_cli_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let home: PathBuf = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    let store = dir.path().join("store");
    FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    cli(
        &home,
        &store,
        &[
            "provider-usage",
            "share",
            "add",
            "--openai-admin-key-ref",
            "synthetic.east",
            "--binding",
            "east",
            "--project-id",
            "proj_synthetic_private",
        ],
    );

    let log = dir.path().join("server.log");
    let output = fs::File::create(&log).unwrap();
    let mut server = Server(
        Command::new(first_launch::launched(
            workspace_bin::path("hotsheet-server"),
            &["--version"],
        ))
        .arg("-C")
        .arg(&store)
        .args(["--bind", "127.0.0.1:0", "--secret", "synthetic-billing"])
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        // Probes on, so startup reads the shares; no AI tool is on this PATH.
        .env_remove("HOTSHEET_AI_TOOL_PROBES")
        // HS2-W6WTSE: never the developer's real tool state.
        .env("HOME", dir.path().join("user"))
        .env("CODEX_HOME", dir.path().join("codex"))
        .env("PATH", "/usr/bin:/bin")
        .arg("--exit-on-stdin-eof")
        .stdin(Stdio::piped())
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .process_group(0)
        .spawn()
        .unwrap(),
    );
    wait_for_instance(&mut server, &home, &store, &log);

    let snapshot = billing_after(&home, &store, 1);
    let billing = &snapshot["api_billing_accounts"][0];
    assert_eq!(billing["provider"], "openai_api");
    assert_eq!(billing["account"], "east");
    assert_eq!(billing["availability"], "unavailable");
    assert_eq!(billing["reason"], "credential_unresolved");
    assert!(billing.get("report").is_none());
    let encoded = snapshot.to_string();
    assert!(!encoded.contains("proj_synthetic_private"));
    assert!(!encoded.contains("synthetic.east"));

    // A second share appears only after an explicit refresh.
    cli(
        &home,
        &store,
        &[
            "provider-usage",
            "share",
            "add",
            "--anthropic-admin-key-ref",
            "synthetic.east",
            "--binding",
            "east",
        ],
    );
    assert_eq!(
        cli(&home, &store, &["provider-usage"])["api_billing_accounts"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "a snapshot read does not refresh"
    );
    let accepted = cli(&home, &store, &["provider-usage", "refresh"]);
    assert!(
        accepted["status"] == "started" || accepted["status"] == "coalesced",
        "{accepted}"
    );
    let snapshot = billing_after(&home, &store, 2);
    assert_eq!(
        snapshot["api_billing_accounts"][0]["provider"],
        "anthropic_api"
    );

    // Removing a share retires its billing on the next refresh.
    cli(
        &home,
        &store,
        &[
            "provider-usage",
            "share",
            "remove",
            "--provider",
            "openai",
            "--binding",
            "east",
        ],
    );
    cli(&home, &store, &["provider-usage", "refresh"]);
    let snapshot = billing_after(&home, &store, 1);
    assert_eq!(
        snapshot["api_billing_accounts"][0]["provider"],
        "anthropic_api"
    );
    drop(server);
}
