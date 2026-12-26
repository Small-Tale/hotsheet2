//! HS2-MP8ZRQ: Codex app-server turns and their approvals through the `ai_drive` plugin.
//! The first-party `hs-ai-drive` runs under the real plugin supervisor and drives
//! `hs-fake-agent --codex-app-server`, a scripted Codex app-server session on stdio that
//! raises approvals during its turn. The host keeps the shared permission bridge: each
//! approval reaches it over the plugin protocol and its decision goes back with
//! `AnswerPermission`. Every case runs over JSON-RPC and protobuf and compares the plugin
//! path with the in-process `run_trigger_controlled`: events, outcome, the requests a person
//! sees (project, connection, tool, action, agent), what the bridge removed unanswered, and
//! the exact reply the tool received (the codex-cli 0.172.0 decision values pinned in
//! `tests/fixtures/codex-0.172.0-approval-decisions.json`). Synthetic data only.

#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hotsheet_aitools::ai_drive_plugin::run_plugin_trigger;
use hotsheet_aitools::{
    ConnectionRegistry, DoneReason, LiveTrigger, PermissionBridge, PermissionDecision as Decision,
    PermissionRequest, PermissionRule, PermissionScope as Scope, Role, SharedPermissionBridge,
    TurnControl, TurnEvent, run_trigger_controlled,
};
use hotsheet_plugin_host::{HostConfig, PluginHost};
use hotsheet_plugin_protocol::Transport as Wire;
use hotsheet_plugins::Plugin;
use serde_json::{Value, json};

const DRIVE: &str = "ai-drive";
const PROJECT: &str = "proj-mp8zrq";
const COMMAND: &str = "item/commandExecution/requestApproval";
const LEGACY: &str = "execCommandApproval";
const WAIT: Duration = Duration::from_secs(30);

/// An approved `hs-ai-drive` package under a supervisor that offers only `wire`.
fn drive_host(root: &Path, wire: Wire) -> Arc<PluginHost> {
    let home = root.join("home");
    let dir = root.join("plugins").join(DRIVE);
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(dir.join("bin")).expect("plugin dir");
    let exe = workspace_bin::path("hs-ai-drive");
    let target = dir.join("bin").join(exe.file_name().expect("exe name"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&exe, &target).expect("link plugin binary");
    #[cfg(not(unix))]
    std::fs::copy(&exe, &target).expect("copy plugin binary");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{DRIVE}\"\ndisplay_name = \"AI drives\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ai_drive\"]\n\n[executable]\nprogram = \"bin/{}\"\n",
            target.file_name().expect("name").to_string_lossy()
        ),
    )
    .expect("manifest");
    let mut config = HostConfig::new(home, "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register");
    host.trust_store().approve(DRIVE, &dir).expect("approve");
    host
}

/// A Codex-shaped AI-tool plugin: the app-server transport with `hs-fake-agent`.
fn codex_tool(dir: &Path) -> Plugin {
    codex_tool_running(dir, &fixture_program::path())
}

/// The same tool with another program, such as a `codex` stand-in.
fn codex_tool_running(dir: &Path, program: &str) -> Plugin {
    std::fs::create_dir_all(dir).expect("tool dir");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"id = "fakecodex"
display_name = "Fake Codex"
product_name = "Fake Codex"
tier = "cli-agent"
[detection]
binaries = ["hs-fake-agent"]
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
transport = "app-server"
program = '{}'
interrupt = true
"#,
            program
        ),
    )
    .expect("tool manifest");
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").expect("instructions");
    Plugin::from_fs_dir(dir).expect("tool plugin")
}

