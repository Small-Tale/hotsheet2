//! HS2-FDNC72: the server's driven turns and its packaged `ai-drive` plugin. The server
//! registers the packaged plugin on its lifetime supervisor and lists it with the packaged
//! first-party plugins, unapproved. A driven `claude-channel` turn of the distributed work
//! loop runs natively until the package is trusted over `POST /plugins/{id}/trust`, then
//! through the plugin, and clients see the same streamed turn, usage and pass outcome either
//! way.
//! Stopping the code plugins stops it. The tool is `hs-fake-agent` speaking Claude
//! stream-json; nothing leaves the machine. Synthetic data only.
//!
//! HS2-MP8ZRQ: a driven Codex app-server turn routes the same way, and its approval is
//! shown to clients and answered over `POST /permissions/{id}` on both paths.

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
            .join("../hotsheet-ai-drive/bundled/ai-drive/manifest.toml"),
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
    pass_tool(state, ctx, "fakeclaude")
}

fn pass_tool(state: &AppState, ctx: LiveDriveCtx, tool: &str) -> StorePass {
    let cfg = DistWorkConfig {
        enabled: true,
        worker: "drive@test.invalid".into(),
        tool: tool.into(),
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

/// A Codex app-server tool: `hs-fake-agent` scripted as one Codex session whose turn asks
/// to run `make release` and records Hot Sheet's reply in `record`.
fn codex_tool(plugins: &Path, dir: &Path, record: &Path) {
    let program = dir.join("fake-codex.sh");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nHS_FAKE_AGENT_SCRIPT='--codex-app-server --codex-record {} \
             --codex-reply released --codex-approval \
             item/commandExecution/requestApproval:make,release' exec '{}' \"$@\"\n",
            record.display(),
            workspace_bin::path("hs-fake-agent").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tool = plugins.join("fakecodex");
    std::fs::create_dir_all(&tool).unwrap();
    std::fs::write(tool.join("instructions.md"), "## Hot Sheet\n").unwrap();
    std::fs::write(
        tool.join("manifest.toml"),
        format!(
            r#"id = "fakecodex"
display_name = "fakecodex"
product_name = "fakecodex"
tier = "cli-agent"
[detection]
binaries = ["sh"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".codex/config.toml"
format = "codex-toml"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[drive]
transport = "app-server"
program = "{}"
interrupt = true
"#,
            program.display()
        ),
    )
    .unwrap();
}

/// HS2-MP8ZRQ: a server-driven Codex turn's approval is listed by `GET /permissions` and
/// answered by `POST /permissions/{id}` the same way natively and through the trusted
/// package, and the tool receives the person's decision.
#[test]
fn hs2_mp8zrq_server_driven_codex_approvals_are_answered_over_the_route_back() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: set before this test starts any thread or child (the runtime below is built
    // after it), and nextest runs each test in its own process. An empty source CODEX_HOME
    // keeps the developer's Codex credentials out of the isolated homes the drive builds.
    unsafe { std::env::set_var("CODEX_HOME", dir.path().join("no-codex-home")) };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let dir = hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
    let home = dir.join("machine-home");
    let plugins = home.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    let (clone, ticket) = store_with_remote(&dir.join("r"));
    let record = dir.join("codex-record");
    codex_tool(&plugins, &dir, &record);
    let state = AppState::new(FsStore::open(&clone).unwrap(), SECRET.into())
        .unwrap()
        .with_machine_home(home.clone())
        .with_plugin_dirs(vec![plugins.clone()]);
    state
        .register_bundled_ai_drive(&stage_package(&dir))
        .unwrap();
    let route = state.ai_drive_route().expect("registered route");
    let router = app(state.clone());

    let mut observed = Vec::new();
    for approved in [false, true] {
        if approved {
            let listed = runtime.block_on(ai_drive_listing(&router));
            let digest = listed["digest"].as_str().unwrap().to_owned();
            let trusted = runtime
                .block_on(router.clone().oneshot(authed(
                    "POST",
                    "/plugins/ai-drive/trust",
                    Some(format!(r#"{{"digest":"{digest}"}}"#)),
                )))
                .unwrap();
            assert_eq!(trusted.status(), StatusCode::NO_CONTENT);
        }
        // A person answers from the client: the `permission_asked` nudge, then the listing
        // and the route-back.
        let mut events = state.subscribe();
        let person = {
            let router = router.clone();
            runtime.spawn(async move {
                loop {
                    let event = events.recv().await.expect("event bus");
                    if event.kind == "permission_asked" {
                        break;
                    }
                }
                let response = router
                    .clone()
                    .oneshot(authed("GET", "/permissions", None))
                    .await
                    .unwrap();
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                let listed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                let request = listed[0].clone();
                let id = request["id"].as_u64().expect("a pending request");
                let answered = router
                    .oneshot(authed(
                        "POST",
                        &format!("/permissions/{id}"),
                        Some(r#"{"decision":"allow","scope":"once"}"#.to_string()),
                    ))
                    .await
                    .unwrap();
                assert_eq!(answered.status(), StatusCode::OK);
                (
                    request["tool"].clone(),
                    request["action"].clone(),
                    request["agent"].clone(),
                    request["connection"].clone(),
                )
            })
        };
        let turns = Turns::default();
        let usage = Arc::new(Mutex::new(Vec::new()));
        let outcome = pass_tool(&state, ctx(&state, &turns, &usage, &dir), "fakecodex");
        let shown = runtime.block_on(person).unwrap();
        assert!(
            matches!(&outcome, StorePass::Worked(id, _) if *id == ticket.id.to_string()),
            "approved={approved}: {outcome:?}"
        );
        let status = route.host().status("ai-drive");
        if approved {
            assert!(
                matches!(status, Some(PluginStatus::Running { .. })),
                "the trusted package ran the turn: {status:?}"
            );
        } else {
            assert!(matches!(status, Some(PluginStatus::Stopped)), "{status:?}");
        }
        let text = std::fs::read_to_string(&record).unwrap();
        std::fs::remove_file(&record).unwrap();
        let replies: Vec<serde_json::Value> = text
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|message| message["id"] == "approval-1")
            .map(|message| message["result"].clone())
            .collect();
        assert_eq!(replies, vec![serde_json::json!({ "decision": "accept" })]);
        assert!(state.permission_bridge().pending().is_empty());
        let turns = turns.lock().unwrap().clone();
        assert!(
            turns.iter().any(
                |event| matches!(event, ClientTurnEvent::Output { content, .. } if content.contains("released"))
            ),
            "{turns:?}"
        );
        assert!(
            !usage.lock().unwrap().is_empty(),
            "the turn's usage was recorded"
        );
        observed.push((outcome, shown, turns));
    }
    assert_eq!(
        observed[0], observed[1],
        "clients see the same turn and request"
    );
    state.stop_code_plugins();
}

/// HS2-K6GW4E: the shared synthetic usage fixtures of `hotsheet-aitools`.
fn usage_fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hotsheet-ai-drive/tests/fixtures/usage")
        .join(path)
}

/// A server with the packaged `ai-drive` registered, trusted over the API when `approved`.
/// Its transcript follows run on an in-process stream, so no case waits on file events.
async fn usage_server(
    dir: &Path,
    approved: bool,
) -> (
    AppState,
    axum::Router,
    FsStore,
    hotsheet_jobs::watch::InProcessStream,
) {
    let store = FsStore::init_git(dir.join("store.hs2"), &StoreMetadata::new("HS")).unwrap();
    std::fs::create_dir_all(store.root().join("metrics")).unwrap();
    std::fs::copy(
        usage_fixture("prices.json"),
        store.root().join("metrics/prices.json"),
    )
    .unwrap();
    let stream = hotsheet_jobs::watch::InProcessStream::default();
    let state = AppState::new(store.clone(), SECRET.into())
        .unwrap()
        .with_machine_home(dir.join("machine-home"))
        .with_default_codex_home(dir.join("no-codex-home"))
        .with_transcript_stream(stream.clone());
    state
        .register_bundled_ai_drive(&stage_package(dir))
        .unwrap();
    let router = app(state.clone());
    let listed = ai_drive_listing(&router).await;
    assert_eq!(listed["trust"], "unapproved", "{listed}");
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
    }
    (state, router, store, stream)
}

async fn send(router: &axum::Router, method: &str, uri: &str, body: Option<String>) -> StatusCode {
    router
        .clone()
        .oneshot(authed(method, uri, body))
        .await
        .unwrap()
        .status()
}

/// Every raw metrics row of `store`, as written.
fn raw_rows(store: &FsStore) -> Vec<serde_json::Value> {
    let dir = store.root().join("metrics/raw");
    let mut days: Vec<_> = std::fs::read_dir(&dir)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    days.sort();
    days.iter()
        .flat_map(|day| {
            std::fs::read_to_string(day)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect::<Vec<serde_json::Value>>()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_k6gw4e_claude_terminal_usage_is_the_same_through_the_trusted_package() {
    let mut observed = Vec::new();
    for approved in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let dir = hotsheet_sync::paths::canonicalize(root.path()).unwrap();
        let (state, router, store, stream) = usage_server(&dir, approved).await;
        let project = dir.join("claude/projects/k6-project");
        std::fs::create_dir_all(&project).unwrap();
        let transcript = project.join("k6-session.jsonl");
        let turn = |event: &str| {
            Some(
                serde_json::json!({
                    "event": event, "session_id": "k6-session",
                    "transcript_path": transcript.to_string_lossy(),
                })
                .to_string(),
            )
        };
        let terminal = Some(r#"{"command":"cat","id":"k6-claude"}"#.to_owned());
        assert_eq!(
            send(&router, "POST", "/terminals", terminal).await,
            StatusCode::OK
        );
        let connect = Some(r#"{"agent":"claude","session_id":"k6-session"}"#.to_owned());
        assert_eq!(
            send(
                &router,
                "POST",
                "/terminals/k6-claude/ai-connection",
                connect
            )
            .await,
            StatusCode::NO_CONTENT
        );
        let endpoint = "/terminals/k6-claude/claude-turn";
        assert_eq!(
            send(&router, "POST", endpoint, turn("start")).await,
            StatusCode::NO_CONTENT
        );
        // The turn writes the fixture transcript and its subagents' transcripts.
        let agents = project.join("k6-session/subagents");
        std::fs::create_dir_all(&agents).unwrap();
        for name in ["agent-a1.jsonl", "agent-a2.jsonl", "agent-not.an.id.jsonl"] {
            std::fs::copy(
                usage_fixture("claude/projects/k6-project/k6-session/subagents").join(name),
                agents.join(name),
            )
            .unwrap();
            stream.changed(&agents.join(name));
        }
        std::fs::copy(
            usage_fixture("claude/projects/k6-project/k6-session.jsonl"),
            &transcript,
        )
        .unwrap();
        stream.changed(&transcript);
        assert_eq!(
            send(&router, "POST", endpoint, turn("stop")).await,
            StatusCode::NO_CONTENT
        );
        let follow =
            std::fs::read_to_string(state.machine_home().join("claude-usage/k6-claude.json"))
                .unwrap();
        let route = state.ai_drive_route().unwrap();
        let status = route.host().status("ai-drive");
        if approved {
            assert!(
                matches!(status, Some(PluginStatus::Running { .. })),
                "the trusted package read the transcripts: {status:?}"
            );
        } else {
            assert!(matches!(status, Some(PluginStatus::Stopped)), "{status:?}");
        }
        send(&router, "DELETE", "/terminals/k6-claude", None).await;
        state.stop_code_plugins();
        // A watcher wake and the Stop flush may record in either order; the rows and their
        // identities are what must match.
        let mut rows = raw_rows(&store);
        rows.sort_by_key(|row| row["turn_id"].as_str().unwrap_or_default().to_owned());
        let follow = follow.replace(dir.to_string_lossy().as_ref(), "<dir>");
        observed.push((rows, follow));
    }
    assert_eq!(
        observed[0], observed[1],
        "the same metrics and follow record"
    );
    let rows = &observed[0].0;
    assert_eq!(rows.len(), 5, "{rows:#?}");
    let sum = |key: &str| {
        rows.iter()
            .map(|row| row[key].as_u64().unwrap())
            .sum::<u64>()
    };
    assert_eq!(
        (sum("tokens_in"), sum("tokens_out")),
        (152 + 59, 53 + 13),
        "the recorded fixture totals"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_k6gw4e_codex_rollout_watch_is_the_same_through_the_trusted_package() {
    const PARENT: &str = "00000000-0000-7000-8000-00000000a6f1";
    let mut observed = Vec::new();
    for approved in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let dir = hotsheet_sync::paths::canonicalize(root.path()).unwrap();
        let (state, router, store, _stream) = usage_server(&dir, approved).await;
        // The Codex home already holds the session's rollout, so the resumed watch's first
        // read finds every record without waiting on a file event.
        let home = dir.join("codex-home");
        let day = home.join("sessions/2026/12/20");
        std::fs::create_dir_all(&day).unwrap();
        let name = format!("rollout-2026-12-20T10-00-00-{PARENT}.jsonl");
        std::fs::copy(
            usage_fixture("codex/sessions/2026/12/20").join(&name),
            day.join(&name),
        )
        .unwrap();
        let terminal = Some(r#"{"command":"cat","id":"k6-codex"}"#.to_owned());
        assert_eq!(
            send(&router, "POST", "/terminals", terminal).await,
            StatusCode::OK
        );
        // The watch a server persisted when the session reported, before a restart.
        let watches = state.machine_home().join("codex-usage");
        std::fs::create_dir_all(&watches).unwrap();
        std::fs::write(
            watches.join("k6-codex.json"),
            serde_json::json!({
                "terminal": "k6-codex", "session_id": PARENT,
                "codex_home": home, "reported_at": "2026-12-20T10:00:00Z",
            })
            .to_string(),
        )
        .unwrap();
        hotsheet_server::resume_codex_session_watches(&state, &["k6-codex".to_owned()]);
        // Signals apply in rollout order and the limit halt is the last one, so once it
        // shows, every earlier response is recorded.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let shown = loop {
            let response = router
                .clone()
                .oneshot(authed("GET", "/terminals/k6-codex", None))
                .await
                .unwrap();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let shown: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            if !shown["halt"].is_null() {
                break shown;
            }
            assert!(std::time::Instant::now() < deadline, "no halt: {shown}");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        let route = state.ai_drive_route().unwrap();
        let status = route.host().status("ai-drive");
        assert_eq!(
            matches!(status, Some(PluginStatus::Running { .. })),
            approved,
            "{status:?}"
        );
        send(&router, "DELETE", "/terminals/k6-codex", None).await;
        state.stop_code_plugins();
        let rows: Vec<_> = raw_rows(&store)
            .into_iter()
            .map(|mut row| {
                // A response's record time is when the server saw it.
                row.as_object_mut().unwrap().remove("ts");
                row
            })
            .collect();
        let mut halt = shown["halt"].clone();
        if let Some(halt) = halt.as_object_mut() {
            halt.retain(|key, _| key == "error_type" || key == "message" || key == "agent");
        }
        observed.push((rows, halt));
    }
    assert_eq!(observed[0], observed[1], "the same responses and halt");
    let (rows, halt) = &observed[0];
    assert_eq!(rows.len(), 3, "{rows:#?}");
    let sum = |key: &str| {
        rows.iter()
            .map(|row| row[key].as_u64().unwrap())
            .sum::<u64>()
    };
    assert_eq!((sum("tokens_in"), sum("tokens_out")), (180, 36));
    assert_eq!(halt["error_type"], "usage_limit_exceeded", "{halt}");
    assert_eq!(halt["message"], "Synthetic usage limit reached.");
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// HS2-R3Y8Z7: a Codex terminal's subagents (a child, a 0.179-shaped child with its copy of
/// the parent's history, and a grandchild on the next day; a stranger's rollout beside them)
/// have their usage recorded once for the parent turn's claimed ticket, under the parent
/// session's response keys, natively and through the trusted package. Their copied turn
/// events change no terminal state, the responses are the store's progress (HS2-PPZQX9),
/// and a restarted server's watch records only what is new. Synthetic fixtures only.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_r3y8z7_codex_subagent_usage_counts_once_for_the_parent_terminal() {
    const PARENT: &str = "00000000-0000-7000-8000-00000000a6f1";
    const CHILD_2: &str = "00000000-0000-7000-8000-00000000a6c2";
    const TERMINAL: &str = "r3-codex";
    let mut observed = Vec::new();
    for approved in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let dir = hotsheet_sync::paths::canonicalize(root.path()).unwrap();
        let (state, router, store, _stream) = usage_server(&dir, approved).await;
        let ticket = create(
            &store,
            Ulid::new(),
            "HS",
            Timestamp::new("2026-12-20T09:00:00Z"),
            NewTicket {
                title: "Codex subagent work".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        hotsheet_ticketing::ops::claim(
            &store,
            &ticket.id,
            &Timestamp::new("2026-12-20T09:00:00Z"),
            Timestamp::new("2099-01-01T00:00:00Z"),
            &hotsheet_aitools::session_worker_id("codex", TERMINAL),
            None,
        )
        .unwrap();
        // The Codex home already holds the session's and its subagents' rollouts, so the
        // resumed watch's first read finds every record without waiting on a file event.
        let home = dir.join("codex-home");
        copy_tree(&usage_fixture("codex/sessions"), &home.join("sessions"));
        let terminal = Some(format!(r#"{{"command":"cat","id":"{TERMINAL}"}}"#));
        assert_eq!(
            send(&router, "POST", "/terminals", terminal).await,
            StatusCode::OK
        );
        let watches = state.machine_home().join("codex-usage");
        std::fs::create_dir_all(&watches).unwrap();
        std::fs::write(
            watches.join(format!("{TERMINAL}.json")),
            serde_json::json!({
                "terminal": TERMINAL, "session_id": PARENT,
                "codex_home": home, "reported_at": "2026-12-20T10:00:00Z",
            })
            .to_string(),
        )
        .unwrap();
        let store_id = hotsheet_server::multistore::store_url_id(&store);
        let before_ms = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
        let codex_rows = || {
            raw_rows(&store)
                .into_iter()
                .filter(|row| row["tool"] == "codex")
                .collect::<Vec<_>>()
        };
        hotsheet_server::resume_codex_session_watches(&state, &[TERMINAL.to_owned()]);
        // The subagents' usage is recorded before the parent's own signals of the same
        // read, so once the parent's limit halt shows every response is recorded.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let shown = loop {
            let response = router
                .clone()
                .oneshot(authed("GET", &format!("/terminals/{TERMINAL}"), None))
                .await
                .unwrap();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let shown: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            if !shown["halt"].is_null() {
                break shown;
            }
            assert!(std::time::Instant::now() < deadline, "no halt: {shown}");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert_eq!(codex_rows().len(), 7, "{:#?}", codex_rows());
        // The copied history's failure is not the session's halt.
        assert_eq!(
            shown["halt"]["error_type"], "usage_limit_exceeded",
            "{shown}"
        );
        // HS2-PPZQX9: the recorded responses are the store's progress.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            hotsheet_server::live_state::refresh(&state, &store_id).unwrap();
            let progress = hotsheet_server::live_record::LiveRecord::load(&store)
                .and_then(|record| record.activity)
                .and_then(|activity| activity.last_progress_ms);
            if progress.is_some_and(|at| at >= before_ms) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "subagent usage is progress: {progress:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let route = state.ai_drive_route().unwrap();
        let status = route.host().status("ai-drive");
        assert_eq!(
            matches!(status, Some(PluginStatus::Running { .. })),
            approved,
            "{status:?}"
        );
        state.stop_code_plugins();
        let rows: Vec<_> = codex_rows()
            .into_iter()
            .map(|mut row| {
                // A response's record time is when the server saw it.
                row.as_object_mut().unwrap().remove("ts");
                row
            })
            .collect();
        observed.push((rows, ticket.id.to_string()));

        // A restarted server resumes the persisted watch, which reads every rollout again
        // from the report time: only the subagent's response written meanwhile is new.
        let child = home.join(format!(
            "sessions/2026/12/20/rollout-2026-12-20T10-00-04-{CHILD_2}.jsonl"
        ));
        let mut appended = std::fs::read_to_string(&child).unwrap();
        appended.push_str(
            &serde_json::json!({"timestamp":"2026-12-20T10:00:20Z","type":"token_usage_record",
                "payload":{"thread_id":CHILD_2,"turn_id":"c2","session_id":PARENT,
                "root_turn_id":"c2","response_id":"resp-k6-child-2c",
                "usage":{"input_tokens":6,"cached_input_tokens":0,"output_tokens":1}}})
            .to_string(),
        );
        appended.push('\n');
        std::fs::write(&child, appended).unwrap();
        let restarted = AppState::new(store.clone(), SECRET.into())
            .unwrap()
            .with_machine_home(dir.join("machine-home"))
            .with_default_codex_home(dir.join("no-codex-home"));
        hotsheet_server::resume_codex_session_watches(&restarted, &[TERMINAL.to_owned()]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while codex_rows().len() < 8 {
            assert!(
                std::time::Instant::now() < deadline,
                "the new response: {:#?}",
                codex_rows()
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        // Its one read delivered every old response first; none was recorded again.
        let rows = codex_rows();
        assert_eq!(rows.len(), 8, "{rows:#?}");
        assert_eq!(
            rows.last().unwrap()["session"],
            format!("codex-work:{PARENT}:resp-k6-child-2c")
        );
        send(&router, "DELETE", &format!("/terminals/{TERMINAL}"), None).await;
    }
    let strip = |rows: &[serde_json::Value]| -> Vec<serde_json::Value> {
        rows.iter()
            .map(|row| {
                let mut row = row.clone();
                row.as_object_mut().unwrap().remove("ticket");
                row
            })
            .collect()
    };
    assert_eq!(
        strip(&observed[0].0),
        strip(&observed[1].0),
        "the same responses natively and through the package"
    );
    for (rows, ticket) in &observed {
        assert!(
            rows.iter().all(|row| row["ticket"] == ticket.as_str()),
            "every response is the parent turn's claimed ticket: {rows:#?}"
        );
    }
    let rows = &observed[0].0;
    let mut sessions: Vec<&str> = rows
        .iter()
        .map(|row| row["session"].as_str().unwrap())
        .collect();
    sessions.sort_unstable();
    assert_eq!(
        sessions,
        [
            "resp-k6-1",
            "resp-k6-2",
            "resp-k6-3",
            "resp-k6-child-1",
            "resp-k6-child-2a",
            "resp-k6-child-2b",
            "resp-k6-grandchild-1",
        ]
        .map(|response| format!("codex-work:{PARENT}:{response}")),
        "subagent responses share the parent session's key; the stranger's is absent"
    );
    let sum = |key: &str| {
        rows.iter()
            .map(|row| row[key].as_u64().unwrap())
            .sum::<u64>()
    };
    assert_eq!(
        (sum("tokens_in"), sum("tokens_out")),
        (180 + 88, 36 + 14),
        "the parent's recorded totals plus its subagents'"
    );
}
