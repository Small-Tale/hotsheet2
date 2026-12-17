//! HS2-Z7XQ28: `hotsheet-cli trigger` against each drive transport's live wiring
//! (`hotsheet-aitools` `live.rs`, `safe_trigger.rs`) with fixture tools from the machine
//! plugin directory: an ACP agent stand-in that completes, resumes and refuses turns, and
//! the launch errors and unsupported transports a person sees before any turn runs. No AI
//! tool runs and nothing leaves the machine. Synthetic data only.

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

    fn missing(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// An ACP agent stand-in (JSON-RPC over stdio): it records each request, streams one
/// agent message chunk and ends the prompt with `$ACP_STOP` (default `end_turn`).
fn acp_agent(world: &World, log: &Path) -> PathBuf {
    world.script(
        "fake-acp.sh",
        &format!(
            r#"#!/bin/sh
stop="${{ACP_STOP:-end_turn}}"
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{log}'
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{}}}}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-new"}}}}\n' "$id" ;;
    *'"method":"session/load"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      session=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"%s","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"synthetic acp reply"}}}}}}}}\n' "$session"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"%s"}}}}\n' "$id" "$stop" ;;
    *)
      if [ -n "$id" ]; then printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"; fi ;;
  esac
done
"#,
            log = log.display()
        ),
    )
}

/// An ACP agent completes a fresh turn, resumes a named session with `session/load`, and a
/// stop reason the host does not know fails the turn with that reason named.
#[test]
fn hs2_z7xq28_trigger_drives_an_acp_agent_through_new_resumed_and_refused_turns() {
    let world = World::new();
    let log = world.root.join("acp-requests");
    let agent = acp_agent(&world, &log);
    world.plugin(
        "acp-fixture",
        &format!("transport = \"acp\"\nprogram = \"{}\"", agent.display()),
    );

    let fresh = world.trigger("acp-fixture", &["--prompt", "Synthetic ACP prompt"]);
    assert!(fresh.status.success(), "{}", stderr(&fresh));
    assert!(
        stdout(&fresh).contains("synthetic acp reply"),
        "{}",
        stdout(&fresh)
    );
    assert!(stderr(&fresh).contains("acp-fixture turn completed"));
    let requests = std::fs::read_to_string(&log).unwrap();
    assert!(
        requests.contains("\"method\":\"session/new\""),
        "{requests}"
    );
    assert!(requests.contains("Synthetic ACP prompt"), "{requests}");
    assert!(!requests.contains("session/load"), "{requests}");
    std::fs::remove_file(&log).unwrap();

    let resumed = world.trigger(
        "acp-fixture",
        &["--prompt", "Synthetic follow-up", "--resume", "sess-prior"],
    );
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    let requests = std::fs::read_to_string(&log).unwrap();
    let load = requests
        .lines()
        .find(|line| line.contains("\"method\":\"session/load\""))
        .expect("the resumed turn loads the named session");
    assert!(load.contains("\"sessionId\":\"sess-prior\""), "{load}");
    assert!(!requests.contains("session/new"), "{requests}");
    let prompt = requests
        .lines()
        .find(|line| line.contains("\"method\":\"session/prompt\""))
        .unwrap();
    assert!(prompt.contains("\"sessionId\":\"sess-prior\""), "{prompt}");

    // `--env` reaches the launched agent, which ends this turn with an unknown reason.
    let refused = world.trigger(
        "acp-fixture",
        &["--prompt", "Synthetic refusal", "--env", "ACP_STOP=refused"],
    );
    assert!(!refused.status.success());
    let message = stderr(&refused);
    assert!(message.contains("acp-fixture turn failed"), "{message}");
    assert!(message.contains("refused"), "{message}");
}

/// A transport this build does not drive is refused as not drivable, before any launch.
#[test]
fn hs2_z7xq28_trigger_refuses_a_transport_it_cannot_drive() {
    let world = World::new();
    let marker = world.missing("pigeon-ran");
    let program = world.script(
        "pigeon.sh",
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    world.plugin(
        "pigeon-fixture",
        &format!(
            "transport = \"carrier-pigeon\"\nprogram = \"{}\"",
            program.display()
        ),
    );
    let output = world.trigger("pigeon-fixture", &[]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("'pigeon-fixture' is not drivable"),
        "{message}"
    );
    assert!(!marker.exists(), "nothing was launched");
}

/// A missing tool program fails at launch and names the program, for the Codex
/// app-server and the Claude channel transports alike; an explicit `--mcp-config` is
/// used as given.
#[test]
fn hs2_z7xq28_trigger_names_a_missing_program_for_each_launching_transport() {
    let world = World::new();
    let app_server = world.missing("missing-app-server");
    world.plugin(
        "ghost-app-server",
        &format!(
            "transport = \"app-server\"\nprogram = \"{}\"",
            app_server.display()
        ),
    );
    let output = world.trigger("ghost-app-server", &[]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(message.contains("missing-app-server"), "{message}");

    let channel = world.missing("missing-channel");
    world.plugin(
        "ghost-channel",
        &format!(
            "transport = \"claude-channel\"\nprogram = \"{}\"",
            channel.display()
        ),
    );
    // No project setup is needed when the caller names the MCP config to use.
    std::fs::remove_file(world.project.join(".mcp.json")).unwrap();
    let explicit = world.root.join("explicit-mcp.json");
    std::fs::write(&explicit, r#"{"mcpServers":{}}"#).unwrap();
    let output = world.trigger(
        "ghost-channel",
        &["--mcp-config", explicit.to_str().unwrap()],
    );
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(message.contains("missing-channel"), "{message}");
    assert!(!message.contains("isn't set up"), "{message}");
}

/// `--shared-daemon` starts the Codex daemon for a daemon-ready isolated home before it
/// connects, and a daemon that will not start fails the trigger with the daemon's own
/// reason, not a hang.
#[test]
fn hs2_z7xq28_trigger_reports_a_shared_daemon_that_will_not_start() {
    let world = World::new();
    let seen = world.root.join("daemon-args");
    let program = world.script(
        "fake-codex-daemon.sh",
        &format!(
            "#!/bin/sh\nprintf '%s|CODEX_HOME=%s\\n' \"$*\" \"$CODEX_HOME\" >> '{}'\necho 'synthetic daemon unavailable' >&2\nexit 3\n",
            seen.display()
        ),
    );
    world.plugin(
        "daemon-fixture",
        &format!(
            "transport = \"app-server\"\nprogram = \"{}\"",
            program.display()
        ),
    );
    let output = world.trigger("daemon-fixture", &["--shared-daemon"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("synthetic daemon unavailable"),
        "{message}"
    );
    let seen = std::fs::read_to_string(&seen).unwrap();
    let start = seen
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("app-server daemon start|CODEX_HOME="))
        .unwrap_or_else(|| panic!("the daemon was started first: {seen}"));
    // The daemon got an isolated home, never the person's own Codex home.
    assert!(!start.is_empty());
    assert!(!start.contains("no-codex-home"), "{start}");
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
