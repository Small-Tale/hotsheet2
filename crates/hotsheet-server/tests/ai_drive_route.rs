//! HS2-FDNC72: the server's driven turns and its packaged `ai-drive` plugin. The server
//! registers the packaged plugin on its lifetime supervisor and lists it with the packaged
//! first-party plugins, unapproved. A driven `claude-channel` turn of the distributed work
//! loop runs natively until the package is trusted over `POST /plugins/{id}/trust`, then
//! through the plugin, and clients see the same streamed turn, usage and pass outcome either
//! way.
//! Stopping the code plugins stops it. The tool is `hs-fake-agent` speaking Claude
//! stream-json; nothing leaves the machine. Synthetic data only.

#![cfg(unix)]

#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_model::{Timestamp, Ulid};
use hotsheet_plugin_host::PluginStatus;
use hotsheet_server::dist_work_loop::{
    DistWorkConfig, LiveDriveCtx, StorePass, live_drive, live_state_usage_sink, work_pass,
};
use hotsheet_server::turn_stream::ClientTurnEvent;
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::ops::{NewTicket, create};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use tower::ServiceExt;

const SECRET: &str = "synthetic-ai-drive-route";

fn git(args: &[&str]) {
    assert!(
        hotsheet_ticketing::git::command()
            .args(args)
            .status()
            .unwrap()
            .success(),
        "git {args:?}"
    );
}

