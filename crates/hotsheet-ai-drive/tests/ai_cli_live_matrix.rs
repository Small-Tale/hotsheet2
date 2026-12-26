//! HS2-4PJNHM: the credential-dependent leg of the AI CLI compatibility matrix.
//!
//! Off by default and ignored: it runs only with `--ignored` and
//! `HOTSHEET_AI_CLI_MATRIX_LIVE=1`, because it starts the installed AI CLIs with their
//! existing sign-ins and spends one tiny model turn per drive path. Ordinary gates never
//! run it. `scripts/ai-cli-matrix.mjs --live` is the supported way to invoke it.
//!
//! For each installed bundled tool it drives a short turn in a new synthetic Git checkout
//! with its own Hot Sheet home through the production `SafeTrigger`, which is what
//! `hotsheet-cli trigger` and the server's Drive use:
//!
//! - `drive_native`: the in-process drive, with an explicit model and effort (model
//!   selection).
//! - `drive_resume`: a second native turn resuming the first one's session.
//! - `drive_plugin`: the same turn through the packaged, approved `hs-ai-drive` plugin
//!   (HS2-FDNC72, HS2-MP8ZRQ). A transport the plugin does not serve records
//!   `not_routed`; an admitted plugin that did not take the turn records a failure.
//!
//! The report (`HOTSHEET_AI_CLI_MATRIX_REPORT`, JSON) holds tool ids, outcome kinds, exit
//! codes, durations and booleans. It never holds the prompt reply, session ids, account
//! names or paths; a failure message is reduced to its first line with home and temporary
//! paths replaced.

#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;
use hotsheet_aitools::{
    ConnectionRegistry, DoneReason, SafeTrigger, TriggerOptions, TurnControl, TurnEvent,
    TurnRequest, prepare_trigger_with_home,
};
use hotsheet_plugin_host::{HostConfig, PluginStatus};
use serde_json::{Value, json};

const LIVE: &str = "HOTSHEET_AI_CLI_MATRIX_LIVE";
const DRIVE: &str = "ai-drive";
const PROMPT: &str = "Reply with only the word: pong";
const RESUME_PROMPT: &str = "Reply with only the word: again";

/// The cheapest model each bundled tool's manifest offers that a signed-in account is
/// likely to have; `HOTSHEET_AI_CLI_MATRIX_<TOOL>_MODEL` overrides it (empty = none).
fn model_for(tool: &str) -> Option<String> {
    let key = format!(
        "HOTSHEET_AI_CLI_MATRIX_{}_MODEL",
        tool.to_ascii_uppercase().replace('-', "_")
    );
    if let Ok(model) = std::env::var(&key) {
        return (!model.is_empty()).then_some(model);
    }
    match tool {
        "claude" => Some("haiku".into()),
        "codex" => Some("gpt-5.6-luna".into()),
        "antigravity" => Some("gemini-helium-low".into()),
        _ => None,
    }
}

fn effort_for(tool: &str) -> Option<&'static str> {
    (tool == "codex").then_some("low")
}

