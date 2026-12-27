//! HS2-EPAEFN: an installed CLI runs an `external` claim backend through the packaged
//! `claim-backends` bridge only after that package's exact bytes are approved, and in
//! process before approval and after the executable goes missing. The person sees the
//! same answers either way, the v1 command reads the same environment, and loading the v1
//! directory warns that its format is deprecated. `plugin verify` runs the account-free
//! `claim_backend` conformance. The v1 plugin is a shell fixture; synthetic data only.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

use super::{stage_bin, workspace_bin};

/// Answers every operation, and logs which process started it and what it inherited.
const SHELL_PLUGIN: &str = r#"#!/bin/sh
input=$(cat)
parent=$(ps -o comm= -p "$PPID")
printf 'parent=%s marker=%s plugin_id=%s\n' "${parent##*/}" "${HS_EPAEFN_MARKER:-}" "${HOTSHEET_PLUGIN_ID:-}" >> "$HOTSHEET_HOME/v1-runs.log"
op=$(printf '%s' "$input" | sed -n 's/.*"op":"\([a-z_]*\)".*/\1/p')
id=$(printf '%s' "$input" | sed -n 's/.*"claim_id":"\([^"]*\)".*/\1/p')
claim="{\"claim_id\":\"$id\",\"fencing_token\":7,\"acquired_at_ms\":1000,\"expires_at_ms\":99999999999999,\"metadata\":{}}"
case "$op" in
  namespaces) echo '{"ok":true,"result":{"namespaces":["vms"]}}' ;;
  get) echo '{"ok":true,"result":{"claim":null}}' ;;
  acquire|renew|release) echo "{\"ok\":true,\"result\":{\"claim\":$claim}}" ;;
  *) echo '{"ok":false,"error":{"code":"unsupported","message":"not in this fixture"}}' ;;
esac
"#;

struct Install {
    _root: tempfile::TempDir,
    cli: PathBuf,
    home: PathBuf,
    package: PathBuf,
    program: PathBuf,
}

