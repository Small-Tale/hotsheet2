//! HS2-8Q4K4S: drive conformance through the `ai_drive` plugin boundary. The first-party
//! `hs-ai-drive` executable runs under the real plugin supervisor and drives
//! `hs-fake-agent` as a spawn-per-turn tool and as a scripted Claude stream-json channel.
//! Each case runs over JSON-RPC and protobuf and compares the plugin path with the
//! in-process `run_trigger_controlled`: events, outcome, session, usage, registry effects,
//! interrupt, environment, working directory and launch failures.

#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hotsheet_aitools::ai_drive_plugin::run_plugin_trigger;
use hotsheet_aitools::{
    ConnectionRegistry, DoneReason, LiveError, LiveTrigger, Role, Transport, TurnControl,
    TurnEvent, run_trigger_controlled,
};
use hotsheet_plugin_host::{HostConfig, PluginHost, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;
use hotsheet_plugins::Plugin;

const DRIVE: &str = "ai-drive";
const CONN: &str = "conn-1";
const BUSY_WINDOW_MS: u64 = 60_000;

struct Fixture {
    root: tempfile::TempDir,
    host: Arc<PluginHost>,
}

/// An approved `hs-ai-drive` package under a supervisor that offers only `wire`.
fn fixture(wire: Wire) -> Fixture {
    let root = tempfile::tempdir().expect("temp dir");
    let home = root.path().join("home");
    let dir = root.path().join("plugins").join(DRIVE);
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(dir.join("bin")).expect("plugin dir");
    // HS2-4TCTEW: the stable snapshot, never the uplifted target path.
    let exe = workspace_bin::path("hs-ai-drive");
    let target = dir.join("bin").join(exe.file_name().expect("exe name"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&exe, &target).expect("link plugin binary");
    #[cfg(not(unix))]
    std::fs::copy(&exe, &target).expect("copy plugin binary");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{DRIVE}\"\ndisplay_name = \"AI drives\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ai_drive\"]\n\n[executable]\nprogram = \"bin/{}\"\n",
            target.file_name().expect("name").to_string_lossy()
        ),
    )
    .expect("manifest");
    let mut config = HostConfig::new(home, "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register");
    host.trust_store().approve(DRIVE, &dir).expect("approve");
    Fixture { root, host }
}

/// An AI-tool plugin whose `[drive]` uses `transport` with `hs-fake-agent` as its program.
fn tool(dir: &Path, transport: &str, program: &str, interrupt: bool) -> Plugin {
    std::fs::create_dir_all(dir).expect("tool dir");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"id = "faketool"
display_name = "Fake Tool"
product_name = "Fake Tool"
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
transport = "{transport}"
program = '{program}'
args = ["--run"]
content = "arg"
interrupt = {interrupt}
"#
        ),
    )
    .expect("tool manifest");
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").expect("instructions");
    Plugin::from_fs_dir(dir).expect("tool plugin")
}

fn trigger(cwd: &Path, prompt: &str, env: Vec<(String, String)>) -> LiveTrigger {
    LiveTrigger {
        cwd: cwd.to_path_buf(),
        prompt: prompt.to_string(),
        model: None,
        effort: None,
        role: Role::Main,
        conn_id: CONN.to_string(),
        resume: None,
        session_cost_baseline_usd: None,
        mcp_config: None,
        permission_mode: None,
        env,
        journal_home: None,
        project_id: "project-1".to_string(),
        shared_daemon: false,
        permission_bridge: None,
        permission_timeout: None,
        plugin_launch: None,
        now_ms: 1_000,
    }
}

/// One run's observable result.
#[derive(Debug, PartialEq)]
struct Observed {
    outcome: Result<(DoneReason, Option<String>, Option<f64>), String>,
    events: Vec<TurnEvent>,
    connection: Option<(String, Transport, Role)>,
    busy_after: bool,
}

enum Route {
    InProcess,
    Plugin,
}

