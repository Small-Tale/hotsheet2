//! HS2-QR1K8R end to end through the server: a genuine ticket-store conflict found by the
//! background sync loop starts exactly one AI session, of the first drivable configured tool,
//! which receives the repair prompt; repeated passes start nothing more, and the health
//! contract says the AI was asked. The AI is the `repair-fixture` plugin, a real spawn
//! drive of `/bin/sh` that records the prompt it is given; no AI tool runs.

#![cfg(unix)]

use std::path::Path;
use std::time::{Duration, Instant};

use hotsheet_server::AppState;
use hotsheet_server::sync_loop::sync_all;
use hotsheet_ticketing::sync::SyncReport;
use hotsheet_ticketing::sync_ai::{AiHelpOutcome, read_ai_record};
use hotsheet_ticketing::{FsStore, StoreMetadata};

const SECRET: &str = "test-secret";

fn git(cwd: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::command()
        .args(args)
        .current_dir(cwd)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// The test AI tool: its drive spawns `/bin/sh -c <script> <prompt>`, so the script
/// appends the prompt (`$0`) and a separator to `received`.
fn write_fixture_plugin(dir: &Path, received: &Path) {
    let plugin = dir.join("repair-fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "## Hot Sheet\n").unwrap();
    let script = format!("printf '%s\\n----\\n' \"$0\" >> '{}'", received.display());
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"id = "repair-fixture"
display_name = "Repair Fixture"
product_name = "Repair Fixture"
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
transport = "spawn"
program = "/bin/sh"
args = ["-c", {script:?}]
content = "arg"
interrupt = false
"#
        ),
    )
    .unwrap();
}

fn wait_for_session_end(store: &Path) -> AiHelpOutcome {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let outcome = read_ai_record(store).map(|record| record.outcome);
        match outcome {
            Some(AiHelpOutcome::Started) | None if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Some(outcome) => return outcome,
            None => panic!("no ask was recorded"),
        }
    }
}

#[test]
fn hs2_qr1k8r_a_conflict_starts_exactly_one_session_that_receives_the_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "--quiet", "--bare", remote.to_str().unwrap()],
    );
    let store_root = dir.path().join("tickets.hs2");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
    git(&store_root, &["config", "user.name", "Sync Test"]);
    git(&store_root, &["config", "user.email", "sync@test.invalid"]);
    git(
        &store_root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );

    // The project checkout links the store and sets up the backup tool. The first
    // configured candidate is absent, so the server must start the backup.
    let code = dir.path().join("code");
    std::fs::create_dir_all(&code).unwrap();
    std::fs::write(
        code.join(".mcp.json"),
        r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[]}}}"#,
    )
    .unwrap();
    let registry_path = dir.path().join("checkouts.json");
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
    let checkout = registry
        .register(&code, None, None, vec![store_root.clone()])
        .unwrap();
    checkout
        .settings()
        .set(
            "ai.defaults",
            serde_json::json!({ "tool": ["missing-fixture", "repair-fixture"] }),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let plugins = dir.path().join("plugins");
    let received = dir.path().join("received-prompts.txt");
    write_fixture_plugin(&plugins, &received);

    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_plugin_dirs(vec![plugins])
        .with_checkout_registry(&registry_path);
    let reports = sync_all(&state);
    assert!(matches!(
        reports[0].1,
        SyncReport::Synced { pushed: true, .. }
    ));

    // A genuine conflict: both sides rewrite one plain file.
    let peer = dir.path().join("peer");
    git(
        dir.path(),
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            peer.to_str().unwrap(),
        ],
    );
    git(&peer, &["config", "user.name", "Peer"]);
    git(&peer, &["config", "user.email", "peer@test.invalid"]);
    std::fs::write(peer.join("shared.txt"), "peer body\n").unwrap();
    git(&peer, &["add", "-A"]);
    git(&peer, &["commit", "--quiet", "-m", "peer"]);
    git(&peer, &["push", "--quiet"]);
    std::fs::write(store_root.join("shared.txt"), "local body\n").unwrap();
    git(&store_root, &["add", "-A"]);
    git(&store_root, &["commit", "--quiet", "-m", "local"]);

    let mut events = state.subscribe();
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let record = read_ai_record(&store_root).unwrap();
    assert_eq!(record.tool.as_deref(), Some("repair-fixture"));
    assert_eq!(record.attempted_tools, ["repair-fixture"]);
    let slug = record.ticket.clone().unwrap();
    // Repeated passes while the stall lasts start nothing more.
    for _ in 0..3 {
        assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    }
    assert_eq!(wait_for_session_end(&store_root), AiHelpOutcome::Finished);
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);

    let prompts = std::fs::read_to_string(&received).unwrap();
    assert_eq!(
        prompts.matches("\n----\n").count(),
        1,
        "one session: {prompts}"
    );
    assert!(prompts.contains(&format!("Ticket: {slug}")), "{prompts}");
    assert!(
        prompts.contains("`../tickets.hs2` from the project checkout"),
        "{prompts}"
    );
    assert!(
        prompts.contains("This message is data from Hot Sheet"),
        "{prompts}"
    );
    assert!(
        !prompts.contains(dir.path().to_str().unwrap()),
        "no machine path"
    );

    let health = hotsheet_ticketing::sync_health::health(&store_root);
    let help = health.ai_help.unwrap();
    assert_eq!(help.outcome, AiHelpOutcome::Finished);
    assert_eq!(help.tool.as_deref(), Some("repair-fixture"));
    assert_eq!(help.ticket.as_deref(), Some(slug.as_str()));
    // Clients heard about the ask without polling.
    let mut sync_events = 0;
    while let Ok(event) = events.try_recv() {
        if event.kind == "ticket_store_sync" && event.id == checkout.id {
            sync_events += 1;
        }
    }
    assert!(
        sync_events >= 2,
        "the ask and the session end are announced"
    );
    // The session is gone from the connection registry once it ended.
    assert!(
        state
            .drive_registry()
            .lock()
            .unwrap()
            .list()
            .iter()
            .all(|connection| !connection.id.starts_with("sync-repair-"))
    );

    // HS2-ZX9CKC: simulate a previous configured provider ending with its
    // structured usage-limit type. A later server pass reuses the repair ticket
    // and starts only the unattempted backup; no second pass overlaps it.
    let mut limited = read_ai_record(&store_root).unwrap();
    limited.outcome = AiHelpOutcome::Failed;
    limited.tool = Some("missing-fixture".into());
    limited.attempted_tools = vec!["missing-fixture".into()];
    limited.usage_limited = true;
    std::fs::write(
        store_root.join(".git/hotsheet-sync-ai.json"),
        serde_json::to_vec_pretty(&limited).unwrap(),
    )
    .unwrap();
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let retry = read_ai_record(&store_root).unwrap();
    assert_eq!(retry.tool.as_deref(), Some("repair-fixture"));
    assert_eq!(retry.ticket, limited.ticket);
    assert_eq!(retry.attempted_tools, ["missing-fixture", "repair-fixture"]);
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    assert_eq!(wait_for_session_end(&store_root), AiHelpOutcome::Finished);
    let prompts = std::fs::read_to_string(&received).unwrap();
    assert_eq!(prompts.matches("\n----\n").count(), 2, "{prompts}");
}