/// A turn of connection `conn` whose fake Codex raises `approvals` (`method:word,word`)
/// and records everything Hot Sheet sent it in `record`.
fn trigger(cwd: &Path, conn: &str, record: &Path, approvals: &[&str]) -> LiveTrigger {
    let mut script = format!(
        "--codex-app-server --codex-record {} --codex-reply finished",
        record.display()
    );
    for approval in approvals {
        script.push_str(" --codex-approval ");
        script.push_str(approval);
    }
    LiveTrigger {
        cwd: cwd.to_path_buf(),
        prompt: "work the ticket".to_string(),
        model: None,
        effort: None,
        role: Role::Main,
        conn_id: conn.to_string(),
        resume: None,
        session_cost_baseline_usd: None,
        mcp_config: None,
        permission_mode: Some("on-request".to_string()),
        env: vec![
            ("HS_FAKE_AGENT_SCRIPT".to_string(), script),
            (
                "HOTSHEET_PERMISSION_PROJECT".to_string(),
                PROJECT.to_string(),
            ),
        ],
        journal_home: None,
        project_id: "project-1".to_string(),
        shared_daemon: false,
        permission_bridge: None,
        permission_timeout: None,
        plugin_launch: None,
        now_ms: 1_000,
    }
}

/// How the stand-in person answers each request the bridge shows.
#[derive(Clone, Copy, Debug)]
enum Person {
    /// Answer every request with this decision, from another thread.
    Answers(Decision),
    /// Withdraw every request, as a stopped chat does (`SharedPermissionBridge::cancel`).
    Cancels,
    /// Never answer: the ask times out.
    Silent,
}

/// A host bridge with a stand-in person answering on its own thread, as the server's
/// `POST /permissions/{id}` route-back does.
struct Desk {
    bridge: Arc<SharedPermissionBridge>,
    removed: Arc<Mutex<usize>>,
    person: std::thread::JoinHandle<Vec<PermissionRequest>>,
}

fn desk(rules: Vec<PermissionRule>, person: Person, expected: usize) -> Desk {
    let bridge = Arc::new(SharedPermissionBridge::new(PermissionBridge::with_rules(
        rules,
    )));
    let (shown_tx, shown) = channel::<PermissionRequest>();
    bridge.set_on_pending(move |request| {
        // A closed channel only means the person stopped watching.
        let _ = shown_tx.send(request.clone());
    });
    let removed = Arc::new(Mutex::new(0usize));
    let counted = Arc::clone(&removed);
    bridge.set_on_removed(move |_| *counted.lock().unwrap() += 1);
    let answering = Arc::clone(&bridge);
    let person = std::thread::spawn(move || {
        let mut seen = Vec::new();
        while seen.len() < expected {
            let Ok(request) = shown.recv_timeout(WAIT) else {
                break;
            };
            match person {
                Person::Answers(decision) => {
                    assert!(
                        answering
                            .resolve(request.id, decision, Scope::Once)
                            .is_some(),
                        "the request was waiting"
                    );
                }
                Person::Cancels => assert!(answering.cancel(request.id)),
                Person::Silent => {}
            }
            seen.push(request);
        }
        seen
    });
    Desk {
        bridge,
        removed,
        person,
    }
}

/// What a person and the tool saw of one turn.
#[derive(Debug, PartialEq)]
struct Observed {
    outcome: Result<(DoneReason, Option<String>), String>,
    events: Vec<TurnEvent>,
    /// The requests shown: (project, connection, tool, action, agent).
    shown: Vec<(String, String, String, String, Option<String>)>,
    /// How many shown requests the bridge removed unanswered (a cancel or a timeout).
    removed: usize,
    pending_after: usize,
    /// The approval replies the tool received, by request id, in arrival order.
    replies: Vec<(String, Value)>,
    /// The approval policy the thread was opened with.
    approval_policy: Value,
}

