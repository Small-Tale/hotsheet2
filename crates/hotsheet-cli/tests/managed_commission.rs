//! HS2-K4NXF9 headless E2E: commission the managed authority through the real binary
//! against disposable code and ticket receivers. The pre-receive policy follows the
//! HS2-M3MK0J receiving fixtures. These fixtures execute POSIX hooks.
#![cfg(unix)]

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use hotsheet_ticketing::{FsStore, ManagedCompletionMode, StoreMetadata};
use serde_json::Value;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = hotsheet_ticketing::git::run(
        hotsheet_ticketing::git::command_in(dir)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(args),
    )
    .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
    output.stdout_lossy().trim().to_owned()
}

fn executable(path: &Path) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    code: PathBuf,
    store: PathBuf,
    remotes: [PathBuf; 2],
}

impl Fixture {
    fn new(protected: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_owned();
        let remotes = [root.join("code.git"), root.join("ticket.git")];
        for remote in &remotes {
            git(
                &root,
                &[
                    "init",
                    "-q",
                    "--bare",
                    "-b",
                    "main",
                    remote.to_str().unwrap(),
                ],
            );
        }
        let code = root.join("code");
        git(&root, &["init", "-q", "-b", "main", code.to_str().unwrap()]);
        std::fs::create_dir_all(code.join(".githooks")).unwrap();
        let guard = code.join(".githooks/pre-push");
        std::fs::write(&guard, "#!/bin/sh\nexit 0\n").unwrap();
        executable(&guard);
        git(&code, &["add", ".githooks/pre-push"]);
        git(&code, &["commit", "-q", "-m", "Track the guard"]);
        git(&code, &["config", "core.hooksPath", ".githooks"]);
        git(
            &code,
            &["remote", "add", "origin", remotes[0].to_str().unwrap()],
        );
        git(&code, &["push", "-q", "origin", "main"]);
        let store = root.join("store");
        FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
        git(&store, &["add", "--all"]);
        git(
            &store,
            &["commit", "-q", "--allow-empty", "-m", "Establish the store"],
        );
        git(
            &store,
            &["remote", "add", "origin", remotes[1].to_str().unwrap()],
        );
        git(&store, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
        if protected {
            for remote in &remotes {
                let hook = remote.join("hooks/pre-receive");
                std::fs::write(
                    &hook,
                    "#!/bin/sh\necho 'unmanaged writer refused' >&2\nexit 1\n",
                )
                .unwrap();
                executable(&hook);
            }
        }
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        Self {
            _dir: dir,
            home,
            code,
            store,
            remotes,
        }
    }

    fn cli(&self, args: &[&str]) -> Output {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .arg("-C")
            .arg(&self.store)
            .arg("managed-commission")
            .arg("--project")
            .arg(&self.code)
            .args(args)
            .env("HOTSHEET_HOME", &self.home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env_remove("HOTSHEET_STORE")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .current_dir(&self.store)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn state(&self) -> (bool, bool, Vec<String>) {
        let code = hotsheet_ticketing::git::stdout_at(
            &self.code,
            &["config", "--local", "--get", "hotsheet.managedPublication"],
        )
        .is_some_and(|value| value.trim() == "true");
        let ticket = FsStore::open(&self.store)
            .unwrap()
            .metadata()
            .unwrap()
            .managed_completion
            == Some(ManagedCompletionMode::CooperativeGit);
        let refs = self
            .remotes
            .iter()
            .map(|remote| {
                git(
                    remote,
                    &["for-each-ref", "--format=%(refname) %(objectname)"],
                )
            })
            .collect();
        (code, ticket, refs)
    }
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn hs2_k4nxf9_cli_commissions_protected_receivers_once() {
    let fixture = Fixture::new(true);
    let (_, _, before) = fixture.state();

    let unprobed = fixture.cli(&["check"]);
    assert!(!unprobed.status.success());
    let value = report(&unprobed);
    assert_eq!(value["probed"], false);
    assert_eq!(value["ready"], false);
    assert!(value["next_steps"][0].as_str().unwrap().contains("--probe"));

    let probed = fixture.cli(&["check", "--probe"]);
    assert!(
        probed.status.success(),
        "{}",
        String::from_utf8_lossy(&probed.stderr)
    );
    assert_eq!(report(&probed)["ready"], true);
    assert_eq!(fixture.state(), (false, false, before.clone()));

    let unattributed = fixture.cli(&["enable"]);
    assert!(!unattributed.status.success());
    assert!(String::from_utf8_lossy(&unattributed.stderr).contains("--actor-role human"));
    let ai = fixture.cli(&["--actor-role", "ai", "enable"]);
    assert!(!ai.status.success());
    assert_eq!(fixture.state(), (false, false, before.clone()));

    let enabled = fixture.cli(&["--actor-role", "human", "enable"]);
    assert!(
        enabled.status.success(),
        "{}",
        String::from_utf8_lossy(&enabled.stderr)
    );
    let value = report(&enabled);
    assert_eq!(
        (value["ready"].clone(), value["changed"].clone()),
        (true.into(), true.into())
    );
    assert_eq!(fixture.state(), (true, true, before.clone()));

    let rerun = fixture.cli(&["--actor-role", "human", "enable"]);
    assert!(rerun.status.success());
    assert_eq!(report(&rerun)["changed"], false);
    assert_eq!(fixture.state(), (true, true, before));
}

#[test]
fn hs2_k4nxf9_cli_refuses_open_receivers_with_next_steps() {
    let fixture = Fixture::new(false);
    let (_, _, before) = fixture.state();
    let refused = fixture.cli(&["--actor-role", "human", "enable"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("not ready"));
    let value = report(&refused);
    assert_eq!(value["changed"], false);
    let steps: Vec<&str> = value["next_steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step.as_str().unwrap())
        .collect();
    assert!(steps[0].starts_with("1. On the code remote, allow only the trusted managed writer"));
    assert!(
        steps
            .iter()
            .any(|step| step.contains("refs/hotsheet/completion-receipts/*"))
    );
    assert_eq!(fixture.state(), (false, false, before));
}