fn observe(
    f: &Fixture,
    route: Route,
    plugin: &Plugin,
    t: &LiveTrigger,
    interrupt_on_output: bool,
) -> Observed {
    let mut registry = ConnectionRegistry::new(BUSY_WINDOW_MS);
    let control = TurnControl::default();
    let mut events = Vec::new();
    let mut on_event = |event: &TurnEvent| {
        if interrupt_on_output && matches!(event, TurnEvent::Output(_)) {
            control.request_interrupt();
        }
        events.push(event.clone());
    };
    let result = match route {
        Route::InProcess => {
            run_trigger_controlled(plugin, t, &mut registry, Some(&control), &mut on_event)
        }
        Route::Plugin => run_plugin_trigger(
            &f.host,
            DRIVE,
            plugin,
            t,
            &mut registry,
            Some(&control),
            &mut on_event,
        ),
    };
    Observed {
        outcome: result
            .map(|done| (done.reason, done.session_id, done.session_cost_usd))
            .map_err(|error| format!("{error}")),
        events,
        connection: registry
            .get(CONN)
            .map(|c| (c.tool.clone(), c.transport, c.role)),
        busy_after: registry.is_busy(CONN, 1_001),
    }
}

/// Runs `t` both ways over each transport, asserts they match, and returns the result.
fn conformance(
    transport: &str,
    interrupt: bool,
    t: impl Fn(&Path) -> LiveTrigger,
    interrupt_on_output: bool,
) -> Observed {
    let program = fixture_program::path();
    let mut expected = None;
    for wire in [Wire::Json, Wire::Protobuf] {
        let f = fixture(wire);
        let plugin = tool(&f.root.path().join("tool"), transport, &program, interrupt);
        let cwd = f.root.path().join("work");
        std::fs::create_dir_all(&cwd).expect("cwd");
        let t = t(&cwd);
        let native = observe(&f, Route::InProcess, &plugin, &t, interrupt_on_output);
        let plugged = observe(&f, Route::Plugin, &plugin, &t, interrupt_on_output);
        assert_eq!(
            plugged, native,
            "{wire:?}: plugin path differs from in process"
        );
        match f.host.status(DRIVE) {
            Some(PluginStatus::Running { transport, .. }) => assert_eq!(transport, wire),
            other => panic!("expected the drive plugin running, got {other:?}"),
        }
        f.host.shutdown_all();
        if let Some(previous) = &expected {
            assert_eq!(&plugged, previous, "both transports agree");
        }
        expected = Some(plugged);
    }
    expected.expect("ran")
}

fn script(flags: &str) -> Vec<(String, String)> {
    vec![("HS_FAKE_AGENT_SCRIPT".to_string(), flags.to_string())]
}

#[test]
fn hs2_8q4k4s_a_spawn_turn_completes_and_fails_the_same_through_the_plugin() {
    hotsheet_ai_drive::install();
    let done = conformance(
        "spawn",
        false,
        |cwd| trigger(cwd, "--exit 0", vec![]),
        false,
    );
    assert_eq!(
        done.outcome,
        Ok((DoneReason::Completed, None, None)),
        "{done:?}"
    );
    assert_eq!(
        done.connection,
        Some(("faketool".to_string(), Transport::Spawn, Role::Main))
    );
    assert!(!done.busy_after);
    assert_eq!(done.events, vec![TurnEvent::Done(DoneReason::Completed)]);

    let failed = conformance(
        "spawn",
        false,
        |cwd| trigger(cwd, "--exit 3", vec![]),
        false,
    );
    assert!(
        matches!(
            failed.outcome,
            Ok((DoneReason::Failed { exit_code: 3, .. }, None, None))
        ),
        "{failed:?}"
    );
}

#[test]
fn hs2_8q4k4s_the_tool_sees_the_same_environment_and_directory() {
    hotsheet_ai_drive::install();
    // A variable only the host process has: the plugin process itself never inherits it.
    let inherited = std::env::var("CARGO_MANIFEST_DIR").expect("set by the test runner");
    let observed = conformance(
        "spawn",
        false,
        |cwd| {
            trigger(
                cwd,
                &format!(
                    "--require-env FOO bar --require-env CARGO_MANIFEST_DIR {inherited} \
                     --require-unset HOTSHEET_PLUGIN_DATA_DIR --require-unset GIT_DIR \
                     --write-cwd {}",
                    cwd.join("seen-cwd").display()
                ),
                vec![("FOO".to_string(), "bar".to_string())],
            )
        },
        false,
    );
    assert_eq!(
        observed.outcome,
        Ok((DoneReason::Completed, None, None)),
        "{observed:?}"
    );
}