fn recorded(record: &Path) -> (Vec<(String, Value)>, Value) {
    let text = std::fs::read_to_string(record).unwrap_or_default();
    let messages: Vec<Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let replies = messages
        .iter()
        .filter(|message| message.get("method").is_none())
        .filter_map(|message| {
            let id = message.get("id")?.as_str()?;
            id.starts_with("approval-")
                .then(|| (id.to_string(), message["result"].clone()))
        })
        .collect();
    let policy = messages
        .iter()
        .find(|message| message["method"] == "thread/start")
        .map(|message| message["params"]["approvalPolicy"].clone())
        .unwrap_or(Value::Null);
    (replies, policy)
}

#[derive(Clone, Copy, Debug)]
enum Route {
    InProcess,
    Plugin,
}

fn run(host: &Arc<PluginHost>, route: Route, plugin: &Plugin, t: &LiveTrigger) -> Observed {
    let mut registry = ConnectionRegistry::new(60_000);
    let control = TurnControl::default();
    let mut events = Vec::new();
    let mut on_event = |event: &TurnEvent| events.push(event.clone());
    let result = match route {
        Route::InProcess => {
            run_trigger_controlled(plugin, t, &mut registry, Some(&control), &mut on_event)
        }
        Route::Plugin => run_plugin_trigger(
            host,
            DRIVE,
            plugin,
            t,
            &mut registry,
            Some(&control),
            &mut on_event,
        ),
    };
    Observed {
        outcome: result
            .map(|done| (done.reason, done.session_id))
            .map_err(|error| error.to_string()),
        events,
        shown: Vec::new(),
        removed: 0,
        pending_after: 0,
        replies: Vec::new(),
        approval_policy: Value::Null,
    }
}

/// One turn raising `approvals`, answered by `person` (with no bridge when `None`).
fn observe(
    root: &Path,
    host: &Arc<PluginHost>,
    route: Route,
    approvals: &[&str],
    person: Option<(Person, Vec<PermissionRule>)>,
    timeout: Option<Duration>,
) -> Observed {
    let plugin = codex_tool(&root.join("tool"));
    let cwd = root.join("work");
    std::fs::create_dir_all(&cwd).expect("cwd");
    let record = root.join(format!("record-{route:?}-{}", ulidish()));
    let mut t = trigger(&cwd, "conn-1", &record, approvals);
    t.permission_timeout = timeout;
    let desk = person.map(|(person, rules)| {
        let expected = if rules.is_empty() { approvals.len() } else { 0 };
        desk(rules, person, expected)
    });
    t.permission_bridge = desk.as_ref().map(|desk| Arc::clone(&desk.bridge));
    let mut observed = run(host, route, &plugin, &t);
    if let Some(desk) = desk {
        let pending_after = desk.bridge.pending().len();
        let removed = *desk.removed.lock().unwrap();
        observed.shown = desk
            .person
            .join()
            .expect("person")
            .into_iter()
            .map(|r| (r.project, r.connection, r.tool, r.action, r.agent))
            .collect();
        observed.removed = removed;
        observed.pending_after = pending_after;
    }
    (observed.replies, observed.approval_policy) = recorded(&record);
    observed
}

/// A distinct suffix per run in one test.
fn ulidish() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::SeqCst)
}

/// Runs the turn both ways over each wire, asserts they match, and returns the result.
fn conformance(
    approvals: &[&str],
    person: impl Fn() -> Option<(Person, Vec<PermissionRule>)>,
    timeout: Option<Duration>,
) -> Observed {
    let mut expected: Option<Observed> = None;
    for wire in [Wire::Json, Wire::Protobuf] {
        let root = tempfile::tempdir().expect("temp dir");
        let host = drive_host(root.path(), wire);
        let native = observe(
            root.path(),
            &host,
            Route::InProcess,
            approvals,
            person(),
            timeout,
        );
        let plugged = observe(
            root.path(),
            &host,
            Route::Plugin,
            approvals,
            person(),
            timeout,
        );
        assert_eq!(
            plugged, native,
            "{wire:?}: plugin path differs from in process"
        );
        host.shutdown_all();
        if let Some(previous) = &expected {
            assert_eq!(&plugged, previous, "both wires agree");
        }
        expected = Some(plugged);
    }
    expected.expect("ran")
}

