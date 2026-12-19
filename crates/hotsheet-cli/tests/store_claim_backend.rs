//! HS2-VPZGJK headless E2E: a Git ticket store bound to an `external` claim backend takes
//! its claims through that backend, through the real binary with an injected
//! `HOTSHEET_HOME`. The plugin is a shell fixture that grants every acquire and confirms
//! every renew and release. The native credential store is denied. Synthetic names only.
#![cfg(unix)]

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SHELL_PLUGIN: &str = r#"#!/bin/sh
input=$(cat)
op=$(printf '%s' "$input" | sed -n 's/.*"op":"\([a-z_]*\)".*/\1/p')
id=$(printf '%s' "$input" | sed -n 's/.*"claim_id":"\([^"]*\)".*/\1/p')
claim="{\"claim_id\":\"$id\",\"fencing_token\":1,\"acquired_at_ms\":1000,\"expires_at_ms\":99999999999999,\"metadata\":{}}"
case "$op" in
  namespaces) echo '{"ok":true,"result":{"namespaces":[]}}' ;;
  get) echo '{"ok":true,"result":{"claim":null}}' ;;
  acquire|renew|release) echo "{\"ok\":true,\"result\":{\"claim\":$claim}}" ;;
  *) echo '{"ok":false,"error":{"code":"unsupported","message":"not in this fixture"}}' ;;
esac
"#;

struct Env {
    _root: tempfile::TempDir,
    home: PathBuf,
    store: PathBuf,
}

fn cli(env: &Env, args: &[&str]) -> std::process::Output {
    Command::new(workspace_bin::path("hotsheet-cli"))
        .args(args)
        .env("HOTSHEET_HOME", &env.home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_WORKER_ID")
        .current_dir(&env.store)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn ok(env: &Env, args: &[&str]) -> String {
    let output = cli(env, args);
    assert!(
        output.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn install_plugin(home: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = home.join("claim-backends").join("shellplug");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        r#"id = "shellplug"
display_name = "Shell fixture"
command = ["run.sh"]
timeout_seconds = 10

[capabilities]
guarantee = "exclusive_with_fencing"
"#,
    )
    .unwrap();
    let script = dir.join("run.sh");
    std::fs::write(&script, SHELL_PLUGIN).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn tokens(env: &Env) -> usize {
    std::fs::read_dir(env.home.join("resource-claims").join("ticket-claims"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn hs2_vpzgjk_a_store_bound_to_an_external_backend_claims_through_it_headlessly() {
    let root = tempfile::tempdir().unwrap();
    let env = Env {
        home: root.path().join("home"),
        store: root.path().join("tickets.hs2"),
        _root: root,
    };
    std::fs::create_dir_all(&env.store).unwrap();
    let plugin = install_plugin(&env.home);
    let store_arg = env.store.to_str().unwrap().to_owned();
    ok(&env, &["init", "--prefix", "EB"]);
    let created = ok(&env, &["new", "--title", "synthetic claim target"]);
    let slug = created
        .split_whitespace()
        .find(|word| word.starts_with("EB-"))
        .unwrap_or_else(|| panic!("{created}"))
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_owned();
    ok(
        &env,
        &[
            "resource",
            "backend",
            "add",
            "plug",
            "--kind",
            "external",
            "--setting",
            "plugin=shellplug",
        ],
    );
    // HS2-VPZGJK: binding a store to an external backend is no longer refused.
    let bound = ok(
        &env,
        &[
            "resource",
            "source",
            "bind",
            "--store",
            &store_arg,
            "--backend",
            "plug",
        ],
    );
    assert!(bound.contains("\"created\""), "{bound}");

    ok(&env, &["claim", &slug, "--worker", "worker-a"]);
    assert_eq!(
        tokens(&env),
        1,
        "the backend granted the claim on this machine"
    );
    ok(&env, &["renew", &slug, "--worker", "worker-a"]);
    assert_eq!(tokens(&env), 1);
    ok(&env, &["release", &slug, "--worker", "worker-a"]);
    assert_eq!(tokens(&env), 0, "the release went to the backend");

    // Changed plugin code is not approved: the claim fails closed and nothing is claimed.
    std::fs::write(plugin.join("extra.txt"), "changed").unwrap();
    let refused = cli(&env, &["claim", &slug, "--worker", "worker-a"]);
    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("resource plugin trust shellplug"),
        "{stderr}"
    );
    let shown = ok(&env, &["show", &slug]);
    assert!(!shown.contains("claimed_by: worker-a"), "{shown}");
}