/// A clone of a fresh bare remote, so distributed claims work, with one Up Next ticket.
fn store_with_remote(root: &Path) -> (PathBuf, hotsheet_model::Ticket) {
    let bare = root.join("remote.git");
    let base = root.join("base");
    git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
    git(&["init", "-q", "-b", "main", base.to_str().unwrap()]);
    let store = FsStore::init_git(&base, &StoreMetadata::new("HS")).unwrap();
    let ticket = create(
        &store,
        Ulid::new(),
        "HS",
        now(),
        NewTicket {
            title: "Synthetic driven ticket".into(),
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap();
    let base = base.to_str().unwrap();
    git(&[
        "-C",
        base,
        "remote",
        "add",
        "origin",
        bare.to_str().unwrap(),
    ]);
    git(&["-C", base, "push", "-q", "-u", "origin", "main"]);
    let clone = root.join("clone");
    git(&[
        "clone",
        "-q",
        bare.to_str().unwrap(),
        clone.to_str().unwrap(),
    ]);
    (clone, ticket)
}

fn now() -> Timestamp {
    Timestamp::from_datetime(time::OffsetDateTime::now_utc())
}

/// A Claude-channel tool: `hs-fake-agent` scripted as one Claude stream-json turn that
/// replies, reports usage and cost, and leaves the ticket open. Each launch adds a line to
/// `runs`.
fn claude_tool(plugins: &Path, dir: &Path, runs: &Path) {
    let program = dir.join("fake-claude.sh");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nHS_FAKE_AGENT_SCRIPT='--append {} run --wait-line --claude-init sess-1 \
             --claude-reply hello --claude-result 0.25' exec '{}' \"$@\"\n",
            runs.display(),
            workspace_bin::path("hs-fake-agent").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tool = plugins.join("fakeclaude");
    std::fs::create_dir_all(&tool).unwrap();
    std::fs::write(tool.join("instructions.md"), "## Hot Sheet\n").unwrap();
    std::fs::write(
        tool.join("manifest.toml"),
        format!(
            r#"id = "fakeclaude"
display_name = "fakeclaude"
product_name = "fakeclaude"
tier = "cli-agent"
[detection]
binaries = ["sh"]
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
program = "{}"
"#,
            program.display()
        ),
    )
    .unwrap();
}

/// The packaged tree as `scripts/stage-headless.mjs` lays it out; returns its root.
fn stage_package(dir: &Path) -> PathBuf {
    let root = dir.join("ai-drives");
    let package = root.join("ai-drive");
    std::fs::create_dir_all(package.join("bin")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hotsheet-aitools/bundled/ai-drive/manifest.toml"),
        package.join("manifest.toml"),
    )
    .unwrap();
    let exe = workspace_bin::path("hs-ai-drive");
    stage_bin::stage(&exe, &package.join("bin").join(exe.file_name().unwrap())).unwrap();
    root
}

type Turns = Arc<Mutex<Vec<ClientTurnEvent>>>;

fn ctx(state: &AppState, turns: &Turns, usage: &Arc<Mutex<Vec<u64>>>, dir: &Path) -> LiveDriveCtx {
    let turns = turns.clone();
    let usage = usage.clone();
    let host_usage = live_state_usage_sink(state);
    LiveDriveCtx {
        journal_home: Some(state.machine_home().to_path_buf()),
        permission_bridge: Some(state.permission_bridge()),
        drive_registry: Some(state.drive_registry()),
        server_env: Some(("http://127.0.0.1:9".into(), SECRET.into())),
        turn_sink: Some(Arc::new(
            move |_store, _conn, _tool, _ticket, _turn, event| {
                turns.lock().unwrap().push(event);
            },
        )),
        usage_sink: Some(Arc::new(move |store, event| {
            usage.lock().unwrap().push(event.tokens_in);
            host_usage(store, event);
        })),
        worker_sessions: Some(Default::default()),
        persistent_home_root: Some(dir.join("worker-homes")),
        plugin_dirs: Some(state.plugin_dirs()),
        ai_drive: state.ai_drive_route(),
        ..LiveDriveCtx::default()
    }
}

fn pass(state: &AppState, ctx: LiveDriveCtx) -> StorePass {
    let cfg = DistWorkConfig {
        enabled: true,
        worker: "drive@test.invalid".into(),
        tool: "fakeclaude".into(),
        prompt: "say hello".into(),
        ..Default::default()
    };
    let drive = live_drive(cfg.tool.clone(), cfg.prompt.clone(), ctx);
    let passes = work_pass(state, &cfg, &now(), &drive);
    assert_eq!(passes.len(), 1, "{passes:?}");
    passes.into_iter().next().unwrap().1
}

fn authed(method: &str, uri: &str, body: Option<String>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    request
        .body(body.map_or(Body::empty(), Body::from))
        .unwrap()
}

async fn ai_drive_listing(router: &axum::Router) -> serde_json::Value {
    let response = router
        .clone()
        .oneshot(authed("GET", "/plugins", None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let listing: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    listing["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|plugin| plugin["id"] == "ai-drive")
        .cloned()
        .expect("the packaged ai-drive is listed")
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_fdnc72_server_driven_claude_turns_route_through_the_trusted_package() {
    let dir = tempfile::tempdir().unwrap();
    let dir = hotsheet_sync::paths::canonicalize(dir.path())
        .map(|path| (dir, path))
        .unwrap();
    let (_guard, dir) = dir;
    let home = dir.join("machine-home");
    let plugins = home.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    let (clone, ticket) = store_with_remote(&dir.join("r"));
    std::fs::write(
        clone.join(".mcp.json"),
        r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[],"env":{}}}}"#,
    )
    .unwrap();
    let runs = dir.join("runs");
    claude_tool(&plugins, &dir, &runs);
    let state = AppState::new(FsStore::open(&clone).unwrap(), SECRET.into())
        .unwrap()
        .with_machine_home(home.clone())
        .with_plugin_dirs(vec![plugins.clone()]);
    assert!(state.ai_drive_route().is_none(), "nothing packaged yet");
    state
        .register_bundled_ai_drive(&stage_package(&dir))
        .unwrap();
    let route = state.ai_drive_route().expect("registered route");
    let router = app(state.clone());

    // Discovery grants nothing: listed as packaged first-party, unapproved, not running.
    let listed = ai_drive_listing(&router).await;
    assert_eq!(listed["packaged"], true, "{listed}");
    assert_eq!(listed["capabilities"], serde_json::json!(["ai_drive"]));
    assert_eq!(listed["trust"], "unapproved", "{listed}");

    let launches = || std::fs::read_to_string(&runs).map_or(0, |runs| runs.lines().count());
    let mut observed = Vec::new();
    for approved in [false, true] {
        if approved {
            let digest = listed["digest"].as_str().unwrap().to_owned();
            let trusted = router
                .clone()
                .oneshot(authed(
                    "POST",
                    "/plugins/ai-drive/trust",
                    Some(format!(r#"{{"digest":"{digest}"}}"#)),
                ))
                .await
                .unwrap();
            assert_eq!(trusted.status(), StatusCode::NO_CONTENT);
            assert_eq!(ai_drive_listing(&router).await["trust"], "trusted");
        }
        let turns = Turns::default();
        let usage = Arc::new(Mutex::new(Vec::new()));
        let state_for_pass = state.clone();
        let pass_ctx = ctx(&state, &turns, &usage, &dir);
        let outcome = tokio::task::spawn_blocking(move || pass(&state_for_pass, pass_ctx))
            .await
            .unwrap();
        // The loop scores this turn (it changes nothing on the ticket); the score must be
        // the same whichever drive ran it.
        assert!(
            matches!(&outcome, StorePass::Worked(id, _) if *id == ticket.id.to_string()),
            "approved={approved}: {outcome:?}"
        );
        assert_eq!(launches(), observed.len() + 1, "one launch per turn");
        let status = route.host().status("ai-drive");
        if approved {
            assert!(
                matches!(status, Some(PluginStatus::Running { .. })),
                "the trusted package ran the turn: {status:?}"
            );
        } else {
            assert!(matches!(status, Some(PluginStatus::Stopped)), "{status:?}");
        }
        let turns = turns.lock().unwrap().clone();
        let usage = usage.lock().unwrap().clone();
        assert!(
            turns.iter().any(
                |event| matches!(event, ClientTurnEvent::Output { content, .. } if content.contains("hello"))
            ),
            "{turns:?}"
        );
        assert!(!usage.is_empty(), "the turn's usage was recorded");
        observed.push((outcome, turns, usage));
    }
    assert_eq!(
        observed[0], observed[1],
        "clients see the same turn either way"
    );

    // Server shutdown stops the supervised plugin.
    state.stop_code_plugins();
    assert!(matches!(
        route.host().status("ai-drive"),
        Some(PluginStatus::Stopped) | None
    ));
}