fn approvals() -> [&'static str; 2] {
    [
        "item/commandExecution/requestApproval:rm,-rf,build",
        "execCommandApproval:cargo,test",
    ]
}

fn shown_both() -> Vec<(String, String, String, String, Option<String>)> {
    vec![
        (
            PROJECT.into(),
            "conn-1".into(),
            COMMAND.into(),
            "rm -rf build".into(),
            Some("codex".into()),
        ),
        (
            PROJECT.into(),
            "conn-1".into(),
            LEGACY.into(),
            "cargo test".into(),
            Some("codex".into()),
        ),
    ]
}

/// The decision values codex-cli 0.172.0 accepts, from the pinned schema fixture.
fn fixture_decisions(method: &str) -> Vec<Value> {
    let fixture: Value = serde_json::from_str(include_str!(
        "fixtures/codex-0.172.0-approval-decisions.json"
    ))
    .expect("fixture");
    fixture["methods"][method]["oneOf"]
        .as_array()
        .expect("decision variants")
        .iter()
        .flat_map(|variant| {
            variant["enum"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| variant["required"].as_array().cloned().unwrap_or_default())
        })
        .collect()
}

fn decision_name(reply: &Value) -> Value {
    match &reply["decision"] {
        Value::Object(object) => Value::String(object.keys().next().cloned().unwrap_or_default()),
        other => other.clone(),
    }
}

fn completed_turn(observed: &Observed) {
    assert_eq!(
        observed.outcome,
        Ok((DoneReason::Completed, Some("thread-1".into()))),
        "{observed:?}"
    );
    assert_eq!(
        observed.events.first(),
        Some(&TurnEvent::Output("asking".into()))
    );
    assert!(
        observed
            .events
            .contains(&TurnEvent::Output("finished".into()))
    );
    assert!(
        observed
            .events
            .iter()
            .any(|event| matches!(event, TurnEvent::Usage(usage) if usage.tokens_in > 0))
    );
    assert_eq!(
        observed.events.last(),
        Some(&TurnEvent::Done(DoneReason::Completed))
    );
    assert_eq!(observed.approval_policy, json!("on-request"));
}

#[test]
fn hs2_mp8zrq_approvals_reach_the_host_bridge_and_its_decision_reaches_codex() {
    hotsheet_ai_drive::install();
    let allowed = conformance(
        &approvals(),
        || Some((Person::Answers(Decision::Allow), Vec::new())),
        None,
    );
    completed_turn(&allowed);
    assert_eq!(
        allowed.shown,
        shown_both(),
        "a person sees the same requests"
    );
    assert_eq!((allowed.removed, allowed.pending_after), (0, 0));
    assert_eq!(
        allowed.replies,
        vec![
            ("approval-1".to_string(), json!({ "decision": "accept" })),
            ("approval-2".to_string(), json!({ "decision": "approved" })),
        ]
    );

    let denied = conformance(
        &approvals(),
        || Some((Person::Answers(Decision::Deny), Vec::new())),
        None,
    );
    completed_turn(&denied);
    assert_eq!(denied.shown, shown_both());
    assert_eq!(
        denied.replies,
        vec![
            ("approval-1".to_string(), json!({ "decision": "decline" })),
            (
                "approval-2".to_string(),
                json!({ "decision": { "denied": { "rejection": "Hot Sheet declined this request." } } })
            ),
        ]
    );
    // Every value Codex received is one its pinned schema accepts.
    for (observed, _) in [(&allowed, ()), (&denied, ())] {
        for ((_, reply), method) in observed.replies.iter().zip([COMMAND, LEGACY]) {
            assert!(
                fixture_decisions(method).contains(&decision_name(reply)),
                "{method}: {reply}"
            );
        }
    }
}

