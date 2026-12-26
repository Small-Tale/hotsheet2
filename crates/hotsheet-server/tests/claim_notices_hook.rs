//! HS2-23G0Z8: a busy AI session that lost its claim is told at its next tool call. The real
//! `hotsheet-cli permission-hook` process reads the terminal worker's pending losses from a real
//! server socket and prints them as `PreToolUse` model context, never a decision: Claude through
//! its existing `claude-activity` report, Codex through `claim-notices`. Only the session
//! connected to the losing terminal reads them, once; a subagent's tool call, another terminal
//! or another session reads nothing and consumes nothing. Synthetic conflict records only.

use std::io::Write;
use std::process::{Command, Stdio};

use hotsheet_model::Ulid;
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

const SECRET: &str = "synthetic-secret";

fn request(base: &str, path: &str, body: Value) -> (u16, Value) {
    let mut response = hotsheet_http::run(
        &hotsheet_http::build(hotsheet_http::config().http_status_as_error(false)),
        "POST",
        &format!("{base}{path}"),
        &[
            ("x-hotsheet-secret", SECRET),
            ("content-type", "application/json"),
        ],
        Some(body.to_string().as_bytes()),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn conflict(slug: &str, worker: &str) -> Value {
    json!({
        "ticket": Ulid::new().to_string(),
        "slug": slug,
        "worker": worker,
        "holder": "synthetic-holder",
        "detected_at": "2026-12-25T00:00:00Z",
    })
}

/// Run the hook binary as `agent`'s hook in Hot Sheet terminal `terminal`; its stdout.
fn hook(home: &std::path::Path, base: &str, agent: &str, terminal: &str, input: &Value) -> String {
    let mut child = Command::new(workspace_bin::path("hotsheet-cli"))
        .args(["permission-hook", "--agent", agent])
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_SERVER", base)
        .env("HOTSHEET_SECRET", SECRET)
        .env("HOTSHEET_TERMINAL_ID", terminal)
        .env_remove("HOTSHEET_CLAUDE_PRETOOLUSE")
        .env_remove("HOTSHEET_CLAUDE_HEADLESS_AUTO")
        .env_remove("HOTSHEET_PROJECT")
        .env_remove("HOTSHEET_AGENT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn tool_call(session: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "session_id": session,
        "tool_name": "Bash",
        "tool_input": {"command": "cargo test"},
    })
}

fn pending_slugs(records: &std::path::Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(records) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<Value>>(&text)
        .unwrap()
        .iter()
        .map(|record| record["slug"].as_str().unwrap().to_owned())
        .collect()
}

/// The context a hook printed, after checking it decides nothing.
fn context(stdout: &str) -> String {
    let output: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|error| {
        panic!("not hook JSON ({error}): {stdout:?}");
    });
    let specific = &output["hookSpecificOutput"];
    assert_eq!(specific["hookEventName"], "PreToolUse", "{output}");
    for key in [
        "permissionDecision",
        "permissionDecisionReason",
        "updatedInput",
    ] {
        assert!(specific.get(key).is_none(), "{key} in {output}");
    }
    specific["additionalContext"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn hs2_23g0z8_the_losing_session_reads_its_loss_at_the_next_tool_call() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let store = dir.path().join("store");
    FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(FsStore::open(&store).unwrap(), SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_machine_home(home.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let records = store.join(".git/hotsheet-claim-conflicts.json");

    tokio::task::spawn_blocking(move || {
        // Three command terminals: each one's worker is `terminal-<id>`.
        for (id, agent, session) in [
            ("claude-t", "claude", "s-claude"),
            ("codex-t", "codex", "s-codex"),
            ("other-t", "claude", "s-other"),
        ] {
            let (status, opened) =
                request(&base, "/terminals", json!({"command": "cat", "id": id}));
            assert_eq!(status, 200, "{opened}");
            let (status, connected) = request(
                &base,
                &format!("/terminals/{id}/ai-connection"),
                json!({"agent": agent, "session_id": session}),
            );
            assert_eq!(status, 204, "{connected}");
        }
        std::fs::write(
            &records,
            json!([
                conflict("HS-CLAUDE", "terminal-claude-t"),
                conflict("HS-CODEX", "terminal-codex-t"),
            ])
            .to_string(),
        )
        .unwrap();

        // Another terminal's session, a subagent's tool call, or a question: nothing read.
        assert_eq!(
            hook(&home, &base, "claude", "other-t", &tool_call("s-other")),
            ""
        );
        let mut subagent = tool_call("s-claude");
        subagent["agent_id"] = json!("agent-1");
        assert_eq!(hook(&home, &base, "claude", "claude-t", &subagent), "");
        assert_eq!(
            hook(&home, &base, "claude", "claude-t", &tool_call("s-stale")),
            "",
            "an earlier session in the terminal is refused"
        );
        assert_eq!(pending_slugs(&records), ["HS-CLAUDE", "HS-CODEX"]);

        // The losing Claude session's next tool call reads its loss, once.
        let started = std::time::Instant::now();
        let told = context(&hook(
            &home,
            &base,
            "claude",
            "claude-t",
            &tool_call("s-claude"),
        ));
        let elapsed = started.elapsed();
        assert!(
            told.contains("your claim on HS-CLAUDE was lost")
                && told.contains("synthetic-holder")
                && told.contains("Stop work on HS-CLAUDE now"),
            "{told}"
        );
        assert!(!told.contains("terminal-claude-t"), "no worker id: {told}");
        assert!(
            elapsed < std::time::Duration::from_secs(30),
            "one bounded request: {elapsed:?}"
        );
        assert_eq!(pending_slugs(&records), ["HS-CODEX"], "acknowledged");
        assert_eq!(
            hook(&home, &base, "claude", "claude-t", &tool_call("s-claude")),
            "",
            "told once"
        );

        // Codex: the wrong session is refused and consumes nothing; the right one reads it.
        assert_eq!(
            hook(&home, &base, "codex", "codex-t", &tool_call("s-claude")),
            ""
        );
        assert_eq!(pending_slugs(&records), ["HS-CODEX"]);
        let told = context(&hook(
            &home,
            &base,
            "codex",
            "codex-t",
            &tool_call("s-codex"),
        ));
        assert!(told.contains("your claim on HS-CODEX was lost"), "{told}");
        assert!(pending_slugs(&records).is_empty());
        assert_eq!(
            hook(&home, &base, "codex", "codex-t", &tool_call("s-codex")),
            ""
        );

        // Empty, then refill: a later loss is read at the following tool call.
        std::fs::write(
            &records,
            json!([conflict("HS-LATER", "terminal-claude-t")]).to_string(),
        )
        .unwrap();
        let told = context(&hook(
            &home,
            &base,
            "claude",
            "claude-t",
            &tool_call("s-claude"),
        ));
        assert!(told.contains("HS-LATER"), "{told}");

        // An older hook that does not ask still gets 204 and consumes nothing.
        std::fs::write(
            &records,
            json!([conflict("HS-OLD", "terminal-claude-t")]).to_string(),
        )
        .unwrap();
        let (status, _) = request(
            &base,
            "/terminals/claude-t/claude-activity",
            json!({"session_id": "s-claude", "hook": tool_call("s-claude")}),
        );
        assert_eq!(status, 204);
        assert_eq!(pending_slugs(&records), ["HS-OLD"]);
        let (status, _) = request(
            &base,
            "/terminals/other-t/claim-notices",
            json!({"agent": "codex", "session_id": "s-other"}),
        );
        assert_eq!(status, 409, "the agent must match the connected session");
        for id in ["claude-t", "codex-t", "other-t"] {
            let _ = hotsheet_http::run(
                &hotsheet_http::build(hotsheet_http::config().http_status_as_error(false)),
                "DELETE",
                &format!("{base}/terminals/{id}"),
                &[("x-hotsheet-secret", SECRET)],
                None,
            );
        }
    })
    .await
    .unwrap();
}