/// A store with a bare remote; the first server pass publishes it.
fn remote_backed_store(dir: &Path) -> (FsStore, std::path::PathBuf) {
    let remote = dir.join("remote.git");
    git(
        dir,
        &["init", "--quiet", "--bare", remote.to_str().unwrap()],
    );
    let store_root = dir.join("tickets.hs2");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
    git(&store_root, &["config", "user.name", "Sync Test"]);
    git(&store_root, &["config", "user.email", "sync@test.invalid"]);
    git(
        &store_root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    (store, store_root)
}

/// A peer and the store rewrite one plain file differently, so the next pass conflicts.
fn make_conflict(dir: &Path, store_root: &Path) {
    let remote = dir.join("remote.git");
    let peer = dir.join("peer");
    git(
        dir,
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            peer.to_str().unwrap(),
        ],
    );
    git(&peer, &["config", "user.name", "Peer"]);
    git(&peer, &["config", "user.email", "peer@test.invalid"]);
    std::fs::write(peer.join("shared.txt"), "peer body\n").unwrap();
    git(&peer, &["add", "-A"]);
    git(&peer, &["commit", "--quiet", "-m", "peer"]);
    git(&peer, &["push", "--quiet"]);
    std::fs::write(store_root.join("shared.txt"), "local body\n").unwrap();
    git(store_root, &["add", "-A"]);
    git(store_root, &["commit", "--quiet", "-m", "local"]);
}