fn turn_deadline() -> Duration {
    std::env::var("HOTSHEET_AI_CLI_MATRIX_TURN_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(240))
}

struct World {
    _root: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    store: PathBuf,
    project: PathBuf,
    drives: PathBuf,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = hotsheet_sync::paths::canonicalize(dir.path()).expect("canonical root");
        let world = Self {
            home: root.join("hotsheet-home"),
            store: root.join("store.hs2"),
            project: root.join("synthetic-project"),
            drives: root.join("ai-drives"),
            root,
            _root: dir,
        };
        std::fs::create_dir_all(&world.home).expect("home");
        std::fs::create_dir_all(&world.project).expect("project");
        hotsheet_ticketing::FsStore::init_git(
            &world.store,
            &hotsheet_ticketing::StoreMetadata::new("SYN"),
        )
        .expect("store");
        std::fs::write(
            world.project.join("README.md"),
            "Synthetic compatibility checkout. No customer content.\n",
        )
        .expect("readme");
        let git = |args: &[&str]| {
            let status = hotsheet_ticketing::git::command_in(&world.project)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Synthetic")
                .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
                .env("GIT_COMMITTER_NAME", "Synthetic")
                .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        };
        // The project MCP file HS2-103 isolation pins a channel tool to, with the portable
        // Hot Sheet entry `setup` writes. Written directly: setup's Claude local layer would
        // also register this temporary checkout in the user's own Claude config.
        std::fs::write(
            world.project.join(".mcp.json"),
            r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":["--project","."],"env":{}}}}"#,
        )
        .expect("mcp config");
        git(&["init", "-q"]);
        git(&["add", "README.md", ".mcp.json"]);
        git(&["commit", "-q", "-m", "Synthetic checkout"]);
        world
    }

    /// The package exactly as `scripts/stage-headless.mjs` lays it out, approved on this
    /// machine home only.
    fn approved_route(&self) -> AiDriveRoute {
        let package = self.drives.join(DRIVE);
        let exe = workspace_bin::path("hs-ai-drive");
        let staged = package.join("bin").join(exe.file_name().expect("exe name"));
        std::fs::create_dir_all(package.join("bin")).expect("package dir");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/ai-drive/manifest.toml"),
            package.join("manifest.toml"),
        )
        .expect("manifest");
        stage_bin::stage(&exe, &staged).expect("stage hs-ai-drive");
        hotsheet_plugin_host::TrustStore::new(&self.home)
            .approve(DRIVE, &package)
            .expect("approve");
        let mut config = HostConfig::new(self.home.clone(), "hotsheet-matrix", "0.0.0");
        config.default_deadline = turn_deadline();
        AiDriveRoute::owned(config, &self.drives).expect("packaged route")
    }

    fn trigger(&self, tool: &str, route: Option<AiDriveRoute>) -> anyhow::Result<SafeTrigger> {
        prepare_trigger_with_home(
            &self.store,
            tool,
            TriggerOptions {
                project: Some(self.project.clone()),
                journal_home: Some(self.home.clone()),
                ai_drive: route,
                ..TriggerOptions::default()
            },
        )
    }

    /// Reduce a failure message to one line without machine paths.
    fn redact(&self, message: &str) -> String {
        let mut line = message.lines().next().unwrap_or_default().to_string();
        line = line.replace(&self.root.display().to_string(), "<synthetic>");
        if let Some(home) = std::env::var_os("HOME") {
            let home = home.to_string_lossy().into_owned();
            if !home.is_empty() {
                line = line.replace(&home, "~");
            }
        }
        line.replace(&std::env::temp_dir().display().to_string(), "<tmp>/")
            .chars()
            .take(200)
            .collect()
    }
}

struct Turn {
    record: Value,
    session: Option<String>,
    completed: bool,
}

struct Selection {
    model: Option<String>,
    effort: Option<&'static str>,
}

impl Selection {
    const DEFAULT: Selection = Selection {
        model: None,
        effort: None,
    };

    fn explicit(tool: &str) -> Self {
        Self {
            model: model_for(tool),
            effort: effort_for(tool),
        }
    }
}

