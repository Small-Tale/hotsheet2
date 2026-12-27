//! HS2-7NSYRN: "Continue with <next>" on a terminal's limit halt seeds the new terminal with
//! the halted session's transcript. A real server reads the halted terminal's own session
//! record (a Claude transcript its hooks named, or a Codex rollout under the reported
//! `CODEX_HOME`), frames the newest turns as context only, and delivers them through the new
//! terminal's session-push `message` adapter (a loopback fake of OpenCode's API here) once a
//! readiness event arrives. A tool without a record, or a new tool that cannot take messages,
//! opens unseeded, and the reply says why. Synthetic fixtures only.

#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "synthetic-continue-seed";
const CODEX_SESSION: &str = "00000000-0000-7000-8000-0000000007e1";

fn ai_drive_fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hotsheet-ai-drive/tests/fixtures")
        .join(path)
}

async fn send(router: &axum::Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET);
    let body = if body.is_null() {
        Body::empty()
    } else {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    };
    let response = router
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn write_plugin(root: &Path, id: &str, extra: &str) {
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
args = ["--print-template", "wired:{{arg:1}}:{{arg:2}}:end", "--hold-ms", "30000", "--"]
{extra}"#,
            program = fixture_program::path(),
        ),
    )
    .unwrap();
}

struct Fixture {
    _dirs: Vec<tempfile::TempDir>,
    dir: PathBuf,
    router: axum::Router,
    state: AppState,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let dir = hotsheet_sync::paths::canonicalize(root.path()).unwrap();
    let store = FsStore::init_git(dir.join("store.hs2"), &StoreMetadata::new("HS")).unwrap();
    let plugins = dir.join("plugins");
    std::fs::create_dir(&plugins).unwrap();
    write_plugin(
        &plugins,
        "fake-push",
        r#"
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
"#,
    );
    write_plugin(&plugins, "fake-nopush", "");
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.join("machine-home"))
        .with_default_codex_home(dir.join("no-codex-home"))
        .with_transcript_stream(hotsheet_jobs::watch::InProcessStream::default())
        .with_plugin_dirs(vec![plugins]);
    Fixture {
        _dirs: vec![root],
        dir,
        router: app(state.clone()),
        state,
    }
}

