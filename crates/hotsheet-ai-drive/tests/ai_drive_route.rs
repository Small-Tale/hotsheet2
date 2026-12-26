//! HS2-FDNC72: route activation. A `SafeTrigger`, the shared CLI and server launch path,
//! runs a `claude-channel` turn through the packaged `ai-drive` plugin only while that
//! package is runnable and matches a machine approval, and through the native drive
//! otherwise. Each state drives `hs-fake-agent` as a scripted Claude stream-json tool over
//! JSON-RPC and protobuf and compares the outcome and events with the native path. A run
//! counter proves the tool started exactly once per turn, including when an approved plugin
//! cannot take the turn. HS2-MP8ZRQ adds the Codex `app-server` transport, whose approvals
//! the host's permission bridge decides either way. Synthetic data only; no AI tool runs.

#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;
#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::time::Duration;

use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;
use hotsheet_aitools::{
    ConnectionRegistry, DoneReason, ResumeSession, SafeTrigger, TriggerOptions, TurnEvent,
    prepare_trigger_with_home,
};
use hotsheet_plugin_host::{HostConfig, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;

const DRIVE: &str = "ai-drive";

struct World {
    _root: tempfile::TempDir,
    home: PathBuf,
    store: PathBuf,
    project: PathBuf,
    plugins: PathBuf,
    /// The packaged tree: `ai-drives/ai-drive/{manifest.toml,bin/hs-ai-drive}`.
    drives: PathBuf,
    runs: PathBuf,
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temp dir");
        let path = hotsheet_sync::paths::canonicalize(root.path()).expect("canonical root");
        let world = Self {
            home: path.join("home"),
            store: path.join("store.hs2"),
            project: path.join("project"),
            plugins: path.join("plugins"),
            drives: path.join("ai-drives"),
            runs: path.join("runs"),
            _root: root,
        };
        for dir in [&world.home, &world.project, &world.plugins] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        hotsheet_ticketing::FsStore::init_git(
            &world.store,
            &hotsheet_ticketing::StoreMetadata::new("TST"),
        )
        .expect("store");
        std::fs::write(
            world.project.join(".mcp.json"),
            r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[],"env":{}}}}"#,
        )
        .expect("mcp config");
        world.stage_package();
        world.tool("fakeclaude", "claude-channel");
        world.tool("fakespawn", "spawn");
        world.tool("fakecodex", "app-server");
        world
    }

    fn package(&self) -> PathBuf {
        self.drives.join(DRIVE)
    }

    fn executable(&self) -> PathBuf {
        let exe = workspace_bin::path("hs-ai-drive");
        self.package()
            .join("bin")
            .join(exe.file_name().expect("exe name"))
    }

    /// The package exactly as `scripts/stage-headless.mjs` lays it out.
    fn stage_package(&self) {
        std::fs::create_dir_all(self.package().join("bin")).expect("package dir");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/ai-drive/manifest.toml"),
            self.package().join("manifest.toml"),
        )
        .expect("manifest");
        stage_bin::stage(&workspace_bin::path("hs-ai-drive"), &self.executable())
            .expect("stage hs-ai-drive");
    }

    fn approve(&self) {
        hotsheet_plugin_host::TrustStore::new(&self.home)
            .approve(DRIVE, &self.package())
            .expect("approve");
    }

    /// An AI-tool plugin whose `[drive]` runs `hs-fake-agent` with `transport`.
    fn tool(&self, id: &str, transport: &str) {
        let dir = self.plugins.join(id);
        std::fs::create_dir_all(&dir).expect("tool dir");
        std::fs::write(
            dir.join("manifest.toml"),
            format!(
                r#"id = "{id}"
display_name = "{id}"
product_name = "{id}"
tier = "cli-agent"
[detection]
binaries = ["hs-fake-agent"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "{format}"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[drive]
transport = "{transport}"
program = '{program}'
args = ["--run"]
content = "arg"
"#,
                program = fixture_program::path(),
                format = if transport == "app-server" {
                    "codex-toml"
                } else {
                    "claude-json"
                },
            ),
        )
        .expect("tool manifest");
        std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").expect("instructions");
    }

    fn route(&self, wire: Wire) -> AiDriveRoute {
        let mut config = HostConfig::new(self.home.clone(), "hotsheet-test", "0.0.0");
        config.transports = vec![wire];
        config.default_deadline = Duration::from_secs(20);
        config.shutdown_grace = Duration::from_secs(2);
        AiDriveRoute::owned(config, &self.drives).expect("packaged route")
    }

    fn trigger(&self, tool: &str, script: &str, route: Option<AiDriveRoute>) -> SafeTrigger {
        prepare_trigger_with_home(
            &self.store,
            tool,
            TriggerOptions {
                project: Some(self.project.clone()),
                envs: vec![format!("HS_FAKE_AGENT_SCRIPT={script}")],
                journal_home: Some(self.home.clone()),
                plugin_dirs: Some(vec![self.plugins.clone()]),
                ai_drive: route,
                ..TriggerOptions::default()
            },
        )
        .expect("prepare trigger")
    }

    fn launches(&self) -> usize {
        std::fs::read_to_string(&self.runs)
            .map(|runs| runs.lines().count())
            .unwrap_or(0)
    }
}

