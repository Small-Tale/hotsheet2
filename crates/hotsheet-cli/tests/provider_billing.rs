//! HS2-GBRC9J, HS2-1JGQBW: the production CLI launches with no ticket store or live
//! credentials.

use std::{path::Path, time::Duration};

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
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
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("provider-billing-%p-%m.profraw")),
        )
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .timeout(Duration::from_secs(20));
    command
}

#[test]
fn hs2_cajy7q_billing_share_cli_works_without_a_host_or_credentials() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let output = isolated_command(home.path())
            .args(["provider-usage", "share"])
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice::<serde_json::Value>(&output).unwrap()
    };
    assert_eq!(run(&["list"])["shares"], serde_json::json!([]));
    for (flag, scope_flag, scope) in [
        (
            "--openai-admin-key-ref",
            "--project-id",
            "proj_synthetic_private",
        ),
        (
            "--anthropic-admin-key-ref",
            "--workspace-id",
            "wrkspc_synthetic_private",
        ),
    ] {
        let result = run(&[
            "add",
            flag,
            "unregistered-reference",
            "--binding",
            "shared",
            scope_flag,
            scope,
        ]);
        assert_eq!(result["registered"]["scoped"], true);
        assert!(!result.to_string().contains(scope));
    }
    let listed = run(&["list"]);
    assert_eq!(listed["shares"].as_array().unwrap().len(), 2);
    assert!(!listed.to_string().contains("synthetic_private"));
    run(&[
        "add",
        "--openai-admin-key-ref",
        "replacement",
        "--binding",
        "shared",
    ]);
    let listed = run(&["list"]);
    assert_eq!(listed["shares"][1]["key_ref"], "replacement");
    assert_eq!(listed["shares"][1]["scoped"], false);
    for provider in ["openai", "anthropic"] {
        assert_eq!(
            run(&["remove", "--provider", provider, "--binding", "shared"])["removed"],
            true
        );
        assert_eq!(
            run(&["remove", "--provider", provider, "--binding", "shared"])["removed"],
            false
        );
    }
    assert_eq!(run(&["list"])["shares"], serde_json::json!([]));
    for args in [
        vec![
            "add",
            "--openai-admin-key-ref",
            "a",
            "--anthropic-admin-key-ref",
            "b",
            "--binding",
            "one",
        ],
        vec![
            "add",
            "--openai-admin-key-ref",
            "a",
            "--workspace-id",
            "wrkspc_wrong",
            "--binding",
            "one",
        ],
        vec![
            "add",
            "--openai-admin-key-ref",
            "invalid:reference",
            "--binding",
            "one",
        ],
    ] {
        isolated_command(home.path())
            .args(["provider-usage", "share"])
            .args(args)
            .assert()
            .failure();
    }
    assert_eq!(run(&["list"])["shares"], serde_json::json!([]));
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

#[test]
fn hs2_1jgqbw_anthropic_flags_are_exclusive_and_ranges_are_refused_before_credential_access() {
    let home = tempfile::tempdir().unwrap();
    let billing = |extra: &[&str]| {
        let mut command = isolated_command(home.path());
        command.args(["provider-billing", "--binding", "billing-east"]);
        command.args(extra);
        command
    };
    // 2026-03-01 and 2026-03-04 UTC midnights.
    let range = ["--start-time", "1772323200", "--end-time", "1772582400"];
    for mixed in [
        vec![
            "--anthropic-admin-key-ref",
            "a",
            "--openai-admin-key-ref",
            "o",
        ],
        vec![
            "--anthropic-admin-key-ref",
            "a",
            "--project-id",
            "proj_synthetic",
        ],
        vec![
            "--openai-admin-key-ref",
            "o",
            "--workspace-id",
            "wrkspc_synthetic",
        ],
        vec!["--workspace-id", "wrkspc_synthetic"],
    ] {
        billing(&[mixed.as_slice(), &range].concat())
            .assert()
            .failure()
            .stderr(contains("cannot be used with").or(contains("required")));
    }
    for (start, end) in [("1772323201", "1772582400"), ("1735689600", "1735776000")] {
        billing(&[
            "--anthropic-admin-key-ref",
            "synthetic-anthropic-reference",
            "--start-time",
            start,
            "--end-time",
            end,
        ])
        .assert()
        .failure()
        .stderr(contains("Anthropic billing ranges use whole UTC days"))
        .stderr(contains("synthetic-anthropic-reference").not());
    }
    // A valid range with nothing registered fails at lookup, before any transport.
    billing(&[&["--anthropic-admin-key-ref", "unregistered"][..], &range].concat())
        .arg("--test-fixture-credentials")
        .assert()
        .failure()
        .stderr(contains(
            "could not resolve the registered Anthropic Admin billing credential",
        ));
}

#[test]
fn hs2_1jgqbw_key_cli_keeps_anthropic_admin_openai_admin_and_generic_aliases_independent() {
    let home = tempfile::tempdir().unwrap();
    let run = || {
        let mut command = isolated_command(home.path());
        command.arg("--test-fixture-credentials");
        command
    };
    let reference = "billing-east";
    run()
        .args(["key", "set-openai-admin", reference])
        .write_stdin("synthetic-openai-admin-key\n")
        .assert()
        .success();
    run()
        .args(["key", "set-anthropic-admin", reference])
        .write_stdin("synthetic-anthropic-admin-key\n")
        .assert()
        .success()
        .stdout("Stored encrypted Anthropic Admin billing credential\n");
    run()
        .args(["key", "get", "anthropic-admin-billing:v1:billing-east"])
        .assert()
        .failure()
        .stderr(contains("synthetic-anthropic-admin-key").not());
    run()
        .args(["key", "delete-anthropic-admin", reference])
        .assert()
        .success()
        .stdout("Removed Anthropic Admin billing credential\n");
    run()
        .args(["key", "delete-anthropic-admin", reference])
        .assert()
        .success()
        .stdout("No Anthropic Admin billing credential was registered\n");
    // The OpenAI Admin key under the same reference is untouched.
    run()
        .args(["key", "delete-openai-admin", reference])
        .assert()
        .success()
        .stdout("Removed OpenAI Admin billing credential\n");
}
