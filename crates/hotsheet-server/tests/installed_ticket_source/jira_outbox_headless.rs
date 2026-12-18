//! HS2-FGM2K4: the shipped `hotsheet-cli provider-outbox` command and the
//! `hotsheet_provider_outbox` MCP tool list, retry and discard Jira write-behind operations
//! through a real `hotsheet-server` with `HOTSHEET_JIRA_WRITE_BEHIND=1`, against a loopback
//! Jira that answers the REST shapes the dispatcher reads and writes. Repeated retry,
//! discard-then-retry and retry after success keep one outcome and never resend an edit.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    JIRA_EMAIL, SECRET, TOKEN, read_synthetic_request, respond, respond_with_status, stage_server,
    start_server_with_outbox, workspace_bin,
};

const CONNECTION: &str = "legacy-jira";
const NATIVE_ID: &str = "SYNTH-42";

/// What the loopback Jira holds and has been asked to do.
#[derive(Default)]
struct JiraIssue {
    title: String,
    revision: u32,
    /// Refuse the next field update with Jira's 403 error shape.
    refuse_next_write: bool,
    writes: Vec<String>,
    unexpected: Vec<String>,
}

#[test]
fn hs2_fgm2k4_cli_and_mcp_recover_jira_write_behind_idempotently() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let (server, _resources) = stage_server(root);
    let listener = TcpListener::bind("127.0.0.1:0").expect("synthetic Jira HTTP fixture");
    let address = listener.local_addr().unwrap();
    let row: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION, "provider":"jira", "locator":"SYNTH",
        "settings":{"base_url":format!("http://{address}"),"email":JIRA_EMAIL,
            "credential":{"secret":"synthetic-server-key"}}
    }))
    .expect("saved synthetic Jira connection");
    ProviderConfigRegistry::for_store_in(&home, store.root())
        .unwrap()
        .save(&[row])
        .expect("seed fixture registry");
    let jira = Arc::new(Mutex::new(JiraIssue {
        title: "Synced title".into(),
        revision: 1,
        refuse_next_write: true,
        ..JiraIssue::default()
    }));
    let (wrote, write_event) = mpsc::channel();
    let fixture_http = {
        let jira = Arc::clone(&jira);
        std::thread::spawn(move || serve_jira(&listener, &jira, &wrote))
    };
    let (running, url) = start_server_with_outbox(&server, store.root(), &home, root, true);
    let cli = |args: &[&str]| run_cli(store.root(), &home, root, args);
    let mcp_http =
        |calls: &[Value]| run_mcp(&home, root, &["--server", &url, "--secret", SECRET], calls);
    let store_arg = store
        .root()
        .to_str()
        .expect("UTF-8 fixture path")
        .to_owned();
    let mcp_serverless = |calls: &[Value]| run_mcp(&home, root, &["--path", &store_arg], calls);

    // A refused write leaves the operation needing attention; the CLI lists it.
    queue(&url, "headless-retry", "Headless title");
    assert_eq!(
        write_event.recv_timeout(Duration::from_secs(30)).unwrap(),
        403
    );
    wait_for_state(&url, "headless-retry", "needs_attention");
    let listed = cli_json(&cli(&["provider-outbox", CONNECTION, "list", "--json"]));
    let row = find(&listed, "headless-retry");
    assert_eq!(row["state"], "needs_attention", "{listed}");
    assert!(row["last_error"].is_string(), "{listed}");
    let lines = cli_text(&cli(&["provider-outbox", CONNECTION, "list"]));
    assert!(
        lines.contains("headless-retry\tSYNTH-42\tneeds_attention\tattempts=1\terror="),
        "{lines}"
    );

    // Repeated retry: one requeue, one delivery.
    let retried = cli_json(&cli(&[
        "provider-outbox",
        CONNECTION,
        "retry",
        "headless-retry",
        "--json",
    ]));
    assert_eq!(retried["state"], "queued", "{retried}");
    assert_eq!(
        write_event.recv_timeout(Duration::from_secs(30)).unwrap(),
        204
    );
    wait_for_state(&url, "headless-retry", "confirmed");
    assert_eq!(jira.lock().unwrap().title, "Headless title");

    // Retry after success, through the CLI and both MCP backends, reports the confirmed row.
    let again = cli_text(&cli(&[
        "provider-outbox",
        CONNECTION,
        "retry",
        "headless-retry",
    ]));
    assert_eq!(
        again.trim(),
        "headless-retry\tSYNTH-42\tconfirmed\tattempts=2"
    );
    let retry = json!({"connection":CONNECTION,"action":"retry","operation_id":"headless-retry"});
    for replies in [
        mcp_http(std::slice::from_ref(&retry)),
        mcp_serverless(&[retry]),
    ] {
        let (error, settled) = &replies[0];
        assert!(!error, "{settled}");
        assert_eq!(settled["state"], "confirmed", "{settled}");
    }

    // Discard after a refused send reads Jira first, then repeats and a retry keep it withdrawn.
    jira.lock().unwrap().refuse_next_write = true;
    queue(&url, "headless-discard", "Withdrawn title");
    assert_eq!(
        write_event.recv_timeout(Duration::from_secs(30)).unwrap(),
        403
    );
    wait_for_state(&url, "headless-discard", "needs_attention");
    let discard =
        json!({"connection":CONNECTION,"action":"discard","operation_id":"headless-discard"});
    let replies = mcp_http(&[discard.clone(), discard.clone()]);
    for (error, discarded) in &replies {
        assert!(!error, "{discarded}");
        assert_eq!(discarded["state"], "discarded", "{discarded}");
    }
    let replies = mcp_serverless(&[
        discard,
        json!({"connection":CONNECTION,"action":"retry","operation_id":"headless-discard"}),
        json!({"connection":CONNECTION,"action":"list"}),
    ]);
    assert!(!replies[0].0, "{}", replies[0].1);
    assert_eq!(replies[0].1["state"], "discarded");
    assert!(
        replies[1].0,
        "a discarded operation is not retried: {}",
        replies[1].1
    );
    assert!(
        replies[1].1.to_string().contains("discarded"),
        "{}",
        replies[1].1
    );
    assert_eq!(
        find(&replies[2].1, "headless-discard")["state"],
        "discarded"
    );
    assert_eq!(find(&replies[2].1, "headless-retry")["state"], "confirmed");
    let refused = cli(&["provider-outbox", CONNECTION, "retry", "headless-discard"]);
    assert!(!refused.status.success(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("discarded"), "{stderr}");

    {
        let jira = jira.lock().unwrap();
        assert_eq!(
            jira.title, "Headless title",
            "the withdrawn edit never landed"
        );
        assert_eq!(
            jira.writes,
            ["Headless title", "Headless title", "Withdrawn title"],
            "one refused and one delivered write per edit, nothing resent"
        );
        assert!(jira.unexpected.is_empty(), "{:?}", jira.unexpected);
    }

    // Without a running host the headless paths refuse clearly.
    drop(running);
    let offline = cli(&["provider-outbox", CONNECTION, "list"]);
    assert!(!offline.status.success(), "{offline:?}");
    let stderr = String::from_utf8_lossy(&offline.stderr);
    assert!(stderr.contains("no running Hot Sheet"), "{stderr}");
    let replies = mcp_serverless(&[json!({"connection":CONNECTION,"action":"list"})]);
    assert!(replies[0].0, "{}", replies[0].1);
    assert!(
        replies[0]
            .1
            .to_string()
            .contains("need a running Hot Sheet host"),
        "{}",
        replies[0].1
    );

    drop(TcpStream::connect(address).expect("stop the loopback Jira"));
    fixture_http.join().expect("synthetic Jira exchanges");
}