/// A plain terminal whose Claude session's hooks named the synthetic usage transcript.
async fn claude_source(fixture: &Fixture, id: &str) {
    let project = fixture.dir.join("claude/projects/seed-project");
    std::fs::create_dir_all(&project).unwrap();
    let transcript = project.join("k6-session.jsonl");
    std::fs::copy(
        ai_drive_fixture("usage/claude/projects/k6-project/k6-session.jsonl"),
        &transcript,
    )
    .unwrap();
    let router = &fixture.router;
    let (status, body) = send(
        router,
        "POST",
        "/terminals",
        json!({"command": fixture_program::path(), "args": ["--hold-ms", "30000"], "id": id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(
        router,
        "POST",
        &format!("/terminals/{id}/ai-connection"),
        json!({"agent": "claude", "session_id": "k6-session"}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = send(
        router,
        "POST",
        &format!("/terminals/{id}/claude-turn"),
        json!({"event": "start", "session_id": "k6-session", "transcript_path": transcript}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// A plain terminal whose Codex session's rollout watch a server persisted before a restart.
async fn codex_source(fixture: &Fixture, id: &str) {
    let home = fixture.dir.join("codex-home");
    let day = home.join("sessions/2026/12/20");
    std::fs::create_dir_all(&day).unwrap();
    let name = format!("rollout-2026-12-20T11-00-00-{CODEX_SESSION}.jsonl");
    std::fs::copy(
        ai_drive_fixture("conversation/codex/sessions/2026/12/20").join(&name),
        day.join(&name),
    )
    .unwrap();
    let (status, body) = send(
        &fixture.router,
        "POST",
        "/terminals",
        json!({"command": fixture_program::path(), "args": ["--hold-ms", "30000"], "id": id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let watches = fixture.state.machine_home().join("codex-usage");
    std::fs::create_dir_all(&watches).unwrap();
    std::fs::write(
        watches.join(format!("{id}.json")),
        json!({
            "terminal": id, "session_id": CODEX_SESSION,
            "codex_home": home, "reported_at": "2026-12-20T11:00:00Z",
        })
        .to_string(),
    )
    .unwrap();
    hotsheet_server::resume_codex_session_watches(&fixture.state, &[id.to_owned()]);
}

/// Open `tool` in terminal `id`, continuing from `source`; the reply's `seed`.
async fn continue_into(fixture: &Fixture, tool: &str, id: &str, source: &str) -> Value {
    let (status, body) = send(
        &fixture.router,
        "POST",
        "/terminals",
        json!({"connect": tool, "id": id, "continue_from": source}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], id);
    body["seed"].clone()
}

/// The port the fake TUI in terminal `id` was launched with.
async fn wired_port(router: &axum::Router, id: &str) -> u16 {
    for _ in 0..250 {
        let (_, terminal) = send(router, "GET", &format!("/terminals/{id}"), Value::Null).await;
        let scrollback = terminal["scrollback"]
            .as_str()
            .unwrap_or_default()
            .replace(['\r', '\n'], "");
        if let Some(start) = scrollback.find("wired:")
            && let Some(end) = scrollback[start..].find(":end")
        {
            let fields: Vec<&str> = scrollback[start + 6..start + end].split(':').collect();
            return fields[1].parse().unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the fake TUI never printed its wiring");
}

/// A loopback fake of OpenCode's session API on `port`; every prompt body it received.
fn fake_opencode(port: u16) -> Arc<Mutex<Vec<Value>>> {
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let record = prompts.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let mut parts = line.split_whitespace();
            let route = format!(
                "{} {}",
                parts.next().unwrap_or_default(),
                parts
                    .next()
                    .unwrap_or_default()
                    .split('?')
                    .next()
                    .unwrap_or_default()
            );
            let mut length = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut raw = vec![0; length];
            reader.read_exact(&mut raw).unwrap();
            let (status, payload) = match route.as_str() {
                "GET /session" => (200, "[]".to_string()),
                "POST /session" => (200, r#"{"id":"ses_seed","directory":"/x"}"#.to_string()),
                "POST /session/ses_seed/prompt_async" => {
                    record
                        .lock()
                        .unwrap()
                        .push(serde_json::from_slice(&raw).unwrap());
                    (204, String::new())
                }
                _ => (200, "true".to_string()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
        }
    });
    prompts
}

fn prompt_text(body: &Value) -> String {
    body["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_7nsyrn_a_claude_halt_seeds_the_next_session_through_its_message_adapter() {
    let fixture = fixture();
    claude_source(&fixture, "halted-claude").await;
    let seed = continue_into(&fixture, "fake-push", "next-session", "halted-claude").await;
    assert_eq!(
        seed,
        json!({"status": "seeded", "source_tool": "claude", "turns": 4, "omitted_turns": 0}),
    );
    // The fake session listens only once its port is known; its first readiness event (the
    // tool's hook reporting in) delivers the held seed.
    let prompts = fake_opencode(wired_port(&fixture.router, "next-session").await);
    let (status, body) = send(
        &fixture.router,
        "POST",
        "/terminals/next-session/ai-connection",
        json!({"agent": "fake-push", "session_id": "ses_seed"}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let text = loop {
        if let Some(body) = prompts.lock().unwrap().first() {
            break prompt_text(body);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the seed never arrived"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert!(
        text.starts_with(
            "Here is a transcript of my earlier session with Claude, provided for context only."
        ),
        "{text}"
    );
    assert!(text.contains("**Me:**\nsynthetic prompt one"), "{text}");
    assert!(text.contains("**Me:**\nsynthetic prompt two"), "{text}");
    assert!(
        !text.contains("toolu_k6"),
        "no tool result is seeded: {text}"
    );
    assert!(!text.contains("left out"), "{text}");
    // Another readiness event never sends it twice.
    send(
        &fixture.router,
        "POST",
        "/terminals/next-session/ai-connection",
        json!({"agent": "fake-push", "session_id": "ses_seed"}),
    )
    .await;
    assert_eq!(prompts.lock().unwrap().len(), 1);
    for id in ["next-session", "halted-claude"] {
        send(
            &fixture.router,
            "DELETE",
            &format!("/terminals/{id}"),
            Value::Null,
        )
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_7nsyrn_a_codex_rollout_seeds_and_unseeded_continues_say_why() {
    let fixture = fixture();
    codex_source(&fixture, "halted-codex").await;
    let seed = continue_into(&fixture, "fake-push", "next-codex", "halted-codex").await;
    assert_eq!(
        seed,
        json!({"status": "seeded", "source_tool": "codex", "turns": 3, "omitted_turns": 0}),
    );
    // A new tool without a session-push mechanism cannot take the transcript.
    let seed = continue_into(&fixture, "fake-nopush", "next-nopush", "halted-codex").await;
    assert_eq!(
        seed,
        json!({
            "status": "unseeded", "source_tool": "codex", "turns": 0, "omitted_turns": 0,
            "reason": "target_cannot_receive",
        }),
    );
    // A terminal whose tool reported no session record opens the shell unseeded.
    let seed = continue_into(&fixture, "fake-push", "next-unknown", "no-such-terminal").await;
    assert_eq!(
        seed,
        json!({
            "status": "unseeded", "turns": 0, "omitted_turns": 0,
            "reason": "no_session_record",
        }),
    );
    // A plain launch carries no seed.
    let (status, body) = send(
        &fixture.router,
        "POST",
        "/terminals",
        json!({"connect": "fake-nopush", "id": "plain"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("seed").is_none(), "{body}");
    for id in [
        "next-codex",
        "next-nopush",
        "next-unknown",
        "plain",
        "halted-codex",
    ] {
        send(
            &fixture.router,
            "DELETE",
            &format!("/terminals/{id}"),
            Value::Null,
        )
        .await;
    }
}
