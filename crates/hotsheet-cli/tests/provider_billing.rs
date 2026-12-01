//! HS2-GBRC9J: the production CLI launches with no ticket store or live credentials.

use std::{path::Path, time::Duration};

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

fn isolated_command(home: &Path) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command.env_clear();
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
        .current_dir(home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .timeout(Duration::from_secs(20));
    command
}

#[test]
fn hs2_gbrc9j_invalid_billing_range_is_reported_before_credential_access() {
    let home = tempfile::tempdir().unwrap();
    isolated_command(home.path())
        .args([
            "provider-billing",
            "--openai-admin-key-ref",
            "synthetic-admin-reference",
            "--binding",
            "billing-east",
            "--start-time",
            "100",
            "--end-time",
            "99",
        ])
        .assert()
        .failure()
        .stderr(contains(
            "billing time range must be positive and at most 31 days",
        ))
        .stderr(contains("synthetic-admin-reference").not());
}

#[test]
fn hs2_gbrc9j_key_cli_keeps_openai_admin_and_generic_aliases_independent() {
    let home = tempfile::tempdir().unwrap();
    let run = || {
        let mut command = isolated_command(home.path());
        command.arg("--test-fixture-credentials");
        command
    };
    let reference = "billing-east";
    run()
        .args(["key", "set", reference])
        .write_stdin("synthetic-github-key\n")
        .assert()
        .success();
    run()
        .args(["key", "set-openai-admin", reference])
        .write_stdin("synthetic-openai-admin-key\n")
        .assert()
        .success()
        .stdout("Stored encrypted OpenAI Admin billing credential\n");
    run()
        .args(["key", "get", "openai-admin-billing:v1:billing-east"])
        .assert()
        .failure()
        .stderr(contains("synthetic-openai-admin-key").not());
    run()
        .args(["key", "delete-openai-admin", reference])
        .assert()
        .success()
        .stdout("Removed OpenAI Admin billing credential\n");
    run()
        .args(["key", "delete-openai-admin", reference])
        .assert()
        .success()
        .stdout("No OpenAI Admin billing credential was registered\n");
    run()
        .args(["key", "get", reference])
        .assert()
        .success()
        .stdout("synthetic-github-key\n");
}
