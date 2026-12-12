#![cfg(unix)] // HS2-2TD7M7: cat and detached Unix socket broker fixtures.

//! Live terminal-attach WebSocket E2E (HS2-XTTTMV): boot a real server, open a `cat`
//! terminal over HTTP, attach over a WebSocket, and prove the stream — the scrollback replays,
//! input the viewer sends is forwarded to the PTY, and `cat`'s echo streams back as output.

use futures_util::{SinkExt, StreamExt};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as WsMessage;

#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

const SECRET: &str = "test-secret";

#[tokio::test]
async fn hs2_s46j0w_git_status_in_sibling_checkout_keeps_terminal_owned_by_launch_directory() {
    let launch = tempfile::tempdir().unwrap();
    let sibling = tempfile::tempdir().unwrap();
    let git = hotsheet_ticketing::git::command_in(sibling.path())
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(git.success());
    let store = FsStore::init(launch.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let base = format!("http://{addr}");
    let launch_path = launch.path().to_string_lossy().into_owned();
    let sibling_path = sibling.path().to_string_lossy().into_owned();
    tokio::task::spawn_blocking(move || {
        let body = serde_json::json!({
            "id": "sibling-git-status",
            "command": "/bin/sh",
            "args": ["-i"],
            "cwd": launch_path,
        });
        let opened = hotsheet_http::agent().post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&body.to_string())
            .unwrap();
        assert_eq!(opened.status(), 200);
        let input = format!(
            "cd '{sibling_path}'\ngit status\nprintf '\\033]7;file://host{sibling_path}\\007'\nprintf 'done-marker\\n'\n"
        );
        hotsheet_http::agent().post(&format!("{base}/terminals/sibling-git-status/input"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&serde_json::json!({ "data": input }).to_string())
            .unwrap();
        for _ in 0..200 {
            let value: serde_json::Value = serde_json::from_str(
                &hotsheet_http::agent().get(&format!("{base}/terminals/sibling-git-status"))
                    .header("x-hotsheet-secret", SECRET)
                    .call()
                    .unwrap()
                    .into_body().read_to_string()
                    .unwrap(),
            )
            .unwrap();
            if value["scrollback"].as_str().unwrap_or_default().contains("done-marker")
                && value["cwd"] == sibling_path
            {
                assert!(value["scrollback"].as_str().unwrap().contains("On branch"));
                assert!(value["alive"].as_bool().unwrap_or(false));
                assert_eq!(value["launch_cwd"], launch_path);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("shell did not complete git status and report the sibling cwd");
    })
    .await
    .unwrap();
}

async fn wait_for_terminal_text(base: String, id: String, needle: &'static str) {
    tokio::task::spawn_blocking(move || {
        for _ in 0..100 {
            let response = hotsheet_http::agent()
                .get(&format!("{base}/terminals/{id}"))
                .header("x-hotsheet-secret", SECRET)
                .call()
                .unwrap();
            let value: serde_json::Value =
                serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
            if value["scrollback"]
                .as_str()
                .unwrap_or_default()
                .contains(needle)
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("terminal never produced readiness marker {needle}");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn fake_agent_permission_round_trip_in_a_terminal_persists_always_rule() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let rules = dir.path().join("permission-rules.json");
    let plugin_root = tempfile::tempdir().unwrap();
    let plugin = plugin_root.path().join("fake-permission");
    std::fs::create_dir(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "Fake permission agent\n").unwrap();
    // A missing hs-fake-agent fails here: run nextest with --workspace, or
    // `cargo build -p hotsheet-terminals --bin hs-fake-agent` into the same target dir.
    let fake_agent = workspace_bin::path("hs-fake-agent");
    // The terminal's readiness windows below must not include the macOS first-launch
    // assessment of a freshly linked fake agent (HS2-W00050, HS2-04D6DW).
    let fake_agent = first_launch::launched(fake_agent, &["--exit", "0"]);
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"
id = "fake-permission"
display_name = "Fake Permission"
product_name = "Fake Permission Agent"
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
program = {fake_agent:?}
args = ["--permission", "Bash", "rm important"]
"#
        ),
    )
    .unwrap();

    hotsheet_aitools::enable_test_permission_vault();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_permission_rules(&rules)
        .with_plugin_dirs(vec![plugin_root.path().to_path_buf()]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    state.set_terminal_server_url(base.clone());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    let output = tokio::task::spawn_blocking(move || {
        let opened = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"connect":"fake-permission","id":"perm-agent"}"#)
            .unwrap();
        assert_eq!(opened.status(), 200);

        let pending_id = loop {
            let value: serde_json::Value = serde_json::from_str(
                &hotsheet_http::agent()
                    .get(&format!("{base}/permissions"))
                    .header("x-hotsheet-secret", SECRET)
                    .call()
                    .unwrap()
                    .into_body()
                    .read_to_string()
                    .unwrap(),
            )
            .unwrap();
            if let Some(id) = value
                .as_array()
                .and_then(|a| a.first())
                .and_then(|p| p["id"].as_u64())
            {
                break id;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let answer = hotsheet_http::agent()
            .post(&format!("{base}/permissions/{pending_id}"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"decision":"allow","scope":"always"}"#)
            .unwrap();
        assert_eq!(answer.status(), 200);

        for _ in 0..100 {
            let value: serde_json::Value = serde_json::from_str(
                &hotsheet_http::agent()
                    .get(&format!("{base}/terminals/perm-agent"))
                    .header("x-hotsheet-secret", SECRET)
                    .call()
                    .unwrap()
                    .into_body()
                    .read_to_string()
                    .unwrap(),
            )
            .unwrap();
            let output = value["scrollback"].as_str().unwrap_or_default().to_string();
            if output.contains("permission:allow") {
                return output;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        String::new()
    })
    .await
    .unwrap();
    assert!(output.contains("permission:allow"), "{output}");
    let saved = std::fs::read_to_string(rules).unwrap();
    assert!(saved.contains("\"version\":4"), "{saved}");
    assert!(saved.contains("\"ciphertext\":"), "{saved}");
    assert!(!saved.contains("rm important"), "{saved}");
}

#[tokio::test]
async fn attach_replays_scrollback_streams_output_and_forwards_input() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    // Open a `cat` terminal over HTTP (blocking ureq off the runtime).
    let base = format!("http://{addr}");
    let id = tokio::task::spawn_blocking(move || {
        let resp = hotsheet_http::agent().post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(
                r#"{"command":"/bin/sh","args":["-c","stty -echo; printf 'DIRECT-READY\\n'; exec cat"]}"#,
            )
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&resp.into_body().read_to_string().unwrap()).unwrap();
        v["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    wait_for_terminal_text(format!("http://{addr}"), id.clone(), "DIRECT-READY").await;

    // Write immediately before attach. The PTY drain can publish this concurrently with the
    // snapshot/subscription handoff; it must land in exactly one side of that boundary.
    let handoff_base = format!("http://{addr}");
    let handoff_id = id.clone();
    tokio::task::spawn_blocking(move || {
        hotsheet_http::agent()
            .post(&format!("{handoff_base}/terminals/{handoff_id}/input"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"data":"direct-handoff-marker\n"}"#)
            .unwrap();
    })
    .await
    .unwrap();

    // Attach over the WebSocket.
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _resp) = tokio_tungstenite::connect_async(url)
        .await
        .expect("ws attach connects");

    // Send a line of input — `cat` (and the PTY echo) will stream it back as output.
    ws.send(WsMessage::Text("hotsheet-echo\n".into()))
        .await
        .unwrap();

    // Read frames until the echo shows up (or time out).
    let mut seen = String::new();
    let saw_echo = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(msg)) = ws.next().await {
            match msg {
                WsMessage::Binary(b) => seen.push_str(&String::from_utf8_lossy(&b)),
                WsMessage::Text(t) => seen.push_str(&t),
                WsMessage::Close(_) => break,
                _ => {}
            }
            if seen.contains("hotsheet-echo") {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(
        saw_echo,
        "the attach stream should carry cat's echo; saw: {seen:?}"
    );
    assert_eq!(
        seen.matches("direct-handoff-marker").count(),
        1,
        "concurrent direct-server handoff must deliver its marker exactly once: {seen:?}"
    );

    // A bad secret is rejected at the upgrade (no stream).
    let bad = format!("ws://{addr}/terminals/{id}/attach?secret=wrong");
    assert!(
        tokio_tungstenite::connect_async(bad).await.is_err(),
        "a wrong secret must be rejected"
    );
}

#[tokio::test]
async fn osc9_terminal_output_reaches_the_scoped_notification_inbox_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    let base = format!("http://{addr}");
    let open_base = base.clone();
    let id = tokio::task::spawn_blocking(move || {
        let response = hotsheet_http::agent()
            .post(&format!("{open_base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"command":"/bin/sh","args":["-c","stty -echo; exec cat"]}"#)
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut first, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let (_second, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    first
        .send(WsMessage::Binary(
            b"\x1b]9;Synthetic job done\x07\n".to_vec().into(),
        ))
        .await
        .unwrap();

    let notices = tokio::task::spawn_blocking(move || {
        for _ in 0..100 {
            let response = hotsheet_http::agent()
                .get(&format!("{base}/notifications"))
                .header("x-hotsheet-secret", SECRET)
                .call()
                .unwrap();
            let value: serde_json::Value =
                serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
            if value.as_array().is_some_and(|items| !items.is_empty()) {
                return value;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("OSC 9 notification was not published");
    })
    .await
    .unwrap();
    let items = notices.as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["message"], "Synthetic job done");
    assert!(
        items[0]["store"]
            .as_str()
            .is_some_and(|store| !store.is_empty())
    );
    assert!(
        items[0]["dedupe_key"]
            .as_str()
            .is_some_and(|key| !key.contains("Synthetic"))
    );
}

#[tokio::test]
async fn bounded_attach_replay_starts_after_a_truncated_ansi_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    // Pin the historical 256 KiB replay; the default now follows the machine's memory.
    let home = dir.path().join("machine-home");
    hotsheet_ticketing::Settings::with_global_home(dir.path(), &home)
        .set(
            "terminal.replay_bytes",
            serde_json::json!(hotsheet_terminals::SCROLLBACK_BYTES),
            hotsheet_ticketing::Scope::Global,
        )
        .unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(&home);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app(state)).await.unwrap();
    });

    let base = format!("http://{addr}");
    let open_base = base.clone();
    let id = tokio::task::spawn_blocking(move || {
        let fill = hotsheet_terminals::SCROLLBACK_BYTES - 2;
        let script = format!(
            "printf 'prefix\\033[38;5;61m'; head -c {fill} /dev/zero | LC_ALL=C tr '\\000' A; sleep 5"
        );
        let body = serde_json::json!({
            "command": "/bin/sh",
            "args": ["-c", script],
        })
        .to_string();
        let response = hotsheet_http::agent().post(&format!("{open_base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&body)
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();

    let wait_base = base.clone();
    let wait_id = id.clone();
    tokio::task::spawn_blocking(move || {
        for _ in 0..200 {
            let response = hotsheet_http::agent()
                .get(&format!("{wait_base}/terminals/{wait_id}"))
                .header("x-hotsheet-secret", SECRET)
                .call()
                .unwrap();
            let value: serde_json::Value =
                serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
            if value["scrollback"].as_str().unwrap_or_default().len()
                >= hotsheet_terminals::SCROLLBACK_BYTES - 2
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("terminal never filled the bounded replay");
    })
    .await
    .unwrap();

    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let WsMessage::Binary(replay) = first else {
        panic!("first attach frame was not the binary replay: {first:?}");
    };
    assert_eq!(replay.len(), hotsheet_terminals::SCROLLBACK_BYTES - 2);
    assert!(
        replay.iter().all(|byte| *byte == b'A'),
        "replay exposed a truncated ANSI parameter prefix: {:?}",
        &replay[..replay.len().min(16)]
    );
}

/// Read the first (replay) frame of a fresh attach, then disconnect.
async fn attach_replay(addr: std::net::SocketAddr, id: &str) -> Vec<u8> {
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let WsMessage::Binary(replay) = first else {
        panic!("first attach frame was not the binary replay: {first:?}");
    };
    let _ = ws.close(None).await;
    replay.to_vec()
}

#[tokio::test]
async fn reconnect_replays_history_sized_from_the_configured_client_limit() {
    // HS2-Y5DYC0: with only the client history configured, the server replay is sized from it,
    // so a reconnect restores about what the client would have kept, and keeps doing so.
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app(state)).await.unwrap();
    });
    let base = format!("http://{addr}");
    let history_lines = 1_500u32;
    let expected = usize::try_from(
        hotsheet_ticketing::terminal_limits::replay_bytes_for_history(history_lines),
    )
    .unwrap();

    let open_base = base.clone();
    let id = tokio::task::spawn_blocking(move || {
        let limits = hotsheet_http::agent().put(&format!("{open_base}/terminal-limits"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&format!(r#"{{"history_lines":{history_lines}}}"#))
            .unwrap();
        let limits: serde_json::Value =
            serde_json::from_str(&limits.into_body().read_to_string().unwrap()).unwrap();
        assert_eq!(
            limits["effective"]["replay_bytes"],
            serde_json::json!(expected)
        );
        // Far more output than the replay holds: numbered ~100-byte lines, then a marker.
        let script = "i=0; while [ $i -lt 9000 ]; do printf 'line %05d %089d\\n' $i 0; i=$((i+1)); done; printf DONE; sleep 30";
        let body = serde_json::json!({ "command": "/bin/sh", "args": ["-c", script] }).to_string();
        let response = hotsheet_http::agent().post(&format!("{open_base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&body)
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    wait_for_terminal_text(base.clone(), id.clone(), "DONE").await;

    let first = attach_replay(addr, &id).await;
    assert!(
        first.len() <= expected && first.len() + 128 > expected,
        "replay of {} bytes is not sized from the {history_lines}-line history ({expected} bytes)",
        first.len()
    );
    assert!(
        first.ends_with(b"DONE"),
        "the replay lost the newest output"
    );
    assert!(
        first.len() > hotsheet_terminals::SCROLLBACK_BYTES,
        "the replay is still capped at the historical 256 KiB"
    );
    let replayed_lines = String::from_utf8_lossy(&first).matches("line ").count();
    assert!(
        replayed_lines >= history_lines as usize,
        "a reconnect restored only {replayed_lines} of the client's {history_lines} lines"
    );

    // A second reconnect replays the same window: a viewer does not consume the buffer.
    let second = attach_replay(addr, &id).await;
    assert_eq!(second, first);
}

#[tokio::test]
async fn empty_attach_replay_is_an_explicit_binary_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app(state)).await.unwrap();
    });

    let base = format!("http://{addr}");
    let id = tokio::task::spawn_blocking(move || {
        let response = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"command":"/bin/sh","args":["-c","sleep 2"]}"#)
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
        value["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();

    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(first, WsMessage::Binary(replay) if replay.is_empty()));
}

/// Boot a server + open a `cat` terminal; returns (tempdir, addr, terminal id).
async fn boot_with_cat() -> (tempfile::TempDir, std::net::SocketAddr, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let id = tokio::task::spawn_blocking(move || {
        let resp = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"command":"cat"}"#)
            .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&resp.into_body().read_to_string().unwrap()).unwrap();
        v["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    (dir, addr, id)
}

#[tokio::test]
async fn a_size_claim_resizes_the_pty_and_broadcasts_the_decision() {
    let (_d, addr, id) = boot_with_cat().await;
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();

    // A focused viewport claims 100x40 (the terminal spawned at 80x24). The server feeds the
    // arbiter, resizes the PTY, and broadcasts the decision back as a Text control frame.
    ws.send(WsMessage::Text(
        r#"{"resize":{"viewer_id":"v1","cols":100,"rows":40,"focus":true}}"#.into(),
    ))
    .await
    .unwrap();

    // The attach reports the spawn size first (HS2-7Y1BQ2), then the claim's decision.
    assert_eq!(
        next_size_frame(&mut ws).await,
        Some((80, 24, String::new()))
    );
    assert_eq!(
        next_size_frame(&mut ws).await,
        Some((100, 40, "v1".to_string())),
        "the size claim should resize the PTY and broadcast {{pty_size, driven_by}}"
    );
}

type TestWs =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The next `{pty_size, driven_by}` frame as (cols, rows, driver or ""), skipping output.
async fn next_size_frame(ws: &mut TestWs) -> Option<(u64, u64, String)> {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(msg)) = ws.next().await {
            if let WsMessage::Text(t) = msg
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
                && let Some(size) = v.get("pty_size")
            {
                return Some((
                    size["cols"].as_u64().unwrap(),
                    size["rows"].as_u64().unwrap(),
                    v["driven_by"].as_str().unwrap_or("").to_string(),
                ));
            }
        }
        None
    })
    .await
    .unwrap_or(None)
}

/// The first two frames of an attach: the binary replay boundary, then the applied size as
/// text, before any claim from this viewer (HS2-7Y1BQ2).
async fn expect_replay_then_size(ws: &mut TestWs) -> (u64, u64, String) {
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
        .await
        .expect("replay in time")
        .unwrap()
        .unwrap();
    assert!(
        matches!(first, WsMessage::Binary(_)),
        "the binary replay stays the first attach frame, got {first:?}"
    );
    let second = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
        .await
        .expect("size in time")
        .unwrap()
        .unwrap();
    let WsMessage::Text(text) = second else {
        panic!("the applied size follows the replay, got {second:?}");
    };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    (
        v["pty_size"]["cols"].as_u64().unwrap(),
        v["pty_size"]["rows"].as_u64().unwrap(),
        v["driven_by"].as_str().unwrap_or("").to_string(),
    )
}

/// Drive a terminal to 132x40 from one viewer, then attach a second, non-claiming viewer: it
/// learns the PTY grid and its driver from the attach alone (HS2-7Y1BQ2).
async fn second_viewer_learns_the_driven_size(addr: std::net::SocketAddr, id: &str) {
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut driver, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(
        expect_replay_then_size(&mut driver).await,
        (80, 24, String::new()),
        "a fresh terminal reports its spawn size with no driver"
    );
    driver
        .send(WsMessage::Text(
            r#"{"resize":{"viewer_id":"wide","cols":132,"rows":40,"focus":true,"interacting":true}}"#
                .into(),
        ))
        .await
        .unwrap();
    assert_eq!(
        next_size_frame(&mut driver).await,
        Some((132, 40, "wide".to_string()))
    );

    let (mut preview, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(
        expect_replay_then_size(&mut preview).await,
        (132, 40, "wide".to_string()),
        "a viewer of a stable-size terminal learns the grid without claiming"
    );

    // The driver leaves: the PTY holds 132x40, and later viewers see it as undriven.
    driver.close(None).await.unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let (mut late, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        let report = expect_replay_then_size(&mut late).await;
        if report == (132, 40, String::new()) {
            break;
        }
        assert_eq!(
            report,
            (132, 40, "wide".to_string()),
            "only the driver may change"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "the held size never dropped its departed driver"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_new_viewer_receives_the_applied_size_without_claiming() {
    let (_d, addr, id) = boot_with_cat().await;
    second_viewer_learns_the_driven_size(addr, &id).await;
}

#[tokio::test]
async fn a_new_broker_viewer_receives_the_applied_size_without_claiming() {
    use hotsheet_server::terminal_broker::TerminalBroker;
    use std::sync::Arc;

    let bdir = tempfile::tempdir().unwrap();
    let sock = bdir.path().join("b.sock");
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(hotsheet_terminals::serve_broker(
        listener,
        "proj".into(),
        Arc::new(hotsheet_terminals::TerminalManager::new()),
    ));
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_terminal_broker_at(TerminalBroker::at(&sock, "proj"));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(tcp, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let id = tokio::task::spawn_blocking(move || {
        let resp = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"command":"cat","id":"bsized"}"#)
            .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&resp.into_body().read_to_string().unwrap()).unwrap();
        v["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    second_viewer_learns_the_driven_size(addr, &id).await;
}

/// The live WS attach must also work when terminals live in the **detached broker**
/// (HS2-ERT00F item 4): the server bridges the WebSocket to a streaming broker connection, so
/// the scrollback replays, input the viewer sends reaches the broker-hosted PTY, `cat`'s echo
/// streams back, and a size claim routes through to the broker's arbiter.
#[tokio::test]
async fn broker_mode_attach_streams_through_the_broker() {
    use hotsheet_server::terminal_broker::TerminalBroker;
    use std::sync::Arc;

    // A broker (stand-in for the separate process) on a temp socket.
    let bdir = tempfile::tempdir().unwrap();
    let sock = bdir.path().join("b.sock");
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(hotsheet_terminals::serve_broker(
        listener,
        "proj".into(),
        Arc::new(hotsheet_terminals::TerminalManager::new()),
    ));

    // A server whose terminals route through that broker.
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_terminal_broker_at(TerminalBroker::at(&sock, "proj"));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(tcp, app).await.unwrap();
    });

    // Open a `cat` terminal over HTTP — it lives in the broker.
    let base = format!("http://{addr}");
    let id = tokio::task::spawn_blocking(move || {
        let resp = hotsheet_http::agent().post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(
                r#"{"command":"/bin/sh","args":["-c","stty -echo; printf 'BROKER-READY\\n'; exec cat"],"id":"bws"}"#,
            )
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&resp.into_body().read_to_string().unwrap()).unwrap();
        v["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    assert_eq!(id, "bws");
    wait_for_terminal_text(format!("http://{addr}"), id.clone(), "BROKER-READY").await;

    let handoff_base = format!("http://{addr}");
    let handoff_id = id.clone();
    tokio::task::spawn_blocking(move || {
        hotsheet_http::agent()
            .post(&format!("{handoff_base}/terminals/{handoff_id}/input"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"data":"broker-handoff-marker\n"}"#)
            .unwrap();
    })
    .await
    .unwrap();

    // Attach over the WebSocket — bridged to the broker stream.
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _resp) = tokio_tungstenite::connect_async(url)
        .await
        .expect("broker-mode ws attach connects");

    // A size claim routes through to the broker's arbiter, which broadcasts the decision back.
    ws.send(WsMessage::Text(
        r#"{"resize":{"viewer_id":"v1","cols":90,"rows":30,"focus":true}}"#.into(),
    ))
    .await
    .unwrap();
    // Input streams to the broker-hosted PTY; `cat` echoes it back as live output.
    ws.send(WsMessage::Text("broker-echo\n".into()))
        .await
        .unwrap();

    let (mut saw_echo, mut saw_size, mut seen_output) = (false, false, String::new());
    let done = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(msg)) = ws.next().await {
            match msg {
                WsMessage::Binary(b) => seen_output.push_str(&String::from_utf8_lossy(&b)),
                WsMessage::Text(t) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
                        && v.get("pty_size").is_some()
                    {
                        saw_size = v["pty_size"]["cols"].as_u64() == Some(90)
                            && v["driven_by"].as_str() == Some("v1");
                    }
                }
                WsMessage::Close(_) => break,
                _ => {}
            }
            saw_echo = seen_output.contains("broker-echo");
            if saw_echo && saw_size {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);

    assert!(
        done && saw_echo && saw_size,
        "broker attach should stream cat's echo AND route the size claim through \
         (echo={saw_echo}, size={saw_size})"
    );
    assert_eq!(
        seen_output.matches("broker-handoff-marker").count(),
        1,
        "concurrent broker handoff must deliver its marker exactly once: {seen_output:?}"
    );
}

/// A custom shell-command button must run the command AND keep the terminal open so its output stays
/// visible instead of exiting the instant the command finishes (HS2-2BKPGK).
#[tokio::test]
async fn shell_command_terminal_runs_the_command_and_stays_open() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let (scrollback, alive) = tokio::task::spawn_blocking(move || {
        let opened = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"shell_command":"echo hs2-shell-marker","id":"sc1"}"#)
            .unwrap();
        assert_eq!(opened.status(), 200);
        let read = || -> (String, bool) {
            let value: serde_json::Value = serde_json::from_str(
                &hotsheet_http::agent()
                    .get(&format!("{base}/terminals/sc1"))
                    .header("x-hotsheet-secret", SECRET)
                    .call()
                    .unwrap()
                    .into_body()
                    .read_to_string()
                    .unwrap(),
            )
            .unwrap();
            (
                value["scrollback"].as_str().unwrap_or_default().to_string(),
                value["alive"].as_bool().unwrap_or(false),
            )
        };
        for _ in 0..300 {
            if read().0.contains("hs2-shell-marker") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Give the re-exec'd interactive shell a moment, then confirm the terminal is still open.
        std::thread::sleep(std::time::Duration::from_millis(200));
        read()
    })
    .await
    .unwrap();
    assert!(
        scrollback.contains("hs2-shell-marker"),
        "command output missing: {scrollback:?}"
    );
    assert!(
        alive,
        "the shell-command terminal exited instead of staying open: {scrollback:?}"
    );
}

/// HS2-51HQ3S: a viewer can tell a live attach from a half-open one. The server announces
/// liveness after the replay-then-size preamble and answers `terminal_ping` with
/// `terminal_pong`; the probe never reaches the PTY (`cat` would echo it back).
#[tokio::test]
async fn liveness_probes_are_answered_after_the_preamble_and_never_reach_the_pty() {
    let (_d, addr, id) = boot_with_cat().await;
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    expect_replay_then_size(&mut ws).await;
    let wait = std::time::Duration::from_secs(5);
    let hello = tokio::time::timeout(wait, ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        matches!(&hello, WsMessage::Text(t) if t.as_str() == r#"{"terminal_liveness":1}"#),
        "the hello follows the preamble: {hello:?}"
    );
    ws.send(WsMessage::Text(r#"{"terminal_ping":41}"#.into()))
        .await
        .unwrap();
    ws.send(WsMessage::Text("after-probe\n".into()))
        .await
        .unwrap();
    let mut seen = String::new();
    let mut pong = false;
    let deadline = std::time::Instant::now() + wait;
    while !(pong && seen.contains("after-probe")) && std::time::Instant::now() < deadline {
        match tokio::time::timeout(wait, ws.next()).await {
            Ok(Some(Ok(WsMessage::Text(t)))) if t.as_str() == r#"{"terminal_pong":41}"# => {
                pong = true
            }
            Ok(Some(Ok(WsMessage::Binary(b)))) => seen.push_str(&String::from_utf8_lossy(&b)),
            Ok(Some(Ok(_))) => {}
            _ => break,
        }
    }
    assert!(pong, "the probe is answered");
    assert!(
        seen.contains("after-probe"),
        "ordinary input still reaches the PTY: {seen:?}"
    );
    assert!(
        !seen.contains("terminal_ping"),
        "the probe is never PTY input: {seen:?}"
    );
}

/// A terminal that floods output until it reads one line of input, then records that line in
/// `marker` and stops flooding (HS2-J52ZJ7).
fn flood_until_input_body(id: &str, marker: &std::path::Path) -> String {
    let script = format!(
        "stty -echo; yes FLOOD-0123456789abcdef0123456789abcdef & read line; printf %s \"$line\" > '{}'; kill $!; exec cat",
        marker.display()
    );
    serde_json::json!({ "command": "/bin/sh", "args": ["-c", script], "id": id }).to_string()
}

/// Attach a viewer that stops reading while the terminal floods output, then type: the input
/// must reach the PTY promptly even though the viewer's socket is backed up, and once the
/// viewer resumes reading the stream is still healthy (a probe is answered) (HS2-J52ZJ7).
async fn slow_viewer_input_reaches_the_pty(addr: std::net::SocketAddr, id: &str) {
    let marker_dir = tempfile::tempdir().unwrap();
    let marker = marker_dir.path().join("input.txt");
    let base = format!("http://{addr}");
    let body = flood_until_input_body(id, &marker);
    tokio::task::spawn_blocking(move || {
        let resp = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&body)
            .unwrap();
        assert_eq!(resp.status(), 200);
    })
    .await
    .unwrap();
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    // A small receive buffer stands in for a slow viewer, so the back-pressure reaches the
    // server's send quickly instead of after megabytes of loopback buffering.
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4 * 1024).unwrap();
    let stream = socket.connect(addr).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
    // Stop reading while the flood fills every buffer between the PTY and this viewer.
    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    let typed = std::time::Instant::now();
    ws.send(WsMessage::Text("typed-under-backpressure\n".into()))
        .await
        .unwrap();
    // HS2-K3QG1J: the regression holds input behind output for as long as the viewer stops reading,
    // which here is indefinitely, so this bound only has to exceed scheduling delay. The former 3 s
    // failed under full-workspace load while the PTY's `yes` flood competed for the same CPUs.
    let delivered = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if std::fs::read_to_string(&marker).unwrap_or_default() == "typed-under-backpressure" {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        delivered.is_ok(),
        "input sat behind output back-pressure for {:?} without reaching the PTY",
        typed.elapsed()
    );
    // The viewer catches up: a probe is still answered on the same socket.
    ws.send(WsMessage::Text(r#"{"terminal_ping":9}"#.into()))
        .await
        .unwrap();
    let pong = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while let Some(Ok(message)) = ws.next().await {
            if matches!(&message, WsMessage::Text(t) if t.as_str() == r#"{"terminal_pong":9}"#) {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(
        pong,
        "the backed-up viewer recovers and its probe is answered"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_viewer_under_heavy_output_still_gets_input_to_the_pty() {
    let (_d, addr, _cat) = boot_with_cat().await;
    slow_viewer_input_reaches_the_pty(addr, "flood-direct").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_kkybcd_direct_viewer_can_type_before_draining_the_initial_replay() {
    use std::time::Duration;

    const REPLAY_BYTES: usize = 4 * 1024 * 1024;
    const INPUT: &str = "typed-while-replay-is-held";
    const READY: &str = "replay-ready\r\n";
    let wait = Duration::from_secs(20);
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let home = dir.path().join("machine-home");
    hotsheet_ticketing::Settings::with_global_home(dir.path(), &home)
        .set(
            hotsheet_ticketing::terminal_limits::REPLAY_BYTES_SETTING,
            serde_json::json!(REPLAY_BYTES),
            hotsheet_ticketing::Scope::Global,
        )
        .unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(&home);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    let marker = dir.path().join("input.txt");
    let script = format!(
        "stty -echo; head -c {REPLAY_BYTES} /dev/zero | LC_ALL=C tr '\\000' R; printf 'replay-ready\\n'; IFS= read -r value; printf %s \"$value\" > '{}'; exec cat",
        marker.display()
    );
    tokio::task::spawn_blocking(move || {
        let terminal = format!("http://{addr}/terminals");
        let agent = hotsheet_http::agent();
        let body = serde_json::json!({ "id": "held-replay", "command": "/bin/sh", "args": ["-c", script] });
        agent
            .post(&terminal)
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(&body.to_string())
            .unwrap();
        let deadline = std::time::Instant::now() + wait;
        while std::time::Instant::now() < deadline {
            let response = agent
                .get(&format!("{terminal}/held-replay"))
                .header("x-hotsheet-secret", SECRET)
                .call()
                .unwrap();
            let value: serde_json::Value =
                serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap();
            let replay = value["scrollback"].as_str().unwrap();
            if replay.len() == REPLAY_BYTES && replay.ends_with(READY) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("terminal never filled the initial replay and reached its input read");
    })
    .await
    .unwrap();

    let url = format!("ws://{addr}/terminals/held-replay/attach?secret={SECRET}");
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4 * 1024).unwrap();
    let stream = socket.connect(addr).await.unwrap();
    let (mut ws, _) = tokio_tungstenite::client_async(url, stream).await.unwrap();
    ws.send(WsMessage::Text(format!("{INPUT}\n").into()))
        .await
        .unwrap();
    ws.send(WsMessage::Text(r#"{"terminal_ping":11}"#.into()))
        .await
        .unwrap();
    // Read no replay until the shell proves it received the input over this socket.
    tokio::time::timeout(wait, async {
        loop {
            if std::fs::read_to_string(&marker).ok().as_deref() == Some(INPUT) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("direct terminal input must reach the shell before the viewer reads the replay");

    tokio::time::timeout(wait, async {
        let Some(Ok(WsMessage::Binary(replay))) = ws.next().await else {
            panic!("terminal replay must be the first WebSocket frame");
        };
        assert_eq!(replay.len(), REPLAY_BYTES);
        assert!(replay.ends_with(READY.as_bytes()));
        assert!(matches!(ws.next().await, Some(Ok(WsMessage::Text(text))) if text.starts_with(r#"{"pty_size":{"#)));
        assert!(matches!(ws.next().await, Some(Ok(WsMessage::Text(text))) if text.as_str() == r#"{"terminal_liveness":1}"#));
        assert!(matches!(ws.next().await, Some(Ok(WsMessage::Text(text))) if text.as_str() == r#"{"terminal_pong":11}"#));
    })
    .await
    .expect("the viewer must drain the ordered preamble and receive the queued reply");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_broker_viewer_under_heavy_output_still_gets_input_to_the_pty() {
    use hotsheet_server::terminal_broker::TerminalBroker;
    use std::sync::Arc;

    let bdir = tempfile::tempdir().unwrap();
    let sock = bdir.path().join("b.sock");
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(hotsheet_terminals::serve_broker(
        listener,
        "proj".into(),
        Arc::new(hotsheet_terminals::TerminalManager::new()),
    ));
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_terminal_broker_at(TerminalBroker::at(&sock, "proj"));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(tcp, app).await.unwrap();
    });
    slow_viewer_input_reaches_the_pty(addr, "flood-broker").await;
}

/// Every `{pty_size}` frame `ws` receives within `window`, as (cols, rows, driver or "").
async fn size_frames_within(
    ws: &mut TestWs,
    window: std::time::Duration,
) -> Vec<(u64, u64, String)> {
    let mut frames = Vec::new();
    let _ = tokio::time::timeout(window, async {
        while let Some(Ok(msg)) = ws.next().await {
            if let WsMessage::Text(t) = msg
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
                && let Some(size) = v.get("pty_size")
            {
                frames.push((
                    size["cols"].as_u64().unwrap(),
                    size["rows"].as_u64().unwrap(),
                    v["driven_by"].as_str().unwrap_or("").to_string(),
                ));
            }
        }
    })
    .await;
    frames
}

fn claim_frame(viewer: &str, cols: u16, rows: u16, interacting: bool) -> WsMessage {
    WsMessage::Text(
        format!(
            r#"{{"resize":{{"viewer_id":"{viewer}","cols":{cols},"rows":{rows},"focus":true,"visible":true,"interacting":{interacting}}}}}"#
        )
        .into(),
    )
}

/// HS2-1YX5VS: through the real attach, a passive second viewer's claims, observer jitter, and
/// reconnects never resize a PTY that another viewer's user last typed in; only its own
/// interaction takes the size, once.
#[tokio::test]
async fn a_passive_viewer_never_resizes_the_pty_until_its_user_interacts() {
    let (_d, addr, id) = boot_with_cat().await;
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut desk, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(
        expect_replay_then_size(&mut desk).await,
        (80, 24, String::new())
    );
    desk.send(claim_frame("desk", 160, 48, true)).await.unwrap();
    assert_eq!(
        next_size_frame(&mut desk).await,
        Some((160, 48, "desk".into()))
    );

    // The phone attaches, reconnects twice, and streams passive claims at a jittering grid.
    for _ in 0..3 {
        let (mut phone, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        assert_eq!(
            expect_replay_then_size(&mut phone).await,
            (160, 48, "desk".into())
        );
        for step in 0..10u16 {
            phone
                .send(claim_frame("phone", 80 + step % 3, 24, false))
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        phone.close(None).await.unwrap();
    }
    let (mut phone, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(
        expect_replay_then_size(&mut phone).await,
        (160, 48, "desk".into())
    );
    phone
        .send(claim_frame("phone", 80, 24, false))
        .await
        .unwrap();
    desk.send(claim_frame("desk", 160, 48, false))
        .await
        .unwrap();
    assert_eq!(
        size_frames_within(&mut desk, std::time::Duration::from_millis(1_500)).await,
        vec![],
        "passive claims and reconnects never resize the PTY"
    );

    // The phone's user types: after the focus hold the phone drives, exactly once.
    phone
        .send(claim_frame("phone", 80, 24, true))
        .await
        .unwrap();
    assert_eq!(
        size_frames_within(&mut desk, std::time::Duration::from_millis(1_500)).await,
        vec![(80, 24, "phone".to_string())]
    );
}

/// The next `{pty_size}` frame's (driven_by, answered_by), "" for null, skipping output.
async fn next_answerer_frame(ws: &mut TestWs) -> Option<(String, String)> {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while let Some(Ok(msg)) = ws.next().await {
            if let WsMessage::Text(t) = msg
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
                && v.get("pty_size").is_some()
            {
                return Some((
                    v["driven_by"].as_str().unwrap_or("").to_string(),
                    v["answered_by"].as_str().unwrap_or("").to_string(),
                ));
            }
        }
        None
    })
    .await
    .unwrap_or(None)
}

/// A claim from a viewer that is not sizing-eligible (hidden), optionally unable to answer.
fn hidden_claim_frame(viewer: &str, answers_queries: bool) -> WsMessage {
    WsMessage::Text(
        format!(
            r#"{{"resize":{{"viewer_id":"{viewer}","cols":80,"rows":24,"focus":false,"visible":false,"answers_queries":{answers_queries}}}}}"#
        )
        .into(),
    )
}

fn pair(driven_by: &str, answered_by: &str) -> Option<(String, String)> {
    Some((driven_by.to_string(), answered_by.to_string()))
}

/// HS2-0GZZHV: through the real attach, every size frame names the one viewer that answers the
/// program's terminal queries: the earliest attached while nobody drives, the driver once one
/// does, the survivor at once when the driver leaves without a resize, and never a viewer that
/// cannot answer.
#[tokio::test]
async fn size_frames_name_the_one_viewer_that_answers_terminal_queries() {
    let (_d, addr, id) = boot_with_cat().await;
    one_viewer_answers_terminal_queries(addr, &id).await;
}

/// The same answerer frames through the detached broker (HS2-0GZZHV).
#[tokio::test]
async fn broker_size_frames_name_the_one_viewer_that_answers_terminal_queries() {
    use hotsheet_server::terminal_broker::TerminalBroker;
    use std::sync::Arc;

    let bdir = tempfile::tempdir().unwrap();
    let sock = bdir.path().join("b.sock");
    let listener = tokio::net::UnixListener::bind(&sock).unwrap();
    tokio::spawn(hotsheet_terminals::serve_broker(
        listener,
        "proj".into(),
        Arc::new(hotsheet_terminals::TerminalManager::new()),
    ));
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_terminal_broker_at(TerminalBroker::at(&sock, "proj"));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(tcp, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let id = tokio::task::spawn_blocking(move || {
        let resp = hotsheet_http::agent()
            .post(&format!("{base}/terminals"))
            .header("x-hotsheet-secret", SECRET)
            .header("content-type", "application/json")
            .send(r#"{"command":"cat","id":"banswer"}"#)
            .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&resp.into_body().read_to_string().unwrap()).unwrap();
        v["id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap();
    one_viewer_answers_terminal_queries(addr, &id).await;
}

async fn one_viewer_answers_terminal_queries(addr: std::net::SocketAddr, id: &str) {
    let url = format!("ws://{addr}/terminals/{id}/attach?secret={SECRET}");
    let (mut desk, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(
        next_answerer_frame(&mut desk).await,
        pair("", ""),
        "nobody claimed yet"
    );
    // A hidden viewer drives nothing, but as the only one it answers.
    desk.send(hidden_claim_frame("desk", true)).await.unwrap();
    assert_eq!(next_answerer_frame(&mut desk).await, pair("", "desk"));

    // A read-only preview attaches and claims; it never answers.
    let (mut preview, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(next_answerer_frame(&mut preview).await, pair("", "desk"));
    preview
        .send(hidden_claim_frame("preview", false))
        .await
        .unwrap();
    let (mut phone, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert_eq!(
        next_answerer_frame(&mut phone).await,
        pair("", "desk"),
        "a later attach learns the answerer and does not take it"
    );

    // The desk's user types: it drives and answers.
    desk.send(claim_frame("desk", 120, 40, true)).await.unwrap();
    assert_eq!(next_answerer_frame(&mut desk).await, pair("desk", "desk"));
    // The phone's user types: after the focus hold it drives and answers, in the same frame.
    // (A later millisecond than the desk's interaction, so recency, not a tie, decides.)
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    phone
        .send(claim_frame("phone", 100, 30, true))
        .await
        .unwrap();
    assert_eq!(next_answerer_frame(&mut desk).await, pair("phone", "phone"));
    assert_eq!(next_answerer_frame(&mut phone).await, pair("desk", "desk"));
    assert_eq!(
        next_answerer_frame(&mut phone).await,
        pair("phone", "phone")
    );

    // The desk is hidden, then the phone leaves: nothing resizes, yet the desk answers again.
    desk.send(hidden_claim_frame("desk", true)).await.unwrap();
    phone.close(None).await.unwrap();
    assert_eq!(next_answerer_frame(&mut desk).await, pair("", "desk"));

    // The desk leaves too: the remaining preview cannot answer, so the frame names nobody.
    desk.close(None).await.unwrap();
    for expected in [
        pair("desk", "desk"),
        pair("phone", "phone"),
        pair("", "desk"),
        pair("", ""),
    ] {
        assert_eq!(next_answerer_frame(&mut preview).await, expected);
    }
}

/// HS2-QWT94V: the close code that tells a viewer its terminal ended.
const TERMINAL_ENDED_CLOSE_CODE: u16 = 4000;

/// A server whose terminals live in-process (`None`) or in a detached broker (`Some`); the
/// guards keep its directories alive.
struct EndServer {
    _dirs: Vec<tempfile::TempDir>,
    addr: std::net::SocketAddr,
}

async fn boot_for_ends(broker: bool) -> EndServer {
    use hotsheet_server::terminal_broker::TerminalBroker;
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let mut state = AppState::new(store, SECRET.into()).unwrap();
    let mut dirs = vec![dir];
    if broker {
        let bdir = tempfile::tempdir().unwrap();
        let sock = bdir.path().join("b.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        tokio::spawn(hotsheet_terminals::serve_broker(
            listener,
            "proj".into(),
            std::sync::Arc::new(hotsheet_terminals::TerminalManager::new()),
        ));
        state = state.with_terminal_broker_at(TerminalBroker::at(&sock, "proj"));
        dirs.push(bdir);
    }
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let app = app(state);
    tokio::spawn(async move {
        axum::serve(tcp, app).await.unwrap();
    });
    EndServer { _dirs: dirs, addr }
}

impl EndServer {
    async fn open(&self, body: serde_json::Value) {
        let base = format!("http://{}", self.addr);
        tokio::task::spawn_blocking(move || {
            let resp = hotsheet_http::agent()
                .post(&format!("{base}/terminals"))
                .header("x-hotsheet-secret", SECRET)
                .header("content-type", "application/json")
                .send(&body.to_string())
                .unwrap();
            assert_eq!(resp.status(), 200);
        })
        .await
        .unwrap();
    }

    async fn kill(&self, id: &str) -> u16 {
        let url = format!("http://{}/terminals/{id}", self.addr);
        tokio::task::spawn_blocking(move || {
            match hotsheet_http::agent()
                .delete(&url)
                .header("x-hotsheet-secret", SECRET)
                .call()
            {
                Ok(resp) => resp.status().as_u16(),
                Err(ureq::Error::StatusCode(code)) => code,
                Err(other) => panic!("kill failed: {other}"),
            }
        })
        .await
        .unwrap()
    }

    /// Wait until the terminal reports its child exited and its replay holds `needle`.
    async fn wait_exited(&self, id: &str, needle: &'static str) {
        let url = format!("http://{}/terminals/{id}", self.addr);
        tokio::task::spawn_blocking(move || {
            for _ in 0..500 {
                let value: serde_json::Value = serde_json::from_str(
                    &hotsheet_http::agent()
                        .get(&url)
                        .header("x-hotsheet-secret", SECRET)
                        .call()
                        .unwrap()
                        .into_body()
                        .read_to_string()
                        .unwrap(),
                )
                .unwrap();
                if value["alive"] == false
                    && value["scrollback"]
                        .as_str()
                        .unwrap_or_default()
                        .contains(needle)
                {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("terminal never exited with {needle}");
        })
        .await
        .unwrap();
    }

    async fn attach(&self, id: &str) -> TestWs {
        let url = format!("ws://{}/terminals/{id}/attach?secret={SECRET}", self.addr);
        tokio_tungstenite::connect_async(url).await.unwrap().0
    }
}

/// Read a viewer's socket until it closes: the output it carried, the size frames, and the
/// close code (`None` for a close without one). Panics past the deadline.
async fn read_until_closed(ws: &mut TestWs) -> (String, Vec<u64>, Option<u16>) {
    let (mut output, mut sizes) = (String::new(), Vec::new());
    let code = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while let Some(message) = ws.next().await {
            match message {
                Ok(WsMessage::Binary(bytes)) => output.push_str(&String::from_utf8_lossy(&bytes)),
                Ok(WsMessage::Text(text)) => {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                        && let Some(cols) = value["pty_size"]["cols"].as_u64()
                    {
                        sizes.push(cols);
                    }
                }
                Ok(WsMessage::Close(frame)) => return frame.map(|frame| u16::from(frame.code)),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    })
    .await
    .expect("the socket never closed");
    (output, sizes, code)
}

/// After the close, nothing more arrives and a late claim is never answered.
async fn assert_stays_closed(ws: &mut TestWs) {
    let _ = ws.send(claim_frame("late", 120, 40, true)).await;
    let next = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
        .await
        .expect("the closed socket ends");
    assert!(
        !matches!(next, Some(Ok(WsMessage::Text(_) | WsMessage::Binary(_)))),
        "nothing follows the ended close: {next:?}"
    );
}

/// HS2-QWT94V, in-process and through the broker: killing a terminal closes every attached
/// socket once, after its pending output, with the ended code; a claim before the kill is
/// applied and reported to both viewers, a claim after it reaches nothing, and reopening the
/// id gives a fresh live terminal.
async fn kill_closes_attached_viewers_once(broker: bool) {
    let server = boot_for_ends(broker).await;
    for round in 0..2u16 {
        server
            .open(serde_json::json!({"command": "cat", "id": "kill-end"}))
            .await;
        let mut driver = server.attach("kill-end").await;
        let mut watcher = server.attach("kill-end").await;
        expect_replay_then_size(&mut driver).await;
        expect_replay_then_size(&mut watcher).await;
        let cols = 100 + round;
        driver
            .send(claim_frame("driver", cols, 30, true))
            .await
            .unwrap();
        driver
            .send(WsMessage::Text("echo-before-kill\n".into()))
            .await
            .unwrap();
        for viewer in [&mut driver, &mut watcher] {
            assert_eq!(
                next_size_frame(viewer).await.map(|(cols, ..)| cols),
                Some(u64::from(cols)),
                "round {round}: the claim before the kill is applied and reported"
            );
        }
        wait_for_terminal_text(
            format!("http://{}", server.addr),
            "kill-end".into(),
            "echo-before-kill",
        )
        .await;

        assert_eq!(server.kill("kill-end").await, 204, "round {round}");
        for viewer in [&mut driver, &mut watcher] {
            let (_, sizes, code) = read_until_closed(viewer).await;
            assert_eq!(code, Some(TERMINAL_ENDED_CLOSE_CODE), "round {round}");
            assert!(
                sizes.iter().all(|&c| c == u64::from(cols)),
                "round {round}: {sizes:?}"
            );
            assert_stays_closed(viewer).await;
        }
        // A repeated kill is harmless and closes nothing twice (each socket already ended).
        assert!(
            matches!(server.kill("kill-end").await, 204 | 404),
            "round {round}"
        );
    }
}

#[tokio::test]
async fn hs2_qwt94v_kill_closes_each_attached_socket_once_with_the_ended_code() {
    kill_closes_attached_viewers_once(false).await;
}

#[tokio::test]
async fn hs2_qwt94v_broker_kill_closes_each_attached_socket_once_with_the_ended_code() {
    kill_closes_attached_viewers_once(true).await;
}

/// HS2-QWT94V, in-process and through the broker: a child that exits on its own closes the
/// attached socket after its last output with the ended code; the exited terminal stays
/// inspectable, and every later attach replays it, reports its size, then closes the same way
/// instead of staying open forever.
async fn exit_closes_attached_and_later_viewers(broker: bool) {
    let server = boot_for_ends(broker).await;
    server
        .open(serde_json::json!({
            "command": "/bin/sh",
            "args": ["-c", "read line; printf 'got-%s-done' \"$line\""],
            "id": "exit-end",
        }))
        .await;
    let mut viewer = server.attach("exit-end").await;
    expect_replay_then_size(&mut viewer).await;
    viewer.send(WsMessage::Text("bye\n".into())).await.unwrap();
    let (output, _, code) = read_until_closed(&mut viewer).await;
    assert!(
        output.contains("got-bye-done"),
        "the last output precedes the close: {output:?}"
    );
    assert_eq!(code, Some(TERMINAL_ENDED_CLOSE_CODE));
    assert_stays_closed(&mut viewer).await;
    server.wait_exited("exit-end", "got-bye-done").await;

    for attempt in 0..3 {
        let mut late = server.attach("exit-end").await;
        let (replay, sizes, code) = read_until_closed(&mut late).await;
        assert!(
            replay.contains("got-bye-done"),
            "attempt {attempt}: {replay:?}"
        );
        assert_eq!(sizes.len(), 1, "attempt {attempt}: the applied size, once");
        assert_eq!(code, Some(TERMINAL_ENDED_CLOSE_CODE), "attempt {attempt}");
    }
    assert_eq!(server.kill("exit-end").await, 204);
}

#[tokio::test]
async fn hs2_qwt94v_child_exit_closes_attached_and_later_viewers_with_the_ended_code() {
    exit_closes_attached_and_later_viewers(false).await;
}

#[tokio::test]
async fn hs2_qwt94v_broker_child_exit_closes_attached_and_later_viewers_with_the_ended_code() {
    exit_closes_attached_and_later_viewers(true).await;
}
