//! Exercise the headless boundary around the store's own Git source.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use hotsheet_ticketing::{FsStore, ProviderConfigRegistry};
use serde_json::Value;

fn isolated(mut command: Command, home: &Path) -> Command {
    command
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("GIT_AUTHOR_NAME", "Synthetic fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Synthetic fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .current_dir(home)
        .stdin(Stdio::null());
    for name in ["PATH", "SystemRoot", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

fn stdout(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn hs2_vvkrpp_provider_remove_refuses_the_store_git_source() {
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let store = fixture.path().join("store");
    let project = fixture.path().join("project");
    for path in [&home, &store, &project] {
        std::fs::create_dir(path).unwrap();
    }
    let cli = || {
        let mut command = isolated(Command::new(workspace_bin::path("hotsheet-cli")), &home);
        command.arg("-C").arg(&store).env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("provider-remove-%p-%m.profraw")),
        );
        command
    };
    let run = |args: &[&str]| cli().args(args).output().unwrap();
    let git = |args: &[&str]| {
        stdout(
            isolated(hotsheet_ticketing::git::command(), &home)
                .arg("-C")
                .arg(&store)
                .args(args)
                .output()
                .unwrap(),
        )
    };
    stdout(run(&["init", "--prefix", "FIX"]));
    stdout(run(&["new", "--title", "Synthetic source ticket"]));

    let providers = ProviderConfigRegistry::for_store_in(&home, &store).unwrap();
    providers.save(&[]).unwrap();
    let listed: Vec<Value> =
        serde_json::from_slice(&stdout(run(&["providers", "--json"]))).unwrap();
    let [source] = listed.as_slice() else {
        panic!("expected only the store's Git provider");
    };
    assert_eq!(source["provider"], "git");
    let id = source["connection_id"].as_str().unwrap();
    stdout(
        cli()
            .args(["checkout", "register"])
            .arg(&project)
            .args(["--alias", "linked", "--store"])
            .arg(&store)
            .output()
            .unwrap(),
    );
    let resolve = || stdout(run(&["checkout", "resolve", "linked"]));
    let checkout_before = resolve();
    let checkout: Value = serde_json::from_slice(&checkout_before).unwrap();
    assert_eq!(checkout["sources"][0]["connection_id"], id);
    assert_eq!(checkout["default_source"], id);

    let fs_store = FsStore::open_without_maintenance(&store).unwrap();
    let tickets = fs_store.list_tickets().unwrap();
    let [ticket] = tickets.as_slice() else {
        panic!("expected exactly one private ticket");
    };
    let protected = [
        home.join("checkouts.json"),
        providers.path().to_path_buf(),
        store.join("hotsheet-store.json"),
        fs_store.ticket_path(&ticket.id),
    ]
    .map(|path| {
        let bytes = std::fs::read(&path).unwrap();
        (path, bytes)
    });
    let head_before = git(&["rev-parse", "HEAD"]);
    let status_before = git(&["status", "--porcelain"]);

    let refusal = run(&["provider-remove", id, "--json"]);
    assert_eq!(refusal.status.code(), Some(1));
    assert!(refusal.stdout.is_empty());
    let stderr = String::from_utf8(refusal.stderr).unwrap();
    assert!(
        stderr.contains(&format!(
            "'{id}' is this store's git ticket source, not an external provider connection"
        )),
        "{stderr}"
    );
    for (path, bytes) in protected {
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{}", path.display());
    }
    assert_eq!(git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(git(&["status", "--porcelain"]), status_before);
    assert_eq!(resolve(), checkout_before);
}
