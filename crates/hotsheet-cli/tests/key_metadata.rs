//! HS2-HWC0FS: actual headless parents, explicit debug synthetic credential port.
#![cfg(any(unix, windows))]
use assert_cmd::Command;
use std::{path::Path, time::Duration};

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

fn command(root: &Path, home: &Path) -> Command {
    // Launched once first so the macOS first-launch assessment never counts against the
    // 20 s run timeout below (HS2-04D6DW).
    let mut command = Command::new(first_launch::launched(
        workspace_bin::path("hotsheet-cli"),
        &["--version"],
    ));
    let system_root = std::env::var_os("SystemRoot");
    command.env_clear();
    if let Some(system_root) = system_root {
        command.env("SystemRoot", system_root);
    }
    command
        .current_dir(root)
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(root.join("cli-key-metadata-%p-%m.profraw")),
        )
        .env("HOME", root.join("user"))
        .env("USERPROFILE", root.join("user"))
        .env("HOTSHEET_HOME", home)
        .env("CODEX_HOME", root.join("no-codex"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("HOTSHEET_CACHE_DIR", root.join("cache"))
        .env("TMPDIR", root.join("tmp"))
        .env("TMP", root.join("tmp"))
        .env("TEMP", root.join("tmp"))
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .timeout(Duration::from_secs(20));
    command
}

#[test]
fn hs2_c3st2s_machine_key_commands_leave_linked_worklists_untouched() {
    use hotsheet_ticketing::{FsStore, StoreMetadata, worklist::CHECKOUT_WORKLIST};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    let checkout = root.path().join("checkout");
    for dir in [
        "user", "config", "data", "state", "cache", "tmp", "checkout",
    ] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    let store =
        FsStore::init_git(root.path().join("source.hs2"), &StoreMetadata::new("SYN")).unwrap();
    hotsheet_cli::link_store(store.root(), &checkout).unwrap();
    let worklist = checkout.join(CHECKOUT_WORKLIST);
    let sentinel = "synthetic key worklist sentinel\n";
    std::fs::write(&worklist, sentinel).unwrap();

    let run = || {
        let mut command = command(root.path(), &home);
        command
            .current_dir(&checkout)
            .arg("--test-fixture-credentials");
        command
    };
    let assert_store_untouched = || {
        assert!(
            std::fs::read_to_string(&worklist).unwrap() == sentinel,
            "key commands must leave the linked worklist intact"
        );
        assert!(!home.join("index").exists());
    };
    run()
        .args(["key", "list"])
        .assert()
        .success()
        .stdout("(no registered keys)\n");
    assert_store_untouched();

    let account = "synthetic-linked-checkout-key";
    run()
        .args(["key", "set", account])
        .write_stdin("synthetic-test-key\n")
        .assert()
        .success();
    assert_store_untouched();
    run()
        .args(["key", "get", account])
        .assert()
        .success()
        .stdout("synthetic-test-key\n");
    assert_store_untouched();
    run().args(["key", "delete", account]).assert().success();
    assert_store_untouched();
    run()
        .args(["key", "list"])
        .assert()
        .success()
        .stdout("(no registered keys)\n");
    assert_store_untouched();
}

#[test]
fn hs2_4dy08j_account_listing_preserves_linked_worklists_and_indexes() {
    use hotsheet_ticketing::{
        FsStore, ProviderConfigRegistry, StoreMetadata, worklist::CHECKOUT_WORKLIST,
    };

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    let checkout = root.path().join("checkout");
    for dir in [
        "user", "config", "data", "state", "cache", "tmp", "checkout", "machine",
    ] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    let store =
        FsStore::init_git(root.path().join("source.hs2"), &StoreMetadata::new("SYN")).unwrap();
    hotsheet_cli::link_store(store.root(), &checkout).unwrap();
    let worklist = checkout.join(CHECKOUT_WORKLIST);
    let sentinel = "synthetic account worklist sentinel\n";
    std::fs::write(&worklist, sentinel).unwrap();
    std::fs::write(
        ProviderConfigRegistry::for_machine(&home).path(),
        r#"{"connections":[
            {"id":"fixture-github","provider":"github","locator":"example/synthetic",
             "name":"Synthetic","settings":{"credential":{"secret":"fixture-account"}}}
        ]}"#,
    )
    .unwrap();

    let run = || {
        let mut command = command(root.path(), &home);
        command
            .current_dir(&checkout)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .args(["account", "list"]);
        command
    };
    let assert_no_refresh = || {
        assert_eq!(std::fs::read_to_string(&worklist).unwrap(), sentinel);
        assert!(!home.join("index").exists());
    };

    run()
        .assert()
        .success()
        .stdout(predicates::str::contains("fixture-account"))
        .stdout(predicates::str::contains("example/synthetic"));
    assert_no_refresh();

    let output = run().arg("--json").assert().success();
    let accounts: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(accounts.as_array().unwrap().len(), 1);
    assert_eq!(accounts[0]["id"], "fixture-account");
    assert_eq!(accounts[0]["sources"][0]["connection_id"], "fixture-github");
    assert_eq!(accounts[0]["sources"][0]["locator"], "example/synthetic");
    assert_no_refresh();
}

