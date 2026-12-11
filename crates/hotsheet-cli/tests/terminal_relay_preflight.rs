//! HS2-R65SE1: invalid relay server paths fail before any launch control or agent write.
#![cfg(unix)] // HS2-HGK6JB: the synthetic launchctl uses a Unix shell.
#![cfg(target_os = "macos")]

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

const FAKE_LAUNCHCTL: &str = r#"#!/bin/sh
S="$FAKE_LAUNCHCTL_STATE"
printf '%s\n' "$1" >> "$S/calls"
case "$1" in
  managername) echo Aqua ;;
  print) echo "state = running" ;;
  bootout) printf '%s\n' stopped > "$S/service" ;;
  bootstrap) echo "synthetic bootstrap refusal" >&2; exit 47 ;;
  *) exit 64 ;;
esac
"#;

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let launchctl = dir.path().join("launchctl");
        fs::write(&launchctl, FAKE_LAUNCHCTL).unwrap();
        fs::set_permissions(&launchctl, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.path().join("service"), "loaded\n").unwrap();
        Self(dir)
    }

    fn cli(&self, subcommand: &str, server: &Path) -> Command {
        let root = self.0.path();
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .current_dir(root)
            .args(["terminal-relay", subcommand, "--server"])
            .arg(server)
            .env("HOTSHEET_HOME", root.join("home"))
            .env("HOTSHEET_LAUNCHCTL", root.join("launchctl"))
            .env("HOTSHEET_LAUNCH_AGENTS_DIR", root.join("agents"))
            .env("FAKE_LAUNCHCTL_STATE", root);
        command
    }
}

#[test]
fn hs2_r65se1_rejects_directories_and_nonexecutables_before_launchctl() {
    let fixture = Fixture::new();
    let root = fixture.0.path();
    let directory = root.join("directory");
    fs::create_dir(&directory).unwrap();
    let nonexecutable = root.join("nonexecutable");
    fs::write(&nonexecutable, "synthetic").unwrap();
    fs::set_permissions(&nonexecutable, fs::Permissions::from_mode(0o600)).unwrap();

    for candidate in [&directory, &nonexecutable] {
        fixture
            .cli("install", candidate)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "terminal relay requires an executable regular file",
            ));
    }
    assert!(!root.join("calls").exists());
    assert!(!root.join("agents").exists());
    assert_eq!(
        fs::read_to_string(root.join("service")).unwrap(),
        "loaded\n"
    );

    fixture
        .cli("status", &nonexecutable)
        .assert()
        .success()
        .stdout(predicate::str::contains("not in use"));
}

#[test]
fn hs2_r65se1_accepts_a_symlink_to_an_executable_server() {
    let fixture = Fixture::new();
    let root = fixture.0.path();
    let executable = root.join("synthetic-server");
    fs::write(&executable, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let symlink_path = root.join("server-link");
    symlink(&executable, &symlink_path).unwrap();

    fixture
        .cli("install", &symlink_path)
        .assert()
        .failure()
        .stderr(predicate::str::contains("synthetic bootstrap refusal"));
    assert_eq!(
        fs::read_to_string(root.join("calls")).unwrap(),
        "managername\nprint\nbootout\nbootstrap\n"
    );
    let mut definitions = fs::read_dir(root.join("agents")).unwrap();
    let file = definitions.next().unwrap().unwrap().path();
    assert!(definitions.next().is_none());
    let canonical = hotsheet_sync::paths::canonicalize(&executable).unwrap();
    assert!(
        fs::read_to_string(file)
            .unwrap()
            .contains(&format!("<string>{}</string>", canonical.display()))
    );
}
