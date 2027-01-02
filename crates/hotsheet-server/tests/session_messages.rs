//! E2E for the **message session** operation (HS2-PEJ962): a Connect-launched AI terminal
//! whose plugin declares `[session_push] mechanism = "opencode-http"` is launched with a
//! loopback port and a per-session password, advertises the `message` connection action, and
//! `POST /connections/{id}/message` delivers through the real adapter and `ureq` port to the
//! session's API (a loopback fake of OpenCode's server here). Tools without a mechanism, an
//! unreachable session, and ended terminals fail explicitly.

#[path = "support/change_feed.rs"]
mod change_feed;
#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine as _;
#[cfg(unix)]
use hotsheet_server::resume_broker_terminal_sessions;
#[cfg(unix)]
use hotsheet_server::terminal_broker::TerminalBroker;
use hotsheet_server::{AppState, app};
#[cfg(unix)]
use hotsheet_terminals::TerminalManager;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use tower::ServiceExt;

const SECRET: &str = "test-secret";

fn authed(method: &str, uri: &str, body: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(body.map_or(Body::empty(), |text| Body::from(text.to_string())))
        .unwrap()
}

async fn send(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let response = router
        .clone()
        .oneshot(authed(method, uri, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

/// A store, a plugin directory with a push-capable and a push-less fake tool, and the app.
fn fixture() -> (tempfile::TempDir, tempfile::TempDir, axum::Router) {
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    // The fake "TUI" prints the wiring it was launched with: the push mechanism's appended
    // `--port <p>` and the password from its environment (HS2-6EW369: the portable fixture).
    write_plugin(
        plugins.path(),
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    write_plugin(plugins.path(), "fake-nopush", "");
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()]);
    (store_dir, plugins, app(state))
}

fn write_plugin(root: &std::path::Path, id: &str, extra: &str) {
    let dir = root.join(id);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("instructions.md"), "Fake setup marker\n").unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"
id = "{id}"
display_name = "Fake {id}"
product_name = "Fake {id}"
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
args = ["--print-template", "wired:{{arg:1}}:{{arg:2}}:{{env:OPENCODE_SERVER_PASSWORD}}:end", "--hold-ms", "30000", "--"]
{extra}"#,
            program = fixture_program::path(),
        ),
    )
    .unwrap();
}

/// Launch `tool` in terminal `id` and wait for the fake TUI to print its wiring.
async fn launch(router: &axum::Router, tool: &str, id: &str) -> (String, String, String) {
    launch_in(router, tool, id, None).await
}

async fn launch_in(
    router: &axum::Router,
    tool: &str,
    id: &str,
    cwd: Option<&std::path::Path>,
) -> (String, String, String) {
    let body = serde_json::json!({ "connect": tool, "id": id, "cwd": cwd }).to_string();
    let (status, json) = send(router, "POST", "/terminals", Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    for _ in 0..100 {
        let (_, terminal) = send(router, "GET", &format!("/terminals/{id}"), None).await;
        // A Windows pseudo console may break a long line; the wiring is one logical line.
        let scrollback = terminal["scrollback"]
            .as_str()
            .unwrap_or_default()
            .replace(['\r', '\n'], "");
        if let Some(start) = scrollback.find("wired:")
            && let Some(end) = scrollback[start..].find(":end")
        {
            let fields: Vec<&str> = scrollback[start + 6..start + end].split(':').collect();
            return (
                fields[0].to_string(),
                fields[1].to_string(),
                fields[2].to_string(),
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the fake TUI never printed its wiring");
}

#[derive(Debug, Clone)]
struct Seen {
    route: String,
    query: String,
    authorization: Option<String>,
    body: Option<serde_json::Value>,
}

/// A loopback fake of OpenCode's session API on `port`, answering until the test ends.
fn fake_opencode(port: u16) -> Arc<Mutex<Vec<Seen>>> {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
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
            let (path, query) = target.split_once('?').unwrap_or((&target, ""));
            let (mut length, mut authorization) = (0usize, None);
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').unwrap();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap(),
                    "authorization" => authorization = Some(value.trim().to_string()),
                    _ => {}
                }
            }
            let mut raw = vec![0; length];
            reader.read_exact(&mut raw).unwrap();
            let route = format!("{method} {path}");
            let (status, payload) = match route.as_str() {
                "GET /session" => (200, "[]".to_string()),
                "POST /session" => (200, r#"{"id":"ses_e2e","directory":"/x"}"#.to_string()),
                "POST /session/ses_e2e/prompt_async" => (204, String::new()),
                _ => (200, "true".to_string()),
            };
            record.lock().unwrap().push(Seen {
                route,
                query: query.to_string(),
                authorization,
                body: (!raw.is_empty()).then(|| serde_json::from_slice(&raw).unwrap()),
            });
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
        }
    });
    seen
}

fn connection(list: &serde_json::Value, id: &str) -> serde_json::Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == id)
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