#[test]
fn hs2_mp8zrq_an_unanswered_approval_times_out_to_a_denial() {
    hotsheet_ai_drive::install();
    let observed = conformance(
        &approvals()[..1],
        || Some((Person::Silent, Vec::new())),
        Some(Duration::from_millis(300)),
    );
    completed_turn(&observed);
    assert_eq!(observed.shown, shown_both()[..1].to_vec());
    assert_eq!((observed.removed, observed.pending_after), (1, 0));
    assert_eq!(
        observed.replies,
        vec![("approval-1".to_string(), json!({ "decision": "decline" }))]
    );
}

#[test]
fn hs2_mp8zrq_a_withdrawn_request_is_declined_and_leaves_no_prompt() {
    hotsheet_ai_drive::install();
    let observed = conformance(&approvals(), || Some((Person::Cancels, Vec::new())), None);
    completed_turn(&observed);
    assert_eq!(observed.shown, shown_both());
    assert_eq!((observed.removed, observed.pending_after), (2, 0));
    assert_eq!(
        observed
            .replies
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["approval-1", "approval-2"]
    );
    assert_eq!(observed.replies[0].1, json!({ "decision": "decline" }));
}

#[test]
fn hs2_mp8zrq_a_headless_turn_declines_and_a_rule_answers_without_a_prompt() {
    hotsheet_ai_drive::install();
    // No bridge: declined in the plugin as in process (HS2-0G1FP6); nobody is asked.
    let headless = conformance(&approvals()[..1], || None, None);
    completed_turn(&headless);
    assert!(headless.shown.is_empty());
    assert_eq!(
        headless.replies,
        vec![("approval-1".to_string(), json!({ "decision": "decline" }))]
    );

    // A remembered allow rule in the host bridge answers at once, with nothing shown.
    let rule = || PermissionRule {
        project: PROJECT.into(),
        tool: COMMAND.into(),
        action: "rm -rf build".into(),
        exact_action: None,
        pattern: None,
        description: None,
        decision: Decision::Allow,
        persist: false,
        connection: None,
        tool_wide: false,
    };
    let ruled = conformance(
        &approvals()[..1],
        || Some((Person::Silent, vec![rule()])),
        None,
    );
    completed_turn(&ruled);
    assert!(ruled.shown.is_empty(), "{ruled:?}");
    assert_eq!(
        ruled.replies,
        vec![("approval-1".to_string(), json!({ "decision": "accept" }))]
    );
}

/// Two connections run at once through one plugin process, each parked on its own
/// approval. Answering the second connection first, then the first, gives each tool only
/// its own decision: request ids and connections never cross.
#[test]
fn hs2_mp8zrq_interleaved_prompts_of_two_turns_are_answered_out_of_order() {
    hotsheet_ai_drive::install();
    for wire in [Wire::Json, Wire::Protobuf] {
        for route in [Route::InProcess, Route::Plugin] {
            let root = tempfile::tempdir().expect("temp dir");
            let host = drive_host(root.path(), wire);
            let plugin = codex_tool(&root.path().join("tool"));
            let cwd = root.path().join("work");
            std::fs::create_dir_all(&cwd).expect("cwd");
            let bridge = Arc::new(SharedPermissionBridge::default());
            let (shown_tx, shown) = channel::<PermissionRequest>();
            bridge.set_on_pending(move |request| {
                // A closed channel only means the test stopped watching.
                let _ = shown_tx.send(request.clone());
            });
            let turns: Vec<_> = ["conn-a", "conn-b"]
                .into_iter()
                .map(|conn| {
                    let record = root.path().join(format!("record-{conn}"));
                    let mut t = trigger(&cwd, conn, &record, &approvals()[..1]);
                    t.permission_bridge = Some(Arc::clone(&bridge));
                    let host = Arc::clone(&host);
                    let plugin = plugin.clone();
                    let handle = std::thread::spawn(move || run(&host, route, &plugin, &t));
                    (conn, record, handle)
                })
                .collect();
            let mut asked: Vec<PermissionRequest> = (0..2)
                .map(|_| shown.recv_timeout(WAIT).expect("both turns ask"))
                .collect();
            assert_eq!(
                bridge.pending().len(),
                2,
                "{wire:?} {route:?}: both wait at once"
            );
            asked.sort_by(|a, b| b.connection.cmp(&a.connection));
            // conn-b first (deny), then conn-a (allow).
            for request in &asked {
                let decision = if request.connection == "conn-a" {
                    Decision::Allow
                } else {
                    Decision::Deny
                };
                assert!(bridge.resolve(request.id, decision, Scope::Once).is_some());
            }
            for (conn, record, handle) in turns {
                let observed = handle.join().expect("turn");
                assert_eq!(
                    observed.outcome,
                    Ok((DoneReason::Completed, Some("thread-1".into()))),
                    "{wire:?} {route:?} {conn}"
                );
                let expected = if conn == "conn-a" {
                    "accept"
                } else {
                    "decline"
                };
                assert_eq!(
                    recorded(&record).0,
                    vec![("approval-1".to_string(), json!({ "decision": expected }))],
                    "{wire:?} {route:?} {conn}"
                );
            }
            assert!(bridge.pending().is_empty());
            host.shutdown_all();
        }
    }
}

