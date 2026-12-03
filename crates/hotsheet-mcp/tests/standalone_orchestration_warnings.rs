//! HS2-XB3DQN: a standalone orchestrator can report a failed note over stderr
//! while its JSON-RPC reply and subsequent requests keep working.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

use hotsheet_model::Ulid;
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::orchestration::{
    DispatchMode, NewRun, RunRegistry, RunTarget, RunTicket, Transaction,
};
use hotsheet_ticketing::{Clock, FsStore, NewTicket, Rng, StoreMetadata, ops};
use serde_json::{Value, json};

struct TestClock;

impl Clock for TestClock {
    fn now_ms(&self) -> u64 {
        1_700_000_000_000
    }
}

struct TestRng(u128);

impl Rng for TestRng {
    fn next_u128(&mut self) -> u128 {
        self.0 += 1;
        self.0
    }
}

fn reply(input: &mut impl Write, output: &mut impl BufRead, id: u32, request: Value) -> Value {
    writeln!(input, "{request}").unwrap();
    input.flush().unwrap();
    let mut line = String::new();
    assert!(
        output.read_line(&mut line).unwrap() > 0,
        "missing reply {id}"
    );
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["jsonrpc"], "2.0");
    assert_eq!(reply["id"], id);
    reply
}

#[test]
fn hs2_xb3dqn_standalone_note_failure_stays_on_stderr_and_stdio_recovers() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store_path = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&project).unwrap();
    let store = FsStore::init_git(&store_path, &StoreMetadata::new("SYN")).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![store_path.clone()])
        .unwrap();
    let connection = &checkout.sources[0].connection_id;
    let ticket = ops::create(
        &store,
        Ulid::from(1u128),
        "SYN",
        "2023-11-14T22:13:20Z".into(),
        NewTicket {
            title: "synthetic note carrier private text".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let mut rng = TestRng(100);
    let mut tx = Transaction {
        clock: &TestClock,
        rng: &mut rng,
    };
    let registry = RunRegistry::new(&home);
    let mut seed = |operation: &str, native_id: Ulid| {
        registry
            .begin(
                &checkout.id,
                NewRun {
                    operation_id: operation.into(),
                    ticket: RunTicket {
                        connection_id: connection.clone(),
                        native_id: ticket.id.to_string(),
                    },
                    target: RunTarget {
                        target_id: Ulid::from(2u128).to_string(),
                        connection_id: connection.clone(),
                        native_id: native_id.to_string(),
                    },
                    mode: DispatchMode::Dispatcher,
                    worker_id: None,
                },
                Some("synthetic-worker".into()),
                &mut tx,
            )
            .unwrap()
            .0
    };
    let obstructed = seed("obstructed-note", Ulid::from(3u128));
    let healthy = seed("healthy-note", Ulid::from(4u128));

    let lock = store_path.join(".hotsheet-note-mutation.lock");
    if lock.is_file() {
        std::fs::remove_file(&lock).unwrap();
    }
    std::fs::create_dir(&lock).unwrap();
    let mut child = Command::new(workspace_bin::path("hotsheet-mcp"))
        .arg("--path")
        .arg(&store_path)
        .current_dir(&project)
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("RUST_LOG", "trace")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let cancel = |id, run: &str| {
        json!({
            "jsonrpc":"2.0", "id":id, "method":"tools/call",
            "params":{"name":"hotsheet_targets", "arguments":{
                "checkout":checkout.id, "action":"run_cancel", "run_id":run,
                "actor_role":"ai", "actor_id":"synthetic-worker"
            }}
        })
    };
    let assert_cancelled = |value: &Value| {
        assert_eq!(value["result"]["isError"], false, "{value}");
        let payload: Value =
            serde_json::from_str(value["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["state"], "cancelled");
    };

    let first = reply(&mut input, &mut output, 1, cancel(1, &obstructed.run_id));
    assert_cancelled(&first);
    assert!(store.read_ticket(&ticket.id).unwrap().notes.is_empty());
    let next = reply(
        &mut input,
        &mut output,
        2,
        json!({"jsonrpc":"2.0", "id":2, "method":"tools/list", "params":{}}),
    );
    assert!(next["result"]["tools"].as_array().is_some());

    std::fs::remove_dir(&lock).unwrap();
    let last = reply(&mut input, &mut output, 3, cancel(3, &healthy.run_id));
    assert_cancelled(&last);
    drop(input);
    let mut extra_stdout = String::new();
    output.read_to_string(&mut extra_stdout).unwrap();
    assert!(extra_stdout.is_empty(), "{extra_stdout}");
    let result = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    let diagnostics: Vec<_> = stderr
        .lines()
        .filter(|line| line.contains("orchestration ticket note not written"))
        .collect();
    assert_eq!(diagnostics.len(), 1, "{stderr}");
    let warning = diagnostics[0];
    assert!(warning.contains("run_activity"));
    assert!(warning.contains("stage=\"append\""));
    assert!(warning.contains("note_append_failed"));
    assert!(warning.contains("failures=1"));
    assert!(warning.contains(&checkout.id));
    assert!(warning.contains(connection));
    assert!(warning.contains(&ticket.id.to_string()));
    assert!(!warning.contains("synthetic note carrier private text"));
    assert!(!warning.contains("Orchestration run"));
    assert!(!warning.contains(root.path().to_str().unwrap()));
    assert!(!stderr.contains(" TRACE "));
    let saved = store.read_ticket(&ticket.id).unwrap();
    assert_eq!(saved.notes.len(), 1);
    assert!(saved.notes[0].text.contains(&healthy.run_id));
}
