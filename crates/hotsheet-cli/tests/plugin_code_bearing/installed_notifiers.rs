//! HS2-V9TA0W: the headless lifecycle of a third-party `notifier` package. A package copied
//! into the plugin directory without approval is reported and never runs; `plugin install`
//! discloses and approves it, `plugin verify` passes the notifier conformance over both
//! transports, and `notify channel test` delivers through it with its secret resolved but
//! redacted from the plugin's log. A changed package is refused until `plugin trust`, and a
//! legacy `notifiers/<dir>/` warns that its format is deprecated. The package is the SDK
//! sample `hs-example-notifier`; synthetic data only.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use super::{stage_bin, workspace_bin};

const ID: &str = "example-notifier";
const TOKEN: &str = "synthetic-example-token-4821";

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
        let exe = workspace_bin::path("hs-example-notifier");
        stage_bin::stage(&exe, &source.join(exe.file_name().expect("name")))
            .expect("stage the sample");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-ticket-source-sdk/example/notifier/manifest.toml"),
            source.join("manifest.toml"),
        )
        .expect("sample manifest");
        Self {
            _root: root,
            home,
            source,
        }
    }

    fn installed(&self) -> PathBuf {
        self.home.join("plugins").join(ID)
    }

    fn run(&self, args: &[&str], stdin: Option<&str>, log: Option<&str>) -> Output {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .arg("--test-fixture-credentials")
            .args(args)
            .env("HOTSHEET_HOME", &self.home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .env_remove("RUST_LOG")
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

    fn deliveries(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(
            self.home
                .join("plugin-data")
                .join(ID)
                .join("deliveries.jsonl"),
        )
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("record"))
        .collect()
    }
}

fn text(out: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("dir");
    for entry in std::fs::read_dir(from).expect("read") {
        let entry = entry.expect("entry");
        std::fs::copy(entry.path(), to.join(entry.file_name())).expect("copy");
    }
}

#[test]
fn hs2_v9ta0w_third_party_notifier_package_headless_lifecycle() {
    let env = Env::new();

    // Dropped into the plugin directory without consent: reported, never started.
    copy_dir(&env.source, &env.installed());
    let out = env.run(&["notify", "notifiers"], None, None);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stderr}");
    assert!(!stdout.contains("example-log"), "{stdout}");
    assert!(
        stderr.contains(&format!("notifier package '{ID}'"))
            && stderr.contains(&format!("hotsheet-cli plugin trust {ID}")),
        "{stderr}"
    );
    assert!(!env.home.join("plugin-data").join(ID).exists());
    std::fs::remove_dir_all(env.installed()).expect("remove the unapproved copy");

    // Install discloses and approves; verify runs the notifier conformance on both wires.
    let source = env.source.to_string_lossy().into_owned();
    let out = env.run(&["plugin", "install", &source, "--yes"], None, None);
    assert!(out.status.success(), "{}", text(&out).1);
    let out = env.run(&["plugin", "verify", ID], None, None);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}{stderr}");
    for wire in ["json", "protobuf"] {
        assert!(
            stdout.contains(&format!("speaks {wire} and passed notifier conformance")),
            "{stdout}"
        );
    }
    let out = env.run(&["notify", "notifiers"], None, None);
    let (stdout, stderr) = text(&out);
    assert!(stdout.contains("example-log — Example log"), "{stdout}");
    assert!(!stderr.contains("warning"), "{stderr}");

    // A channel with its credential stored by reference, then a test delivery.
    let out = env.run(
        &[
            "notify",
            "channel",
            "add",
            "log",
            "--notifier",
            "example-log",
            "--set",
            "redaction_probe=true",
        ],
        None,
        None,
    );
    assert!(out.status.success(), "{}", text(&out).1);
    let out = env.run(
        &["notify", "channel", "secret", "log", "token"],
        Some(&format!("{TOKEN}\n")),
        None,
    );
    assert!(out.status.success(), "{}", text(&out).1);
    let config = std::fs::read_to_string(env.home.join("notifications.json")).expect("config");
    assert!(!config.contains(TOKEN), "{config}");
    assert!(
        !config.contains("plugin_digest\": \"sha256"),
        "a package channel records no channel digest: {config}"
    );
    for log in [None, Some("debug")] {
        let out = env.run(&["notify", "channel", "test", "log"], None, log);
        let (stdout, stderr) = text(&out);
        assert!(out.status.success(), "{stdout}{stderr}");
        assert!(
            !stdout.contains(TOKEN) && !stderr.contains(TOKEN),
            "{stderr}"
        );
        assert!(
            stderr.contains("redaction probe token=[redacted]"),
            "{stderr}"
        );
    }
    let records = env.deliveries();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["notifier"], "example-log");
    assert_eq!(records[0]["channel"], "log");
    assert_eq!(records[0]["token_set"], true);

    // A changed package is refused without running, until it is trusted again.
    std::fs::write(env.installed().join("extra.txt"), "changed after approval").expect("edit");
    let out = env.run(&["notify", "channel", "test", "log"], None, None);
    let (stdout, stderr) = text(&out);
    assert!(!out.status.success(), "{stdout}");
    assert!(stderr.contains("changed since it was trusted"), "{stderr}");
    assert_eq!(env.deliveries().len(), 2, "nothing was delivered");
    let out = env.run(&["plugin", "trust", ID, "--yes"], None, None);
    assert!(out.status.success(), "{}", text(&out).1);
    let out = env.run(&["notify", "channel", "test", "log"], None, None);
    assert!(out.status.success(), "{}", text(&out).1);
    assert_eq!(env.deliveries().len(), 3);

    // A legacy one-shot directory still loads, with the deprecation warning naming docs/38.
    let legacy = env.home.join("notifiers").join("legacy");
    std::fs::create_dir_all(&legacy).expect("legacy dir");
    std::fs::write(
        legacy.join("manifest.toml"),
        "id = \"legacy\"\ndisplay_name = \"Legacy\"\ncommand = [\"x\"]\n[capabilities]\nformats=[\"plain\"]\nmax_body_bytes = 10\n",
    )
    .expect("legacy manifest");
    let out = env.run(&["notify", "notifiers"], None, None);
    let (stdout, stderr) = text(&out);
    assert!(stdout.contains("legacy — Legacy"), "{stdout}");
    assert!(
        stderr.contains("deprecated one-shot format")
            && stderr.contains("docs/38-plugin-protocol.md"),
        "{stderr}"
    );
    assert_eq!(
        stderr.matches("deprecated one-shot format").count(),
        1,
        "{stderr}"
    );
}