/// A scripted shared Codex daemon: a WebSocket server on the control socket of a
/// `CODEX_HOME`, as `codex app-server daemon start` leaves behind. Each connection opens a
/// thread, raises one command approval during its turn, records the reply and completes.
#[cfg(unix)]
fn scripted_daemon(socket: std::path::PathBuf, replies: Arc<Mutex<Vec<Value>>>) {
    let (ready_tx, ready) = channel::<()>();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async move {
            use futures_util::{SinkExt, StreamExt};
            use tokio_tungstenite::tungstenite::Message;

            let listener = tokio::net::UnixListener::bind(&socket).expect("bind control socket");
            ready_tx.send(()).expect("ready");
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let replies = Arc::clone(&replies);
                tokio::spawn(async move {
                    let ws = tokio_tungstenite::accept_async(stream)
                        .await
                        .expect("upgrade");
                    let (mut write, mut read) = ws.split();
                    while let Some(Ok(Message::Text(text))) = read.next().await {
                        let message: Value = serde_json::from_str(&text).expect("json");
                        let method = message["method"].as_str().unwrap_or("").to_string();
                        let id = message.get("id").cloned();
                        let respond =
                            |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
                        let mut out = Vec::new();
                        match method.as_str() {
                            "initialize" => out.push(respond(json!({ "userAgent": "daemon" }))),
                            "initialized" => {}
                            "thread/start" => {
                                out.push(respond(json!({ "thread": { "id": "thread-d" } })));
                            }
                            "turn/start" => {
                                out.push(respond(json!({ "turn": { "id": "turn-1" } })));
                                out.push(json!({ "jsonrpc": "2.0", "id": "approval-1",
                                    "method": COMMAND,
                                    "params": { "threadId": "thread-d", "turnId": "turn-1",
                                        "command": ["make", "release"] } }));
                            }
                            "" => {
                                replies.lock().unwrap().push(message.clone());
                                out.push(json!({ "jsonrpc": "2.0",
                                    "method": "item/agentMessage/delta",
                                    "params": { "threadId": "thread-d", "turnId": "turn-1",
                                        "itemId": "answer", "delta": "shipped" } }));
                                out.push(json!({ "jsonrpc": "2.0", "method": "turn/completed",
                                    "params": { "threadId": "thread-d",
                                        "turn": { "id": "turn-1", "status": "completed" } } }));
                            }
                            _ => {
                                if id.is_some() {
                                    out.push(respond(json!({})));
                                }
                            }
                        }
                        for message in out {
                            if write
                                .send(Message::Text(message.to_string().into()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                });
            }
        });
    });
    ready
        .recv_timeout(WAIT)
        .expect("the daemon bound its socket");
}