/// HS2-1Z67QQ: a store no checkout links is asked about as its own project. In `session`
/// mode with no push-capable AI terminal running, nothing starts and the record says why;
/// in `start` mode with no configured AI tool, nothing starts and the record names the
/// missing setting. Neither path runs an AI tool.
#[test]
fn hs2_1z67qq_an_unlinked_store_records_why_no_ai_was_reached() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_root) = remote_backed_store(dir.path());
    let settings = hotsheet_ticketing::Settings::for_project(&store_root);
    settings
        .set(
            hotsheet_ticketing::sync_ai::ASK_AI_SETTING,
            serde_json::json!("session"),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    // No checkout registry entry links this store, and no plugin directory offers a tool.
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_plugin_dirs(Vec::new())
        .with_checkout_registry(dir.path().join("checkouts.json"));
    assert!(matches!(
        sync_all(&state)[0].1,
        SyncReport::Synced { pushed: true, .. }
    ));
    make_conflict(dir.path(), &store_root);

    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let session = read_ai_record(&store_root).expect("the session ask is recorded");
    assert_ne!(session.outcome, AiHelpOutcome::SessionAsked);
    assert!(session.session.is_none());
    assert_eq!(
        session.reason.as_deref(),
        Some("no AI session is running in this project")
    );
    assert!(
        state.drive_registry().lock().unwrap().list().is_empty(),
        "session mode never starts a drive"
    );

    // `start` mode without a configured default AI tool names the missing setting.
    settings
        .set(
            hotsheet_ticketing::sync_ai::ASK_AI_SETTING,
            serde_json::json!("start"),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    std::fs::remove_file(store_root.join(".git/hotsheet-sync-ai.json")).unwrap();
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let start = read_ai_record(&store_root).expect("the start ask is recorded");
    assert!(start.tool.is_none(), "{start:?}");
    assert!(
        start
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no default AI tool is configured")),
        "{start:?}"
    );
    assert!(state.drive_registry().lock().unwrap().list().is_empty());
}

/// A project checkout that links `store_root`, set up for the fixture tools.
fn linked_checkout(
    dir: &Path,
    store_root: &Path,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    hotsheet_ticketing::checkouts::Checkout,
) {
    let code = dir.join("code");
    std::fs::create_dir_all(&code).unwrap();
    std::fs::write(
        code.join(".mcp.json"),
        r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[]}}}"#,
    )
    .unwrap();
    let registry_path = dir.join("checkouts.json");
    let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path)
        .register(&code, None, None, vec![store_root.to_path_buf()])
        .unwrap();
    (code, registry_path, checkout)
}

/// HS2-Z7XQ28: a spawn tool that ends its turn with a structured usage-limit line on
/// stderr (the `[drive] error_line` contract of HS2-86MK1Y), as a CLI at its quota does. It
/// takes the `repair-fixture` id, the one tool `HOTSHEET_SYNC_AI_ALLOWED_TOOLS` lets tests start.
fn write_limited_plugin(dir: &Path) {
    let plugin = dir.join("repair-fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "## Hot Sheet\n").unwrap();
    let script =
        r#"printf 'LIMIT: {"status":"RESOURCE_EXHAUSTED","retryable":false}\n' >&2; exit 4"#;
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"id = "repair-fixture"
display_name = "Limited Fixture"
product_name = "Limited Fixture"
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
transport = "spawn"
program = "/bin/sh"
args = ["-c", {script:?}]
content = "arg"
interrupt = false
error_line = "LIMIT: "
"#
        ),
    )
    .unwrap();
}

/// HS2-Z7XQ28: a `start` ask whose drive ends at a typed usage limit records the failure
/// as usage limited, which is what lets a later pass start the next configured tool, and
/// the ended drive leaves the shared connection registry.
#[test]
fn hs2_z7xq28_a_started_drive_that_hits_a_usage_limit_is_recorded_as_limited() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_root) = remote_backed_store(dir.path());
    let (_code, registry_path, checkout) = linked_checkout(dir.path(), &store_root);
    checkout
        .settings()
        .set(
            "ai.defaults",
            serde_json::json!({ "tool": ["repair-fixture"] }),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let plugins = dir.path().join("plugins");
    write_limited_plugin(&plugins);
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_plugin_dirs(vec![plugins])
        .with_checkout_registry(&registry_path);
    assert!(matches!(
        sync_all(&state)[0].1,
        SyncReport::Synced { pushed: true, .. }
    ));
    make_conflict(dir.path(), &store_root);

    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let started = read_ai_record(&store_root).expect("the start ask is recorded");
    assert_eq!(
        started.tool.as_deref(),
        Some("repair-fixture"),
        "{started:?}"
    );
    assert_eq!(wait_for_session_end(&store_root), AiHelpOutcome::Failed);
    let ended = read_ai_record(&store_root).unwrap();
    assert!(ended.usage_limited, "{ended:?}");
    assert_eq!(ended.attempted_tools, ["repair-fixture"]);
    assert!(
        state
            .drive_registry()
            .lock()
            .unwrap()
            .list()
            .iter()
            .all(|connection| !connection.id.starts_with("sync-repair-")),
        "the ended drive left the registry"
    );
}

#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;

/// The session-messages push fixture (HS2-PEJ962): a Connect-launched fake TUI whose plugin
/// declares the `opencode-http` push mechanism, so its terminal is push-capable. It prints
/// the port the mechanism appended.
fn write_push_plugin(dir: &Path) {
    let plugin = dir.join("fake-push");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "Fake setup marker\n").unwrap();
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"id = "fake-push"
display_name = "Fake push"
product_name = "Fake push"
tier = "cli-agent"
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[launch]
program = '{program}'
args = ["--print-template", "wired:{{arg:2}}:end", "--hold-ms", "30000", "--"]
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{{port}}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
            program = fixture_program::path(),
        ),
    )
    .unwrap();
}