impl Install {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().expect("isolated install");
        let root = hotsheet_sync::paths::canonicalize(temp.path()).expect("canonical root");
        let bin = root.join("prefix/bin");
        let package = root.join("prefix/share/hotsheet2/claim-backends/claim-backends");
        fs::create_dir_all(&bin).expect("bin");
        fs::create_dir_all(package.join("bin")).expect("package bin");
        let real_cli = workspace_bin::path("hotsheet-cli");
        let cli = bin.join(real_cli.file_name().expect("cli name"));
        stage_bin::stage(&real_cli, &cli).expect("stage cli");
        let real_bridge = workspace_bin::path("hs-claim-backend");
        let program = package
            .join("bin")
            .join(real_bridge.file_name().expect("bridge name"));
        stage_bin::stage(&real_bridge, &program).expect("stage hs-claim-backend");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-resource-claims/bundled/claim-backends/manifest.toml"),
            package.join("manifest.toml"),
        )
        .expect("stage manifest");
        let home = root.join("home");
        let plugin = home.join("claim-backends/shellplug");
        fs::create_dir_all(&plugin).expect("v1 plugin");
        fs::write(
            plugin.join("manifest.toml"),
            "id = \"shellplug\"\ndisplay_name = \"Shell fixture\"\ncommand = [\"run.sh\"]\ntimeout_seconds = 10\n\n[capabilities]\nguarantee = \"exclusive_with_fencing\"\n",
        )
        .expect("v1 manifest");
        let script = plugin.join("run.sh");
        fs::write(&script, SHELL_PLUGIN).expect("v1 script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("executable");
        Self {
            cli,
            home,
            package,
            program,
            _root: temp,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(&self.cli)
            .args(args)
            .env("HOTSHEET_HOME", &self.home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HS_EPAEFN_MARKER", "synthetic-marker")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_STORE")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .env_remove("RUST_LOG")
            .current_dir(&self.home)
            .stdin(Stdio::null())
            .output()
            .expect("run isolated CLI")
    }

    fn ok(&self, args: &[&str]) -> (Value, String) {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        (json, stderr(&out))
    }

    /// One acquire, renew and release of `vms/one`, without the per-run token and ids; the
    /// v1 runs it logged.
    fn claim_cycle(&self) -> (Vec<Value>, Vec<String>) {
        let _ = fs::remove_file(self.home.join("v1-runs.log"));
        let (tested, _) = self.ok(&["resource", "backend", "test", "plug"]);
        let (mut acquired, _) = self.ok(&["resource", "acquire", "vms/one", "--duration", "60s"]);
        let token = acquired["renewal_token"]
            .as_str()
            .expect("token")
            .to_owned();
        let (mut renewed, _) =
            self.ok(&["resource", "renew", "--token", &token, "--duration", "60s"]);
        let (mut released, _) = self.ok(&["resource", "release", "--token", &token]);
        for answer in [&mut acquired, &mut renewed, &mut released] {
            scrub(answer);
        }
        let runs = fs::read_to_string(self.home.join("v1-runs.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        (vec![tested, acquired, renewed, released], runs)
    }

    fn bridged(&self) -> bool {
        self.home
            .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
            .join("claim-backends")
            .exists()
    }
}

/// Drop the fields minted per run (tokens, ids) wherever they appear.
fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !matches!(key.as_str(), "renewal_token" | "claim_id"));
            map.values_mut().for_each(scrub);
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        _ => {}
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn hs2_epaefn_installed_cli_claims_through_the_bridge_only_once_approved() {
    let install = Install::new();
    let (_, added) = install.ok(&[
        "resource",
        "backend",
        "add",
        "plug",
        "--kind",
        "external",
        "--setting",
        "plugin=shellplug",
    ]);
    assert!(
        added.contains("deprecated v1") && added.contains("docs/38-plugin-protocol.md"),
        "the v1 directory load warns: {added}"
    );
    install.ok(&["resource", "namespace", "bind", "vms", "--backend", "plug"]);

    // Upgrade without approval: the packaged bridge is discovered but never started.
    let (native, native_runs) = install.claim_cycle();
    assert_eq!(native[1]["acquired"], true, "{native:?}");
    assert_eq!(native[1]["fencing_token"], 7, "{native:?}");
    assert!(!native_runs.is_empty());
    for run in &native_runs {
        assert!(run.starts_with("parent=hotsheet-cli "), "{run}");
        assert!(run.contains("marker=synthetic-marker plugin_id="), "{run}");
    }
    assert!(!install.bridged(), "the unapproved package is unused");

    // Approval is the ordinary headless install of the packaged directory.
    let package = install.package.to_str().expect("utf8 package");
    let out = install.run(&["plugin", "install", package, "--yes"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let (routed, routed_runs) = install.claim_cycle();
    assert_eq!(routed, native, "the routed answers look the same");
    assert_eq!(routed_runs.len(), native_runs.len());
    for run in &routed_runs {
        // Under the bridge the v1 command still reads the host's environment, without the
        // bridge's own plugin variables.
        // Linux truncates a command name to 15 bytes: `hs-claim-backen`.
        assert!(run.starts_with("parent=hs-claim-backen"), "{run}");
        assert!(run.ends_with("marker=synthetic-marker plugin_id="), "{run}");
    }
    assert!(install.bridged(), "the approved package ran");

    // The account-free claim_backend conformance over both transports.
    let out = install.run(&["plugin", "verify", "claim-backends"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", stderr(&out));
    for wire in ["json", "protobuf"] {
        assert!(
            stdout.contains(&format!(
                "speaks {wire} and passed claim_backend conformance"
            )),
            "{stdout}"
        );
    }

    // A package whose executable is gone runs in process again.
    fs::remove_file(&install.program).expect("remove the packaged bridge");
    let (fallback, fallback_runs) = install.claim_cycle();
    assert_eq!(fallback, native, "the fallback answers look the same");
    for run in &fallback_runs {
        assert!(run.starts_with("parent=hotsheet-cli "), "{run}");
    }
}