#[test]
fn hs2_scmvkb_provider_reads_preserve_checkout_worklists_and_indexes() {
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{
        FsStore, NewTicket, StoreMetadata, ops, provider::git_connection_id,
        worklist::CHECKOUT_WORKLIST,
    };

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    let checkout = root.path().join("checkout");
    for dir in [
        "user", "config", "data", "state", "cache", "tmp", "checkout",
    ] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    let store =
        FsStore::init_git(root.path().join("source.hs2"), &StoreMetadata::new("SYN")).unwrap();
    hotsheet_cli::link_store(store.root(), &checkout).unwrap();
    let ticket = ops::create(
        &store,
        Ulid::new(),
        "SYN",
        Timestamp::new("2026-01-01T00:00:00Z"),
        NewTicket {
            title: "Synthetic provider read".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let connection = git_connection_id(&store);
    // HS2-DKYR21: checkout registration needs the same Git search path as fixture setup.
    let git_search_path = std::env::var_os("PATH");
    let run = || {
        let mut command = command(root.path(), &home);
        if let Some(path) = &git_search_path {
            command.env("PATH", path);
        }
        command
            .current_dir(&checkout)
            .env("HOTSHEET_NATIVE_SECRETS", "deny");
        command
    };
    run()
        .args(["checkout", "register"])
        .arg(&checkout)
        .arg("--store")
        .arg(store.root())
        .assert()
        .success();

    let worklist = checkout.join(CHECKOUT_WORKLIST);
    let sentinel = "synthetic provider reader sentinel\n";
    std::fs::write(&worklist, sentinel).unwrap();
    let read = |arguments: &[&str]| -> serde_json::Value {
        let output = run().args(arguments).assert().success();
        assert_eq!(std::fs::read_to_string(&worklist).unwrap(), sentinel);
        assert!(!home.join("index").exists());
        serde_json::from_slice(&output.get_output().stdout).unwrap()
    };
    for arguments in [
        ["providers", "--json"].as_slice(),
        ["providers", "--linked", "--json"].as_slice(),
    ] {
        let sources = read(arguments);
        assert_eq!(sources.as_array().unwrap().len(), 1);
        assert_eq!(sources[0]["connection_id"], connection);
        assert_eq!(sources[0]["provider"], "git");
    }
    let native_id = ticket.id.to_string();
    let listed = read(&["provider-ls", &connection]);
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["native_id"], native_id);
    for selector in [&ticket.slug, &native_id] {
        let found = read(&["provider-get", &connection, selector]);
        assert_eq!(found["native_id"], native_id);
        assert_eq!(found["title"], ticket.title);
    }

    run()
        .args(["provider-new", &connection, "Synthetic mutation"])
        .assert()
        .success();
    assert_ne!(std::fs::read_to_string(&worklist).unwrap(), sentinel);
    assert!(home.join("index").is_dir());
}

#[test]
fn hs2_hwc0fs_cli_key_parents_publish_merge_refuse_and_retry_in_private_home() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("private-key-home");
    for dir in ["user", "config", "data", "state", "cache", "tmp"] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    let capabilities = command(root.path(), &home)
        .arg("--test-fixture-capabilities")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let capabilities: serde_json::Value = serde_json::from_slice(&capabilities).unwrap();
    assert_eq!(
        capabilities["isolated_native_credentials"], true,
        "rebuild owned debug CLI with hotsheet-aitools/test-permission-vault"
    );
    assert!(
        !home.exists(),
        "capability assertion must precede private credential commands"
    );
    let run = || {
        let mut command = command(root.path(), &home);
        command.arg("--test-fixture-credentials");
        command
    };
    let account = "github-app-hwc-cli-synthetic";
    run()
        .args(["key", "set", account])
        .write_stdin("synthetic-first\n")
        .assert()
        .success();
    let first = std::fs::read(home.join("keys.json")).unwrap();
    assert!(!String::from_utf8_lossy(&first).contains("synthetic-first"));
    run()
        .args(["key", "get", account])
        .assert()
        .success()
        .stdout("synthetic-first\n");
    run()
        .args(["key", "set", "hwc-unrelated"])
        .write_stdin("synthetic-unrelated\n")
        .assert()
        .success();
    run()
        .args(["key", "set", account])
        .write_stdin("synthetic-second\n")
        .assert()
        .success();
    let committed = std::fs::read(home.join("keys.json")).unwrap();
    let rows: serde_json::Value = serde_json::from_slice(&committed).unwrap();
    let old: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(rows.as_object().unwrap().len(), 2);
    assert_ne!(
        rows[account]["credential_generation"],
        old[account]["credential_generation"]
    );
    let listed = run()
        .args(["key", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let listed = String::from_utf8(listed).unwrap();
    assert!(listed.contains(account));
    assert!(listed.contains("hwc-unrelated"));
    assert!(!listed.contains("credential_generation"));
    assert!(!listed.contains("synthetic-second"));
    std::fs::write(home.join("keys.json"), b"{").unwrap();
    run()
        .args(["key", "set", account])
        .write_stdin("must-not-replace\n")
        .assert()
        .failure();
    assert_eq!(std::fs::read(home.join("keys.json")).unwrap(), b"{");
    run()
        .args(["key", "get", account])
        .assert()
        .success()
        .stdout("synthetic-second\n");
    // Deliberate synthetic corruption repair only: restoring keys.json by hand is an
    // unsupported operation; the product answer is to re-enter keys (HS2-67SP63).
    std::fs::write(home.join("keys.json"), committed).unwrap();
    run()
        .args(["key", "set", account])
        .write_stdin("synthetic-recovered\n")
        .assert()
        .success();
    run().args(["key", "delete", account]).assert().success();
    run().args(["key", "delete", account]).assert().success();
    run().args(["key", "get", account]).assert().failure();
    run()
        .args(["key", "get", "hwc-unrelated"])
        .assert()
        .success()
        .stdout("synthetic-unrelated\n");
    let final_rows: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("keys.json")).unwrap()).unwrap();
    assert!(final_rows.get(account).is_none());
    assert!(final_rows.get("hwc-unrelated").is_some());
}