#[cfg(unix)] // HS2-2TD7M7: detached Unix broker fixture.
#[tokio::test]
async fn a_broker_terminal_keeps_its_push_session_across_a_server_restart() {
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_plugin(
        plugins.path(),
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    let socket_dir = tempfile::tempdir().unwrap();
    let socket = socket_dir.path().join("broker.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let broker_task = tokio::spawn(hotsheet_terminals::serve_broker(
        listener,
        "session-push-project".into(),
        Arc::new(TerminalManager::new()),
    ));
    let broker = TerminalBroker::at(&socket, "session-push-project");
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_terminal_broker_at(broker.clone());
    let router = app(state);
    let project = tempfile::tempdir().unwrap();
    let (flag, port, password) =
        launch_in(&router, "fake-push", "survives", Some(project.path())).await;
    assert_eq!(flag, "--port");
    assert!(password.len() >= 40);
    let seen = fake_opencode(port.parse().unwrap());
    let (status, delivered) = send(
        &router,
        "POST",
        "/connections/survives/message",
        Some(r#"{"text":"before restart"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["session_id"], "ses_e2e");

    // A second AppState has no adapters until startup reattaches to the detached broker.
    let restarted = AppState::new(FsStore::open(store_dir.path()).unwrap(), SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_terminal_broker_at(broker.clone());
    resume_broker_terminal_sessions(&restarted).await;
    let router = app(restarted);
    let (status, connections) = send(&router, "GET", "/connections", None).await;
    assert_eq!(status, StatusCode::OK);
    let listed = connection(&connections, "survives");
    assert_eq!(
        listed["project"],
        hotsheet_sync::paths::canonicalize(project.path())
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(listed["actions"], serde_json::json!(["message"]));
    assert_eq!(listed["session_id"], "ses_e2e");
    assert!(!connections.to_string().contains(&password));
    let (_, terminals) = send(&router, "GET", "/terminals", None).await;
    assert!(!terminals.to_string().contains(&password));
    let (status, delivered) = send(
        &router,
        "POST",
        "/connections/survives/message",
        Some(r#"{"text":"after restart"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["session_id"], "ses_e2e");

    // Opening the same id from another fresh server reattaches instead of replacing the
    // broker's port, password, and resolved session.
    let reattaching = AppState::new(FsStore::open(store_dir.path()).unwrap(), SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_terminal_broker_at(broker);
    let reattach_router = app(reattaching);
    let (_, reattached_port, reattached_password) =
        launch(&reattach_router, "fake-push", "survives").await;
    assert_eq!(reattached_port, port);
    assert_eq!(reattached_password, password);
    let (_, connections) = send(&reattach_router, "GET", "/connections", None).await;
    assert_eq!(
        connection(&connections, "survives")["project"],
        hotsheet_sync::paths::canonicalize(project.path())
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(
        connection(&connections, "survives")["session_id"],
        "ses_e2e"
    );
    let (status, delivered) = send(
        &reattach_router,
        "POST",
        "/connections/survives/message",
        Some(r#"{"text":"after reattach"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["session_id"], "ses_e2e");
    let routes: Vec<_> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|entry| entry.route.clone())
        .collect();
    assert_eq!(
        routes
            .iter()
            .filter(|route| route.as_str() == "GET /session")
            .count(),
        1
    );
    assert_eq!(
        routes
            .iter()
            .filter(|route| route.as_str() == "POST /session/ses_e2e/prompt_async")
            .count(),
        3
    );
    let (status, _) = send(&reattach_router, "DELETE", "/terminals/survives", None).await;
    assert!(status.is_success());
    broker_task.abort();
}

#[tokio::test]
async fn a_terminal_connection_belongs_to_its_launch_checkout_project() {
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let project_dir = tempfile::tempdir().unwrap();
    let checkout = project_dir.path().join("code");
    std::fs::create_dir(&checkout).unwrap();
    let source = FsStore::init_git(
        project_dir.path().join("tickets"),
        &StoreMetadata::new("TK"),
    )
    .unwrap();
    let registry_path = project_dir.path().join("checkouts.json");
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path)
        .register(&checkout, None, None, vec![source.root().to_path_buf()])
        .unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_plugin(plugins.path(), "fake-nopush", "");
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_checkout_registry(registry_path);
    let router = app(state);
    let body =
        serde_json::json!({"connect":"fake-nopush","id":"checkout-ai","cwd":checkout}).to_string();
    let (status, terminal) = send(&router, "POST", "/terminals", Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{terminal}");
    let (_, connections) = send(&router, "GET", "/connections", None).await;
    assert_eq!(
        connection(&connections, "checkout-ai")["project"],
        hotsheet_sync::paths::canonicalize(&checkout)
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    let (status, _) = send(&router, "DELETE", "/terminals/checkout-ai", None).await;
    assert!(status.is_success());
}

#[tokio::test]
async fn a_push_capable_terminal_is_launched_reachable_and_receives_prompts_and_commands() {
    let (_store, _plugins, router) = fixture();
    let project = tempfile::tempdir().unwrap();
    let (flag, port, password) =
        launch_in(&router, "fake-push", "push-1", Some(project.path())).await;
    assert_eq!(flag, "--port");
    let port: u16 = port.parse().unwrap();
    assert!(
        password.len() >= 40,
        "a random per-session password: {password}"
    );
    let seen = fake_opencode(port);

    let (_, list) = send(&router, "GET", "/connections", None).await;
    let listed = connection(&list, "push-1");
    assert_eq!(
        listed["project"],
        hotsheet_sync::paths::canonicalize(project.path())
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(listed["actions"], serde_json::json!(["message"]));
    assert!(listed.get("session_id").is_none(), "{listed}");

    let (status, delivered) = send(
        &router,
        "POST",
        "/connections/push-1/message",
        Some(r#"{"text":"A human added a note to HS-1","banner":"New note on HS-1"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{delivered}");
    assert_eq!(
        delivered,
        serde_json::json!({
            "delivered": true, "mechanism": "opencode-http", "session_id": "ses_e2e", "confirmed": true
        })
    );
    let requests = seen.lock().unwrap().clone();
    let routes: Vec<&str> = requests.iter().map(|seen| seen.route.as_str()).collect();
    assert_eq!(
        routes,
        [
            "GET /session",
            "POST /session",
            "POST /tui/select-session",
            "POST /tui/show-toast",
            "POST /session/ses_e2e/prompt_async"
        ]
    );
    let expected_auth = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"))
    );
    assert!(
        requests
            .iter()
            .all(|seen| seen.authorization.as_deref() == Some(expected_auth.as_str()))
    );
    assert!(
        requests
            .iter()
            .all(|seen| seen.query.contains("directory="))
    );
    assert_eq!(
        requests[4].body,
        Some(
            serde_json::json!({ "parts": [{ "type": "text", "text": "A human added a note to HS-1" }] })
        )
    );

    // The connection now reports the tool-native session it is messaging.
    let (_, list) = send(&router, "GET", "/connections", None).await;
    assert_eq!(connection(&list, "push-1")["session_id"], "ses_e2e");

    // A second prompt reuses the session; a command runs in the TUI unconfirmed.
    let (status, _) = send(
        &router,
        "POST",
        "/connections/push-1/message",
        Some(r#"{"text":"again"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, command) = send(
        &router,
        "POST",
        "/connections/push-1/message",
        Some(r#"{"command":"agent_cycle"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{command}");
    assert_eq!(command["confirmed"], false);
    let routes: Vec<String> = seen.lock().unwrap()[5..]
        .iter()
        .map(|seen| seen.route.clone())
        .collect();
    assert_eq!(
        routes,
        [
            "POST /session/ses_e2e/prompt_async",
            "POST /tui/execute-command"
        ]
    );

    // Malformed requests are rejected before any delivery.
    for body in [
        r#"{"text":"a","command":"b"}"#,
        r#"{}"#,
        r#"{"command":"b","banner":"c"}"#,
        r#"{"text":"   "}"#,
    ] {
        let (status, _) = send(&router, "POST", "/connections/push-1/message", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(seen.lock().unwrap().len(), 7);

    // Once the terminal ends, its connection and adapter are gone.
    let (status, _) = send(&router, "DELETE", "/terminals/push-1", None).await;
    assert!(status.is_success(), "{status}");
    let mut gone = None;
    for _ in 0..100 {
        let (status, json) = send(
            &router,
            "POST",
            "/connections/push-1/message",
            Some(r#"{"text":"late"}"#),
        )
        .await;
        if status == StatusCode::NOT_FOUND {
            gone = Some(json);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        gone.expect("the ended terminal stops accepting messages")["code"],
        "connection_not_found"
    );
}

#[tokio::test]
async fn a_push_capable_terminal_reopens_after_exit_with_a_fresh_adapter() {
    let (_store, plugins, router) = fixture();
    let manifest = plugins.path().join("fake-push/manifest.toml");
    let original = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, original.replace("\"30000\"", "\"100\"")).unwrap();
    let (_, first_port, first_password) = launch(&router, "fake-push", "push-reopen").await;
    for _ in 0..100 {
        let (_, terminal) = send(&router, "GET", "/terminals/push-reopen", None).await;
        if terminal["alive"] == false {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (_, terminal) = send(&router, "GET", "/terminals/push-reopen", None).await;
    assert_eq!(terminal["alive"], false);

    std::fs::write(&manifest, original).unwrap();
    let (_, second_port, second_password) = launch(&router, "fake-push", "push-reopen").await;
    assert!(first_port.parse::<u16>().is_ok());
    assert!(second_port.parse::<u16>().is_ok());
    assert_ne!(first_password, second_password);
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    let (_, connections) = send(&router, "GET", "/connections", None).await;
    let reopened = connection(&connections, "push-reopen");
    assert_eq!(reopened["actions"], serde_json::json!(["message"]));
    let (status, _) = send(&router, "DELETE", "/terminals/push-reopen", None).await;
    assert!(status.is_success());
}

#[tokio::test]
async fn a_tool_without_a_push_mechanism_reports_the_capability_unsupported() {
    let (_store, _plugins, router) = fixture();
    let (flag, port, password) = launch(&router, "fake-nopush", "plain-1").await;
    assert_eq!(
        (flag.as_str(), port.as_str(), password.as_str()),
        ("", "", ""),
        "no push wiring is added to a tool without [session_push]"
    );
    let (_, list) = send(&router, "GET", "/connections", None).await;
    assert!(connection(&list, "plain-1").get("actions").is_none());

    let (status, json) = send(
        &router,
        "POST",
        "/connections/plain-1/message",
        Some(r#"{"text":"hello"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{json}");
    assert_eq!(json["code"], "session_push_unsupported");
    assert_eq!(
        json["error"],
        "Fake fake-nopush sessions cannot be messaged"
    );

    let (status, json) = send(
        &router,
        "POST",
        "/connections/no-such/message",
        Some(r#"{"text":"hello"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["code"], "connection_not_found");
    let _ = send(&router, "DELETE", "/terminals/plain-1", None).await;
}

#[tokio::test]
async fn an_unreachable_session_api_is_a_502() {
    let (_store, _plugins, router) = fixture();
    // Nothing listens on the allocated port: the fake TUI never starts a server.
    launch(&router, "fake-push", "push-down").await;
    let (status, json) = send(
        &router,
        "POST",
        "/connections/push-down/message",
        Some(r#"{"text":"hello"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{json}");
    assert_eq!(json["code"], "session_unreachable");
    let _ = send(&router, "DELETE", "/terminals/push-down", None).await;
}

/// HS2-4R5MNJ: a stand-in Codex TUI. It shows the update notice until a person answers
/// it, then draws the composer's placeholder and echoes whatever is typed.
#[cfg(unix)] // HS2-652GYE: used only by the Unix broker tests below.
fn write_codex_stand_in(root: &std::path::Path, id: &str) {
    let dir = root.join(id);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("instructions.md"), "Fake setup marker\n").unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"
id = "{id}"
display_name = "Codex"
product_name = "Codex"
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
program = "/bin/sh"
args = ["-c", "printf 'Update available! Press Enter to skip'; read answer; printf '\\033[2J\\033[2mAsk Codex to do anything\\033[0m\\n'; exec cat"]
[session_push]
mechanism = "codex-queue"
"#
        ),
    )
    .unwrap();
}

/// Wait until terminal `id` has printed `text`.
#[cfg(unix)] // HS2-652GYE: used only by the Unix broker tests below.
async fn wait_for_output(router: &axum::Router, id: &str, text: &str) {
    for _ in 0..500 {
        let (_, terminal) = send(router, "GET", &format!("/terminals/{id}"), None).await;
        if terminal["scrollback"]
            .as_str()
            .unwrap_or_default()
            .contains(text)
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("terminal {id} never printed {text:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_brokered_codex_launch_can_bootstrap_only_once() {
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_codex_stand_in(plugins.path(), "fake-codex");
    let socket_dir = tempfile::tempdir().unwrap();
    let socket = socket_dir.path().join("broker.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let broker_task = tokio::spawn(hotsheet_terminals::serve_broker(
        listener,
        "codex-bootstrap-project".into(),
        Arc::new(TerminalManager::new()),
    ));
    let broker = TerminalBroker::at(&socket, "codex-bootstrap-project");
    let router = app(AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_terminal_broker_at(broker.clone()));
    let (status, launched) = send(
        &router,
        "POST",
        "/terminals",
        Some(r#"{"connect":"fake-codex","id":"broker-codex"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{launched}");
    // HS2-4R5MNJ, brokered: held while the stand-in shows its dialog, pasted once its
    // composer appears, then recorded as delivered.
    wait_for_output(&router, "broker-codex", "Update available!").await;
    let (status, held) = send(
        &router,
        "POST",
        "/connections/broker-codex/message",
        Some(r#"{"text":"first"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{held}");
    assert_eq!(held["code"], "session_prompt_held");
    assert!(
        send(
            &router,
            "POST",
            "/terminals/broker-codex/input",
            Some(r#"{"data":"\r"}"#)
        )
        .await
        .0
        .is_success()
    );
    wait_for_output(&router, "broker-codex", "first").await;
    let (status, first) = send(
        &router,
        "POST",
        "/connections/broker-codex/message",
        Some(r#"{"text":"first"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["mechanism"], "codex-pty-bootstrap");
    let (status, repeat) = send(
        &router,
        "POST",
        "/connections/broker-codex/message",
        Some(r#"{"text":"repeat"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{repeat}");
    // A server restart must not mint another first-message opportunity.
    let restarted = AppState::new(FsStore::open(store_dir.path()).unwrap(), SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_terminal_broker_at(broker);
    resume_broker_terminal_sessions(&restarted).await;
    let (status, _) = send(
        &app(restarted),
        "POST",
        "/connections/broker-codex/message",
        Some(r#"{"text":"after restart"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let _ = send(&router, "DELETE", "/terminals/broker-codex", None).await;
    broker_task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_codex_tui_accepts_one_prompt_before_its_thread_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    const THREAD: &str = "01a14736-2ae1-7e92-8da0-5f8db11b19b0";
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    // Built-in plugin IDs take precedence over fixture directories. Use a distinct ID so
    // CI does not try to launch the real Codex binary from the bundled manifest.
    let dir = plugins.path().join("fake-codex");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("instructions.md"), "Fake setup marker\n").unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        r#"
id = "fake-codex"
display_name = "Codex"
product_name = "Codex"
tier = "cli-agent"
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{store}"]
[launch]
program = "/bin/sh"
args = ["-c", "printf 'Update available! Press Enter to skip'; read answer; printf '\\033[2J\\033[2mAsk Codex to do anything\\033[0m\\n'; exec cat"]
[session_push]
mechanism = "codex-queue"
"#,
    )
    .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let log = bin.path().join("queued");
    let codex = bin.path().join("codex");
    std::fs::write(&codex, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\necho 'Queued message m-7 for thread {THREAD}.'\n", log.display())).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let router = app(AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_session_push_program("codex", codex));
    let (status, _) = send(
        &router,
        "POST",
        "/terminals",
        Some(r#"{"connect":"fake-codex","id":"fresh"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, list) = send(&router, "GET", "/connections", None).await;
    assert!(
        connection(&list, "fresh")["actions"]
            .to_string()
            .contains("message")
    );
    // HS2-4R5MNJ: the stand-in TUI shows a first-run dialog first. The prompt is held,
    // not delivered, and nothing is typed into the dialog.
    let scrollback = |terminal: &serde_json::Value| {
        terminal["scrollback"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    for _ in 0..200 {
        let (_, terminal) = send(&router, "GET", "/terminals/fresh", None).await;
        if scrollback(&terminal).contains("Update available!") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    for _ in 0..2 {
        let (status, held) = send(
            &router,
            "POST",
            "/connections/fresh/message",
            Some(r#"{"text":"first line\nsecond line"}"#),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{held}");
        assert_eq!(held["code"], "session_prompt_held");
    }
    let (_, terminal) = send(&router, "GET", "/terminals/fresh", None).await;
    assert!(
        !scrollback(&terminal).contains("first line"),
        "typed into the dialog"
    );
    // A person answers the dialog; the composer appears and the held prompt is pasted.
    assert!(
        send(
            &router,
            "POST",
            "/terminals/fresh/input",
            Some(r#"{"data":"\r"}"#)
        )
        .await
        .0
        .is_success()
    );
    let mut seen_prompt = false;
    for _ in 0..100 {
        let (_, terminal) = send(&router, "GET", "/terminals/fresh", None).await;
        let output = terminal["scrollback"].as_str().unwrap_or_default();
        if output.contains("first line") && output.contains("second line") {
            seen_prompt = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        seen_prompt,
        "the first prompt did not reach the launched PTY"
    );
    let (status, first) = send(
        &router,
        "POST",
        "/connections/fresh/message",
        Some(r#"{"text":"first line\nsecond line"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["mechanism"], "codex-pty-bootstrap");
    assert_eq!(first["confirmed"], false);
    // Recording the delivery typed nothing more: the unit tests pin the single paste.
    // Reattaching must not refresh the one-shot adapter.
    assert_eq!(
        send(
            &router,
            "POST",
            "/terminals",
            Some(r#"{"connect":"fake-codex","id":"fresh"}"#)
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, again) = send(
        &router,
        "POST",
        "/connections/fresh/message",
        Some(r#"{"text":"repeat"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{again}");
    let (status, command) = send(
        &router,
        "POST",
        "/connections/fresh/message",
        Some(r#"{"command":"agent_cycle"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{command}");
    let (status, invalid) = send(
        &router,
        "POST",
        "/connections/fresh/message",
        Some(r#"{"text":"bad\u001b[2J"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    let report = serde_json::json!({ "agent": "codex", "session_id": THREAD });
    assert_eq!(
        send(
            &router,
            "POST",
            "/terminals/fresh/ai-connection",
            Some(&report.to_string())
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (status, queued) = send(
        &router,
        "POST",
        "/connections/fresh/message",
        Some(r#"{"text":"after hook"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{queued}");
    assert_eq!(queued["mechanism"], "codex-queue");
    assert_eq!(
        std::fs::read_to_string(log).unwrap(),
        format!("queue\n--thread={THREAD}\n--message=after hook\n")
    );
    let _ = send(&router, "DELETE", "/terminals/fresh", None).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_reported_codex_thread_receives_prompts_through_codex_queue() {
    // HS2-FKM97G: the Codex SessionStart hook reports the thread id and CODEX_HOME; the server
    // registers the built-in `codex-queue` adapter for that terminal, and the shared operation
    // runs `codex queue` (a fake binary here) for exactly that thread and home.
    use std::os::unix::fs::PermissionsExt;
    const THREAD: &str = "01a14736-2ae1-7e92-8da0-5f8db11b19b0";
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let bin = tempfile::tempdir().unwrap();
    let log = bin.path().join("argv");
    let codex = bin.path().join("codex");
    let script = |body: &str| {
        std::fs::write(&codex, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script(&format!(
        "printf '%s\\n' \"$CODEX_HOME\" \"$@\" > '{}'\necho 'WARNING: noise' >&2\necho 'Queued message m-7 for thread {THREAD}.'",
        log.display()
    ));
    // No daemon socket under either home, so Codex halt detection stays idle.
    let home = bin.path().join("codex-home");
    let router = app(AppState::new(store, SECRET.into())
        .unwrap()
        .with_session_push_program("codex", codex.clone())
        .with_default_codex_home(bin.path().join("no-default-home")));
    let prompt = r#"{"text":"A human answered your FEEDBACK NEEDED note on HS-1."}"#;
    let message = |router: axum::Router, body: &'static str| async move {
        send(&router, "POST", "/connections/codexing/message", Some(body)).await
    };

    let (status, _) = send(
        &router,
        "POST",
        "/terminals",
        Some(r#"{"command":"cat","id":"codexing"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Nothing reported yet: no adapter.
    let (status, body) = message(router.clone(), prompt).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let connect = serde_json::json!({
        "agent": "codex",
        "session_id": THREAD,
        "codex_home": home,
    })
    .to_string();
    let report = |body: String| {
        let router = router.clone();
        async move {
            send(
                &router,
                "POST",
                "/terminals/codexing/ai-connection",
                Some(&body),
            )
            .await
            .0
        }
    };
    assert_eq!(report(connect.clone()).await, StatusCode::NO_CONTENT);
    let (status, body) = message(router.clone(), prompt).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["delivered"], true);
    assert_eq!(body["mechanism"], "codex-queue");
    assert_eq!(body["session_id"], THREAD);
    assert_eq!(body["confirmed"], true);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        format!(
            "{}\nqueue\n--thread={THREAD}\n--message=A human answered your FEEDBACK NEEDED note on HS-1.\n",
            home.display()
        )
    );

    // A permission ask from the same session keeps the reported home.
    std::fs::remove_file(&log).unwrap();
    let ask = serde_json::json!({ "agent": "codex", "session_id": THREAD, "source": "permission_request" });
    assert_eq!(report(ask.to_string()).await, StatusCode::NO_CONTENT);
    assert_eq!(message(router.clone(), prompt).await.0, StatusCode::OK);
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .starts_with(&format!("{}\n", home.display()))
    );

    // Codex has no UI-command channel.
    let (status, body) = message(router.clone(), r#"{"command":"agent_cycle"}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["code"], "session_push_unsupported");

    // Codex refusing the thread (for example, under a different CODEX_HOME) is unreachable.
    script(
        "echo 'Error: failed to queue session message: no rollout found for thread id x' >&2\nexit 1",
    );
    let (status, body) = message(router.clone(), prompt).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(body["code"], "session_unreachable");
    assert!(
        body["error"].as_str().unwrap().contains("no rollout found"),
        "{body}"
    );

    // A report without a thread id leaves nothing to message; a new report re-registers.
    assert_eq!(
        report(r#"{"agent":"codex"}"#.into()).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::NOT_FOUND
    );
    report(connect).await;
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::BAD_GATEWAY
    );

    // SessionEnd drops the adapter.
    send(&router, "DELETE", "/terminals/codexing/ai-connection", None).await;
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::NOT_FOUND
    );
    let _ = send(&router, "DELETE", "/terminals/codexing", None).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_hook_reported_claude_inbox_receives_prompts_and_its_token_is_never_served() {
    // HS2-M15CHN: Claude's SessionStart hook reports its inbox socket, token, and version; the
    // server registers the built-in `claude-inbox` adapter for that terminal, and the shared
    // operation writes the 2.1.302 line shape to exactly that socket. Walk the states: no
    // report, a live inbox, a same-session permission re-report, a command, a vanished
    // socket, an old Claude, a new session without an inbox, and SessionEnd.
    use std::os::unix::net::UnixListener;
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let router = app(AppState::new(store, SECRET.into()).unwrap());
    let prompt = r#"{"text":"Ticket HS-1 changed; re-read it."}"#;
    let message = |router: axum::Router, body: &'static str| async move {
        send(&router, "POST", "/connections/inbox/message", Some(body)).await
    };
    let (status, _) = send(
        &router,
        "POST",
        "/terminals",
        Some(r#"{"command":"cat","id":"inbox"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::NOT_FOUND
    );

    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("cc.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let reader = std::thread::spawn(move || {
        let mut frames = Vec::new();
        for _ in 0..2 {
            let (mut conn, _) = listener.accept().unwrap();
            let mut got = String::new();
            conn.read_to_string(&mut got).unwrap();
            frames.push(got);
        }
        frames
    });
    let claude = |session: &str, version: &str| {
        serde_json::json!({
            "agent": "claude",
            "session_id": session,
            "messaging_socket": socket.display().to_string(),
            "messaging_token": "secret-inbox-token",
            "tool_version": version,
        })
        .to_string()
    };
    let report = |body: String| {
        let router = router.clone();
        async move {
            send(
                &router,
                "POST",
                "/terminals/inbox/ai-connection",
                Some(&body),
            )
            .await
            .0
        }
    };
    assert_eq!(
        report(claude("s-1", "2.1.302")).await,
        StatusCode::NO_CONTENT
    );
    let (status, listed) = send(&router, "GET", "/terminals", None).await;
    assert_eq!(status, StatusCode::OK);
    let raw = listed.to_string();
    assert!(
        !raw.contains("secret-inbox-token") && !raw.contains("cc.sock"),
        "inbox details stay in the server: {raw}"
    );
    let (status, body) = message(router.clone(), prompt).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mechanism"], "claude-inbox");
    assert_eq!(body["session_id"], "s-1");
    assert_eq!(body["confirmed"], false, "the socket never answers");
    // The same session re-reporting without its inbox (a permission ask) keeps it.
    let ask = serde_json::json!({ "agent": "claude", "session_id": "s-1", "source": "permission_request" });
    assert_eq!(report(ask.to_string()).await, StatusCode::NO_CONTENT);
    assert_eq!(
        message(router.clone(), r#"{"text":"second"}"#).await.0,
        StatusCode::OK
    );
    let frames = reader.join().unwrap();
    let lines: Vec<serde_json::Value> = frames[0]
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![
            serde_json::json!({ "type": "auth", "token": "secret-inbox-token" }),
            serde_json::json!({
                "type": "user",
                "message": { "role": "user", "content": "Ticket HS-1 changed; re-read it." },
                "from": "hotsheet",
                "session_id": "s-1",
            }),
        ]
    );
    assert!(frames[1].contains(r#""content":"second""#));

    // Claude has no UI-command channel; a vanished socket is unreachable.
    let (status, body) = message(router.clone(), r#"{"command":"agent_cycle"}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["code"], "session_push_unsupported");
    std::fs::remove_file(&socket).unwrap();
    let (status, body) = message(router.clone(), prompt).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(body["code"], "session_unreachable");

    // A Claude older than the inbox registers nothing; neither does a new session without one.
    report(claude("s-2", "2.1.200")).await;
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::NOT_FOUND
    );
    report(claude("s-3", "2.1.302")).await;
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::BAD_GATEWAY
    );
    report(r#"{"agent":"claude","session_id":"s-4"}"#.into()).await;
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::NOT_FOUND
    );

    // SessionEnd drops the adapter.
    report(claude("s-5", "2.1.302")).await;
    send(
        &router,
        "DELETE",
        "/terminals/inbox/ai-connection?session_id=s-5",
        None,
    )
    .await;
    assert_eq!(
        message(router.clone(), prompt).await.0,
        StatusCode::NOT_FOUND
    );
    let _ = send(&router, "DELETE", "/terminals/inbox", None).await;
}

/// The ids `GET /terminals` marks as their project's primary AI session (HS2-DB2FQ2).
async fn primaries(router: &axum::Router) -> Vec<String> {
    let (status, list) = send(router, "GET", "/terminals", None).await;
    assert_eq!(status, StatusCode::OK);
    let mut ids: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|terminal| terminal["feedback_primary"] == true)
        .map(|terminal| terminal["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn hs2_db2fq2_two_terminals_mark_one_primary_and_promote_on_close_and_reopen() {
    // Synthetic fake tools only. Every push-capable terminal stays connected; exactly one per
    // project is the primary for proactive delivery, the oldest live one (HS2-DB2FQ2).
    let (_store, _plugins, router) = fixture();
    let project = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(
        primaries(&router).await.is_empty(),
        "no terminal, no primary"
    );
    launch_in(&router, "fake-push", "primary-1", Some(project.path())).await;
    assert_eq!(primaries(&router).await, ["primary-1"]);
    // A second terminal in the same project is connected but not primary.
    launch_in(&router, "fake-push", "primary-2", Some(project.path())).await;
    assert_eq!(primaries(&router).await, ["primary-1"]);
    // A terminal without a push mechanism never becomes primary.
    launch_in(
        &router,
        "fake-nopush",
        "primary-plain",
        Some(project.path()),
    )
    .await;
    // Another project has its own primary.
    launch_in(
        &router,
        "fake-push",
        "primary-other",
        Some(elsewhere.path()),
    )
    .await;
    assert_eq!(primaries(&router).await, ["primary-1", "primary-other"]);
    // Closing the primary promotes the remaining push-capable terminal immediately.
    let (status, _) = send(&router, "DELETE", "/terminals/primary-1", None).await;
    assert!(status.is_success());
    assert_eq!(primaries(&router).await, ["primary-2", "primary-other"]);
    // Reopening a terminal does not take the role from the promoted primary.
    launch_in(&router, "fake-push", "primary-1", Some(project.path())).await;
    assert_eq!(primaries(&router).await, ["primary-2", "primary-other"]);
    // Closing every push-capable terminal of the project leaves it without a primary.
    for id in ["primary-1", "primary-2"] {
        let (status, _) = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
        assert!(status.is_success());
    }
    assert_eq!(primaries(&router).await, ["primary-other"]);
    for id in ["primary-plain", "primary-other"] {
        let _ = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}

/// Each live terminal's `(id, feedback_primary, feedback_primary_chosen, feedback_eligible)`.
async fn feedback_roles(router: &axum::Router) -> Vec<(String, bool, bool, bool)> {
    let (status, list) = send(router, "GET", "/terminals", None).await;
    assert_eq!(status, StatusCode::OK);
    let flag = |terminal: &serde_json::Value, name: &str| terminal[name] == true;
    let mut roles: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|terminal| {
            (
                terminal["id"].as_str().unwrap().to_string(),
                flag(terminal, "feedback_primary"),
                flag(terminal, "feedback_primary_chosen"),
                flag(terminal, "feedback_eligible"),
            )
        })
        .collect();
    roles.sort();
    roles
}

/// Whether the change stream after `since` announced a feedback-primary change of `id`.
async fn feedback_primary_announced(
    router: &axum::Router,
    since: &change_feed::Mark,
    id: &str,
) -> bool {
    let (events, _) = change_feed::since(|uri| feed_get(router, uri), since).await;
    events
        .iter()
        .any(|event| event["kind"] == "terminal_feedback_primary" && event["id"] == id)
}

/// Reads a channel poll for [`change_feed`] (HS2-WFNQKA).
async fn feed_get(router: &axum::Router, uri: String) -> serde_json::Value {
    let (status, value) = send(router, "GET", &uri, None).await;
    assert!(status.is_success(), "GET {uri}: {status} {value}");
    value
}

async fn cursor(router: &axum::Router) -> change_feed::Mark {
    change_feed::mark(|uri| feed_get(router, uri)).await
}

#[tokio::test]
async fn hs2_h3s7yq_a_chosen_terminal_holds_the_primary_until_it_closes_or_is_cleared() {
    // Synthetic fake tools only. A person chooses a project's feedback-primary session; the
    // choice is per project, announced on the change stream, and ends with its terminal.
    let (_store, _plugins, router) = fixture();
    let project = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    launch_in(&router, "fake-push", "fp-old", Some(project.path())).await;
    launch_in(&router, "fake-push", "fp-new", Some(project.path())).await;
    launch_in(&router, "fake-nopush", "fp-plain", Some(project.path())).await;
    launch_in(&router, "fake-push", "fp-other", Some(elsewhere.path())).await;
    let role = |id: &str, primary: bool, chosen: bool, eligible: bool| {
        (id.to_string(), primary, chosen, eligible)
    };
    assert_eq!(
        feedback_roles(&router).await,
        [
            role("fp-new", false, false, true),
            role("fp-old", true, false, true),
            role("fp-other", true, false, true),
            role("fp-plain", false, false, false),
        ]
    );

    // Choose the newer terminal: it takes the role in its own project only, with an event.
    let since = cursor(&router).await;
    let (status, body) = send(&router, "PUT", "/terminals/fp-new/feedback-primary", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], "fp-new");
    assert_eq!(body["feedback_primary"], true);
    assert!(feedback_primary_announced(&router, &since, "fp-new").await);
    assert_eq!(primaries(&router).await, ["fp-new", "fp-other"]);
    assert!(
        feedback_roles(&router)
            .await
            .contains(&role("fp-new", true, true, true))
    );
    // Choosing it again changes nothing and announces nothing.
    let since = cursor(&router).await;
    let (status, _) = send(&router, "PUT", "/terminals/fp-new/feedback-primary", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!feedback_primary_announced(&router, &since, "fp-new").await);

    // A session that cannot receive pushed messages, or no terminal at all, is refused.
    let (status, body) = send(&router, "PUT", "/terminals/fp-plain/feedback-primary", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "feedback_primary_ineligible");
    let (status, _) = send(&router, "PUT", "/terminals/missing/feedback-primary", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(primaries(&router).await, ["fp-new", "fp-other"]);

    // Clear: the oldest session takes the role back; clearing again is a quiet no-op.
    let since = cursor(&router).await;
    let (status, _) = send(
        &router,
        "DELETE",
        "/terminals/fp-new/feedback-primary",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(feedback_primary_announced(&router, &since, "fp-new").await);
    assert_eq!(primaries(&router).await, ["fp-old", "fp-other"]);
    let since = cursor(&router).await;
    let (status, _) = send(
        &router,
        "DELETE",
        "/terminals/fp-new/feedback-primary",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!feedback_primary_announced(&router, &since, "fp-new").await);

    // Choose again, then close the chosen terminal: the derived rule takes over, and a later
    // terminal reusing its id does not inherit the choice.
    send(&router, "PUT", "/terminals/fp-new/feedback-primary", None).await;
    let since = cursor(&router).await;
    let (status, _) = send(&router, "DELETE", "/terminals/fp-new", None).await;
    assert!(status.is_success());
    assert!(feedback_primary_announced(&router, &since, "fp-new").await);
    assert_eq!(primaries(&router).await, ["fp-old", "fp-other"]);
    launch_in(&router, "fake-push", "fp-new", Some(project.path())).await;
    assert_eq!(primaries(&router).await, ["fp-old", "fp-other"]);

    // Two projects keep separate choices.
    send(&router, "PUT", "/terminals/fp-new/feedback-primary", None).await;
    send(&router, "PUT", "/terminals/fp-other/feedback-primary", None).await;
    assert_eq!(primaries(&router).await, ["fp-new", "fp-other"]);
    assert!(
        feedback_roles(&router)
            .await
            .contains(&role("fp-other", true, true, true))
    );
    for id in ["fp-old", "fp-new", "fp-plain", "fp-other"] {
        let _ = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}

#[tokio::test]
async fn hs2_db2fq2_feedback_follows_the_primary_across_close_and_reopen() {
    // Synthetic fake tools and tickets only. Two push-capable terminals in one checkout: a
    // human note goes to the primary (the older one) without asking, closing it promotes the
    // other, and a reopened terminal does not take the role.
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_plugin(
        plugins.path(),
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    let registry = tempfile::tempdir().unwrap();
    let router = app(AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_checkout_registry(registry.path().join("checkouts.json")));
    let project = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(project.path()).unwrap();
    let registration = serde_json::json!({
        "root": root, "alias": "routing", "stores": [store_dir.path()]
    })
    .to_string();
    let (status, json) = send(&router, "POST", "/checkouts", Some(&registration)).await;
    assert!(status.is_success(), "{json}");
    let (_, created) = send(
        &router,
        "POST",
        "/checkouts/routing/tickets",
        Some(r#"{"title":"Synthetic routing"}"#),
    )
    .await;
    let path = format!(
        "/checkouts/routing/tickets/{}",
        created["qualified_id"].as_str().unwrap()
    );
    let (status, _) = send(&router, "PATCH", &path, Some(r#"{"status":"started"}"#)).await;
    assert!(status.is_success());
    let open = |id: &'static str| {
        let router = router.clone();
        let root = root.clone();
        async move {
            let (_, port, _) = launch_in(&router, "fake-push", id, Some(&root)).await;
            fake_opencode(port.parse().unwrap())
        }
    };
    let human_note = |text: &'static str| {
        let router = router.clone();
        let path = path.clone();
        async move {
            let body = serde_json::json!({
                "note": text, "actor": {"role": "human"}, "note_kind": "regular"
            })
            .to_string();
            let (status, ticket) = send(&router, "PATCH", &path, Some(&body)).await;
            assert!(status.is_success(), "{ticket}");
            ticket["feedback_delivery"].clone()
        }
    };
    let prompts = |seen: &Arc<Mutex<Vec<Seen>>>| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.route.ends_with("/prompt_async"))
            .count()
    };
    let first = open("route-1").await;
    let second = open("route-2").await;
    let delivery = human_note("Synthetic answer one").await;
    assert_eq!(delivery["status"], "sent", "{delivery}");
    assert_eq!(delivery["connection_id"], "route-1");
    assert_eq!((prompts(&first), prompts(&second)), (1, 0));

    // The primary closes: the next note goes to the promoted session.
    let (status, _) = send(&router, "DELETE", "/terminals/route-1", None).await;
    assert!(status.is_success());
    let delivery = human_note("Synthetic answer two").await;
    assert_eq!(delivery["connection_id"], "route-2", "{delivery}");
    assert_eq!(prompts(&second), 1);

    // A reopened terminal is connected but the promoted primary keeps the role.
    let reopened = open("route-3").await;
    let delivery = human_note("Synthetic answer three").await;
    assert_eq!(delivery["connection_id"], "route-2", "{delivery}");
    assert_eq!((prompts(&second), prompts(&reopened)), (2, 0));

    // HS2-H3S7YQ: a person chooses the newer terminal, so the next note goes there instead.
    let (status, chosen) = send(&router, "PUT", "/terminals/route-3/feedback-primary", None).await;
    assert_eq!(status, StatusCode::OK, "{chosen}");
    let delivery = human_note("Synthetic answer four").await;
    assert_eq!(delivery["connection_id"], "route-3", "{delivery}");
    assert_eq!((prompts(&second), prompts(&reopened)), (2, 1));
    // Clearing the choice returns delivery to the oldest session.
    let (status, _) = send(
        &router,
        "DELETE",
        "/terminals/route-3/feedback-primary",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let delivery = human_note("Synthetic answer five").await;
    assert_eq!(delivery["connection_id"], "route-2", "{delivery}");
    assert_eq!((prompts(&second), prompts(&reopened)), (3, 1));
    for id in ["route-2", "route-3"] {
        let _ = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}

/// HS2-XG3RP6: with no live claim, a person's note goes to the ticket's last session (the
/// newest worker in its claim history or AI notes that still has a live session), not the
/// project's primary, and every outcome says where it went. Covers repeated notes, the claim
/// returning, another worker taking over, several candidates, the last session leaving (the
/// existing fallback, naming it), a note saved without the server and routed on request, and
/// no session at all. Synthetic fake tools and tickets only.
#[tokio::test]
async fn hs2_xg3rp6_a_note_reaches_the_tickets_last_session_and_says_so() {
    let store_dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_plugin(
        plugins.path(),
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    let registry = tempfile::tempdir().unwrap();
    let router = app(AppState::new(store, SECRET.into())
        .unwrap()
        .with_plugin_dirs(vec![plugins.path().to_path_buf()])
        .with_checkout_registry(registry.path().join("checkouts.json")));
    let project = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(project.path()).unwrap();
    let registration = serde_json::json!({
        "root": root, "alias": "last", "stores": [store_dir.path()]
    })
    .to_string();
    let (status, json) = send(&router, "POST", "/checkouts", Some(&registration)).await;
    assert!(status.is_success(), "{json}");
    let (_, created) = send(
        &router,
        "POST",
        "/checkouts/last/tickets",
        Some(r#"{"title":"Synthetic last-session routing"}"#),
    )
    .await;
    let qualified = created["qualified_id"].as_str().unwrap().to_string();
    let path = format!("/checkouts/last/tickets/{qualified}");
    let (status, _) = send(&router, "PATCH", &path, Some(r#"{"status":"started"}"#)).await;
    assert!(status.is_success());
    let open = |id: &'static str| {
        let router = router.clone();
        let root = root.clone();
        async move {
            let (_, port, _) = launch_in(&router, "fake-push", id, Some(&root)).await;
            fake_opencode(port.parse().unwrap())
        }
    };
    let claim = |worker: &str, action: &'static str| {
        let router = router.clone();
        let path = format!("{path}/{action}");
        let body = serde_json::json!({ "worker": worker }).to_string();
        async move {
            let (status, json) = send(&router, "POST", &path, Some(&body)).await;
            assert!(status.is_success(), "{action}: {json}");
        }
    };
    let human_note = |text: &'static str| {
        let router = router.clone();
        let path = path.clone();
        async move {
            let body = serde_json::json!({
                "note": text, "actor": {"role": "human"}, "note_kind": "regular"
            })
            .to_string();
            let (status, ticket) = send(&router, "PATCH", &path, Some(&body)).await;
            assert!(status.is_success(), "{ticket}");
            ticket["feedback_delivery"].clone()
        }
    };
    let prompts = |seen: &Arc<Mutex<Vec<Seen>>>| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.route.ends_with("/prompt_async"))
            .count()
    };
    let activity = || {
        let router = router.clone();
        let path = path.clone();
        async move {
            let (_, ticket) = send(&router, "GET", &path, None).await;
            ticket["notes"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|note| note["text"].as_str())
                .filter(|text| text.starts_with("HS2-25TP3N notified note "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        }
    };
    let primary_worker = hotsheet_aitools::session_worker_id("fake-push", "xg-primary");
    let last_worker = hotsheet_aitools::session_worker_id("fake-push", "xg-last");
    // The primary is the older terminal; the ticket's session opens second.
    let primary = open("xg-primary").await;
    let last = open("xg-last").await;

    // Before any AI worked the ticket, the primary receives a note, as before.
    let delivery = human_note("Synthetic note before any session").await;
    assert_eq!(delivery["connection_id"], "xg-primary", "{delivery}");
    assert_eq!(delivery["route"], "primary", "{delivery}");
    assert!(delivery.get("fallback_from").is_none(), "{delivery}");

    // The ticket's session works it and releases: the note goes there, not to the primary.
    claim(&last_worker, "claim").await;
    claim(&last_worker, "release").await;
    let delivery = human_note("Synthetic answer one").await;
    assert_eq!(delivery["status"], "sent", "{delivery}");
    assert_eq!(delivery["connection_id"], "xg-last", "{delivery}");
    assert_eq!(delivery["route"], "last_session", "{delivery}");
    assert_eq!(delivery["worker"], last_worker.as_str(), "{delivery}");
    assert_eq!(delivery["tool"], "fake-push", "{delivery}");
    assert_eq!((prompts(&primary), prompts(&last)), (1, 1));
    let note_one = delivery["note_id"].as_str().unwrap().to_string();
    let records = activity().await;
    assert!(
        records.iter().any(|text| text
            == &format!(
                "HS2-25TP3N notified note {note_one} through session xg-last (the ticket's \
                 last session, worker {last_worker})."
            )),
        "{records:?}"
    );
    // Asking again for the same note never resends it (HS2-WKRFD5).
    let (status, refused) = send(
        &router,
        "POST",
        &format!("{path}/notes/{note_one}/notify"),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!((prompts(&primary), prompts(&last)), (1, 1));

    // A repeated answer reaches the same session once more.
    let delivery = human_note("Synthetic answer two").await;
    assert_eq!(delivery["connection_id"], "xg-last", "{delivery}");
    assert_eq!(delivery["route"], "last_session");
    assert_eq!((prompts(&primary), prompts(&last)), (1, 2));

    // The claim returns mid-flow: the live claim names the same session.
    claim(&last_worker, "claim").await;
    let delivery = human_note("Synthetic answer three").await;
    assert_eq!(delivery["connection_id"], "xg-last", "{delivery}");
    assert_eq!(delivery["route"], "live_claim", "{delivery}");
    assert_eq!((prompts(&primary), prompts(&last)), (1, 3));

    // Another session takes the ticket over: its live claim wins, and once it releases it is
    // the ticket's newest session.
    claim(&last_worker, "release").await;
    claim(&primary_worker, "claim").await;
    let delivery = human_note("Synthetic answer four").await;
    assert_eq!(delivery["connection_id"], "xg-primary", "{delivery}");
    assert_eq!(delivery["route"], "live_claim");
    claim(&primary_worker, "release").await;
    let delivery = human_note("Synthetic answer five").await;
    assert_eq!(delivery["connection_id"], "xg-primary", "{delivery}");
    assert_eq!(delivery["route"], "last_session");
    assert_eq!((prompts(&primary), prompts(&last)), (3, 3));

    // Several candidates: with the newest gone, the next newest live session receives it.
    let (status, _) = send(&router, "DELETE", "/terminals/xg-primary", None).await;
    assert!(status.is_success());
    let delivery = human_note("Synthetic answer six").await;
    assert_eq!(delivery["connection_id"], "xg-last", "{delivery}");
    assert_eq!(delivery["route"], "last_session");
    assert!(delivery.get("fallback_from").is_none(), "{delivery}");
    assert_eq!(prompts(&last), 4);

    // Every session that worked the ticket is gone: the existing fallback receives it and the
    // result names the ticket's last session that was not reached.
    let (status, _) = send(&router, "DELETE", "/terminals/xg-last", None).await;
    assert!(status.is_success());
    let fresh = open("xg-fresh").await;
    let delivery = human_note("Synthetic answer seven").await;
    assert_eq!(delivery["connection_id"], "xg-fresh", "{delivery}");
    assert_eq!(delivery["route"], "only_session", "{delivery}");
    assert_eq!(
        delivery["fallback_from"],
        primary_worker.as_str(),
        "{delivery}"
    );
    let note_seven = delivery["note_id"].as_str().unwrap().to_string();
    assert!(
        activity().await.iter().any(|text| text
            == &format!(
                "HS2-25TP3N notified note {note_seven} through session xg-fresh (the only \
                 session in the project; the ticket's last session, worker {primary_worker}, \
                 is not connected)."
            )),
        "{:?}",
        activity().await
    );
    assert_eq!(prompts(&fresh), 1);

    // A person's note saved straight to the store (as `hotsheet-cli edit --note` does) is
    // routed on request with the same rules.
    let saved = {
        let store = FsStore::open(store_dir.path()).unwrap();
        let ticket = store
            .list_tickets()
            .unwrap()
            .into_iter()
            .find(|ticket| ticket.title == "Synthetic last-session routing")
            .unwrap();
        let note_id = hotsheet_model::Ulid::new();
        hotsheet_ticketing::ops::add_note_with_metadata(
            &store,
            &ticket.id,
            note_id,
            live_now(),
            hotsheet_model::NoteKind::Regular,
            hotsheet_ticketing::ops::NoteMetadataInput {
                kind_explicit: true,
                actor: Some(hotsheet_model::NoteActor {
                    role: hotsheet_model::AttachmentActorRole::Human,
                    id: None,
                    on_behalf_of: None,
                }),
                ..Default::default()
            },
            "Synthetic headless answer".into(),
        )
        .unwrap();
        note_id.to_string()
    };
    let (status, delivery) = send(
        &router,
        "POST",
        &format!("{path}/notes/{saved}/notify"),
        Some("{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{delivery}");
    assert_eq!(delivery["status"], "sent", "{delivery}");
    assert_eq!(delivery["connection_id"], "xg-fresh");
    assert_eq!(delivery["fallback_from"], primary_worker.as_str());
    assert_eq!(prompts(&fresh), 2);

    // No session at all: Start, still naming the ticket's last session.
    let (status, _) = send(&router, "DELETE", "/terminals/xg-fresh", None).await;
    assert!(status.is_success());
    let delivery = human_note("Synthetic answer eight").await;
    assert_eq!(delivery["status"], "start", "{delivery}");
    assert_eq!(
        delivery["fallback_from"],
        primary_worker.as_str(),
        "{delivery}"
    );
}

#[tokio::test]
async fn hs2_db2fq2_an_exited_push_session_is_announced_so_clients_show_the_new_primary() {
    // A terminal whose tool exits on its own: every client must learn that the project's
    // primary may have moved, through the change stream rather than polling.
    let (_store, plugins, router) = fixture();
    let manifest = plugins.path().join("fake-push/manifest.toml");
    let original = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, original.replace("\"30000\"", "\"100\"")).unwrap();
    let mut since = cursor(&router).await;
    launch(&router, "fake-push", "exits").await;
    let announced = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            // HS2-WFNQKA: the terminal channel's long poll waits for the next publish.
            let (events, next) = change_feed::since_waiting(
                |uri| feed_get(&router, uri),
                &since,
                Some("terminal"),
                200,
            )
            .await;
            since = next;
            if events
                .iter()
                .any(|event| event["kind"] == "terminal_ai_connection" && event["id"] == "exits")
            {
                return;
            }
        }
    })
    .await;
    assert!(announced.is_ok(), "the exited session was never announced");
    let _ = send(&router, "DELETE", "/terminals/exits", None).await;
}

/// A Git-store app whose machine home (and so its feedback delivery journal) is `home`.
#[cfg(unix)] // HS2-652GYE: used only by the Unix broker tests below.
fn journaled_app(
    store_dir: &std::path::Path,
    plugins: &std::path::Path,
    home: &std::path::Path,
) -> axum::Router {
    app(
        AppState::new(FsStore::open(store_dir).unwrap(), SECRET.into())
            .unwrap()
            .with_machine_home(home)
            .with_plugin_dirs(vec![plugins.to_path_buf()]),
    )
}

#[cfg(unix)] // Store write failure is injected through Unix file permissions.
#[tokio::test]
async fn hs2_wkrfd5_a_failed_delivery_record_never_resends_across_retry_and_restart() {
    use std::os::unix::fs::PermissionsExt as _;
    // Synthetic fake tools, tickets and notes only; no customer content.
    let store_dir = tempfile::tempdir().unwrap();
    FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_plugin(
        plugins.path(),
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    let home = tempfile::tempdir().unwrap();
    let router = journaled_app(store_dir.path(), plugins.path(), home.path());
    let project = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(project.path()).unwrap();
    let registration = serde_json::json!({
        "root": root, "alias": "journal", "stores": [store_dir.path()]
    })
    .to_string();
    let (status, json) = send(&router, "POST", "/checkouts", Some(&registration)).await;
    assert!(status.is_success(), "{json}");
    let (_, created) = send(
        &router,
        "POST",
        "/checkouts/journal/tickets",
        Some(r#"{"title":"Synthetic journal"}"#),
    )
    .await;
    let path = format!(
        "/checkouts/journal/tickets/{}",
        created["qualified_id"].as_str().unwrap()
    );
    let (status, _) = send(&router, "PATCH", &path, Some(r#"{"status":"started"}"#)).await;
    assert!(status.is_success());
    // Two human notes saved while no session is open: each offers a start action.
    let mut notes = Vec::new();
    for text in ["Synthetic answer one", "Synthetic answer two"] {
        let body = serde_json::json!({
            "note": text, "actor": {"role": "human"}, "note_kind": "regular"
        })
        .to_string();
        let (status, ticket) = send(&router, "PATCH", &path, Some(&body)).await;
        assert!(status.is_success(), "{ticket}");
        assert_eq!(ticket["feedback_delivery"]["status"], "start", "{ticket}");
        notes.push(
            ticket["feedback_delivery"]["note_id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let journal = home.path().join("feedback-deliveries");
    let entry = |note: &str| -> Option<serde_json::Value> {
        std::fs::read(journal.join(format!("{note}.json")))
            .ok()
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
    };
    let activity = |router: axum::Router, needle: String| {
        let path = path.clone();
        async move {
            let (_, ticket) = send(&router, "GET", &path, None).await;
            ticket["notes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|note| {
                    note["text"]
                        .as_str()
                        .is_some_and(|text| text.contains(&needle))
                })
                .count()
        }
    };
    let prompts = |seen: &Arc<Mutex<Vec<Seen>>>| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.route.ends_with("/prompt_async"))
            .count()
    };
    let notify = |router: axum::Router, note: String, session: &'static str| {
        let path = path.clone();
        async move {
            let body = serde_json::json!({ "connection_id": session }).to_string();
            send(
                &router,
                "POST",
                &format!("{path}/notes/{note}/notify"),
                Some(&body),
            )
            .await
        }
    };

    let (_, port, _) = launch_in(&router, "fake-push", "journal-1", Some(&root)).await;
    let first = fake_opencode(port.parse().unwrap());
    // The store refuses every note write, so the delivery note cannot be written.
    let lock = store_dir.path().join(".hotsheet-note-mutation.lock");
    if !lock.exists() {
        std::fs::write(&lock, b"").unwrap();
    }
    std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (status, delivery) = notify(router.clone(), notes[0].clone(), "journal-1").await;
    assert_eq!(status, StatusCode::OK, "{delivery}");
    assert_eq!(delivery["status"], "sent", "{delivery}");
    assert_eq!(prompts(&first), 1);
    let pending = entry(&notes[0]).expect("the journal keeps the unrecorded delivery");
    assert_eq!(pending["state"], "sent", "{pending}");
    assert_eq!(pending["connection_id"], "journal-1");
    // A retry in the same process is refused and sends nothing.
    let (status, refused) = notify(router.clone(), notes[0].clone(), "journal-1").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(prompts(&first), 1);
    assert!(
        entry(&notes[0]).is_some(),
        "still unrecorded while writes fail"
    );

    // The process stops mid-send of the second note: its intent is journaled, its outcome
    // unknown.
    std::fs::write(
        journal.join(format!("{}.json", notes[1])),
        serde_json::json!({
            "note_id": notes[1],
            "ticket_id": created["id"],
            "store_root": store_dir.path(),
            "connection_id": "journal-1",
            "state": "sending",
        })
        .to_string(),
    )
    .unwrap();
    let _ = send(&router, "DELETE", "/terminals/journal-1", None).await;

    // Restart: a fresh process has no in-memory reservation, and writes work again.
    std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).unwrap();
    let restarted = journaled_app(store_dir.path(), plugins.path(), home.path());
    let (_, port, _) = launch_in(&restarted, "fake-push", "journal-2", Some(&root)).await;
    let second = fake_opencode(port.parse().unwrap());
    let (status, refused) = notify(restarted.clone(), notes[0].clone(), "journal-2").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(prompts(&second), 0, "a delivered note is never resent");
    assert!(entry(&notes[0]).is_none(), "reconciled into the ticket");
    let sent = format!(
        "HS2-25TP3N notified note {} through session journal-1",
        notes[0]
    );
    assert_eq!(activity(restarted.clone(), sent).await, 1);
    let (status, refused) = notify(restarted.clone(), notes[1].clone(), "journal-2").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused["code"] == "feedback_delivery_uncertain",
        "the uncertain outcome is reported: {refused}"
    );
    assert_eq!(prompts(&second), 0, "an uncertain note is never resent");
    assert!(entry(&notes[1]).is_none());
    let uncertain = format!("HS2-25TP3N may have notified note {}", notes[1]);
    assert_eq!(activity(restarted.clone(), uncertain).await, 1);
    // Further retries change nothing.
    for note in &notes {
        let (status, _) = notify(restarted.clone(), note.clone(), "journal-2").await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    assert_eq!(prompts(&second), 0);
    // A new human note on the healthy store is delivered and recorded normally.
    let body = serde_json::json!({
        "note": "Synthetic answer three", "actor": {"role": "human"}, "note_kind": "regular"
    })
    .to_string();
    let (status, ticket) = send(&restarted, "PATCH", &path, Some(&body)).await;
    assert!(status.is_success(), "{ticket}");
    assert_eq!(ticket["feedback_delivery"]["status"], "sent", "{ticket}");
    assert_eq!(prompts(&second), 1);
    assert!(
        std::fs::read_dir(&journal).unwrap().next().is_none(),
        "journal drained"
    );
    let _ = send(&restarted, "DELETE", "/terminals/journal-2", None).await;
}

/// HS2-Z3SBRQ: a synthetic GitHub issue whose status label a test sets, with comments that
/// grow with each POST.
#[derive(Default)]
struct ProviderIssue {
    comments: Mutex<Vec<serde_json::Value>>,
    labels: Mutex<Vec<String>>,
}

impl hotsheet_extsync::GitHubTransport for ProviderIssue {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&serde_json::Value>,
    ) -> Result<hotsheet_extsync::HttpResponse, String> {
        let path = url.split('?').next().unwrap_or(url);
        let ok = |status: u16, body: serde_json::Value| hotsheet_extsync::HttpResponse {
            status,
            headers: std::collections::HashMap::new(),
            body: body.to_string(),
        };
        if path.ends_with("/repos/acme/repo/issues/42/comments") {
            let mut comments = self.comments.lock().unwrap();
            if method == "POST" {
                let comment = serde_json::json!({
                    "id": comments.len() + 1,
                    "body": body.and_then(|body| body["body"].as_str()).unwrap_or_default(),
                    "created_at": format!("2026-11-03T00:{:02}:00Z", comments.len() + 2),
                });
                comments.push(comment.clone());
                return Ok(ok(201, comment));
            }
            return Ok(ok(200, serde_json::Value::Array(comments.clone())));
        }
        if path.ends_with("/repos/acme/repo/issues/42") {
            let labels: Vec<serde_json::Value> = self
                .labels
                .lock()
                .unwrap()
                .iter()
                .map(|name| serde_json::json!({ "name": name }))
                .collect();
            return Ok(ok(
                200,
                serde_json::json!({
                    "number": 42, "title": "Synthetic provider question", "body": "body",
                    "state": "open", "state_reason": null,
                    "html_url": "https://github.test/acme/repo/issues/42",
                    "created_at": "2026-11-03T00:00:00Z", "updated_at": "2026-11-03T00:01:00Z",
                    "closed_at": null, "labels": labels, "assignees": [], "pull_request": null
                }),
            ));
        }
        if path.ends_with("/events") || path.ends_with("/timeline") {
            return Ok(ok(200, serde_json::json!([])));
        }
        Ok(ok(404, serde_json::json!({"message": "Not Found"})))
    }
}

/// HS2-Z3SBRQ: on a GitHub ticket, through the real checkout write route and real push
/// sessions, a person's answer goes back to the AI that asked (its author recorded in the
/// comment): on a Not Started issue only to that AI's live session, never to the older
/// primary; a plain note after the answer reaches nobody; with the asker's session gone
/// nothing is sent; and on a Started issue the asker is preferred over the primary.
/// Synthetic issue, notes and fake tools only.
/// A server whose checkout's default source is the GitHub `connection` at `locator`, served
/// by `provider`, with the push-capable `fake-push` tool installed. The temporary
/// directories live as long as the value.
struct ProviderCheckout {
    router: axum::Router,
    root: std::path::PathBuf,
    checkout: String,
    _dirs: [tempfile::TempDir; 4],
}

fn provider_checkout(
    connection: &str,
    locator: &str,
    provider: Arc<dyn hotsheet_ticketing::TicketProvider>,
) -> ProviderCheckout {
    provider_checkout_of("github", connection, locator, provider)
}

/// [`provider_checkout`] for any provider `kind`, with an advisory claim ledger so a Jira
/// source can select a claimed session (HS2-NJESSY).
fn provider_checkout_of(
    kind: &str,
    connection: &str,
    locator: &str,
    provider: Arc<dyn hotsheet_ticketing::TicketProvider>,
) -> ProviderCheckout {
    let store_dir = tempfile::tempdir().unwrap();
    FsStore::init_git(store_dir.path(), &StoreMetadata::new("HS")).unwrap();
    let plugins = tempfile::tempdir().unwrap();
    write_plugin(
        plugins.path(),
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(project.path()).unwrap();
    let registry = home.path().join("checkouts.json");
    let registered = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
        .register_sources(&root, Some("provider"), None, vec![], None)
        .unwrap();
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    let entry = saved["checkouts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == registered.id)
        .unwrap();
    entry["sources"] = serde_json::json!([
        {"connection_id": connection, "provider": kind, "locator": locator}
    ]);
    entry["default_source"] = serde_json::json!(connection);
    std::fs::write(&registry, serde_json::to_vec(&saved).unwrap()).unwrap();
    let router = app(
        AppState::new(FsStore::open(store_dir.path()).unwrap(), SECRET.into())
            .unwrap()
            .with_machine_home(home.path())
            .with_plugin_dirs(vec![plugins.path().to_path_buf()])
            .with_checkout_registry(&registry)
            .with_ticket_provider(provider)
            .with_advisory_claim_ledger(home.path().join("advisory.sqlite"))
            .unwrap(),
    );
    ProviderCheckout {
        router,
        root,
        checkout: registered.id,
        _dirs: [store_dir, plugins, home, project],
    }
}

#[tokio::test]
async fn hs2_z3sbrq_a_provider_answer_reaches_the_ai_that_asked() {
    let issue = Arc::new(ProviderIssue::default());
    let provider = hotsheet_extsync::GitHubProvider::new(
        hotsheet_extsync::GitHubConfig::new("github-main", "acme/repo", "fixture-token"),
        issue.clone(),
    );
    let ProviderCheckout {
        router,
        root,
        checkout,
        _dirs,
    } = provider_checkout("github-main", "acme/repo", Arc::new(provider));
    let path = format!("/checkouts/{checkout}/tickets/github-main:42");
    let prompts = |seen: &Arc<Mutex<Vec<Seen>>>| -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.route.ends_with("/prompt_async"))
            .filter_map(|seen| {
                seen.body.as_ref()?["parts"][0]["text"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect()
    };
    let note = |body: serde_json::Value| {
        let router = router.clone();
        let path = path.clone();
        async move {
            let (status, ticket) = send(&router, "PATCH", &path, Some(&body.to_string())).await;
            assert_eq!(status, StatusCode::OK, "{ticket}");
            ticket
        }
    };
    let ask = |worker: &'static str| {
        note(serde_json::json!({
            "note": "Reuse the found ticket or open a new one?",
            "note_kind": "feedback_needed",
            "actor": {"role": "ai", "id": worker}
        }))
    };

    // The project's older push-capable session (its primary), then the planner's.
    let (_, port, _) = launch_in(&router, "fake-push", "primary-1", Some(&root)).await;
    let primary = fake_opencode(port.parse().unwrap());
    let (_, port, _) = launch_in(&router, "fake-push", "asker-1", Some(&root)).await;
    let asker = fake_opencode(port.parse().unwrap());

    // The AI asks on the Not Started issue; its comment records it as the author.
    let asked = ask("fake-push-asker-1").await;
    assert_eq!(asked["status"], "not_started", "{asked}");
    assert!(asked.get("feedback_delivery").is_none(), "{asked}");
    let request = asked["notes"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        request["actor"],
        serde_json::json!({"role": "ai", "id": "fake-push-asker-1"}),
        "{request}"
    );
    assert!(
        issue.comments.lock().unwrap()[0]["body"]
            .as_str()
            .unwrap()
            .contains("<!-- hotsheet-note-actor:ai:")
    );

    // A person answers: only the AI that asked is told.
    let answered = note(serde_json::json!({
        "note": "Reuse it.", "actor": {"role": "human"}, "response_to": request["id"]
    }))
    .await;
    assert_eq!(
        answered["feedback_delivery"]["status"], "sent",
        "{answered}"
    );
    assert_eq!(
        answered["feedback_delivery"]["connection_id"], "asker-1",
        "{answered}"
    );
    let told = prompts(&asker);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("Hot Sheet notice: a person answered FEEDBACK NEEDED on"),
        "{told:?}"
    );
    assert!(prompts(&primary).is_empty(), "the primary is not told");

    // A plain note after the answer names no question: nobody is told.
    let plain = note(serde_json::json!({"note": "Thanks.", "actor": {"role": "human"}})).await;
    assert!(plain.get("feedback_delivery").is_none(), "{plain}");

    // It asks again and its session ends: nothing is sent, and no other session is told.
    ask("fake-push-asker-1").await;
    let (status, _) = send(&router, "DELETE", "/terminals/asker-1", None).await;
    assert!(status.is_success());
    let unheard =
        note(serde_json::json!({"note": "Open a new one.", "actor": {"role": "human"}})).await;
    assert!(unheard.get("feedback_delivery").is_none(), "{unheard}");
    assert_eq!(prompts(&asker).len(), 1);
    assert!(prompts(&primary).is_empty());

    // Started: with no claim, the AI that asked is preferred over the older primary.
    issue.labels.lock().unwrap().push("status:started".into());
    let (_, port, _) = launch_in(&router, "fake-push", "asker-2", Some(&root)).await;
    let second = fake_opencode(port.parse().unwrap());
    let asked = ask("fake-push-asker-2").await;
    assert_eq!(asked["status"], "started", "{asked}");
    let request = asked["notes"].as_array().unwrap().last().unwrap().clone();
    let answered = note(serde_json::json!({
        "note": "Open a new one.", "actor": {"role": "human"}, "response_to": request["id"]
    }))
    .await;
    assert_eq!(
        answered["feedback_delivery"]["connection_id"], "asker-2",
        "{answered}"
    );
    assert_eq!(prompts(&second).len(), 1);
    assert!(prompts(&primary).is_empty());
    for id in ["primary-1", "asker-2"] {
        let _ = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}

/// A synthetic Started Jira issue `ENG-9`: issue reads, a comment list that grows with
/// each POST, an empty changelog, and the issue properties that hold advisory claims.
#[derive(Default)]
struct JiraAdvisoryIssue {
    comments: Mutex<Vec<serde_json::Value>>,
    properties: Mutex<std::collections::BTreeMap<String, serde_json::Value>>,
}

impl hotsheet_extsync::GitHubTransport for JiraAdvisoryIssue {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&serde_json::Value>,
    ) -> Result<hotsheet_extsync::HttpResponse, String> {
        let path = url.split('?').next().unwrap_or(url);
        let ok = |status: u16, body: serde_json::Value| hotsheet_extsync::HttpResponse {
            status,
            // Advisory claims read provider time from the Date header.
            headers: std::collections::HashMap::from([(
                "date".into(),
                time::OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc2822)
                    .unwrap(),
            )]),
            body: body.to_string(),
        };
        let issue = "/rest/api/3/issue/ENG-9";
        let Some(rest) = path.split(issue).nth(1) else {
            return Ok(ok(404, serde_json::json!({"errorMessages": ["Not Found"]})));
        };
        Ok(match (method, rest) {
            ("GET", "") => ok(
                200,
                serde_json::json!({"key": "ENG-9", "fields": {
                    "summary": "Synthetic advisory routing issue",
                    "description": null,
                    "status": {"statusCategory": {"key": "indeterminate"}},
                    "issuetype": {"name": "Task"}, "priority": {"name": "Medium"},
                    "labels": [], "created": "2026-11-03T00:00:00Z",
                    "updated": "2026-11-03T00:01:00Z", "resolutiondate": null
                }}),
            ),
            // The note route's field write; this issue's fields never change.
            ("PUT", "") => ok(204, serde_json::Value::Null),
            ("GET", "/changelog") => ok(200, serde_json::json!({"values": [], "isLast": true})),
            ("POST", "/comment") => {
                let mut comments = self.comments.lock().unwrap();
                let created = format!("2026-11-03T00:{:02}:00.000+0000", comments.len() + 2);
                let comment = serde_json::json!({
                    "id": (comments.len() + 1).to_string(),
                    "body": body.map_or(serde_json::Value::Null, |body| body["body"].clone()),
                    "created": created, "updated": created,
                });
                comments.push(comment.clone());
                ok(201, comment)
            }
            ("GET", "/comment") => {
                let comments = self.comments.lock().unwrap().clone();
                ok(
                    200,
                    serde_json::json!({"total": comments.len(), "comments": comments}),
                )
            }
            ("GET", "/properties") => ok(
                200,
                serde_json::json!({"keys": self.properties.lock().unwrap().keys()
                    .map(|key| serde_json::json!({"key": key})).collect::<Vec<_>>()}),
            ),
            (method, property) if property.starts_with("/properties/") => {
                let key = property.trim_start_matches("/properties/").to_string();
                let mut properties = self.properties.lock().unwrap();
                match method {
                    "PUT" => {
                        properties.insert(key, body.cloned().unwrap_or_default());
                        ok(204, serde_json::Value::Null)
                    }
                    "DELETE" => ok(
                        if properties.remove(&key).is_some() {
                            204
                        } else {
                            404
                        },
                        serde_json::Value::Null,
                    ),
                    _ => match properties.get(&key) {
                        Some(value) => ok(200, serde_json::json!({"key": key, "value": value})),
                        None => ok(404, serde_json::json!({"errorMessages": ["Not Found"]})),
                    },
                }
            }
            _ => ok(404, serde_json::json!({"errorMessages": ["Not Found"]})),
        })
    }
}

/// HS2-NJESSY: through the real checkout write route and real push sessions, a human note
/// on a Started Jira ticket reaches the session named by a single remote-verified advisory
/// claim over the project's older primary. A conflicting second claim, or a provisional
/// claim the provider has not confirmed, is not safe to route by, so the note falls back to
/// the primary terminal (HS2-DB2FQ2), never to the claimed session. Synthetic issue,
/// claims, notes and fake tools only.
#[tokio::test]
async fn hs2_njessy_jira_advisory_claim_selects_the_notified_session() {
    use hotsheet_ticketing::TicketProvider as _;
    use hotsheet_ticketing::advisory_claim::{AdvisoryClaimEvent, AdvisoryClaimEventKind};

    let issue = Arc::new(JiraAdvisoryIssue::default());
    let jira = Arc::new(hotsheet_extsync::JiraProvider::new(
        hotsheet_extsync::JiraConfig {
            connection_id: "jira-eng".into(),
            project_key: "ENG".into(),
            base_url: "https://jira.test".into(),
            email: "synthetic@example.test".into(),
            api_root: None,
            token: "fixture".into(),
            default: false,
            up_next_label: "up-next".into(),
            group_labels: false,
        },
        issue.clone(),
    ));
    let ProviderCheckout {
        router,
        root,
        checkout,
        _dirs,
    } = provider_checkout_of("jira", "jira-eng", "ENG", jira.clone());
    let path = format!("/checkouts/{checkout}/tickets/jira-eng:ENG-9");
    let prompts = |seen: &Arc<Mutex<Vec<Seen>>>| -> usize {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.route.ends_with("/prompt_async"))
            .count()
    };
    let human_note = |text: &'static str| {
        let router = router.clone();
        let path = path.clone();
        async move {
            let body = serde_json::json!({"note": text, "actor": {"role": "human"}});
            let (status, ticket) = send(&router, "PATCH", &path, Some(&body.to_string())).await;
            assert_eq!(status, StatusCode::OK, "{ticket}");
            assert_eq!(ticket["status"], "started", "{ticket}");
            assert_eq!(ticket["feedback_delivery"]["status"], "sent", "{ticket}");
            ticket["feedback_delivery"]["connection_id"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let claim = |worker: &str, suffix: &str| {
        let now_ms = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        AdvisoryClaimEvent {
            ticket: hotsheet_ticketing::TicketRef {
                connection_id: "jira-eng".into(),
                native_id: "ENG-9".into(),
            },
            worker: worker.into(),
            operation_id: format!("v2:{now_ms:013}:{suffix}"),
            provider_order: 0,
            kind: AdvisoryClaimEventKind::Claim {
                expires_unix_ms: now_ms + 30 * 60_000,
            },
        }
    };
    let now_ms = || time::OffsetDateTime::now_utc().unix_timestamp() * 1000;

    // The project's older primary, then the session the claim will name.
    let (_, port, _) = launch_in(&router, "fake-push", "primary-1", Some(&root)).await;
    let primary = fake_opencode(port.parse().unwrap());
    let (_, port, _) = launch_in(&router, "fake-push", "claimed-1", Some(&root)).await;
    let claimed = fake_opencode(port.parse().unwrap());

    // One remote-verified claim: the claimed session is told, not the primary.
    jira.append_advisory_claim_event(
        "ENG-9",
        &claim("fake-push-claimed-1", "00000000000000a1"),
        now_ms(),
        60_000,
    )
    .unwrap();
    assert_eq!(human_note("Use the narrower fix.").await, "claimed-1");
    assert_eq!((prompts(&claimed), prompts(&primary)), (1, 0));

    // Another process claimed concurrently (each write saw no live claim), so the issue now
    // holds two markers. Nobody is selected by claim, so the primary is.
    let first = std::mem::take(&mut *issue.properties.lock().unwrap());
    jira.append_advisory_claim_event(
        "ENG-9",
        &claim("fake-push-other", "00000000000000b2"),
        now_ms(),
        60_000,
    )
    .unwrap();
    issue.properties.lock().unwrap().extend(first);
    let projection = jira.advisory_claims("ENG-9", now_ms(), 60_000).unwrap();
    assert!(projection.conflicted, "{projection:?}");
    assert_eq!(human_note("Wait for review first.").await, "primary-1");
    assert_eq!((prompts(&claimed), prompts(&primary)), (1, 1));

    // A provisional claim the provider has not confirmed is not safe to route by either.
    issue.properties.lock().unwrap().clear();
    let provisional = serde_json::json!({
        "worker": "fake-push-claimed-1",
        "operation_id": claim("fake-push-claimed-1", "00000000000000c3").operation_id,
        "kind": {"type": "claim", "expires_unix_ms": now_ms() + 30 * 60_000},
        "provisional": true,
    });
    let (status, admitted) = send(
        &router,
        "POST",
        &format!("/checkouts/{checkout}/providers/jira-eng/tickets/ENG-9/advisory-claim"),
        Some(&provisional.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admitted}");
    assert_eq!(admitted["provisional"], true, "{admitted}");
    assert_eq!(human_note("Ship it after the gate.").await, "primary-1");
    assert_eq!((prompts(&claimed), prompts(&primary)), (1, 2));

    for id in ["primary-1", "claimed-1"] {
        let _ = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}

/// Closes the live issue when the test ends, passed or not.
struct CloseLiveIssue(Arc<hotsheet_extsync::GitHubProvider>, String);

impl Drop for CloseLiveIssue {
    fn drop(&mut self) {
        use hotsheet_ticketing::TicketProvider as _;
        if let Err(error) = self.0.close(
            &self.1,
            live_now(),
            hotsheet_model::CloseReason::Completed,
            None,
        ) {
            eprintln!("left live issue {} open: {error:?}", self.1);
        }
    }
}

fn live_now() -> hotsheet_model::Timestamp {
    hotsheet_model::Timestamp::new(
        time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap(),
    )
}

/// HS2-533PP8: the HS2-Z3SBRQ route above on a live GitHub repository. The AI's question
/// is written as a real issue comment carrying its author, and the person's answer
/// through the checkout route is read back from GitHub and reaches only the asking AI's
/// session: on a Not Started issue never the older primary, a plain note afterwards
/// reaches nobody, and on a Started issue the asker is preferred over the primary.
/// Synthetic issue and notes; the issue is closed afterwards.
#[tokio::test]
#[ignore = "writes the live GitHub test repository; set HOTSHEET_GITHUB_LIVE_REPO, HOTSHEET_GITHUB_LIVE_TOKEN and HOTSHEET_GITHUB_LIVE_WRITE=1"]
async fn hs2_533pp8_a_live_github_answer_reaches_the_ai_that_asked() {
    use hotsheet_ticketing::TicketProvider as _;
    assert_eq!(
        std::env::var("HOTSHEET_GITHUB_LIVE_WRITE").as_deref(),
        Ok("1"),
        "write access to the live test repository must be opted into"
    );
    let repo = std::env::var("HOTSHEET_GITHUB_LIVE_REPO").expect("HOTSHEET_GITHUB_LIVE_REPO");
    let token = hotsheet_extsync::live_credentials::live_token("HOTSHEET_GITHUB_LIVE_TOKEN");
    let config = hotsheet_extsync::GitHubConfig::new("github-live", repo.clone(), token);
    let live = Arc::new(hotsheet_extsync::GitHubProvider::live(config.clone()));
    let created = live
        .create(
            hotsheet_ticketing::MutationContext {
                now: live_now(),
                generated_id: hotsheet_model::Ulid::new(),
            },
            hotsheet_ticketing::ProviderDraft {
                group: None,
                title: format!("Hot Sheet answer routing live test {}", hotsheet_model::Ulid::new()),
                category: "test".into(),
                priority: hotsheet_model::Priority::Default,
                status: hotsheet_model::Status::NotStarted,
                details: "Created by an opt-in Hot Sheet live validation (HS2-533PP8); synthetic content; closed automatically.".into(),
                tags: vec![],
                up_next: false,
                blocked_by: vec![],
                transfer: None,
                created_by: None,
                due_on: None,
                milestone: None,
            },
        )
        .unwrap();
    let _close = CloseLiveIssue(live.clone(), created.native_id.clone());
    eprintln!("github: issue {}", created.native_id);
    let ProviderCheckout {
        router,
        root,
        checkout,
        _dirs,
    } = provider_checkout(
        "github-live",
        &repo,
        Arc::new(hotsheet_extsync::GitHubProvider::live(config)),
    );
    let path = format!(
        "/checkouts/{checkout}/tickets/github-live:{}",
        created.native_id
    );
    let prompts = |seen: &Arc<Mutex<Vec<Seen>>>| -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.route.ends_with("/prompt_async"))
            .filter_map(|seen| {
                seen.body.as_ref()?["parts"][0]["text"]
                    .as_str()
                    .map(str::to_owned)
            })
            .collect()
    };
    let note = |body: serde_json::Value| {
        let router = router.clone();
        let path = path.clone();
        async move {
            // GitHub orders comments by second-granularity timestamps.
            tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
            let (status, ticket) = send(&router, "PATCH", &path, Some(&body.to_string())).await;
            assert_eq!(status, StatusCode::OK, "{ticket}");
            ticket
        }
    };
    let ask = |worker: &'static str| {
        note(serde_json::json!({
            "note": "Synthetic question: reuse the found ticket or open a new one?",
            "note_kind": "feedback_needed",
            "actor": {"role": "ai", "id": worker}
        }))
    };

    let (_, port, _) = launch_in(&router, "fake-push", "primary-1", Some(&root)).await;
    let primary = fake_opencode(port.parse().unwrap());
    let (_, port, _) = launch_in(&router, "fake-push", "asker-1", Some(&root)).await;
    let asker = fake_opencode(port.parse().unwrap());

    let asked = ask("fake-push-asker-1").await;
    assert_eq!(asked["status"], "not_started", "{asked}");
    let request = asked["notes"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        request["actor"],
        serde_json::json!({"role": "ai", "id": "fake-push-asker-1"}),
        "{request}"
    );
    // A fresh read from GitHub, outside the server, sees the same author.
    let fresh = live.get(&created.native_id).unwrap();
    let stored = fresh
        .notes
        .iter()
        .find(|note| request["id"] == note.id.as_str())
        .unwrap();
    assert_eq!(
        stored.actor.as_ref().and_then(|actor| actor.id.as_deref()),
        Some("fake-push-asker-1")
    );

    let answered = note(serde_json::json!({
        "note": "Reuse it.", "actor": {"role": "human"}, "response_to": request["id"]
    }))
    .await;
    assert_eq!(
        answered["feedback_delivery"]["status"], "sent",
        "{answered}"
    );
    assert_eq!(
        answered["feedback_delivery"]["connection_id"], "asker-1",
        "{answered}"
    );
    let told = prompts(&asker);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].starts_with("Hot Sheet notice: a person answered FEEDBACK NEEDED on"),
        "{told:?}"
    );
    assert!(prompts(&primary).is_empty(), "the primary is not told");
    let answer = answered["notes"].as_array().unwrap().last().unwrap();
    assert_ne!(answer["actor"]["role"], "ai", "{answer}");

    let plain = note(serde_json::json!({"note": "Thanks.", "actor": {"role": "human"}})).await;
    assert!(plain.get("feedback_delivery").is_none(), "{plain}");
    assert_eq!(prompts(&asker).len(), 1);

    // Started: the AI that asked is preferred over the older primary.
    let started = note(serde_json::json!({"status": "started"})).await;
    assert_eq!(started["status"], "started", "{started}");
    let (_, port, _) = launch_in(&router, "fake-push", "asker-2", Some(&root)).await;
    let second = fake_opencode(port.parse().unwrap());
    let asked = ask("fake-push-asker-2").await;
    let request = asked["notes"].as_array().unwrap().last().unwrap().clone();
    let answered = note(serde_json::json!({
        "note": "Open a new one.", "actor": {"role": "human"}, "response_to": request["id"]
    }))
    .await;
    assert_eq!(
        answered["feedback_delivery"]["connection_id"], "asker-2",
        "{answered}"
    );
    assert_eq!(prompts(&second).len(), 1);
    assert!(prompts(&primary).is_empty());
    for id in ["primary-1", "asker-1", "asker-2"] {
        let _ = send(&router, "DELETE", &format!("/terminals/{id}"), None).await;
    }
}