fn run(
    world: &World,
    trigger: &SafeTrigger,
    tool: &str,
    selection: &Selection,
    resume: Option<&str>,
) -> Turn {
    let control = TurnControl::default();
    let deadline = turn_deadline();
    let watchdog = {
        let control = control.clone();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            if stop_rx.recv_timeout(deadline).is_err() {
                control.request_interrupt();
            }
        });
        (stop_tx, handle)
    };
    let model = selection.model.clone();
    let mut registry = ConnectionRegistry::new(60_000);
    let mut output = String::new();
    let mut events = 0usize;
    let started = Instant::now();
    let done = trigger.run_turn_controlled_with_options(
        TurnRequest {
            prompt: if resume.is_some() {
                RESUME_PROMPT
            } else {
                PROMPT
            },
            resume,
            model: model.as_deref(),
            effort: selection.effort,
            conn_id: format!("matrix-{tool}"),
            ..TurnRequest::default()
        },
        &mut registry,
        &control,
        &mut |event| {
            events += 1;
            if let TurnEvent::Output(text) = event {
                output.push_str(text);
            }
        },
    );
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let _ = watchdog.0.send(());
    let _ = watchdog.1.join();
    let expected = if resume.is_some() { "again" } else { "pong" };
    let replied = output.to_ascii_lowercase().contains(expected);
    // A `spawn` drive leaves the tool's stdout to the host process and streams no reply
    // (HS2-93YCV5), so only its exit status can count.
    // Built-in plugins only: the matrix never reads this machine's plugin dirs (HS2-SDPD95).
    let streams_reply = hotsheet_plugins::find_in(tool, &[])
        .and_then(|plugin| plugin.manifest.drive.map(|drive| drive.transport))
        .is_none_or(|transport| transport != "spawn");
    match done {
        Ok(done) => {
            let completed = matches!(done.reason, DoneReason::Completed);
            let mut record = json!({
                "elapsed_ms": elapsed_ms,
                "events": events,
                "model": model,
                "effort": selection.effort,
                "replied": replied,
                "reply_streamed": streams_reply,
                "session_reported": done.session_id.is_some(),
            });
            match done.reason {
                DoneReason::Completed => record["outcome"] = json!("completed"),
                DoneReason::Interrupted => record["outcome"] = json!("timed_out"),
                DoneReason::Failed {
                    exit_code,
                    message,
                    error_type,
                    ..
                } => {
                    record["outcome"] = json!("failed");
                    record["exit_code"] = json!(exit_code);
                    record["error_type"] = json!(error_type);
                    record["message"] = json!(message.map(|m| world.redact(&m)));
                }
            }
            Turn {
                record,
                session: done.session_id,
                completed: completed && (replied || !streams_reply),
            }
        }
        Err(error) => Turn {
            record: json!({
                "outcome": "error",
                "elapsed_ms": elapsed_ms,
                "message": world.redact(&format!("{error:#}")),
            }),
            session: None,
            completed: false,
        },
    }
}

fn status(passed: bool) -> &'static str {
    if passed { "passed" } else { "failed" }
}

