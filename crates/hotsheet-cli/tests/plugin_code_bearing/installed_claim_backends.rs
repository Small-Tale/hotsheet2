//! HS2-SC7B2V: the headless lifecycle of a third-party `claim_backend` package that is the
//! backend itself. Adding a configuration that names an unapproved package is refused and
//! runs nothing; `plugin install` discloses and approves it, `plugin verify` passes the
//! claim_backend conformance (Describe included) over both transports, and claims taken in
//! one CLI process are seen, renewed and released by others, with the configuration's
//! secret redacted from the plugin's log. A changed package is refused until `plugin
//! trust`. The package is the SDK sample `hs-example-claim-backend`; synthetic data only.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

use super::{stage_bin, workspace_bin};

const ID: &str = "example-claim-backend";
const TOKEN: &str = "synthetic-claim-token-7316";

struct Env {
    _root: tempfile::TempDir,
    home: PathBuf,
    source: PathBuf,
}

impl Env {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("isolated root");
        let base = hotsheet_sync::paths::canonicalize(root.path()).expect("canonical");
        let home = base.join("home");
        std::fs::create_dir_all(&home).expect("home");
        let source = base.join("build-output");
        std::fs::create_dir_all(&source).expect("source");
        let exe = workspace_bin::path("hs-example-claim-backend");
        stage_bin::stage(&exe, &source.join(exe.file_name().expect("name")))
            .expect("stage the sample");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-ticket-source-sdk/example/claim-backend/manifest.toml"),
            source.join("manifest.toml"),
        )
        .expect("sample manifest");
        Self {
            _root: root,
            home,
            source,
        }
    }

    fn run(&self, args: &[&str], stdin: Option<&str>, log: Option<&str>) -> Output {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .arg("--test-fixture-credentials")
            .args(args)
            .env("HOTSHEET_HOME", &self.home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_STORE")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .env_remove("RUST_LOG")
            .current_dir(&self.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(log) = log {
            command.env("RUST_LOG", log);
        }
        let mut child = command.spawn().expect("run isolated CLI");
        let mut input = child.stdin.take().expect("stdin");
        if let Some(text) = stdin {
            input.write_all(text.as_bytes()).expect("write stdin");
        }
        drop(input);
        child.wait_with_output().expect("CLI output")
    }

    fn ok(&self, args: &[&str]) -> (Value, String) {
        let out = self.run(args, None, None);
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{args:?}: {stderr}");
        (
            serde_json::from_slice(&out.stdout).unwrap_or(Value::Null),
            stderr,
        )
    }

    fn ran(&self) -> bool {
        self.home.join("plugin-data").join(ID).exists()
    }
}

const ADD: &[&str] = &[
    "resource",
    "backend",
    "add",
    "files",
    "--kind",
    "external",
    "--setting",
    "package=example-claim-backend",
    "--setting",
    "redaction_probe=on",
];

#[test]
fn hs2_sc7b2v_third_party_claim_backend_package_headless_lifecycle() {
    let env = Env::new();
    let source = env.source.to_string_lossy().into_owned();

    // Copied in without consent: adding a configuration is refused and nothing runs.
    let installed = env.home.join("plugins").join(ID);
    std::fs::create_dir_all(&installed).expect("plugins dir");
    for entry in std::fs::read_dir(&env.source).expect("read") {
        let entry = entry.expect("entry");
        std::fs::copy(entry.path(), installed.join(entry.file_name())).expect("copy");
    }
    let out = env.run(ADD, None, None);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        stderr.contains("not approved") && stderr.contains(&format!("plugin trust {ID}")),
        "{stderr}"
    );
    assert!(!env.ran(), "an unapproved package never runs");
    std::fs::remove_dir_all(&installed).expect("remove the unapproved copy");

    // Install discloses and approves; verify passes the conformance on both transports.
    let out = env.run(&["plugin", "install", &source, "--yes"], None, None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = env.run(&["plugin", "verify", ID], None, None);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for wire in ["json", "protobuf"] {
        assert!(
            stdout.contains(&format!(
                "speaks {wire} and passed claim_backend conformance"
            )),
            "{stdout}"
        );
    }

    // The configuration, its secret, and a namespace bound to it.
    let (added, _) = env.ok(ADD);
    assert_eq!(added["plugin"]["package"], ID, "{added}");
    let out = env.run(
        &["resource", "backend", "secret", "files", "token"],
        Some(&format!("{TOKEN}\n")),
        None,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    env.ok(&["resource", "namespace", "bind", "vms", "--backend", "files"]);
    let (tested, _) = env.ok(&["resource", "backend", "test", "files"]);
    assert_eq!(tested["ok"], true, "{tested}");

    // Separate CLI processes share the package's store: acquire, a refused second
    // acquire, renew, release. The secret is redacted from the plugin log at every level.
    let out = env.run(
        &["resource", "acquire", "vms/one", "--duration", "60s"],
        None,
        Some("debug"),
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(!stderr.contains(TOKEN), "{stderr}");
    assert!(
        stderr.contains("redaction probe token=[redacted]"),
        "{stderr}"
    );
    let acquired: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(acquired["acquired"], true, "{acquired}");
    assert_eq!(acquired["fencing_token"], 1, "{acquired}");
    let token = acquired["renewal_token"]
        .as_str()
        .expect("token")
        .to_owned();
    let out = env.run(
        &["resource", "acquire", "vms/one", "--duration", "60s"],
        None,
        None,
    );
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains(&token),
        "a second acquirer never gets the first's token"
    );
    let held: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    assert_ne!(held["acquired"], true, "{held}");
    env.ok(&["resource", "renew", "--token", &token, "--duration", "60s"]);
    env.ok(&["resource", "release", "--token", &token]);
    let state = std::fs::read_to_string(
        env.home
            .join("plugin-data")
            .join(ID)
            .join("claims-files.json"),
    )
    .expect("the package's store");
    assert!(!state.contains(TOKEN) && !state.contains(&token), "{state}");

    // A changed package is refused without running, until trusted again.
    std::fs::write(
        env.home.join("plugins").join(ID).join("extra.txt"),
        "changed after approval",
    )
    .expect("edit");
    let out = env.run(
        &["resource", "acquire", "vms/two", "--duration", "60s"],
        None,
        None,
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains("changed since it was trusted"), "{stderr}");
    assert!(
        !std::fs::read_to_string(
            env.home
                .join("plugin-data")
                .join(ID)
                .join("claims-files.json")
        )
        .unwrap()
        .contains("vms/two")
    );
    let out = env.run(&["plugin", "trust", ID, "--yes"], None, None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let (again, _) = env.ok(&["resource", "acquire", "vms/two", "--duration", "60s"]);
    assert_eq!(again["acquired"], true, "{again}");
}
