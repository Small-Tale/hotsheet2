//! Exercise the real server binary's internal OpenCode v2 terminal entry with synthetic inputs.

use std::path::Path;
use std::process::Command;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

fn wrapper(home: &Path) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-server"));
    command
        .current_dir(home)
        .env("HOTSHEET_HOME", home)
        .env_remove("OPENCODE_SERVER_PASSWORD")
        .arg("--opencode-v2-terminal");
    command
}

#[test]
fn hs2_yy8s7k_invalid_startup_inputs_fail_before_launch() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("must-not-start");
    for (arguments, diagnostic) in [
        (["65536", "ses_fixture"], "invalid OpenCode v2 port"),
        (
            ["0", "invalid-session"],
            "invalid OpenCode v2 launch arguments",
        ),
        (
            ["0", "ses_fixture"],
            "OpenCode v2 launch has no session server password",
        ),
    ] {
        let output = wrapper(directory.path())
            .arg(&program)
            .args(arguments)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[cfg(unix)]
#[test]
fn hs2_yy8s7k_an_exited_serve_child_never_starts_the_tui() {
    use std::fs;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;

    const PASSWORD: &str = "synthetic-opencode-password";
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("fake-opencode");
    fs::write(
        &program,
        "#!/bin/sh\nif [ \"$1\" = serve ]; then\n  printf '%s\\n' \"$@\" > serve-args\n  exit 17\nfi\n: > attached\nexit 90\n",
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();

    // Reserve the address so only this fixture can receive any startup probe.
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = loopback.local_addr().unwrap().port().to_string();
    let output = wrapper(directory.path())
        .env("OPENCODE_SERVER_PASSWORD", PASSWORD)
        .arg(&program)
        .args([port.as_str(), "ses_fixture"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        error.contains("OpenCode v2 server exited during startup"),
        "{error}"
    );
    assert!(error.contains("exit status: 17"), "{error}");
    assert!(!error.contains(PASSWORD));
    assert!(output.stdout.is_empty());
    assert_eq!(
        fs::read_to_string(directory.path().join("serve-args")).unwrap(),
        format!("serve\n--hostname\n127.0.0.1\n--port\n{port}\n")
    );
    assert!(!directory.path().join("attached").exists());
}