fn matrix_tool(tool: &str) -> Value {
    let Some(plugin) = hotsheet_plugins::find_in(tool, &[]) else {
        return json!({"tool": tool, "status": "unknown_tool"});
    };
    let Some(drive) = plugin.manifest.drive.as_ref() else {
        return json!({"tool": tool, "status": "not_drivable"});
    };
    if hotsheet_aitools::launch_safety::resolve_program(&drive.program).is_err() {
        return json!({"tool": tool, "status": "missing", "program": drive.program});
    }
    let mut capabilities = serde_json::Map::new();
    let world = World::new();
    // Tools whose project MCP file the trigger pins get it from the production setup
    // writer. Claude's `.mcp.json` is already written (see `World::new`), and Codex's
    // app-server isolates its MCP servers through its own launch home.
    if !matches!(tool, "claude" | "codex") {
        let setup = hotsheet_plugins::setup::run_setup_in(
            &world.store,
            &world.project,
            Some(tool),
            false,
            None,
            &[],
        );
        capabilities.insert(
            "setup".into(),
            match setup {
                Ok(_) => json!({"status": "passed"}),
                Err(error) => {
                    json!({"status": "failed", "message": world.redact(&error.to_string())})
                }
            },
        );
    }
    let prepare_failed = |error: anyhow::Error| {
        json!({
            "status": "failed",
            "turn": {"outcome": "prepare_failed", "message": world.redact(&format!("{error:#}"))},
        })
    };

    match world.trigger(tool, None) {
        Ok(trigger) => {
            // The tool's own default model, then a resumed turn on that session.
            let first = run(&world, &trigger, tool, &Selection::DEFAULT, None);
            capabilities.insert(
                "drive_native".into(),
                json!({"status": status(first.completed), "turn": first.record}),
            );
            capabilities.insert(
                "drive_resume".into(),
                match first.session.as_deref().filter(|_| first.completed) {
                    Some(session) => {
                        let resumed =
                            run(&world, &trigger, tool, &Selection::DEFAULT, Some(session));
                        json!({
                            "status": status(resumed.completed),
                            "same_session": resumed.session.as_deref() == Some(session),
                            "turn": resumed.record,
                        })
                    }
                    None => json!({
                        "status": "skipped",
                        "reason": if first.completed {
                            "the first turn reported no session id"
                        } else {
                            "the first turn did not complete"
                        },
                    }),
                },
            );
            // Model selection: an explicit model (and effort where it applies).
            let selection = Selection::explicit(tool);
            capabilities.insert(
                "model_selection".into(),
                if selection.model.is_none() && selection.effort.is_none() {
                    json!({"status": "skipped", "reason": "no model configured"})
                } else {
                    let turn = run(&world, &trigger, tool, &selection, None);
                    json!({"status": status(turn.completed), "turn": turn.record})
                },
            );
        }
        Err(error) => {
            capabilities.insert("drive_native".into(), prepare_failed(error));
        }
    }

    // The default-model turn through the approved packaged plugin.
    let route = world.approved_route();
    let plugin_record = match world.trigger(tool, Some(route.clone())) {
        Ok(trigger) if !trigger.routes_through_plugin() => {
            json!({"status": "not_routed", "transport": drive.transport})
        }
        Ok(trigger) => {
            let turn = run(&world, &trigger, tool, &Selection::DEFAULT, None);
            let served = matches!(
                route.host().status(DRIVE),
                Some(PluginStatus::Running { .. })
            );
            json!({
                "status": status(turn.completed && served),
                "plugin_served": served,
                "transport": drive.transport,
                "turn": turn.record,
            })
        }
        Err(error) => prepare_failed(error),
    };
    capabilities.insert("drive_plugin".into(), plugin_record);
    json!({"tool": tool, "status": "ran", "transport": drive.transport, "capabilities": capabilities})
}

#[test]
#[ignore = "live: real AI CLIs and sign-ins; set HOTSHEET_AI_CLI_MATRIX_LIVE=1 (scripts/ai-cli-matrix.mjs --live)"]
fn hs2_4pjnhm_live_matrix_drives_installed_clis_natively_and_through_the_plugin() {
    if std::env::var(LIVE).as_deref() != Ok("1") {
        eprintln!("skipped: set {LIVE}=1 to run the live AI CLI matrix");
        return;
    }
    hotsheet_ai_drive::install();
    let tools = std::env::var("HOTSHEET_AI_CLI_MATRIX_TOOLS")
        .unwrap_or_else(|_| "claude,codex,antigravity,opencode".into());
    let rows: Vec<Value> = tools
        .split(',')
        .map(str::trim)
        .filter(|tool| !tool.is_empty())
        .map(matrix_tool)
        .collect();
    let report = json!({"schema": "hs2-ai-cli-live-matrix/1", "tools": rows});
    let text = serde_json::to_string_pretty(&report).expect("report json");
    match std::env::var_os("HOTSHEET_AI_CLI_MATRIX_REPORT") {
        Some(path) => std::fs::write(path, &text).expect("write report"),
        None => eprintln!("{text}"),
    }
    let failures: Vec<String> = rows
        .iter()
        .flat_map(|row| {
            let tool = row["tool"].as_str().unwrap_or_default().to_string();
            row["capabilities"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, value)| value["status"] == "failed")
                .map(move |(name, _)| format!("{tool}.{name}"))
        })
        .collect();
    assert!(failures.is_empty(), "live matrix failures: {failures:?}");
}