fn queue(url: &str, operation: &str, title: &str) {
    let agent = crate::test_agent(Duration::from_secs(30));
    let response = agent
        .post(&format!("{url}/providers/{CONNECTION}/tickets/queued"))
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .send(
            &json!({"operations":[{"operation_id":operation,"native_id":NATIVE_ID,
                "patch":{"title":title}}]})
            .to_string(),
        )
        .expect("queue a Jira edit");
    let queued = crate::json_body(response);
    assert_eq!(queued[0]["operation_id"], operation, "{queued}");
}

/// Wait, bounded, for the host's dispatcher to settle `operation` into `state`. The
/// dispatcher records the outcome after Jira answers, so the answer alone is not enough.
fn wait_for_state(url: &str, operation: &str, state: &str) {
    let agent = crate::test_agent(Duration::from_secs(30));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response = agent
            .get(&format!("{url}/providers/{CONNECTION}/outbox"))
            .header("x-hotsheet-secret", SECRET)
            .call()
            .expect("list the outbox");
        let rows = crate::json_body(response);
        if find(&rows, operation)["state"] == state {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{operation} never reached {state}: {rows}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn find<'a>(rows: &'a Value, operation: &str) -> &'a Value {
    rows.as_array()
        .and_then(|rows| rows.iter().find(|row| row["operation_id"] == operation))
        .unwrap_or_else(|| panic!("{operation} missing from {rows}"))
}