#[test]
fn hs2_8q4k4s_a_claude_channel_turn_streams_output_usage_and_session() {
    hotsheet_ai_drive::install();
    let observed = conformance(
        "claude-channel",
        false,
        |cwd| {
            trigger(
                cwd,
                "say hello",
                script(
                    "--wait-line --claude-init sess-1 --claude-reply hello --claude-result 0.25",
                ),
            )
        },
        false,
    );
    assert_eq!(
        observed.outcome,
        Ok((DoneReason::Completed, Some("sess-1".into()), Some(0.25))),
        "{observed:?}"
    );
    assert_eq!(
        observed.events.first(),
        Some(&TurnEvent::Output("hello".into()))
    );
    let usage = observed
        .events
        .iter()
        .find_map(|event| match event {
            TurnEvent::Usage(usage) => Some(usage.clone()),
            _ => None,
        })
        .expect("usage");
    assert_eq!(
        (
            usage.tokens_in,
            usage.tokens_out,
            usage.cache_read_in,
            usage.cost_usd
        ),
        (150, 40, 30, Some(0.25))
    );
    assert_eq!(
        observed.events.last(),
        Some(&TurnEvent::Done(DoneReason::Completed))
    );
    assert_eq!(
        observed.connection,
        Some(("faketool".to_string(), Transport::Channel, Role::Main))
    );

    let failed = conformance(
        "claude-channel",
        false,
        |cwd| {
            trigger(
                cwd,
                "fail",
                script("--wait-line --claude-init sess-2 --claude-error"),
            )
        },
        false,
    );
    assert!(
        matches!(failed.outcome, Ok((DoneReason::Failed { .. }, Some(_), _))),
        "{failed:?}"
    );
}

#[test]
fn hs2_8q4k4s_a_stop_reaches_the_tool_through_the_plugin() {
    hotsheet_ai_drive::install();
    let observed = conformance(
        "claude-channel",
        false,
        |cwd| {
            trigger(
                cwd,
                "long job",
                script("--wait-line --claude-init sess-3 --claude-reply working --hold-ms 120000"),
            )
        },
        true,
    );
    assert_eq!(
        observed.outcome,
        Ok((DoneReason::Interrupted, Some("sess-3".into()), None)),
        "{observed:?}"
    );
    assert_eq!(
        observed.events,
        vec![
            TurnEvent::Output("working".into()),
            TurnEvent::Done(DoneReason::Interrupted)
        ]
    );
    assert!(!observed.busy_after);
}

#[test]
fn hs2_8q4k4s_a_launch_failure_keeps_its_error_and_registers_nothing() {
    hotsheet_ai_drive::install();
    let missing = std::env::temp_dir().join("hs2-8q4k4s-no-such-tool");
    for wire in [Wire::Json, Wire::Protobuf] {
        let f = fixture(wire);
        let plugin = tool(
            &f.root.path().join("tool"),
            "claude-channel",
            &missing.display().to_string(),
            false,
        );
        let t = trigger(f.root.path(), "hello", vec![]);
        let native = observe(&f, Route::InProcess, &plugin, &t, false);
        let plugged = observe(&f, Route::Plugin, &plugin, &t, false);
        assert_eq!(plugged, native, "{wire:?}");
        assert!(
            plugged
                .outcome
                .as_ref()
                .is_err_and(|e| e.starts_with("launching '")),
            "{plugged:?}"
        );
        assert_eq!(plugged.connection, None);

        // The error keeps its kind, which callers use to say a tool is not installed.
        let mut registry = ConnectionRegistry::new(BUSY_WINDOW_MS);
        let error = run_plugin_trigger(
            &f.host,
            DRIVE,
            &plugin,
            &t,
            &mut registry,
            None,
            &mut |_| {},
        )
        .expect_err("no such program");
        match error {
            LiveError::Launch { source, .. } => {
                assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            }
            other => panic!("expected a launch error, got {other:?}"),
        }
        f.host.shutdown_all();
    }
}