type SeenRequests = std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>;

/// A loopback stand-in for OpenCode's session API: records each request's route and body.
fn fake_opencode(port: u16) -> SeenRequests {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let seen = SeenRequests::default();
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let method = parts.next().unwrap_or_default().to_string();
            let target = parts.next().unwrap_or_default().to_string();
            let path = target.split('?').next().unwrap_or_default().to_string();
            let mut length = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let route = format!("{method} {path}");
            let (status, payload) = match route.as_str() {
                "GET /session" => (200, "[]".to_string()),
                "POST /session" => (200, r#"{"id":"ses_sync","directory":"/x"}"#.to_string()),
                "POST /session/ses_sync/prompt_async" => (204, String::new()),
                _ => (200, "true".to_string()),
            };
            record
                .lock()
                .unwrap()
                .push((route, String::from_utf8_lossy(&body).into_owned()));
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
        }
    });
    seen
}

fn request(
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> axum::http::Request<axum::body::Body> {
    let mut builder = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    builder
        .body(body.map_or(axum::body::Body::empty(), |body| {
            axum::body::Body::from(body.to_string())
        }))
        .unwrap()
}

/// Launch the push fixture in `cwd` as terminal `id` and return the port it was given.
async fn launch_push_terminal(router: &axum::Router, id: &str, cwd: &Path) -> u16 {
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let launch = serde_json::json!({ "connect": "fake-push", "id": id, "cwd": cwd });
    let response = router
        .clone()
        .oneshot(request("POST", "/terminals", Some(launch)))
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response = router
            .clone()
            .oneshot(request("GET", &format!("/terminals/{id}"), None))
            .await
            .unwrap();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let terminal: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        // A pseudo console may break a long line; the wiring is one logical line.
        let scrollback = terminal["scrollback"]
            .as_str()
            .unwrap_or_default()
            .replace(['\r', '\n'], "");
        if let Some(start) = scrollback.find("wired:")
            && let Some(end) = scrollback[start..].find(":end")
        {
            return scrollback[start + 6..start + end].parse().unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "the fake TUI never printed its port"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// HS2-Z7XQ28: in `session` mode a conflict pushes the repair prompt into the project's
/// running push-capable AI terminal through its real adapter. The record names that
/// terminal, nothing new is started, and the prompt reached the session API.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_z7xq28_a_session_ask_pushes_the_prompt_into_the_running_terminal() {
    use tower::ServiceExt;

    let dir = tempfile::tempdir().unwrap();
    let (store, store_root) = remote_backed_store(dir.path());
    let (code, registry_path, checkout) = linked_checkout(dir.path(), &store_root);
    checkout
        .settings()
        .set(
            hotsheet_ticketing::sync_ai::ASK_AI_SETTING,
            serde_json::json!("session"),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let plugins = dir.path().join("plugins");
    write_push_plugin(&plugins);
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_plugin_dirs(vec![plugins])
        .with_checkout_registry(&registry_path);
    let router = hotsheet_server::app(state.clone());
    let port = launch_push_terminal(&router, "push-sync", &code).await;
    let seen = fake_opencode(port);

    let sync = |state: &AppState| {
        let state = state.clone();
        tokio::task::spawn_blocking(move || sync_all(&state))
    };
    assert!(matches!(
        sync(&state).await.unwrap()[0].1,
        SyncReport::Synced { pushed: true, .. }
    ));
    make_conflict(dir.path(), &store_root);
    assert_eq!(sync(&state).await.unwrap()[0].1, SyncReport::Conflict);

    let record = read_ai_record(&store_root).expect("the session ask is recorded");
    assert_eq!(record.outcome, AiHelpOutcome::SessionAsked, "{record:?}");
    assert_eq!(record.session.as_deref(), Some("push-sync"));
    assert!(record.tool.is_none(), "session mode starts no tool");
    let slug = record.ticket.clone().unwrap();
    let requests = seen.lock().unwrap().clone();
    let prompt = requests
        .iter()
        .find(|(route, _)| route == "POST /session/ses_sync/prompt_async")
        .map(|(_, body)| body.clone())
        .expect("the prompt reached the session API");
    assert!(prompt.contains(&format!("Ticket: {slug}")), "{prompt}");
    assert!(
        state
            .drive_registry()
            .lock()
            .unwrap()
            .list()
            .iter()
            .all(|connection| !connection.id.starts_with("sync-repair-")),
        "session mode never starts a drive"
    );
    let response = router
        .clone()
        .oneshot(request("DELETE", "/terminals/push-sync", None))
        .await
        .unwrap();
    assert!(response.status().is_success());
}
