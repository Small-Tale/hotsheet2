//! HS2-FDNC72: an installed CLI runs `trigger` for a `claude-channel` tool through the
//! packaged `ai-drive` plugin only after that package's exact bytes are approved, and
//! natively before approval and after the executable goes missing. The person sees the
//! same output and outcome either way. `plugin verify` runs the account-free `ai_drive`
//! conformance. The tool is `hs-fake-agent` speaking Claude stream-json; synthetic data.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use super::{stage_bin, workspace_bin};

struct Install {
    _root: tempfile::TempDir,
    cli: PathBuf,
    home: PathBuf,
    store: PathBuf,
    project: PathBuf,
    package: PathBuf,
    program: PathBuf,
    runs: PathBuf,
}

impl Install {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("isolated install");
        let root = hotsheet_sync::paths::canonicalize(temp.path()).expect("canonical root");
        let bin = root.join("prefix/bin");
        let package = root.join("prefix/share/hotsheet2/ai-drives/ai-drive");
        fs::create_dir_all(&bin).expect("bin");
        fs::create_dir_all(package.join("bin")).expect("package bin");
        let real_cli = workspace_bin::path("hotsheet-cli");
        let cli = bin.join(real_cli.file_name().expect("cli name"));
        stage_bin::stage(&real_cli, &cli).expect("stage cli");
        let real_drive = workspace_bin::path("hs-ai-drive");
        let program = package
            .join("bin")
            .join(real_drive.file_name().expect("drive name"));
        stage_bin::stage(&real_drive, &program).expect("stage hs-ai-drive");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-aitools/bundled/ai-drive/manifest.toml"),
            package.join("manifest.toml"),
        )
        .expect("stage manifest");

        let install = Self {
            cli,
            home: root.join("home"),
            store: root.join("store.hs2"),
            project: root.join("project"),
            package,
            program,
            runs: root.join("runs"),
            _root: temp,
        };
        fs::create_dir_all(&install.project).expect("project");
        fs::write(
            install.project.join(".mcp.json"),
            r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[],"env":{}}}}"#,
        )
        .expect("project mcp config");
        let tool = install.home.join("plugins/fakeclaude");
        fs::create_dir_all(&tool).expect("tool plugin");
        fs::write(tool.join("instructions.md"), "## Hot Sheet\n").expect("instructions");
        fs::write(
            tool.join("manifest.toml"),
            format!(
                r#"id = "fakeclaude"
display_name = "fakeclaude"
product_name = "fakeclaude"
tier = "cli-agent"
[detection]
binaries = ["hs-fake-agent"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[drive]
transport = "claude-channel"
program = '{}'
args = ["--run"]
content = "arg"
"#,
                workspace_bin::path("hs-fake-agent").display()
            ),
        )
        .expect("tool manifest");
        let init = install.run(&["init"]);
        assert!(init.status.success(), "{}", stderr(&init));
        install
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(&self.cli)
            .arg("-C")
            .arg(&self.store)
            .args(args)
            .env("HOTSHEET_HOME", &self.home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .output()
            .expect("run isolated CLI")
    }

    /// `trigger fakeclaude` for one scripted Claude turn; returns stdout and the stderr
    /// lines a person reads about the turn (the driving line names a temporary path).
    fn trigger(&self) -> (String, Vec<String>) {
        let script = format!(
            "HS_FAKE_AGENT_SCRIPT=--append {} run --wait-line --claude-init sess-1 \
             --claude-reply hello --claude-result 0.25",
            self.runs.display()
        );
        let project = self.project.to_str().expect("utf8 project");
        let out = self.run(&[
            "trigger",
            "fakeclaude",
            "--project",
            project,
            "--prompt",
            "say hello",
            "--env",
            &script,
        ]);
        assert!(out.status.success(), "{}", stderr(&out));
        let lines = stderr(&out)
            .lines()
            .filter(|line| line.contains("session:") || line.contains("turn completed"))
            .map(str::to_owned)
            .collect();
        (String::from_utf8_lossy(&out.stdout).into_owned(), lines)
    }

    fn plugin_data(&self) -> PathBuf {
        self.home
            .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
            .join("ai-drive")
    }

    fn launches(&self) -> usize {
        fs::read_to_string(&self.runs).map_or(0, |runs| runs.lines().count())
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn hs2_fdnc72_installed_cli_routes_claude_turns_only_through_the_approved_package() {
    let install = Install::new();

    // Upgrade without approval: the packaged plugin is discovered but never started.
    let native = install.trigger();
    assert_eq!(native.0.trim(), "hello", "{native:?}");
    assert_eq!(
        native.1,
        vec!["  session: sess-1", "✔ fakeclaude turn completed"]
    );
    assert!(
        !install.plugin_data().exists(),
        "unapproved package is unused"
    );
    assert_eq!(install.launches(), 1);

    // Approval is the ordinary headless install of the packaged directory.
    let package = install.package.to_str().expect("utf8 package");
    let out = install.run(&["plugin", "install", package, "--yes"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(install.trigger(), native, "the routed turn looks the same");
    assert!(
        install.plugin_data().is_dir(),
        "the approved package ran the turn"
    );
    assert_eq!(install.launches(), 2, "the tool started once");

    // The account-free ai_drive conformance over both transports.
    let out = install.run(&["plugin", "verify", "ai-drive"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", stderr(&out));
    for wire in ["json", "protobuf"] {
        assert!(
            stdout.contains(&format!("speaks {wire} and passed ai_drive conformance")),
            "{stdout}"
        );
    }

    // A package whose executable is gone falls back to the native drive.
    fs::remove_dir_all(install.plugin_data()).expect("reset the proof marker");
    fs::remove_file(&install.program).expect("remove packaged executable");
    assert_eq!(install.trigger(), native, "native fallback looks the same");
    assert!(
        !install.plugin_data().exists(),
        "nothing started the plugin"
    );
    assert_eq!(install.launches(), 3);
}
