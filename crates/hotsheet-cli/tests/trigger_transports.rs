//! `hotsheet-cli trigger` against the live drive wiring (`hotsheet-aitools` `live.rs`,
//! `safe_trigger.rs`) with fixture tools from the machine plugin directory. HS2-C70D93: a
//! requested resume reaches the drive. No AI tool runs and nothing leaves the machine.
//! Synthetic data only.

#![cfg(unix)]

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct World {
    _root: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    store: PathBuf,
    project: PathBuf,
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().to_path_buf();
        let home = path.join("home");
        let store = path.join("tickets.hs2");
        let project = path.join("project");
        for dir in [&home, &store, &project, &home.join("plugins")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // Every fixture tool counts as set up in the project (HS2-103 MCP isolation).
        std::fs::write(project.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
        let world = Self {
            _root: root,
            root: path,
            home,
            store,
            project,
        };
        let init = world.cli().arg("init").output().unwrap();
        assert!(init.status.success(), "{}", stderr(&init));
        world
    }

    fn cli(&self) -> Command {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .arg("--test-fixture-credentials")
            .env("HOTSHEET_HOME", &self.home)
            // An empty source home keeps real Codex credentials out of isolated homes.
            .env("CODEX_HOME", self.root.join("no-codex-home"))
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .arg("-C")
            .arg(&self.store);
        command
    }

    /// `hotsheet-cli trigger <tool> --project <project> <extra…>`.
    fn trigger(&self, tool: &str, extra: &[&str]) -> Output {
        self.cli()
            .args(["trigger", tool, "--project"])
            .arg(&self.project)
            .args(extra)
            .output()
            .unwrap()
    }

    /// A fixture plugin `id` whose `[drive]` table is `drive`.
    fn plugin(&self, id: &str, drive: &str) {
        let dir = self.home.join("plugins").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
        std::fs::write(
            dir.join("manifest.toml"),
            format!(
                r#"id = "{id}"
display_name = "{id}"
product_name = "{id}"
tier = "cli-agent"
[detection]
binaries = ["sh"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "codex-toml"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[drive]
{drive}
"#
            ),
        )
        .unwrap();
    }

    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.root.join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A Codex app-server stand-in: it records each thread request and completes the turn
/// on the thread it was asked for, or on a new one.
fn codex_app_server(world: &World, log: &Path) -> PathBuf {
    world.script(
        "fake-codex.sh",
        &format!(
            r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"initialized"'*) : ;;
    *'"method":"thread/start"'*)
      printf '%s\n' "$line" >> '{log}'
      thread=thread-new
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"thread":{{"id":"%s"}}}}}}\n' "$id" "$thread" ;;
    *'"method":"thread/resume"'*)
      printf '%s\n' "$line" >> '{log}'
      thread=$(printf '%s' "$line" | sed -n 's/.*"threadId":"\([^"]*\)".*/\1/p')
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"thread":{{"id":"%s"}}}}}}\n' "$id" "$thread" ;;
    *'"method":"turn/start"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"turn":{{"id":"turn-1"}}}}}}\n' "$id"
      printf '{{"jsonrpc":"2.0","method":"turn/completed","params":{{"threadId":"%s","turn":{{"id":"turn-1","status":"completed"}}}}}}\n' "$thread" ;;
    *)
      if [ -n "$id" ]; then printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"; fi ;;
  esac
done
"#,
            log = log.display()
        ),
    )
}

/// HS2-C70D93: `trigger --resume <thread>` resumes that Codex thread with `thread/resume`
/// and reports it as the session; without `--resume` a new thread starts.
#[test]
fn hs2_c70d93_trigger_resumes_the_named_codex_thread() {
    let world = World::new();
    let log = world.root.join("codex-requests");
    let program = codex_app_server(&world, &log);
    world.plugin(
        "codex-fixture",
        &format!(
            "transport = \"app-server\"\nprogram = \"{}\"\ninterrupt = true",
            program.display()
        ),
    );

    let fresh = world.trigger("codex-fixture", &["--prompt", "Synthetic first turn"]);
    assert!(fresh.status.success(), "{}", stderr(&fresh));
    assert!(
        stderr(&fresh).contains("session: thread-new"),
        "{}",
        stderr(&fresh)
    );

    let resumed = world.trigger(
        "codex-fixture",
        &[
            "--prompt",
            "Synthetic next turn",
            "--resume",
            "thread-prior",
        ],
    );
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert!(
        stderr(&resumed).contains("session: thread-prior"),
        "{}",
        stderr(&resumed)
    );
    let requests: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(requests[0].contains("\"method\":\"thread/start\""));
    assert!(requests[1].contains("\"method\":\"thread/resume\""));
    assert!(requests[1].contains("\"threadId\":\"thread-prior\""));
}