type Observed = (DoneReason, Option<String>, Option<f64>, Vec<TurnEvent>);

fn turn(trigger: &SafeTrigger, resume: Option<&str>) -> Observed {
    let mut registry = ConnectionRegistry::new(60_000);
    let mut events = Vec::new();
    let done = trigger
        .run_turn(
            "say hello",
            resume.map(ResumeSession::id),
            false,
            "conn-1".to_string(),
            &mut registry,
            &mut |event| events.push(event.clone()),
        )
        .expect("turn");
    (done.reason, done.session_id, done.session_cost_usd, events)
}

fn claude_script(world: &World) -> String {
    format!(
        "--append {} run --wait-line --claude-init sess-1 --claude-reply hello --claude-result 0.25",
        world.runs.display()
    )
}

#[test]
fn hs2_fdnc72_a_claude_channel_turn_routes_only_through_an_approved_package() {
    hotsheet_ai_drive::install();
    for wire in [Wire::Json, Wire::Protobuf] {
        let world = World::new();
        let script = claude_script(&world);
        let native = turn(&world.trigger("fakeclaude", &script, None), None);
        assert_eq!(
            (&native.0, native.1.as_deref(), native.2),
            (&DoneReason::Completed, Some("sess-1"), Some(0.25)),
            "{native:?}"
        );
        assert_eq!(world.launches(), 1);

        // Discovered but not approved: native, and the plugin never starts.
        let route = world.route(wire);
        let trigger = world.trigger("fakeclaude", &script, Some(route.clone()));
        assert!(!trigger.routes_through_plugin());
        assert_eq!(turn(&trigger, None), native, "{wire:?}: unapproved");
        assert!(matches!(
            route.host().status(DRIVE),
            Some(PluginStatus::Stopped)
        ));
        assert_eq!(world.launches(), 2);

        // Approved: the same turn through the plugin process, over the offered wire.
        world.approve();
        assert!(trigger.routes_through_plugin());
        assert_eq!(turn(&trigger, None), native, "{wire:?}: routed");
        match route.host().status(DRIVE) {
            Some(PluginStatus::Running { transport, .. }) => assert_eq!(transport, wire),
            other => panic!("{wire:?}: expected the routed plugin running, got {other:?}"),
        }
        assert_eq!(world.launches(), 3, "the routed turn started the tool once");

        // A resumed turn routes too and reports the same session.
        let resumed = turn(&trigger, Some("sess-1"));
        assert_eq!(resumed, native, "{wire:?}: resumed");
        assert_eq!(world.launches(), 4);

        // Another transport keeps the native drive even with the package approved.
        let spawn = world.trigger("fakespawn", "--exit 0", Some(route.clone()));
        assert!(!spawn.routes_through_plugin());
        assert_eq!(turn(&spawn, None).0, DoneReason::Completed);

        // Dropping the last owner of the supervisor stops the plugin process.
        let host = std::sync::Arc::clone(route.host());
        drop((trigger, spawn, route));
        assert!(matches!(
            host.status(DRIVE),
            Some(PluginStatus::Stopped) | None
        ));
    }
}

