//! HS2-RTEQ7R: the built `hotsheet-cli` finds a GitLab token in `GITLAB_TOKEN`, else from
//! a signed-in `glab` for the API root's host, and says which in `job watch status`,
//! never the token itself. A synthetic `glab` script stands in for the real CLI.
//!
//! HS2-652GYE: Unix only. The stand-in is a `/bin/sh` script, and Windows resolves a bare
//! `glab` to an executable image, not a script.
#![cfg(unix)]

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const TOKEN: &str = "synthetic-glab-token";
const API_URL: &str = "https://gitlab.example.test/api/v4";

fn status(home: &Path, path: &Path, api: &str, environment: Option<&str>) -> (Value, String) {
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .args(["job", "watch", "status"])
        .env_clear()
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(path.join("job-gitlab-%p-%m.profraw")),
        )
        .env("HOME", home)
        .env("HOTSHEET_HOME", home)
        .env("PATH", path)
        .env("HOTSHEET_GITLAB_API_URL", api);
    if let Some(token) = environment {
        command.env("GITLAB_TOKEN", token);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let result = serde_json::from_str(&stdout).unwrap();
    (
        result,
        format!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr)),
    )
}

fn fake_glab(bin: &Path, answer: &str) -> PathBuf {
    let glab = bin.join("glab");
    std::fs::write(
        &glab,
        format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${{0%/*}}/asked\"\n{answer}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&glab, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin.join("asked")
}

#[test]
fn hs2_rteq7r_a_glab_sign_in_supplies_the_gitlab_token() {
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    // `glab config get token --host <host>` answers for the API root's host only.
    let asked = fake_glab(
        bin.path(),
        &format!(
            "if [ \"$*\" = 'config get token --host gitlab.example.test' ]; then echo {TOKEN}; else exit 1; fi"
        ),
    );

    let (from_glab, text) = status(home.path(), bin.path(), API_URL, None);
    assert_eq!(from_glab["gitlab_token"], "glab");
    assert!(!text.contains(TOKEN), "the token is never printed");
    assert_eq!(
        std::fs::read_to_string(&asked).unwrap().trim(),
        "config get token --host gitlab.example.test"
    );
    // The variable wins, and glab is not asked.
    let (from_environment, text) = status(
        home.path(),
        bin.path(),
        API_URL,
        Some("synthetic-env-token"),
    );
    assert_eq!(from_environment["gitlab_token"], "GITLAB_TOKEN");
    assert!(!text.contains("synthetic-env-token"));
    assert_eq!(std::fs::read_to_string(&asked).unwrap().lines().count(), 1);
    // Neither: no source, said plainly.
    let empty = tempfile::tempdir().unwrap();
    let (none, _) = status(home.path(), empty.path(), API_URL, None);
    assert_eq!(none.get("gitlab_token"), Some(&Value::Null));
    // Nothing the machine keeps holds the token.
    for entry in walkdir(home.path()) {
        let bytes = std::fs::read(&entry).unwrap_or_default();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(TOKEN),
            "{}",
            entry.display()
        );
    }
}

#[test]
fn hs2_skva3c_invalid_glab_output_never_supplies_a_gitlab_token() {
    for (case, answer, payload) in [
        ("whitespace", "printf ' \\t\\n'", None),
        (
            "multiple words",
            "echo 'synthetic-multiword token'",
            Some("synthetic-multiword"),
        ),
        (
            "nonzero exit",
            "echo synthetic-nonzero-token\nexit 2",
            Some("synthetic-nonzero-token"),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let asked = fake_glab(bin.path(), answer);
        let (result, text) = status(home.path(), bin.path(), API_URL, None);

        assert_eq!(result.get("gitlab_token"), Some(&Value::Null), "{case}");
        assert_eq!(
            std::fs::read_to_string(&asked).unwrap().trim(),
            "config get token --host gitlab.example.test",
            "{case}"
        );
        if let Some(payload) = payload {
            assert!(
                !text.contains(payload),
                "{case} printed the synthetic payload"
            );
        }
    }
}

#[test]
fn hs2_skva3c_a_non_loopback_http_gitlab_root_does_not_invoke_glab() {
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let asked = fake_glab(bin.path(), &format!("echo {TOKEN}"));
    let (result, text) = status(
        home.path(),
        bin.path(),
        "http://gitlab.example.test/api/v4",
        None,
    );

    assert_eq!(result.get("gitlab_token"), Some(&Value::Null));
    assert!(!asked.exists(), "an unsupported API root invoked glab");
    assert!(!text.contains(TOKEN));
}

fn walkdir(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walkdir(&path));
        } else {
            found.push(path);
        }
    }
    found
}