/// HS2-67SP63: the headless recovery step for a key change that another process left
/// unfinished. The pending record is a synthetic pre-backend interruption fixture.
#[test]
fn hs2_67sp63_cli_key_recover_lifts_the_fence_after_reentry_or_delete() {
    use predicates::prelude::PredicateBooleanExt;
    use sha2::{Digest, Sha256};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("private-key-home");
    for dir in ["user", "config", "data", "state", "cache", "tmp"] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    let run = || {
        let mut command = command(root.path(), &home);
        command.arg("--test-fixture-credentials");
        command
    };
    let interrupt = |account: &str, operation: &str| {
        let record = serde_json::json!({
            "version": 1,
            "account": account,
            "operation": operation,
            "operation_id": "01JZZZZZZZZZZZZZZZZZZZZZZZ",
            "generation": "01JZZZZZZZZZZZZZZZZZZZZZZY",
            "row_existed": true,
        });
        std::fs::write(
            home.join("key-metadata-locks")
                .join(format!("{:x}.pending", Sha256::digest(account.as_bytes()))),
            record.to_string(),
        )
        .unwrap();
    };
    let account = "synthetic-recover-key";
    for (name, value) in [(account, "synthetic-first"), ("synthetic-other", "kept")] {
        run()
            .args(["key", "set", name])
            .write_stdin(format!("{value}\n"))
            .assert()
            .success();
    }
    run()
        .args(["key", "recover", account])
        .assert()
        .success()
        .stdout("No unfinished change for synthetic-recover-key\n");

    interrupt(account, "set");
    run()
        .args(["key", "get", account])
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "hotsheet key recover synthetic-recover-key",
        ))
        .stderr(predicates::str::contains("synthetic-first").not());
    run()
        .args(["key", "set", account])
        .write_stdin("synthetic-later\n")
        .assert()
        .failure()
        .stderr(predicates::str::contains("did not finish"));
    run()
        .args(["key", "list"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "synthetic-recover-key (fallback: HOTSHEET_API_KEY_SYNTHETIC_RECOVER_KEY) [recovery required]",
        ))
        .stdout(predicates::str::contains(
            "synthetic-other (fallback: HOTSHEET_API_KEY_SYNTHETIC_OTHER)\n",
        ));
    // Unaffected keys keep working.
    run()
        .args(["key", "get", "synthetic-other"])
        .assert()
        .success()
        .stdout("kept\n");
    // Piped stdin is never read implicitly: a script must choose --reenter or --delete.
    run()
        .args(["key", "recover", account])
        .write_stdin("must-not-be-used\n")
        .assert()
        .failure()
        .stderr(predicates::str::contains("--reenter"));
    run()
        .args(["key", "recover", account, "--reenter"])
        .write_stdin("synthetic-reentered\n")
        .assert()
        .success()
        .stdout("Recovered synthetic-recover-key; its key is stored\n");
    run()
        .args(["key", "get", account])
        .assert()
        .success()
        .stdout("synthetic-reentered\n");
    run()
        .args(["key", "recover", account, "--reenter"])
        .write_stdin("unused\n")
        .assert()
        .success()
        .stdout("No unfinished change for synthetic-recover-key\n");

    // A pending delete needs no secret.
    interrupt(account, "delete");
    run()
        .args(["key", "recover", account])
        .assert()
        .success()
        .stdout("Recovered synthetic-recover-key; its key is deleted\n");
    run().args(["key", "get", account]).assert().failure();

    // --delete resolves an unfinished replacement without the secret.
    run()
        .args(["key", "set", account])
        .write_stdin("synthetic-again\n")
        .assert()
        .success();
    interrupt(account, "set");
    run()
        .args(["key", "recover", account, "--delete"])
        .assert()
        .success()
        .stdout("Recovered synthetic-recover-key; its key is deleted\n");
    let rows: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("keys.json")).unwrap()).unwrap();
    assert!(rows.get(account).is_none());
    assert!(rows.get("synthetic-other").is_some());
    assert!(
        std::fs::read_dir(home.join("key-metadata-locks"))
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".pending"))
    );
}

/// HS2-R7Y4H0: the native item listing and prune reach the OS store only outside tests.
#[test]
fn hs2_r7y4h0_native_maintenance_refuses_in_test_processes() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    for dir in ["user", "config", "data", "state", "cache", "tmp"] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    for args in [
        &["key", "native-items"][..],
        &["key", "native-items", "--accounts"],
        &["key", "native-prune", "--family", "permission-rules-v3"],
        &[
            "key",
            "native-prune",
            "--family",
            "permission-rules-v3",
            "--delete",
        ],
    ] {
        command(root.path(), &home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .args(args)
            .assert()
            .failure()
            .stderr(predicates::str::contains("HS2-XTQHPK"));
        command(root.path(), &home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .arg("--test-fixture-credentials")
            .args(args)
            .assert()
            .failure()
            .stderr(predicates::str::contains(
                "synthetic fixture credentials have no native items",
            ));
    }
    command(root.path(), &home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .args(["key", "native-prune", "--family", "machine-master"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("invalid value"));
    assert!(!home.join("machine-secrets").exists());
}