#[test]
fn hs2_8q4k4s_a_lost_plugin_fails_the_turn_and_one_connection_runs_one_turn() {
    hotsheet_ai_drive::install();
    for wire in [Wire::Json, Wire::Protobuf] {
        let f = fixture(wire);
        let program = fixture_program::path();
        let plugin = tool(&f.root.path().join("tool"), "spawn", &program, false);
        let marker = f.root.path().join("started");
        let held = trigger(
            f.root.path(),
            // Held until the test's directory goes, so a stopped plugin leaves no tool behind.
            &format!(
                "--write-cwd {} --wait-file {}",
                marker.display(),
                f.root.path().join("never").display()
            ),
            vec![],
        );
        let host = Arc::clone(&f.host);
        let watcher = {
            let plugin = plugin.clone();
            let second = trigger(f.root.path(), "--exit 0", vec![]);
            let marker: PathBuf = marker.clone();
            std::thread::spawn(move || {
                // The held turn has started once its tool wrote the marker.
                let deadline = std::time::Instant::now() + Duration::from_secs(30);
                while !marker.exists() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "the held turn started"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                let mut registry = ConnectionRegistry::new(BUSY_WINDOW_MS);
                let refused = run_plugin_trigger(
                    &host,
                    DRIVE,
                    &plugin,
                    &second,
                    &mut registry,
                    None,
                    &mut |_| {},
                );
                host.stop(DRIVE);
                refused
            })
        };
        let mut registry = ConnectionRegistry::new(BUSY_WINDOW_MS);
        let mut events = Vec::new();
        let done = run_plugin_trigger(
            &f.host,
            DRIVE,
            &plugin,
            &held,
            &mut registry,
            None,
            &mut |e| {
                events.push(e.clone());
            },
        )
        .expect("the turn started");
        let refused = watcher.join().expect("watcher");
        match refused {
            Err(LiveError::Connect(id, message)) => {
                assert_eq!(id, DRIVE);
                assert!(message.contains("already running"), "{message}");
            }
            other => panic!("expected a refused second turn, got {other:?}"),
        }
        match &done.reason {
            DoneReason::Failed {
                exit_code: -1,
                message: Some(message),
                ..
            } => assert!(message.contains("ai_drive plugin"), "{message}"),
            other => panic!("expected a lost-plugin failure, got {other:?}"),
        }
        assert!(matches!(events.last(), Some(TurnEvent::Done(_))));
        assert!(!registry.is_busy(CONN, 1_001));
        f.host.shutdown_all();
    }
}

/// HS2-BKCJZB: a peer that exits at once races the `initialize` write against its EOF, so
/// either route may report a broken pipe or a closed connection. Both mean the same outcome;
/// every other observed field is still compared.
fn exited_before_initialize(mut observed: Observed) -> Observed {
    if let Err(message) = &observed.outcome
        && (message.contains("Broken pipe")
            || message.contains("os error 232")
            || message == "ACP connection closed while waiting for initialize")
    {
        observed.outcome = Err("the ACP peer exited before initialize".to_owned());
    }
    observed
}

/// HS2-MP8ZRQ retired stage 1's refusal: a trigger that carries the shared permission
/// bridge reaches the plugin, which answers its approvals through `AnswerPermission`
/// (`tests/ai_drive_codex.rs`). An ACP tool that is not an ACP agent fails the same way
/// through the plugin as in process.
#[test]
fn hs2_mp8zrq_a_permission_bridge_turn_reaches_the_plugin() {
    hotsheet_ai_drive::install();
    for wire in [Wire::Json, Wire::Protobuf] {
        let f = fixture(wire);
        let program = fixture_program::path();
        let plugin = tool(&f.root.path().join("tool"), "acp", &program, false);
        let mut t = trigger(f.root.path(), "--exit 0", vec![]);
        t.permission_bridge = Some(Arc::new(hotsheet_aitools::SharedPermissionBridge::default()));
        let native = exited_before_initialize(observe(&f, Route::InProcess, &plugin, &t, false));
        let plugged = exited_before_initialize(observe(&f, Route::Plugin, &plugin, &t, false));
        assert_eq!(plugged, native, "{wire:?}");
        assert!(plugged.outcome.is_err(), "{plugged:?}");
        assert!(
            matches!(f.host.status(DRIVE), Some(PluginStatus::Running { .. })),
            "the plugin took the turn"
        );
        f.host.shutdown_all();
    }
}