fn run_cli(store: &Path, home: &Path, root: &Path, args: &[&str]) -> Output {
    Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("-C")
        .arg(store)
        .args(args)
        .current_dir(root)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_CACHE_DIR", root.join("cache"))
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .stdin(Stdio::null())
        .output()
        .expect("run hotsheet-cli")
}

fn cli_text(output: &Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout.clone()).expect("UTF-8 CLI output")
}

fn cli_json(output: &Output) -> Value {
    serde_json::from_str(&cli_text(output)).expect("CLI JSON output")
}

/// Send each `hotsheet_provider_outbox` call to one `hotsheet-mcp` process and return
/// `(isError, result)` per call.
fn run_mcp(home: &Path, root: &Path, backend: &[&str], calls: &[Value]) -> Vec<(bool, Value)> {
    let mut child = Command::new(workspace_bin::path("hotsheet-mcp"))
        .args(backend)
        .current_dir(root)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_CACHE_DIR", root.join("cache"))
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start hotsheet-mcp");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let replies = calls
        .iter()
        .enumerate()
        .map(|(id, arguments)| {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{"name":"hotsheet_provider_outbox","arguments":arguments}});
            writeln!(stdin, "{request}").unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            let reply: Value = serde_json::from_str(&line).expect("JSON-RPC reply");
            assert_eq!(reply["id"], id, "{reply}");
            let text = reply["result"]["content"][0]["text"].as_str().unwrap();
            (
                reply["result"]["isError"] == true,
                serde_json::from_str(text).unwrap_or_else(|_| json!({"error": text})),
            )
        })
        .collect();
    drop(stdin);
    child.wait().expect("hotsheet-mcp exits when stdin closes");
    replies
}

/// Jira Cloud REST v3 shapes for one issue: detail and comment reads, and field updates
/// that answer 204, or 403 with Jira's error body when a refusal is armed.
fn serve_jira(listener: &TcpListener, jira: &Mutex<JiraIssue>, wrote: &mpsc::Sender<u16>) {
    let credential = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    let issue_path = format!("/rest/api/3/issue/{NATIVE_ID}");
    let comment_path = format!("{issue_path}/comment");
    loop {
        let (mut stream, _) = listener.accept().expect("accept synthetic Jira request");
        let Some(request) = read_synthetic_request(&stream, ("authorization", &credential)) else {
            break;
        };
        let mut jira = jira.lock().unwrap();
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", path) if path == issue_path => {
                let issue = json!({"key":NATIVE_ID, "fields":{
                    "summary":jira.title,"description":null,
                    "status":{"statusCategory":{"key":"new"}},
                    "issuetype":{"name":"Task"},"labels":[],"assignee":null,
                    "created":"2026-01-01T00:00:00Z",
                    "updated":format!("2026-01-01T00:{:02}:00Z", jira.revision)
                }});
                respond(&mut stream, &issue.to_string());
            }
            ("GET", path) if path == comment_path => {
                respond(
                    &mut stream,
                    r#"{"startAt":0,"maxResults":50,"total":0,"comments":[]}"#,
                );
            }
            ("POST", "/rest/api/3/search/jql") => {
                respond(&mut stream, r#"{"issues":[],"isLast":true}"#);
            }
            ("PUT", path) if path == issue_path => {
                let body: Value = serde_json::from_slice(&request.body).expect("Jira update body");
                let title = body["fields"]["summary"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                jira.writes.push(title.clone());
                if std::mem::take(&mut jira.refuse_next_write) {
                    respond_with_status(
                        &mut stream,
                        "403 Forbidden",
                        r#"{"errorMessages":["You do not have permission to edit this issue."],"errors":{}}"#,
                    );
                    let _ = wrote.send(403);
                } else {
                    jira.title = title;
                    jira.revision += 1;
                    stream
                        .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                        .expect("acknowledge the Jira update");
                    let _ = wrote.send(204);
                }
            }
            (method, path) => {
                jira.unexpected.push(format!("{method} {path}"));
                respond_with_status(
                    &mut stream,
                    "404 Not Found",
                    r#"{"errorMessages":["not found"]}"#,
                );
            }
        }
    }
}