#[test]
fn hs2_fdnc72_a_changed_missing_or_unanswering_package_keeps_the_native_drive() {
    hotsheet_ai_drive::install();
    let world = World::new();
    let script = claude_script(&world);
    let native = turn(&world.trigger("fakeclaude", &script, None), None);
    world.approve();
    let route = world.route(Wire::Protobuf);
    let trigger = world.trigger("fakeclaude", &script, Some(route.clone()));
    assert!(trigger.routes_through_plugin());

    // Bytes changed after approval: the approval no longer covers them.
    std::fs::write(world.package().join("README.md"), "changed after approval").expect("edit");
    assert!(!trigger.routes_through_plugin());
    assert_eq!(turn(&trigger, None), native, "changed package");
    std::fs::remove_file(world.package().join("README.md")).expect("restore");
    assert!(trigger.routes_through_plugin());

    // An approved executable that is not an ai_drive plugin: the handshake fails before
    // anything launched, so the turn runs natively and the tool starts exactly once.
    std::fs::remove_file(world.executable()).expect("remove");
    stage_bin::stage(Path::new(&fixture_program::path()), &world.executable())
        .expect("stage a non-plugin program");
    world.approve();
    assert!(trigger.routes_through_plugin());
    let before = world.launches();
    assert_eq!(turn(&trigger, None), native, "unanswering plugin");
    assert_eq!(
        world.launches(),
        before + 1,
        "the native fallback ran the turn once"
    );

    // The executable is gone: native, before any launch attempt.
    std::fs::remove_file(world.executable()).expect("remove");
    assert!(!trigger.routes_through_plugin());
    assert_eq!(turn(&trigger, None), native, "missing executable");
}

/// HS2-MP8ZRQ: a Codex app-server turn routes through the approved package the same way,
/// with its isolated `CODEX_HOME` from the host's launch safety, and its approval is
/// decided by the trigger's permission bridge on both paths.
#[test]
fn hs2_mp8zrq_a_codex_turn_and_its_approval_route_only_through_an_approved_package() {
    hotsheet_ai_drive::install();
    use hotsheet_aitools::{PermissionDecision, PermissionScope, SharedPermissionBridge};
    use std::sync::Arc;

    for wire in [Wire::Json, Wire::Protobuf] {
        let world = World::new();
        let codex_source = world.home.join("codex-source");
        std::fs::create_dir_all(&codex_source).expect("codex source");
        let record = world.home.join("codex-record");
        let bridge = Arc::new(SharedPermissionBridge::default());
        let answering = Arc::clone(&bridge);
        // A person allows every approval as it is shown.
        bridge.set_on_pending(move |request| {
            let (bridge, id) = (Arc::clone(&answering), request.id);
            std::thread::spawn(move || {
                bridge.resolve(id, PermissionDecision::Allow, PermissionScope::Once);
            });
        });
        let codex = |route: Option<AiDriveRoute>| {
            prepare_trigger_with_home(
                &world.store,
                "fakecodex",
                TriggerOptions {
                    project: Some(world.project.clone()),
                    envs: vec![format!(
                        "HS_FAKE_AGENT_SCRIPT=--append {runs} run --require-set CODEX_HOME \
                         --codex-app-server --codex-record {record} --codex-reply finished \
                         --codex-approval item/commandExecution/requestApproval:rm,-rf,build",
                        runs = world.runs.display(),
                        record = record.display(),
                    )],
                    permission_mode: Some("on-request".into()),
                    journal_home: Some(world.home.clone()),
                    source_tool_home: Some(codex_source.clone()),
                    plugin_dirs: Some(vec![world.plugins.clone()]),
                    ai_drive: route,
                    ..TriggerOptions::default()
                },
            )
            .expect("prepare trigger")
            .with_permission_bridge(Arc::clone(&bridge))
        };
        let replies = || -> Vec<serde_json::Value> {
            let text = std::fs::read_to_string(&record).unwrap_or_default();
            std::fs::remove_file(&record).ok(); // the next turn records afresh
            text.lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .filter(|message| message["id"] == "approval-1")
                .map(|message| message["result"].clone())
                .collect()
        };
        let native = turn(&codex(None), None);
        assert_eq!(
            (&native.0, native.1.as_deref()),
            (&DoneReason::Completed, Some("thread-1")),
            "{native:?}"
        );
        let accepted = vec![serde_json::json!({ "decision": "accept" })];
        assert_eq!(replies(), accepted);

        let route = world.route(wire);
        let trigger = codex(Some(route.clone()));
        assert!(!trigger.routes_through_plugin(), "unapproved");
        assert_eq!(turn(&trigger, None), native, "{wire:?}: unapproved");
        assert_eq!(replies(), accepted);
        assert!(matches!(
            route.host().status(DRIVE),
            Some(PluginStatus::Stopped)
        ));

        world.approve();
        assert!(trigger.routes_through_plugin());
        assert_eq!(turn(&trigger, None), native, "{wire:?}: routed");
        assert_eq!(replies(), accepted, "{wire:?}: the bridge decided");
        match route.host().status(DRIVE) {
            Some(PluginStatus::Running { transport, .. }) => assert_eq!(transport, wire),
            other => panic!("{wire:?}: expected the routed plugin running, got {other:?}"),
        }
        assert_eq!(world.launches(), 3, "each turn started the tool once");
        assert!(bridge.pending().is_empty());
    }
}