/// HS2-MP8ZRQ: a shared-daemon turn (HS2-B7C66H) through the plugin. The plugin starts the
/// daemon for the turn's isolated `CODEX_HOME` with exactly the environment a host start
/// gives it (not the plugin's cleared one), attaches over the WebSocket control socket, and
/// the daemon's approval reaches the host bridge. Both routes match.
#[cfg(unix)]
#[test]
fn hs2_mp8zrq_a_shared_daemon_turn_starts_and_attaches_from_the_plugin() {
    hotsheet_ai_drive::install();
    use std::os::unix::fs::PermissionsExt;

    // A short directory: the control socket path must fit a Unix socket address.
    let root = tempfile::tempdir_in("/tmp").expect("temp dir");
    let codex_home = root.path().join("ch");
    std::fs::create_dir_all(codex_home.join("app-server-control")).expect("control dir");
    let replies = Arc::new(Mutex::new(Vec::new()));
    scripted_daemon(
        hotsheet_ai_drive::codex_control_socket_path(&codex_home),
        Arc::clone(&replies),
    );
    // A `codex app-server daemon start` stand-in that records what it was started with.
    let program = root.path().join("codex");
    std::fs::write(
        &program,
        "#!/bin/sh\n[ \"$*\" = \"app-server daemon start\" ] || exit 9\nenv > \"$CODEX_HOME/started.env\"\n",
    )
    .expect("program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let plugin = codex_tool_running(&root.path().join("tool"), &program.display().to_string());

    let started = || -> std::collections::BTreeMap<String, String> {
        std::fs::read_to_string(codex_home.join("started.env"))
            .expect("the daemon start ran")
            .lines()
            .filter_map(|line| line.split_once('='))
            // The shell's own bookkeeping, and the directory it was started in.
            .filter(|(name, _)| !matches!(*name, "PWD" | "OLDPWD" | "SHLVL" | "_"))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    for wire in [Wire::Json, Wire::Protobuf] {
        let host = drive_host(&root.path().join(format!("{wire:?}")), wire);
        let mut seen = Vec::new();
        for route in [Route::InProcess, Route::Plugin] {
            let desk = desk(Vec::new(), Person::Answers(Decision::Allow), 1);
            let mut t = trigger(root.path(), "conn-d", &root.path().join("unused"), &[]);
            t.env = vec![("CODEX_HOME".to_string(), codex_home.display().to_string())];
            t.shared_daemon = true;
            t.permission_bridge = Some(Arc::clone(&desk.bridge));
            let observed = run(&host, route, &plugin, &t);
            let shown = desk.person.join().expect("person");
            assert_eq!(
                observed.outcome,
                Ok((DoneReason::Completed, Some("thread-d".into()))),
                "{wire:?} {route:?}"
            );
            assert_eq!(shown.len(), 1, "{wire:?} {route:?}");
            assert_eq!(
                (shown[0].tool.as_str(), shown[0].action.as_str()),
                (COMMAND, "make release")
            );
            let env = started();
            assert_eq!(
                env.get("CODEX_HOME").map(String::as_str),
                codex_home.to_str()
            );
            assert!(
                env.contains_key("CARGO_MANIFEST_DIR"),
                "{route:?}: the host's environment, not the plugin's cleared one"
            );
            assert!(!env.contains_key("HOTSHEET_PLUGIN_DATA_DIR"), "{route:?}");
            seen.push((observed.events, env));
        }
        assert_eq!(seen[0], seen[1], "{wire:?}: the same turn and daemon start");
        host.shutdown_all();
    }
    let replies = replies.lock().unwrap();
    assert_eq!(replies.len(), 4);
    assert!(
        replies
            .iter()
            .all(|reply| reply["result"] == json!({ "decision": "accept" })),
        "{replies:?}"
    );
}
