//! Drive conformance (`docs/13` §13.7), minus the `hs-fake-agent` parts (HS2-64):
//! `run` with an injected spawner reports the exact command; the `TurnHandle` goes
//! busy → done; interrupt acts; absent caps are false. Plus a real-process check of the
//! `SystemSpawner` adapter.

use super::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

// ---- a fake spawner + process ----------------------------------------------------

struct FakeProc {
    alive: bool,
    code: i32,
    killed: Rc<Cell<bool>>,
}
impl SpawnedProcess for FakeProc {
    fn is_running(&mut self) -> bool {
        self.alive
    }
    fn wait(&mut self) -> i32 {
        self.alive = false;
        self.code
    }
    fn kill(&mut self) {
        self.killed.set(true);
        self.alive = false;
    }
}

struct FakeSpawner {
    last: RefCell<Option<SpawnSpec>>,
    code: i32,
    killed: Rc<Cell<bool>>,
}
impl FakeSpawner {
    fn new(code: i32) -> Self {
        Self {
            last: RefCell::new(None),
            code,
            killed: Rc::new(Cell::new(false)),
        }
    }
    fn last(&self) -> SpawnSpec {
        self.last.borrow().clone().expect("run() spawned something")
    }
}
impl ProcessSpawner for FakeSpawner {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Box<dyn SpawnedProcess>> {
        *self.last.borrow_mut() = Some(spec.clone());
        Ok(Box::new(FakeProc {
            alive: true,
            code: self.code,
            killed: self.killed.clone(),
        }))
    }
}

fn ctx<'a>(spawner: &'a FakeSpawner, cwd: &str) -> DriveCtx<'a> {
    DriveCtx {
        cwd: PathBuf::from(cwd),
        model: None,
        effort: None,
        spawner,
        env: Vec::new(),
        app_server: None,
        channel: None,
        acp: None,
    }
}

// ---- a fake codex app-server daemon ----------------------------------------------

struct FakeTurn {
    running: bool,
    outcome: AppServerOutcome,
    interrupted: Rc<Cell<bool>>,
}
impl AppServerTurn for FakeTurn {
    fn is_running(&mut self) -> bool {
        self.running
    }
    fn wait(&mut self) -> AppServerOutcome {
        self.running = false;
        self.outcome.clone()
    }
    fn interrupt(&mut self) {
        self.interrupted.set(true);
        self.running = false;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturedAppServerTurn {
    thread_id: String,
    content: String,
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Default)]
struct FakeAppServer {
    opened: RefCell<Option<(Option<String>, PathBuf)>>, // (resume, cwd)
    last_turn: RefCell<Option<CapturedAppServerTurn>>,
    interrupted: Rc<Cell<bool>>,
    fail: bool,
}
impl AppServerClient for FakeAppServer {
    fn open_thread(
        &self,
        resume: Option<&str>,
        cwd: &std::path::Path,
    ) -> Result<String, AppServerError> {
        if self.fail {
            return Err(AppServerError::Unavailable("daemon down".into()));
        }
        *self.opened.borrow_mut() = Some((resume.map(str::to_string), cwd.to_path_buf()));
        Ok(resume
            .map(str::to_string)
            .unwrap_or_else(|| "thread-1".to_string()))
    }
    fn start_turn(
        &self,
        thread_id: &str,
        content: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<Box<dyn AppServerTurn>, AppServerError> {
        *self.last_turn.borrow_mut() = Some(CapturedAppServerTurn {
            thread_id: thread_id.to_string(),
            content: content.to_string(),
            model: model.map(str::to_string),
            effort: effort.map(str::to_string),
        });
        Ok(Box::new(FakeTurn {
            running: true,
            outcome: AppServerOutcome::Completed,
            interrupted: self.interrupted.clone(),
        }))
    }
}

fn appctx<'a>(spawner: &'a FakeSpawner, app: &'a FakeAppServer, cwd: &str) -> DriveCtx<'a> {
    DriveCtx {
        cwd: PathBuf::from(cwd),
        model: None,
        effort: None,
        spawner,
        env: Vec::new(),
        app_server: Some(app),
        channel: None,
        acp: None,
    }
}

// ---- the checklist ---------------------------------------------------------------

#[test]
fn spawn_drive_reports_the_exact_command_and_completes() {
    let spawner = FakeSpawner::new(0);
    let drive = SpawnDrive::codex();
    assert_eq!(drive.info().transport, Transport::Spawn);
    assert!(drive.supports_interrupt());

    let mut turn = drive
        .run(
            &Target::default(),
            "work the top ticket",
            &ctx(&spawner, "/work"),
        )
        .unwrap();

    // reports the exact content it would send (no real tool)
    let spec = spawner.last();
    assert_eq!(spec.program, "codex");
    assert_eq!(spec.args, vec!["exec", "work the top ticket"]);
    assert_eq!(spec.cwd, PathBuf::from("/work"));
    assert_eq!(spec.stdin, None);

    // busy → done
    assert!(turn.is_busy());
    assert_eq!(turn.wait(), DoneReason::Completed);
    assert!(!turn.is_busy());
    assert_eq!(turn.wait(), DoneReason::Completed, "wait is idempotent");
}

#[test]
fn spawn_drive_applies_runtime_model_and_effort_before_the_prompt() {
    let spawner = FakeSpawner::new(0);
    let mut selected = ctx(&spawner, "/work");
    selected.model = Some("gemini-3.1-pro-high".into());
    selected.effort = Some("high".into());
    let _turn = SpawnDrive::agy()
        .run(&Target::default(), "work", &selected)
        .unwrap();
    assert_eq!(
        spawner.last().args,
        [
            "--print",
            "--model",
            "gemini-3.1-pro-high",
            "--effort",
            "high",
            "work"
        ]
    );
}

#[test]
fn a_nonzero_exit_is_failed() {
    let spawner = FakeSpawner::new(3);
    let mut turn = SpawnDrive::codex()
        .run(&Target::default(), "x", &ctx(&spawner, "/w"))
        .unwrap();
    assert_eq!(
        turn.wait(),
        DoneReason::Failed {
            exit_code: 3,
            message: None,
            error_type: None,
            provider_limit: None,
        }
    );
}

#[test]
fn interrupt_kills_the_turn() {
    let spawner = FakeSpawner::new(0);
    let mut turn = SpawnDrive::codex()
        .run(&Target::default(), "x", &ctx(&spawner, "/w"))
        .unwrap();
    assert!(turn.is_busy());
    assert!(turn.interrupt(), "codex drive supports interrupt");
    assert!(spawner.killed.get(), "the process was killed");
    assert!(!turn.is_busy());
    assert_eq!(turn.wait(), DoneReason::Interrupted);
}

#[test]
fn content_via_stdin_and_absent_interrupt_cap() {
    let drive = SpawnDrive::new(SpawnConfig {
        program: "some-tool".into(),
        args: vec!["-p".into()],
        content: ContentMode::Stdin,
        interrupt: false,
        resume_flag: None,
        model_flag: None,
        effort_flag: None,
        model_catalog: None,
        error_line: None,
    });
    // absence is the signal
    assert!(!drive.supports_interrupt());
    let spec = drive.spec("hello", std::path::Path::new("/w"), None);
    assert_eq!(spec.args, vec!["-p"], "content did NOT go into args");
    assert_eq!(spec.stdin.as_deref(), Some("hello"));

    // a turn from a non-interruptible drive won't act on interrupt
    let spawner = FakeSpawner::new(0);
    let mut turn = drive
        .run(&Target::default(), "hello", &ctx(&spawner, "/w"))
        .unwrap();
    assert!(!turn.interrupt());
    assert_eq!(turn.wait(), DoneReason::Completed);
}

#[test]
fn agy_drive_resumes_a_conversation() {
    let drive = SpawnDrive::agy();
    assert_eq!(drive.info().transport, Transport::Spawn);
    // Fresh conversation → no --conversation.
    let fresh = drive.spec("do it", std::path::Path::new("/w"), None);
    assert_eq!(fresh.program, "agy");
    assert_eq!(fresh.args, vec!["--print", "do it"]);
    // Resume → inject `--conversation <id>` before the prompt (continuous thread).
    let resumed = drive.spec("keep going", std::path::Path::new("/w"), Some("conv-7"));
    assert_eq!(
        resumed.args,
        vec!["--print", "--conversation", "conv-7", "keep going"]
    );
}

// ---- plugins -> drive -> registry glue (host) ------------------------------------

#[test]
fn trigger_codex_uses_the_app_server_and_registers_a_connection() {
    let spawner = FakeSpawner::new(0);
    let app = FakeAppServer::default();
    let mut reg = ConnectionRegistry::new(5_000);
    let codex = hotsheet_plugins::find_in("codex", &[]).expect("codex plugin");

    // codex is driven via the persistent app-server (not a spawn).
    assert_eq!(
        drive_for(&codex).unwrap().info().transport,
        Transport::AppServer
    );

    let out = trigger(
        &codex,
        TriggerRequest {
            project: "/proj",
            role: Role::Main,
            conn_id: "sess-1".into(),
            content: "work the top ticket",
            resume: None,
            now_ms: 1_000,
        },
        &appctx(&spawner, &app, "/proj"),
        &mut reg,
    )
    .unwrap();

    // a connection registered as an app-server transport + marked busy
    let c = reg.get("sess-1").unwrap();
    assert_eq!(c.tool, "codex");
    assert_eq!(c.transport, Transport::AppServer);
    assert!(reg.is_busy("sess-1", 1_000));

    // it opened a NEW thread (no resume) and sent the turn — no process spawned
    assert_eq!(app.opened.borrow().as_ref().unwrap().0, None);
    assert_eq!(
        app.last_turn.borrow().as_ref().unwrap().content,
        "work the top ticket"
    );
    assert!(
        spawner.last.borrow().is_none(),
        "app-server drive spawns no process"
    );

    let mut turn = out.turn;
    assert_eq!(turn.wait(), DoneReason::Completed);
}

#[test]
fn app_server_drive_resumes_a_thread_and_interrupts() {
    let spawner = FakeSpawner::new(0);
    let app = FakeAppServer::default();
    let drive = AppServerDrive::new();
    assert_eq!(drive.info().transport, Transport::AppServer);
    assert!(drive.supports_interrupt());

    // Target selects the thread to resume.
    let mut turn = drive
        .run(
            &Target(Some("thread-42".into())),
            "continue",
            &appctx(&spawner, &app, "/w"),
        )
        .unwrap();
    assert_eq!(
        app.opened.borrow().as_ref().unwrap().0.as_deref(),
        Some("thread-42")
    );
    assert!(turn.is_busy());
    assert!(turn.interrupt());
    assert!(app.interrupted.get());
    assert_eq!(turn.wait(), DoneReason::Interrupted);
}

#[test]
fn app_server_drive_passes_per_turn_model_and_effort() {
    let spawner = FakeSpawner::new(0);
    let app = FakeAppServer::default();
    let mut context = appctx(&spawner, &app, "/w");
    context.model = Some("gpt-5.4".into());
    context.effort = Some("high".into());
    let mut turn = AppServerDrive::new()
        .run(&Target::default(), "continue", &context)
        .unwrap();
    assert_eq!(turn.wait(), DoneReason::Completed);
    let sent = app.last_turn.borrow();
    let sent = sent.as_ref().unwrap();
    assert_eq!(sent.thread_id, "thread-1");
    assert_eq!(sent.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(sent.effort.as_deref(), Some("high"));
}

#[test]
fn app_server_drive_errors_without_a_connection() {
    let spawner = FakeSpawner::new(0);
    // No app_server in the ctx. (Box<dyn TurnHandle> isn't Debug, so match.)
    match AppServerDrive::new().run(&Target::default(), "x", &ctx(&spawner, "/w")) {
        Err(DriveError::NotConnected(_)) => {}
        _ => panic!("expected NotConnected"),
    }

    // A daemon-down client surfaces as an app-server error.
    let app = FakeAppServer {
        fail: true,
        ..Default::default()
    };
    match AppServerDrive::new().run(&Target::default(), "x", &appctx(&spawner, &app, "/w")) {
        Err(DriveError::AppServer(_)) => {}
        _ => panic!("expected AppServer error"),
    }
}

#[test]
fn claude_is_drivable_via_the_channel_transport() {
    let claude = hotsheet_plugins::find_in("claude", &[]).expect("claude plugin");
    let drive = drive_for(&claude).expect("claude declares a channel drive");
    assert_eq!(drive.info().transport, Transport::ClaudeChannel);
    assert!(
        drive.supports_interrupt(),
        "Stop ends the per-turn claude process (HS2-V0SWSM)"
    );
    assert!(
        claude.manifest.drive.as_ref().unwrap().interrupt,
        "the manifest declares the interrupt capability"
    );
}

// ---- the real AppServerClient over a scripted daemon (HS2-112) -------------------

use crate::codex::CodexAppServer;
use crate::codex::scripted::{ScriptedDaemon, TurnMode};

#[test]
fn codex_client_starts_a_thread_and_completes_a_turn() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoComplete)).unwrap();
    let thread = cx
        .open_thread(None, std::path::Path::new("/work/proj"))
        .unwrap();
    assert_eq!(thread, "thread-1", "new thread id from thread/start");
    // The opened thread id is exposed for cross-turn resume (HS2-3C1XK3).
    assert_eq!(cx.session_id().as_deref(), Some("thread-1"));

    let mut turn = cx
        .start_turn(&thread, "work the top ticket", None, None)
        .unwrap();
    assert_eq!(turn.wait(), AppServerOutcome::Completed);
    assert!(!turn.is_running());
    assert_eq!(
        turn.wait(),
        AppServerOutcome::Completed,
        "wait is idempotent"
    );
    // The turn's token usage is captured from the notification immediately before completion.
    let usage = turn.usage().expect("completed turn reports usage");
    assert_eq!(usage.model, None, "Codex 0.148's usage event has no model");
    assert_eq!((usage.tokens_in, usage.tokens_out), (1200, 340));
}

/// HS2-NHRDMW: the selected approval policy rides `thread/start` and `thread/resume`, the
/// sandbox stays `workspace-write`, and a non-Codex mode (a Claude value) keeps `never`.
#[test]
fn codex_client_opens_threads_with_the_selected_approval_policy() {
    let (daemon, log) = ScriptedDaemon::recording(TurnMode::AutoComplete);
    let cx = CodexAppServer::connect(daemon).unwrap();
    let policies = |method: &str| -> Vec<(String, String)> {
        log.lock()
            .unwrap()
            .iter()
            .filter(|message| message["method"] == method)
            .map(|message| {
                (
                    message["params"]["approvalPolicy"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                    message["params"]["sandbox"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let cwd = std::path::Path::new("/w");
    cx.open_thread(None, cwd).unwrap();
    cx.set_approval_policy(Some("on-request"));
    cx.open_thread(Some("thread-7"), cwd).unwrap();
    cx.set_approval_policy(Some("acceptEdits"));
    cx.open_thread(Some("thread-7"), cwd).unwrap();
    cx.set_approval_policy(Some("untrusted"));
    cx.open_thread(None, cwd).unwrap();
    let ws = "workspace-write".to_string();
    assert_eq!(
        policies("thread/start"),
        [
            ("never".to_string(), ws.clone()),
            ("untrusted".into(), ws.clone())
        ]
    );
    assert_eq!(
        policies("thread/resume"),
        [("on-request".to_string(), ws.clone()), ("never".into(), ws)]
    );
    for mode in crate::codex::CODEX_APPROVAL_POLICIES {
        assert_eq!(crate::codex::codex_approval_policy(Some(mode)), mode);
    }
    assert_eq!(crate::codex::codex_approval_policy(None), "never");
}

#[test]
fn codex_client_reads_the_paginated_visible_runtime_model_catalog() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoComplete)).unwrap();
    let catalog = cx.list_models().unwrap();
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["runtime-default", "runtime-fast"]
    );
    assert_eq!(catalog.models[0].effort_levels, ["medium", "high"],);
    assert_eq!(catalog.models[0].default_effort.as_deref(), Some("medium"));
    assert!(catalog.models[0].is_default);
    assert_eq!(catalog.models[1].label, "Runtime Fast");
}

#[test]
fn codex_client_streams_native_activity_and_agent_output_before_done() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoComplete)).unwrap();
    let thread = cx.open_thread(None, std::path::Path::new("/w")).unwrap();
    let mut turn = cx.start_turn(&thread, "work", None, None).unwrap();
    // HS2-90FMR2: the command is announced as in flight when it starts; the reasoning item and
    // another thread's item are not.
    let started = turn.next_event().unwrap();
    match &started {
        TurnEvent::NativeActivity { source, payload } => {
            assert_eq!(source, "codex-item-started");
            assert_eq!(payload["id"], "item-1");
            assert_eq!(payload["status"], "inProgress");
        }
        other => panic!("expected a started item, got {other:?}"),
    }
    assert_eq!(
        crate::tool_progress::tool_transition(&started),
        Some(crate::tool_progress::ToolTransition::Started {
            id: Some("item-1".into()),
            name: "Shell".into()
        })
    );
    let completed = turn.next_event().unwrap();
    match &completed {
        TurnEvent::NativeActivity { source, payload } => {
            assert_eq!(source, "codex-transcript");
            assert_eq!(payload["type"], "commandExecution");
            assert_eq!(payload["command"], "cargo test");
        }
        other => panic!("expected native activity, got {other:?}"),
    }
    assert_eq!(
        crate::tool_progress::tool_transition(&completed),
        Some(crate::tool_progress::ToolTransition::Finished {
            id: Some("item-1".into()),
            name: Some("Shell".into())
        })
    );
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Output("Today is Thursday.".into()))
    );
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Completed))
    );
    assert_eq!(turn.next_event(), None);
}

#[test]
fn codex_client_resumes_a_thread_by_id() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoComplete)).unwrap();
    // Resuming echoes the requested thread id back (thread/resume by threadId).
    let thread = cx
        .open_thread(Some("thread-42"), std::path::Path::new("/w"))
        .unwrap();
    assert_eq!(thread, "thread-42");
    // The resumed thread id is surfaced as the session id (cross-turn resume, HS2-3C1XK3).
    assert_eq!(cx.session_id().as_deref(), Some("thread-42"));
    let mut turn = cx.start_turn(&thread, "keep going", None, None).unwrap();
    assert_eq!(turn.wait(), AppServerOutcome::Completed);
}

#[test]
fn codex_client_maps_a_failed_turn() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoFail)).unwrap();
    let thread = cx.open_thread(None, std::path::Path::new("/w")).unwrap();
    let mut turn = cx.start_turn(&thread, "x", None, None).unwrap();
    match turn.wait() {
        AppServerOutcome::Failed(msg) => assert_eq!(msg, "boom"),
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn codex_client_reports_a_long_running_command_as_in_flight_until_interrupted() {
    // HS2-90FMR2: a command that never completes is in flight from its `item/started`.
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::ToolUntilInterrupt)).unwrap();
    let thread = cx.open_thread(None, std::path::Path::new("/w")).unwrap();
    let mut turn = cx.start_turn(&thread, "run the suite", None, None).unwrap();
    let started = turn.next_event().unwrap();
    assert_eq!(
        crate::tool_progress::tool_transition(&started),
        Some(crate::tool_progress::ToolTransition::Started {
            id: Some("item-long".into()),
            name: "Shell".into()
        })
    );
    assert!(turn.is_running(), "the command keeps the turn running");
    turn.interrupt();
    assert!(!turn.is_running());
}

#[test]
fn codex_client_interrupts_a_running_turn() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::UntilInterrupt)).unwrap();
    let thread = cx.open_thread(None, std::path::Path::new("/w")).unwrap();
    let mut turn = cx.start_turn(&thread, "long task", None, None).unwrap();
    assert!(turn.is_running(), "no turn/completed until interrupt");
    turn.interrupt();
    assert!(!turn.is_running());
}

#[test]
fn codex_client_drives_the_appserver_drive_end_to_end() {
    // The real client behind the AppServerDrive: a full trigger, no process spawned.
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoComplete)).unwrap();
    let spawner = FakeSpawner::new(0);
    let ctx = DriveCtx {
        cwd: PathBuf::from("/proj"),
        model: None,
        effort: None,
        spawner: &spawner,
        env: Vec::new(),
        app_server: Some(&cx),
        channel: None,
        acp: None,
    };
    let mut turn = AppServerDrive::new()
        .run(&Target::default(), "work the top ticket", &ctx)
        .unwrap();
    assert_eq!(turn.wait(), DoneReason::Completed);
    assert!(
        spawner.last.borrow().is_none(),
        "app-server drive spawns no process"
    );
}

#[test]
fn codex_appserver_drive_retains_failed_message_in_stream_and_wait() {
    let cx = CodexAppServer::connect(ScriptedDaemon::new(TurnMode::AutoFail)).unwrap();
    let spawner = FakeSpawner::new(0);
    let ctx = DriveCtx {
        cwd: PathBuf::from("/proj"),
        model: None,
        effort: None,
        spawner: &spawner,
        env: Vec::new(),
        app_server: Some(&cx),
        channel: None,
        acp: None,
    };
    let mut turn = AppServerDrive::new()
        .run(&Target::default(), "work", &ctx)
        .unwrap();
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::failed(1, "boom")))
    );
    assert_eq!(turn.next_event(), None);
    assert_eq!(turn.wait(), DoneReason::failed(1, "boom"));
    assert_eq!(turn.wait(), DoneReason::failed(1, "boom"));
}

/// LIVE, gated: a real `codex app-server` turn against a persistent codex process. Off by
/// default (and even under `--ignored` it needs `HOTSHEET_CODEX_LIVE=1`), because it needs
/// Codex creds and invokes the model. Run under the HS2-103 launch safety (isolated
/// `CODEX_HOME`, no HS1-reachable MCP). Proves the real `StdioTransport` + `CodexAppServer`
/// drive one persistent instance through a complete turn (no process per play).
#[test]
#[ignore = "live: needs a real codex + creds; set HOTSHEET_CODEX_LIVE=1"]
fn codex_live_turn_against_the_daemon() {
    if std::env::var("HOTSHEET_CODEX_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CODEX_LIVE=1 to run the live codex turn");
        return;
    }
    let program = std::env::var("HOTSHEET_CODEX_BIN").unwrap_or_else(|_| "codex".into());
    let cwd = std::env::var("CODEX_LIVE_CWD")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let source_home = crate::launch_safety::default_codex_home();
    let isolated = crate::launch_safety::IsolatedCodexHome::create(
        &source_home,
        "hotsheet-disabled",
        &fixture_program::path(),
        &["--exit".into(), "1".into()],
    )
    .expect("isolated MCP-free CODEX_HOME");
    let env = vec![(
        "CODEX_HOME".to_string(),
        isolated.path().display().to_string(),
    )];
    let transport =
        crate::codex::StdioTransport::spawn(&program, &cwd, &env).expect("app-server spawn");
    let cx = CodexAppServer::connect(transport).expect("initialize handshake");
    let thread = cx.open_thread(None, &cwd).expect("thread/start");
    eprintln!("live: opened thread {thread}");
    let mut turn = cx
        .start_turn(
            &thread,
            "Run `pwd`, then reply with only the word: pong",
            None,
            None,
        )
        .expect("turn/start");
    let mut saw_native = false;
    let outcome = loop {
        match turn.next_event() {
            Some(TurnEvent::NativeActivity { source, payload }) => {
                eprintln!(
                    "live: native activity source={source} type={:?}",
                    payload.get("type")
                );
                saw_native = true;
            }
            Some(TurnEvent::Done(DoneReason::Completed)) => break AppServerOutcome::Completed,
            Some(TurnEvent::Done(reason)) => {
                break AppServerOutcome::Failed(format!("{reason:?}"));
            }
            Some(_) => {}
            None => break turn.wait(),
        }
    };
    eprintln!("live: turn outcome = {outcome:?}");
    assert!(
        saw_native,
        "live turn captures at least one completed transcript item"
    );
    assert_eq!(
        outcome,
        AppServerOutcome::Completed,
        "live turn should complete"
    );
    let usage = turn
        .usage()
        .expect("live turn/completed must expose parseable token usage");
    eprintln!("live: usage {usage:?}");
    assert!(usage.tokens_in > 0, "live turn reports input tokens");
    assert!(usage.tokens_out > 0, "live turn reports output tokens");
}

// ---- the shared-daemon WebSocket transport over a scripted WS daemon (HS2-115) ----

/// A scripted WebSocket "daemon": binds a Unix socket, upgrades one connection with
/// `accept_async` (exactly like the real codex control socket), and answers the
/// `initialize`/`thread/start`/`turn/start` JSON-RPC as text frames — so the real
/// [`UdsWsTransport`] and [`CodexAppServer`] are exercised end to end over a WebSocket with
/// no codex. It signals `ready` only after the listener binds so the client can't race it.
#[cfg(unix)]
fn spawn_scripted_ws_daemon(sock: std::path::PathBuf) -> std::sync::mpsc::Receiver<()> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            use futures_util::{SinkExt, StreamExt};
            use serde_json::{Value, json};
            use tokio_tungstenite::tungstenite::Message;

            let listener = tokio::net::UnixListener::bind(&sock).expect("bind uds");
            ready_tx.send(()).unwrap();

            let (stream, _) = listener.accept().await.expect("accept");
            let ws = tokio_tungstenite::accept_async(stream)
                .await
                .expect("ws upgrade");
            let (mut write, mut read) = ws.split();

            while let Some(Ok(Message::Text(t))) = read.next().await {
                let v: Value = serde_json::from_str(&t).expect("client sends valid JSON");
                let method = v.get("method").and_then(Value::as_str).unwrap_or("");
                let id = v.get("id").cloned();
                let mut out: Vec<Value> = Vec::new();
                match method {
                    "initialize" => {
                        if let Some(id) = &id {
                            out.push(json!({"jsonrpc":"2.0","id":id,
                                "result":{"userAgent":"codex/test"}}));
                        }
                    }
                    "initialized" => {}
                    "thread/start" => {
                        if let Some(id) = &id {
                            out.push(json!({"jsonrpc":"2.0","id":id,
                                "result":{"thread":{"id":"thread-1"}}}));
                        }
                    }
                    "turn/start" => {
                        let thread_id = v
                            .pointer("/params/threadId")
                            .and_then(Value::as_str)
                            .unwrap_or("thread-1")
                            .to_string();
                        if let Some(id) = &id {
                            out.push(json!({"jsonrpc":"2.0","id":id,
                                "result":{"turn":{"id":"turn-1","status":"inProgress"}}}));
                        }
                        out.push(json!({"jsonrpc":"2.0","method":"turn/completed",
                            "params":{"threadId":thread_id,
                                      "turn":{"id":"turn-1","status":"completed"}}}));
                    }
                    _ => {
                        if let Some(id) = &id {
                            out.push(json!({"jsonrpc":"2.0","id":id,"result":{}}));
                        }
                    }
                }
                for msg in out {
                    if write
                        .send(Message::Text(msg.to_string().into()))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        });
    });
    ready_rx
}

/// Proves the WebSocket framing: the real [`UdsWsTransport`] connects to a scripted WS
/// daemon over a temp UDS, and the unchanged [`CodexAppServer`] engine handshakes, opens a
/// thread, and completes a turn — the same protocol as [`ScriptedDaemon`], just WS-framed.
#[test]
#[cfg(unix)]
fn codex_client_drives_a_turn_over_a_websocket_uds() {
    use crate::codex::UdsWsTransport;

    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("s.sock");
    let ready = spawn_scripted_ws_daemon(sock.clone());
    ready.recv().expect("daemon bound its socket");

    let transport = UdsWsTransport::connect(&sock).expect("connect + ws handshake");
    let cx = CodexAppServer::connect(transport).expect("initialize over websocket");
    let thread = cx
        .open_thread(None, std::path::Path::new("/work/proj"))
        .expect("thread/start over websocket");
    assert_eq!(thread, "thread-1");
    let mut turn = cx
        .start_turn(&thread, "work the top ticket", None, None)
        .unwrap();
    assert_eq!(turn.wait(), AppServerOutcome::Completed);
}

/// HS2-5A5SKV: the real transport follows a daemon-generated long control alias and
/// performs the ordinary initialize/thread-open handshake on the actual short socket.
#[test]
#[cfg(unix)]
fn hs2_5a5skv_codex_client_connects_over_a_long_control_alias() {
    use crate::codex::{UdsWsTransport, codex_control_socket_path};
    use std::os::unix::fs::symlink;
    use std::os::unix::net::SocketAddr;

    let root = tempfile::tempdir_in("/tmp").unwrap();
    let socket = root.path().join("control.sock");
    let home = root.path().join("configured-home-".repeat(10));
    let alias = codex_control_socket_path(&home);
    std::fs::create_dir_all(alias.parent().unwrap()).unwrap();
    let ready = spawn_scripted_ws_daemon(socket.clone());
    ready.recv().expect("daemon bound its short socket");
    symlink(&socket, &alias).unwrap();
    assert!(SocketAddr::from_pathname(&alias).is_err());

    let transport = UdsWsTransport::connect(&alias).expect("connect using the long control alias");
    let cx = CodexAppServer::connect(transport).expect("initialize over websocket");
    let thread = cx
        .open_thread(None, root.path())
        .expect("thread/start over websocket");
    assert_eq!(thread, "thread-1");
}

/// LIVE no-inference control (HS2-5A5SKV): the caller starts and stops an isolated,
/// unauthenticated Codex daemon whose long CODEX_HOME alias points at its own short socket.
/// This deliberately does not send a model turn or use the ambient provider home.
#[test]
#[cfg(unix)]
#[ignore = "requires an explicitly prepared isolated no-auth Codex daemon"]
fn hs2_5a5skv_real_daemon_long_alias_opens_a_thread_without_inference() {
    use crate::codex::{UdsWsTransport, codex_control_socket_path};
    use std::os::unix::net::SocketAddr;

    let home = std::path::PathBuf::from(
        std::env::var_os("HOTSHEET_CODEX_LONG_SOCKET_FIXTURE")
            .expect("explicit isolated no-auth daemon home"),
    );
    assert!(
        !home.join("auth.json").exists(),
        "fixture must have no auth copy"
    );
    let alias = codex_control_socket_path(&home);
    assert!(SocketAddr::from_pathname(&alias).is_err());
    assert!(
        std::fs::symlink_metadata(&alias)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let workspace = tempfile::tempdir().unwrap();
    let transport = UdsWsTransport::connect(&alias).expect("connect through the actual long alias");
    let cx = CodexAppServer::connect(transport).expect("initialize over the actual daemon");
    let thread = cx
        .open_thread(None, workspace.path())
        .expect("open an isolated thread");
    assert!(!thread.is_empty());
}

/// Connecting to a socket path that no daemon is serving fails at connect time (a clean
/// error), not as a later `initialize` timeout.
#[test]
#[cfg(unix)]
fn uds_ws_transport_reports_a_missing_socket() {
    use crate::codex::UdsWsTransport;
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.sock");
    assert!(
        UdsWsTransport::connect(&missing).is_err(),
        "no daemon at the path → connect fails"
    );
}

/// LIVE, gated: a real turn against the **shared** codex daemon over the WebSocket control
/// socket ([`UdsWsTransport`]). Off by default; set `HOTSHEET_CODEX_LIVE=1`. Proves the
/// shared-daemon path (multiple host connections can reuse one codex instance) end to end.
#[test]
#[cfg(unix)]
#[ignore = "live: needs a real codex daemon + creds; set HOTSHEET_CODEX_LIVE=1"]
fn codex_live_turn_over_the_shared_daemon() {
    use crate::codex::{UdsWsTransport, codex_control_socket_path, ensure_codex_daemon};

    if std::env::var("HOTSHEET_CODEX_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CODEX_LIVE=1 to run the shared-daemon turn");
        return;
    }
    let program = std::env::var("HOTSHEET_CODEX_BIN").unwrap_or_else(|_| "codex".into());
    let codex_home = std::env::var("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".codex")
        });
    let cwd = std::env::var("CODEX_LIVE_CWD")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());

    ensure_codex_daemon(&program).expect("daemon start");
    let sock = codex_control_socket_path(&codex_home);
    let transport = UdsWsTransport::connect(&sock).expect("connect to control socket");
    let cx = CodexAppServer::connect(transport).expect("initialize over the shared daemon");
    let thread = cx.open_thread(None, &cwd).expect("thread/start");
    eprintln!("live(shared): opened thread {thread}");
    let mut turn = cx
        .start_turn(&thread, "Reply with only the word: pong", None, None)
        .expect("turn/start");
    let outcome = turn.wait();
    eprintln!("live(shared): turn outcome = {outcome:?}");
    assert_eq!(
        outcome,
        AppServerOutcome::Completed,
        "live turn should complete"
    );
}

// ---- the Claude channel drive over a scripted claude (HS2-116) -------------------

use crate::claude::ClaudeChannel;
use crate::claude::scripted::{ClaudeMode, ScriptedClaude};

fn chanctx<'a>(spawner: &'a FakeSpawner, ch: &'a ClaudeChannel, cwd: &str) -> DriveCtx<'a> {
    DriveCtx {
        cwd: PathBuf::from(cwd),
        model: None,
        effort: None,
        spawner,
        env: Vec::new(),
        app_server: None,
        channel: Some(ch),
        acp: None,
    }
}

#[test]
fn claude_channel_streams_output_then_done() {
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::Success));
    let mut turn = ch.start_turn("work the top ticket").unwrap();

    // Streaming view: assistant Output, then a terminal Done.
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Output("done: work the top ticket".into()))
    );
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Completed))
    );
    assert_eq!(turn.next_event(), None, "stream ends after Done");
    assert!(!turn.is_busy());
    // Token usage captured from the `result` event (HS2-TJ8FGR).
    let usage = turn.usage().expect("result reported usage");
    assert_eq!(usage.model.as_deref(), Some("claude-opus-4-8"));
    assert_eq!((usage.tokens_in, usage.tokens_out), (800, 150));
}

#[test]
fn claude_channel_emits_a_repeated_provider_assistant_record_once() {
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::DuplicateOutput));
    let mut turn = ch.start_turn("what time is it?").unwrap();

    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Output("done: what time is it?".into()))
    );
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Completed)),
        "the repeated assistant records do not become repeated output events"
    );
    assert_eq!(turn.next_event(), None);
}

#[test]
fn claude_channel_projects_native_tool_use_as_the_verified_hook_contract() {
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::RichSuccess));
    let mut turn = ch.start_turn("work").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));
    match turn.next_event() {
        Some(TurnEvent::NativeActivity { source, payload }) => {
            assert_eq!(source, "claude-hooks");
            assert_eq!(payload["hook_event_name"], "PreToolUse");
            assert_eq!(payload["tool_name"], "Bash");
            assert_eq!(payload["tool_input"]["command"], "cargo test");
            assert_eq!(payload["session_id"], "sess-abc");
        }
        other => panic!("expected native activity, got {other:?}"),
    }
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Completed))
    );
}

#[test]
fn claude_channel_keeps_sub_agent_text_out_of_the_reply_and_finishes_tools_on_results() {
    // HS2-RGMJSP through the live channel pump (synthetic cassette, not a live capture).
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::SubagentStream));
    let mut turn = ch.start_turn("research").unwrap();
    let events = drain_turn(turn.as_mut());
    let reply = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::Output(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert!(!reply.contains("Searching") && !reply.contains("Found the answer"));
    assert!(reply.ends_with("Here is the summary."));
    let hooks = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::NativeActivity { payload, .. } => payload["hook_event_name"].as_str(),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        hooks.iter().filter(|hook| **hook == "PostToolUse").count(),
        2
    );
    assert_eq!(
        hooks
            .iter()
            .filter(|hook| **hook == "SubagentMessage")
            .count(),
        2
    );
    assert_eq!(
        hooks
            .iter()
            .filter(|hook| **hook == "TaskNotification")
            .count(),
        2
    );
    assert_eq!(events.last(), Some(&TurnEvent::Done(DoneReason::Completed)));
}

#[test]
fn claude_channel_captures_the_session_id_and_maps_failure() {
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::Failure));
    let mut turn = ch.start_turn("x").unwrap();
    // wait() drains the stream to the terminal reason.
    assert_eq!(
        turn.wait(),
        DoneReason::failed(1, "Selected model is at capacity")
    );
    // session id came from the `system`/`init` event.
    assert_eq!(ch.session_id().as_deref(), Some("sess-abc"));
}

#[test]
fn claude_channel_runs_two_sequential_turns() {
    // Transition test: a second turn on the same channel starts fresh from its cursor.
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::Success));
    let mut t1 = ch.start_turn("first").unwrap();
    assert_eq!(t1.wait(), DoneReason::Completed);

    let mut t2 = ch.start_turn("second").unwrap();
    assert_eq!(
        t2.next_event(),
        Some(TurnEvent::Output("done: second".into())),
        "second turn sees its own output, not the first's"
    );
    assert_eq!(t2.wait(), DoneReason::Completed);
}

/// Drain a turn to its terminal `Done`, returning every event in order.
fn drain_turn(turn: &mut dyn TurnHandle) -> Vec<TurnEvent> {
    let mut events = Vec::new();
    while let Some(event) = turn.next_event() {
        let done = matches!(event, TurnEvent::Done(_));
        events.push(event);
        if done {
            break;
        }
    }
    assert_eq!(turn.next_event(), None, "nothing follows Done");
    events
}

#[test]
fn persistent_channel_ends_at_a_premature_zero_usage_result_without_reporting_zero_tokens() {
    // HS2-M5GN19 regression pin: the persistent mode stops at the first `result`, which is
    // why the live per-turn process uses the single-turn mode below. Even here the empty
    // result reports no usage instead of `0 tokens`.
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::PrematureResult));
    let mut turn = ch.start_turn("work on HS2-XMJGFJ now").unwrap();
    assert_eq!(
        drain_turn(turn.as_mut()),
        [TurnEvent::Done(DoneReason::Completed)]
    );
    assert_eq!(
        turn.usage(),
        None,
        "a result without model work is not usage"
    );
}

#[test]
fn single_turn_channel_streams_work_that_follows_a_premature_result() {
    // HS2-M5GN19: the captured turn reported "ended without output" and 0 tokens while
    // the process went on to claim the ticket unobserved.
    let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::PrematureResult));
    let mut turn = ch.start_turn("work on HS2-XMJGFJ now").unwrap();
    let events = drain_turn(turn.as_mut());
    assert!(
        matches!(&events[0], TurnEvent::NativeActivity { payload, .. }
            if payload["tool_name"] == "mcp__hotsheet__hotsheet_claim"),
        "tool use after the early result reaches the turn: {events:?}"
    );
    assert_eq!(
        events[1..],
        [
            TurnEvent::Output("done: work on HS2-XMJGFJ now".into()),
            TurnEvent::Done(DoneReason::Completed),
        ]
    );
    let usage = turn.usage().expect("the real result's usage");
    assert_eq!((usage.tokens_in, usage.tokens_out), (800, 150));
    assert!(!turn.is_busy());
}

#[test]
fn hs2_tb7whr_claude_limits_require_a_typed_error_and_failed_result() {
    use hotsheet_ticketing::sync_ai::{ProviderLimit, ProviderLimitKind};

    const RESULT: &str = r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#;
    const WARNING: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"seven_day","resetsAt":2000000000}}"#;
    const REJECTED: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"seven_day","resetsAt":2000000000}}"#;
    const ASSISTANT_LIMIT: &str =
        r#"{"type":"assistant","error":"rate_limit","message":{"content":[]}}"#;
    const ASSISTANT_QUOTA: &str = r#"{"type":"assistant","error":"rate_limit","apiError":"usage_limit_reached","quotaLimits":{"resetsAt":2000000000},"message":{"content":[]}}"#;
    const ASSISTANT_WORK: &str =
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Synthetic work"}]}}"#;
    const SUBAGENT_LIMIT: &str = r#"{"type":"assistant","error":"rate_limit","parent_tool_use_id":"synthetic-tool","message":{"content":[]}}"#;
    // HS2-E0QB55: a limit with no work before it in the turn is a refusal before execution.
    let quota = ProviderLimit {
        kind: ProviderLimitKind::UsageLimit,
        resets_at_ms: Some(2_000_000_000_000),
        refused_before_execution: true,
    };
    let rate_limit = ProviderLimit {
        kind: ProviderLimitKind::RateLimit,
        resets_at_ms: None,
        refused_before_execution: true,
    };
    let rate_limit_after_work = ProviderLimit {
        refused_before_execution: false,
        ..rate_limit
    };
    let cases: &[(&[&str], Option<ProviderLimit>)] = &[
        (&[REJECTED, ASSISTANT_LIMIT, RESULT], Some(quota)),
        (&[ASSISTANT_LIMIT, REJECTED, RESULT], Some(quota)),
        (&[ASSISTANT_QUOTA, RESULT], Some(quota)),
        (&[WARNING, ASSISTANT_LIMIT, RESULT], Some(rate_limit)),
        (&[REJECTED, RESULT], None),
        (&[REJECTED, SUBAGENT_LIMIT, RESULT], None),
        (&[REJECTED, ASSISTANT_LIMIT, ASSISTANT_WORK, RESULT], None),
        (
            &[REJECTED, ASSISTANT_WORK, ASSISTANT_LIMIT, RESULT],
            Some(rate_limit_after_work),
        ),
        (
            &[REJECTED, ASSISTANT_LIMIT, WARNING, RESULT],
            Some(rate_limit),
        ),
        (&[REJECTED, ASSISTANT_LIMIT, RESULT, RESULT], None),
    ];
    for &(synthetic_events, expected) in cases {
        let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::ReplayLines(
            synthetic_events,
        )));
        let mut turn = ch.start_turn("synthetic task").unwrap();
        let DoneReason::Failed { provider_limit, .. } = turn.wait() else {
            panic!("expected a failed synthetic Claude turn");
        };
        assert_eq!(provider_limit, expected, "{synthetic_events:?}");
    }
}

#[test]
fn hs2_e0qb55_a_limit_is_a_refusal_only_when_the_turn_shows_no_work() {
    // Record shapes of the live captures (claude-2.1.302-*.json: init, hook, tool_use,
    // tool_result, sub-agent and task records) and the HS2-TB7WHR limit records. The limit
    // record may carry the provider's own message as text; that is not work.
    const INIT: &str =
        r#"{"type":"system","subtype":"init","session_id":"synthetic-session","tools":[]}"#;
    const HOOK: &str = r#"{"type":"system","subtype":"hook_started","hook_event_name":"UserPromptSubmit","session_id":"synthetic-session"}"#;
    const HOOK_DONE: &str = r#"{"type":"system","subtype":"hook_response","hook_event_name":"UserPromptSubmit","exit_code":0,"session_id":"synthetic-session"}"#;
    const LIMIT_WITH_TEXT: &str = r#"{"type":"assistant","error":"rate_limit","apiError":"usage_limit_reached","quotaLimits":{"resetsAt":2000000000},"message":{"model":"<synthetic>","content":[{"type":"text","text":"Synthetic limit message"}]},"parent_tool_use_id":null,"session_id":"synthetic-session"}"#;
    const TOOL_USE: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tool-1","name":"Bash","input":{"command":"true"}}]},"parent_tool_use_id":null,"session_id":"synthetic-session"}"#;
    const THINKING: &str = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Synthetic"}]},"parent_tool_use_id":null,"session_id":"synthetic-session"}"#;
    const EMPTY_TEXT: &str = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"  "}]},"parent_tool_use_id":null,"session_id":"synthetic-session"}"#;
    const TOOL_RESULT: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","content":"ok"}]},"parent_tool_use_id":null,"session_id":"synthetic-session"}"#;
    const SUBAGENT: &str = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Synthetic sub-agent"}]},"parent_tool_use_id":"tool-1","session_id":"synthetic-session"}"#;
    const TASK: &str = r#"{"type":"system","subtype":"task_started","task_id":"task-1","session_id":"synthetic-session"}"#;
    const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":true,"result":"Synthetic limit message","usage":{"input_tokens":0,"output_tokens":0},"session_id":"synthetic-session"}"#;
    const RESULT_WITH_OUTPUT: &str = r#"{"type":"result","subtype":"success","is_error":true,"result":"Synthetic limit message","usage":{"input_tokens":10,"output_tokens":12},"session_id":"synthetic-session"}"#;
    let refused = |events: &'static [&'static str]| {
        let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::ReplayLines(
            events,
        )));
        let mut turn = ch.start_turn("synthetic task").unwrap();
        let DoneReason::Failed { provider_limit, .. } = turn.wait() else {
            panic!("expected a failed synthetic Claude turn: {events:?}");
        };
        provider_limit
            .expect("a typed limit")
            .refused_before_execution
    };
    // Nothing but session setup, hooks and an empty assistant record came before the limit.
    assert!(refused(&[INIT, HOOK, HOOK_DONE, LIMIT_WITH_TEXT, RESULT]));
    assert!(refused(&[INIT, EMPTY_TEXT, LIMIT_WITH_TEXT, RESULT]));
    // Any work before the limit, or output tokens in its result, means it was not refused.
    let after_work: [&'static [&'static str]; 5] = [
        &[INIT, TOOL_USE, LIMIT_WITH_TEXT, RESULT],
        &[INIT, THINKING, LIMIT_WITH_TEXT, RESULT],
        &[INIT, TOOL_RESULT, LIMIT_WITH_TEXT, RESULT],
        &[INIT, SUBAGENT, LIMIT_WITH_TEXT, RESULT],
        &[INIT, TASK, LIMIT_WITH_TEXT, RESULT],
    ];
    for events in after_work {
        assert!(!refused(events), "{events:?}");
    }
    assert!(!refused(&[INIT, LIMIT_WITH_TEXT, RESULT_WITH_OUTPUT]));
}

const RESUME_BACKGROUND_CASSETTE: &str =
    include_str!("../tests/fixtures/claude-2.1.302-resume-background.json");

#[test]
fn recorded_resumed_turn_with_background_work_drains_both_results_and_reports_its_own_cost() {
    // HS2-4JPDJA, live Claude 2.1.302: a `--resume` turn that leaves a background Bash call
    // running ends its first `result` ("STARTED") early, then Claude self-starts a follow-up
    // turn for the task notification. The single-turn channel keeps both. `total_cost_usd`
    // continues from the resumed session's total (0.00577084 after the previous process), so
    // only the host-supplied baseline turns it into this turn's own cost.
    let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::Replay(
        RESUME_BACKGROUND_CASSETTE,
    )));
    ch.set_session_cost_baseline(Some(0.005_770_84));
    let mut turn = ch.start_turn("start a background command").unwrap();
    let events = drain_turn(turn.as_mut());
    let outputs = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::Output(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(outputs[0], "STARTED");
    assert!(outputs[1].starts_with("The background command"));
    assert_eq!(events.last(), Some(&TurnEvent::Done(DoneReason::Completed)));
    let usage = turn.usage().expect("both results' usage");
    // Per-result usage adds: (4 + 52931 + 420) + (4 + 26836 + 434) in, 126 + 41 out.
    assert_eq!((usage.tokens_in, usage.tokens_out), (80_629, 167));
    let cost = usage.cost_usd.unwrap();
    assert!((cost - 0.001_052_77).abs() < 1e-9, "{cost}");
    assert_eq!(ch.session_cost_usd(), Some(0.006_823_61));
}

#[test]
fn a_turn_without_a_baseline_reports_the_session_total_and_a_mismatched_one_is_ignored() {
    for (baseline, expected) in [(None, 0.006_823_61), (Some(0.5), 0.006_823_61)] {
        let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::Replay(
            RESUME_BACKGROUND_CASSETTE,
        )));
        ch.set_session_cost_baseline(baseline);
        let mut turn = ch.start_turn("go").unwrap();
        drain_turn(turn.as_mut());
        let cost = turn.usage().unwrap().cost_usd.unwrap();
        assert!((cost - expected).abs() < 1e-12, "{baseline:?} -> {cost}");
    }
}

#[test]
fn a_persistent_channel_measures_a_turn_from_the_host_baseline_and_tracks_the_session_total() {
    // A persistent process ends its turn at the first `result`: that turn costs the first
    // cumulative total minus the host baseline, while the session total the channel reports
    // (for the next turn's baseline) is the highest seen, including the follow-up result.
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::Replay(
        RESUME_BACKGROUND_CASSETTE,
    )));
    ch.set_session_cost_baseline(Some(0.005_770_84));
    let mut first = ch.start_turn("one").unwrap();
    drain_turn(first.as_mut());
    let first_cost = first.usage().unwrap().cost_usd.unwrap();
    assert!((first_cost - (0.006_447_55 - 0.005_770_84)).abs() < 1e-9);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while ch.session_cost_usd() != Some(0.006_823_61) {
        assert!(
            std::time::Instant::now() < deadline,
            "follow-up result tracked"
        );
        std::thread::yield_now();
    }
    // Once the process has reported a cost, a later host baseline cannot rewind it.
    ch.set_session_cost_baseline(Some(0.000_1));
    assert_eq!(ch.session_cost_usd(), Some(0.006_823_61));
}

#[test]
fn single_turn_channel_shows_the_result_text_of_a_tool_only_turn() {
    let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::ToolOnly));
    let mut turn = ch.start_turn("work on HS2-XMJGFJ now").unwrap();
    let events = drain_turn(turn.as_mut());
    assert!(matches!(&events[0], TurnEvent::NativeActivity { .. }));
    assert_eq!(
        events[1..],
        [
            TurnEvent::Output("Claimed HS2-XMJGFJ and started work.".into()),
            TurnEvent::Done(DoneReason::Completed),
        ]
    );
    let usage = turn.usage().unwrap();
    assert_eq!((usage.tokens_in, usage.tokens_out), (900, 60));
    assert_eq!(usage.cost_usd, Some(0.04));
}

#[test]
fn single_turn_channel_keeps_ordinary_turns_and_failures_unchanged() {
    for (mode, expected) in [
        (ClaudeMode::Success, DoneReason::Completed),
        (
            ClaudeMode::Failure,
            DoneReason::failed(1, "Selected model is at capacity"),
        ),
    ] {
        let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(mode));
        let mut turn = ch.start_turn("x").unwrap();
        assert!(turn.is_busy(), "busy until the process exits");
        let events = drain_turn(turn.as_mut());
        assert_eq!(events[0], TurnEvent::Output("done: x".into()));
        assert_eq!(events.last(), Some(&TurnEvent::Done(expected.clone())));
        assert_eq!(
            events.len(),
            2,
            "the result text never duplicates streamed output"
        );
        assert_eq!(turn.wait(), expected, "wait after Done repeats the outcome");
    }
}

#[test]
fn single_turn_channel_reports_a_process_that_exits_without_a_result() {
    let ch = ClaudeChannel::connect_single_turn(ScriptedClaude::new(ClaudeMode::Crash));
    let mut turn = ch.start_turn("x").unwrap();
    assert_eq!(turn.wait(), DoneReason::failed(1, "Claude channel closed"));
    assert_eq!(turn.usage(), None);
}

// ---- stopping a Claude turn by ending its process (HS2-V0SWSM) -------------------

use crate::claude::ChannelTiming;

fn quick_timing(turn_timeout_ms: u64, grace_ms: u64) -> ChannelTiming {
    ChannelTiming {
        turn_timeout: std::time::Duration::from_millis(turn_timeout_ms),
        background_turn_timeout: std::time::Duration::from_millis(turn_timeout_ms * 3),
        terminate_grace: std::time::Duration::from_millis(grace_ms),
    }
}

#[test]
fn background_tasks_extend_silence_but_still_stop_the_process_after_a_finite_bound() {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let events = claude.events();
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(70, 5));
    let mut turn = ch.start_turn("long background job").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));
    events.send(serde_json::json!({"type":"system", "subtype":"background_tasks_changed", "tasks":[{"id":"task-1"}]}));
    let started = std::time::Instant::now();
    assert!(matches!(turn.wait(), DoneReason::Failed { .. }));
    assert!(started.elapsed() >= std::time::Duration::from_millis(160));
    assert_eq!(*signals.lock().unwrap(), vec!["TERM"]);
}

#[test]
fn clearing_background_tasks_restores_the_normal_silence_bound() {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let events = claude.events();
    let mut timing = quick_timing(70, 5);
    timing.background_turn_timeout = std::time::Duration::from_millis(500);
    let ch = ClaudeChannel::connect_single_turn_with(claude, timing);
    let mut turn = ch.start_turn("long background job").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));
    events.send(serde_json::json!({"type":"system", "subtype":"background_tasks_changed", "tasks":[{"id":"task-1"}]}));
    events.send(
        serde_json::json!({"type":"system", "subtype":"background_tasks_changed", "tasks":[]}),
    );
    let started = std::time::Instant::now();
    assert!(matches!(turn.wait(), DoneReason::Failed { .. }));
    assert!(started.elapsed() < std::time::Duration::from_millis(350));
}

#[test]
fn malformed_background_update_preserves_the_last_valid_state_and_early_success_cannot_hide_timeout()
 {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let events = claude.events();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(70, 5));
    let mut turn = ch.start_turn("long background job").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));
    events.send(serde_json::json!({"type":"system", "subtype":"background_tasks_changed", "tasks":[{"id":"task-1"}]}));
    events.send(serde_json::json!({"type":"system", "subtype":"background_tasks_changed", "tasks":"invalid"}));
    events.send(serde_json::json!({"type":"result", "subtype":"success", "is_error":false, "result":"provisional"}));
    let started = std::time::Instant::now();
    assert!(matches!(turn.wait(), DoneReason::Failed { .. }));
    assert!(started.elapsed() >= std::time::Duration::from_millis(160));
}

#[test]
fn claude_channel_drive_declares_interrupt_support() {
    assert!(ClaudeChannelDrive.supports_interrupt());
}

#[test]
fn stopping_a_claude_turn_mid_work_terminates_its_process_and_reports_interrupted() {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(30_000, 5_000));
    let mut turn = ch.start_turn("long job").unwrap();
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Output("working: long job".into()))
    );
    assert!(turn.is_busy(), "the process keeps working without a result");

    assert!(turn.interrupt(), "a live process can be stopped");
    assert_eq!(*signals.lock().unwrap(), vec!["TERM"], "SIGTERM was enough");
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Interrupted))
    );
    assert_eq!(turn.next_event(), None);
    assert_eq!(turn.wait(), DoneReason::Interrupted);
    assert!(!turn.is_busy());
    assert!(!turn.interrupt(), "a finished turn has nothing to stop");
    assert_eq!(signals.lock().unwrap().len(), 1, "no second signal");
}

#[test]
fn a_stop_request_wakes_a_claude_turn_blocked_waiting_for_events() {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(30_000, 5_000));
    let control = TurnControl::default();
    ch.wake_on_interrupt(&control);
    let mut turn = ch.start_turn("long job").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));

    let request = control.clone();
    let requester = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        request.request_interrupt();
    });
    let started = std::time::Instant::now();
    // Blocks inside the channel (no events arrive) until the Stop request wakes it.
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Interrupted))
    );
    requester.join().unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "Stop is observed promptly, not after the turn timeout"
    );
    assert_eq!(*signals.lock().unwrap(), vec!["TERM"]);
}

#[test]
fn a_stop_requested_before_the_turn_waits_is_honoured_at_once() {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(30_000, 5_000));
    let control = TurnControl::default();
    control.request_interrupt();
    ch.wake_on_interrupt(&control);
    let mut turn = ch.start_turn("x").unwrap();
    assert_eq!(turn.wait(), DoneReason::Interrupted);
    assert_eq!(*signals.lock().unwrap(), vec!["TERM"]);
}

#[test]
fn a_claude_process_that_ignores_sigterm_is_killed_after_the_grace_period() {
    let claude = ScriptedClaude::new(ClaudeMode::HangIgnoringTerm);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(30_000, 100));
    let mut turn = ch.start_turn("x").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));
    let started = std::time::Instant::now();
    assert!(turn.interrupt());
    assert!(started.elapsed() >= std::time::Duration::from_millis(100));
    assert_eq!(*signals.lock().unwrap(), vec!["TERM", "KILL"]);
    assert_eq!(turn.wait(), DoneReason::Interrupted);
}

#[test]
fn hs2_9pvhcc_incomplete_cleanup_reports_a_failed_interrupt() {
    let claude = ScriptedClaude::new(ClaudeMode::HangIncompleteCleanup);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(30_000, 20));
    let mut turn = ch.start_turn("x").unwrap();
    assert!(matches!(turn.next_event(), Some(TurnEvent::Output(_))));
    assert!(turn.interrupt());
    assert_eq!(
        turn.wait(),
        DoneReason::failed(
            1,
            "Claude process was stopped, but tool subprocess cleanup could not be confirmed"
        )
    );
    assert_eq!(*signals.lock().unwrap(), vec!["TERM", "KILL"]);
}

#[test]
fn a_timed_out_claude_turn_stops_its_process_instead_of_abandoning_it() {
    let claude = ScriptedClaude::new(ClaudeMode::Hang);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(150, 100));
    let mut turn = ch.start_turn("x").unwrap();
    assert_eq!(
        turn.wait(),
        DoneReason::failed(
            1,
            "Timed out waiting for Claude turn result; the Claude process was stopped"
        )
    );
    assert_eq!(*signals.lock().unwrap(), vec!["TERM"]);
}

#[test]
fn a_timed_out_turn_that_ignores_sigterm_is_killed() {
    let claude = ScriptedClaude::new(ClaudeMode::HangIgnoringTerm);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(150, 100));
    let mut turn = ch.start_turn("x").unwrap();
    assert!(matches!(turn.wait(), DoneReason::Failed { .. }));
    assert_eq!(*signals.lock().unwrap(), vec!["TERM", "KILL"]);
}

#[test]
fn hs2_9pvhcc_incomplete_cleanup_reports_a_failed_timeout() {
    let claude = ScriptedClaude::new(ClaudeMode::HangIncompleteCleanup);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn_with(claude, quick_timing(150, 20));
    let mut turn = ch.start_turn("x").unwrap();
    assert_eq!(
        turn.wait(),
        DoneReason::failed(
            1,
            "Timed out waiting for Claude turn result; the Claude process was stopped, but tool subprocess cleanup could not be confirmed"
        )
    );
    assert_eq!(*signals.lock().unwrap(), vec!["TERM", "KILL"]);
}

#[test]
fn a_completed_claude_turn_sends_no_signal() {
    let claude = ScriptedClaude::new(ClaudeMode::Success);
    let signals = claude.signal_log();
    let ch = ClaudeChannel::connect_single_turn(claude);
    let mut turn = ch.start_turn("x").unwrap();
    assert_eq!(turn.wait(), DoneReason::Completed);
    assert!(!turn.interrupt());
    assert!(signals.lock().unwrap().is_empty());
}

#[test]
fn turn_control_wakers_run_on_request_and_immediately_when_already_requested() {
    let control = TurnControl::default();
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let early = hits.clone();
    control.on_interrupt(move || {
        early.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    control.request_interrupt();
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    let late = hits.clone();
    control.on_interrupt(move || {
        late.fetch_add(10, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(
        hits.load(std::sync::atomic::Ordering::SeqCst),
        11,
        "a waker registered after the request runs at once"
    );
}

#[test]
fn claude_channel_drive_runs_a_turn_end_to_end() {
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::Success));
    let spawner = FakeSpawner::new(0);
    let mut turn = ClaudeChannelDrive
        .run(
            &Target::default(),
            "work the top ticket",
            &chanctx(&spawner, &ch, "/proj"),
        )
        .unwrap();
    assert_eq!(turn.wait(), DoneReason::Completed);
    assert!(
        spawner.last.borrow().is_none(),
        "channel drive spawns no process"
    );
}

#[test]
fn claude_channel_drive_errors_without_a_connection() {
    let spawner = FakeSpawner::new(0);
    // No channel in the ctx. (Box<dyn TurnHandle> isn't Debug, so match.)
    match ClaudeChannelDrive.run(&Target::default(), "x", &ctx(&spawner, "/w")) {
        Err(DriveError::NotConnected(_)) => {}
        _ => panic!("expected NotConnected"),
    }
}

#[test]
fn trigger_claude_uses_the_channel_and_registers_a_connection() {
    let spawner = FakeSpawner::new(0);
    let ch = ClaudeChannel::connect(ScriptedClaude::new(ClaudeMode::Success));
    let mut reg = ConnectionRegistry::new(5_000);
    let claude = hotsheet_plugins::find_in("claude", &[]).expect("claude plugin");

    let out = trigger(
        &claude,
        TriggerRequest {
            project: "/proj",
            role: Role::Main,
            conn_id: "sess-1".into(),
            content: "work the top ticket",
            resume: None,
            now_ms: 1_000,
        },
        &chanctx(&spawner, &ch, "/proj"),
        &mut reg,
    )
    .unwrap();

    let c = reg.get("sess-1").unwrap();
    assert_eq!(c.tool, "claude");
    assert_eq!(c.transport, Transport::ClaudeChannel);
    assert!(reg.is_busy("sess-1", 1_000));

    let mut turn = out.turn;
    assert_eq!(turn.wait(), DoneReason::Completed);
}

/// LIVE, gated: a real turn through a persistent `claude` stream-json session. Off by
/// default (needs `HOTSHEET_CLAUDE_LIVE=1`); needs Claude creds and invokes the model. Run
/// under HS2-103 safety in an isolated, MCP-free cwd. Proves the real `ClaudeStreamTransport`
/// + `ClaudeChannel` drive one persistent session through a complete turn.
#[test]
#[ignore = "live: needs a real claude + creds; set HOTSHEET_CLAUDE_LIVE=1"]
fn claude_live_turn_over_the_channel() {
    if std::env::var("HOTSHEET_CLAUDE_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CLAUDE_LIVE=1 to run the live claude turn");
        return;
    }
    let program = std::env::var("HOTSHEET_CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
    let cwd = std::env::var("CLAUDE_LIVE_CWD")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    // Only the given (empty) MCP config, so nothing else is reachable.
    let configured_mcp = std::env::var("CLAUDE_LIVE_MCP")
        .ok()
        .map(std::path::PathBuf::from);
    let isolated_mcp = configured_mcp.is_none().then(|| {
        let file = tempfile::NamedTempFile::new().expect("temporary empty MCP config");
        std::fs::write(file.path(), r#"{"mcpServers":{}}"#).expect("write empty MCP config");
        file
    });
    let mcp = configured_mcp
        .as_deref()
        .or_else(|| isolated_mcp.as_ref().map(|f| f.path()));
    let transport = crate::claude::ClaudeStreamTransport::spawn(
        &program,
        &cwd,
        crate::claude::ClaudeStreamSpawnOptions {
            mcp_config: mcp,
            ..Default::default()
        },
    )
    .expect("claude spawn");
    let ch = ClaudeChannel::connect(transport);
    let mut turn = ch
        .start_turn("Use Glob with the pattern '*' once, then reply with only the word: pong")
        .expect("start_turn");
    // Stream the events, then assert the terminal reason.
    let mut saw_output = false;
    let mut saw_native = false;
    let reason = loop {
        match turn.next_event() {
            Some(TurnEvent::Output(t)) => {
                eprintln!("live: output {t:?}");
                saw_output = true;
            }
            Some(TurnEvent::PermissionAsked(p)) => eprintln!("live: permission {p:?}"),
            Some(TurnEvent::Usage(u)) => eprintln!("live: nested usage {u:?}"),
            Some(TurnEvent::NativeActivity { source, payload }) => {
                eprintln!(
                    "live: native activity source={source} type={:?}",
                    payload.get("type")
                );
                saw_native = true;
            }
            Some(TurnEvent::Done(r)) => break r,
            None => break turn.wait(),
        }
    };
    eprintln!("live: done {reason:?}, session={:?}", ch.session_id());
    assert!(saw_output, "streamed at least one assistant output");
    assert!(
        saw_native,
        "streamed at least one native tool-use activity event"
    );
    let usage = turn
        .usage()
        .expect("live result must expose parseable token usage");
    eprintln!("live: usage {usage:?}");
    assert!(usage.tokens_in > 0, "live result reports input tokens");
    assert!(usage.tokens_out > 0, "live result reports output tokens");
    assert_eq!(reason, DoneReason::Completed, "live turn should complete");
}

// ---- the live trigger over a real (harmless) spawn tool (HS2-109) ----------------

use crate::live::{LiveError, LiveTrigger, run_trigger};

#[path = "../../test-support/fixture_program.rs"]
mod fixture_program;

/// Write a minimal on-disk plugin whose `[drive]` is a real spawn of
/// `hs-fake-agent --run <prompt>` (HS2-6EW369), the portable stand-in for `sh -c <prompt>`
/// — a genuine live trigger (SystemSpawner + host::trigger + registry) with no AI tool.
fn write_fixture_plugin(dir: &std::path::Path) -> hotsheet_plugins::Plugin {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"id = "shtool"
display_name = "Sh Tool"
product_name = "Sh Tool"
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
transport = "spawn"
program = '{}'
args = ["--run"]
content = "arg"
interrupt = false
"#,
            fixture_program::path()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    hotsheet_plugins::Plugin::from_fs_dir(dir).unwrap()
}

/// Write a minimal on-disk plugin whose `[drive]` is a real spawn of `/bin/sh -c <prompt>`,
/// for the shell-scripted stderr cases below.
#[cfg(unix)]
fn write_sh_plugin(dir: &std::path::Path) -> hotsheet_plugins::Plugin {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        r#"id = "shtool"
display_name = "Sh Tool"
product_name = "Sh Tool"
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
args = ["--path", "{store}"]
[drive]
transport = "spawn"
program = "/bin/sh"
args = ["-c"]
content = "arg"
interrupt = false
"#,
    )
    .unwrap();
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    hotsheet_plugins::Plugin::from_fs_dir(dir).unwrap()
}

fn live(prompt: &str, cwd: &std::path::Path) -> LiveTrigger {
    LiveTrigger {
        cwd: cwd.to_path_buf(),
        prompt: prompt.to_string(),
        model: None,
        effort: None,
        role: Role::Main,
        conn_id: "conn-1".into(),
        resume: None,
        session_cost_baseline_usd: None,
        mcp_config: None,
        permission_mode: None,
        env: Vec::new(),
        journal_home: None,
        project_id: hotsheet_tls::project_id(cwd),
        shared_daemon: false,
        permission_bridge: None,
        permission_timeout: None,
        plugin_launch: None,
        now_ms: 1_000,
    }
}

/// HS2-V0SWSM end to end over a real process: a stand-in `claude` (a shell script speaking
/// the stream-json channel) works forever without a `result`; a Stop request through the
/// live `run_trigger_controlled` wiring terminates it and the turn reports `Interrupted`.
#[cfg(unix)]
#[test]
fn stop_ends_a_real_claude_channel_process_through_the_live_trigger() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("fake-claude.sh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
echo '{"type":"system","subtype":"init","session_id":"sess-real"}'
read line
echo '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"working"}]}}'
while :; do sleep 0.05; done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plugin_dir = tmp.path().join("fakeclaude");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    std::fs::write(
        plugin_dir.join("manifest.toml"),
        format!(
            r#"id = "fakeclaude"
display_name = "Fake Claude"
product_name = "Fake Claude"
tier = "cli-agent"
[detection]
binaries = ["sh"]
[instructions]
target = "CLAUDE.md"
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
content = "stdin"
interrupt = true
"#,
            script.display()
        ),
    )
    .unwrap();
    std::fs::write(plugin_dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    let plugin = hotsheet_plugins::Plugin::from_fs_dir(&plugin_dir).unwrap();

    let control = crate::drive::TurnControl::default();
    let mut reg = ConnectionRegistry::new(5_000);
    let mut events = Vec::new();
    let request = control.clone();
    // Stop only once the process has proven it started and streamed (HS2-44P3C6): a fixed
    // sleep raced the process start under load, so the Stop sometimes landed before the
    // `init` line and the turn ended with no session id. The requester still stops from
    // another thread while the turn is blocked on the now-silent process.
    let (streamed_tx, streamed_rx) = std::sync::mpsc::channel::<()>();
    // A start that stalls past the bound still gets its Stop, so the test fails on the
    // assertion below instead of hanging for the 600 s turn timeout.
    let requester = std::thread::spawn(move || {
        let streamed = streamed_rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .is_ok();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let stop_requested_at = std::time::Instant::now();
        request.request_interrupt();
        (streamed, stop_requested_at)
    });
    let done = crate::live::run_trigger_controlled(
        &plugin,
        &live("long job", tmp.path()),
        &mut reg,
        Some(&control),
        &mut |event| {
            if matches!(event, TurnEvent::Output(_)) {
                let _ = streamed_tx.send(());
            }
            events.push(event.clone());
        },
    )
    .unwrap();
    let stopped_at = std::time::Instant::now();
    let (streamed, stop_requested_at) = requester.join().unwrap();
    assert!(
        streamed,
        "the fake claude never streamed its first output (process start stalled)"
    );

    assert_eq!(done.reason, DoneReason::Interrupted);
    assert_eq!(done.session_id.as_deref(), Some("sess-real"));
    // Measured from the Stop request: SIGTERM ends the silent process at once.
    assert!(
        stopped_at.duration_since(stop_requested_at) < std::time::Duration::from_secs(5),
        "SIGTERM ended the process without waiting for the kill grace"
    );
    assert_eq!(
        events,
        vec![
            TurnEvent::Output("working".into()),
            TurnEvent::Done(DoneReason::Interrupted)
        ]
    );
    assert!(!reg.is_busy("conn-1", 1_000));
}

#[test]
fn run_trigger_drives_a_real_spawn_tool_and_tracks_the_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = write_fixture_plugin(&tmp.path().join("shtool"));
    let mut reg = ConnectionRegistry::new(5_000);

    let mut events = Vec::new();
    let reason = run_trigger(
        &plugin,
        &live("--exit 0", tmp.path()),
        &mut reg,
        &mut |ev| events.push(format!("{ev:?}")),
    )
    .unwrap()
    .reason;

    assert_eq!(reason, DoneReason::Completed);
    // The connection was registered (spawn transport) and then set idle at Done.
    let c = reg.get("conn-1").expect("connection registered");
    assert_eq!(c.tool, "shtool");
    assert_eq!(c.transport, Transport::Spawn);
    assert!(!reg.is_busy("conn-1", 1_000), "set idle after the turn");
    // A spawn tool streams no output events, only the terminal Done.
    assert_eq!(events, vec!["Done(Completed)"]);
}

#[test]
fn run_trigger_threads_env_into_a_spawn_tool() {
    // The fixture drive runs `hs-fake-agent --run <prompt>`; the prompt exits 0 only if FOO
    // reached the process env — proving LiveTrigger.env is threaded through SpawnDrive
    // (HS2-0TWTZ4, the HS2-103 safety PATH shim rides the same path).
    let tmp = tempfile::tempdir().unwrap();
    let plugin = write_fixture_plugin(&tmp.path().join("shtool"));
    let mut reg = ConnectionRegistry::new(5_000);

    let mut t = live("--require-env FOO bar", tmp.path());
    t.env = vec![("FOO".to_string(), "bar".to_string())];
    let reason = run_trigger(&plugin, &t, &mut reg, &mut |_| {})
        .unwrap()
        .reason;
    assert_eq!(
        reason,
        DoneReason::Completed,
        "env FOO=bar reached the spawned process"
    );

    // Sanity: without the env, the same check fails (FOO unset) — so the pass above is the
    // env being threaded, not the prompt always succeeding.
    let reason = run_trigger(
        &plugin,
        &live("--require-env FOO bar", tmp.path()),
        &mut reg,
        &mut |_| {},
    )
    .unwrap()
    .reason;
    assert_eq!(
        reason,
        DoneReason::Failed {
            exit_code: 1,
            message: None,
            error_type: None,
            provider_limit: None,
        },
        "unset FOO → the check fails"
    );
}

#[test]
fn run_trigger_reports_a_nonzero_exit_as_failed() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = write_fixture_plugin(&tmp.path().join("shtool"));
    let mut reg = ConnectionRegistry::new(5_000);
    let reason = run_trigger(
        &plugin,
        &live("--exit 5", tmp.path()),
        &mut reg,
        &mut |_| {},
    )
    .unwrap()
    .reason;
    assert_eq!(
        reason,
        DoneReason::Failed {
            exit_code: 5,
            message: None,
            error_type: None,
            provider_limit: None,
        }
    );
}

/// HS2-86MK1Y: a `/bin/sh` stand-in for agy, declaring agy's structured failure line,
/// driven through `run_trigger` and the real `SystemSpawner`.
#[cfg(unix)]
fn write_error_line_plugin(dir: &std::path::Path, error_line: bool) -> hotsheet_plugins::Plugin {
    let plugin = write_sh_plugin(dir);
    if error_line {
        let manifest = dir.join("manifest.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(
            &manifest,
            text.replace(
                "interrupt = false\n",
                "interrupt = false\nerror_line = \"AGY_ERROR: \"\n",
            ),
        )
        .unwrap();
        return hotsheet_plugins::Plugin::from_fs_dir(dir).unwrap();
    }
    plugin
}

#[cfg(unix)]
#[test]
fn hs2_86mk1y_a_structured_failure_line_types_a_real_spawned_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = write_error_line_plugin(&tmp.path().join("shtool"), true);
    assert_eq!(
        plugin
            .manifest
            .drive
            .as_ref()
            .unwrap()
            .error_line
            .as_deref(),
        Some("AGY_ERROR: ")
    );
    let mut reg = ConnectionRegistry::new(5_000);
    let mut run = |script: &str| {
        run_trigger(&plugin, &live(script, tmp.path()), &mut reg, &mut |_| {})
            .unwrap()
            .reason
    };
    let failed = |exit_code, message: Option<&str>, error_type: Option<&str>| DoneReason::Failed {
        exit_code,
        message: message.map(str::to_owned),
        error_type: error_type.map(str::to_owned),
        provider_limit: None,
    };
    // Synthetic lines in the shape agy 1.5.10 writes; the quota statuses are assumed
    // until a real one is captured (HS2-GETFE4).
    let quota = r#"echo 'AGY_ERROR: {"short_error":"Quota reached.","status":"RESOURCE_EXHAUSTED","retryable":false}' >&2; exit 3"#;
    assert_eq!(
        run(quota),
        failed(3, Some("Quota reached."), Some("usage_limit_exceeded"))
    );
    let rate = r#"echo 'AGY_ERROR: {"short_error":"Slow down.","status":"RESOURCE_EXHAUSTED","code":429,"retryable":true}' >&2; exit 3"#;
    assert_eq!(run(rate), failed(3, Some("Slow down."), Some("rate_limit")));
    // The observed print-timeout line is a failure, not a limit.
    let timeout = r#"echo 'AGY_ERROR: {"short_error":"Timed out.","status":"DEADLINE_EXCEEDED","retryable":false,"reason":"print_timeout"}' >&2; exit 3"#;
    assert_eq!(run(timeout), failed(3, Some("Timed out."), None));
    // Text alone is never read as a limit.
    let text = "echo '429 RESOURCE_EXHAUSTED: quota exceeded' >&2; exit 1";
    assert_eq!(run(text), failed(1, None, None));
    // A successful exit is completed, whatever stderr says.
    let ok = r#"echo 'AGY_ERROR: {"status":"RESOURCE_EXHAUSTED"}' >&2; exit 0"#;
    assert_eq!(run(ok), DoneReason::Completed);
    // The line is found after 200 KB of earlier stderr (the kept tail is bounded).
    let noisy = r#"i=0; while [ $i -lt 2000 ]; do printf '%0100d\n' 0 >&2; i=$((i+1)); done; echo 'AGY_ERROR: {"status":"RESOURCE_EXHAUSTED","retryable":true}' >&2; exit 3"#;
    assert_eq!(run(noisy), failed(3, None, Some("rate_limit")));

    // A plugin that declares no error line reads nothing from stderr.
    let plain = write_error_line_plugin(&tmp.path().join("plain"), false);
    let reason = run_trigger(&plain, &live(quota, tmp.path()), &mut reg, &mut |_| {})
        .unwrap()
        .reason;
    assert_eq!(reason, failed(3, None, None));
}

#[test]
fn run_trigger_rejects_a_non_drivable_plugin() {
    // The built-in Claude plugin IS drivable; a plugin with no [drive] is not. Use a
    // minimal on-disk plugin without a [drive] block.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("nodrive");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        r#"id = "nodrive"
display_name = "No Drive"
product_name = "No Drive"
tier = "cli-agent"
[detection]
binaries = ["nodrive"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{store}"]
"#,
    )
    .unwrap();
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    let plugin = hotsheet_plugins::Plugin::from_fs_dir(&dir).unwrap();
    let mut reg = ConnectionRegistry::new(5_000);
    match run_trigger(&plugin, &live("x", tmp.path()), &mut reg, &mut |_| {}) {
        Err(LiveError::NotDrivable(id)) => assert_eq!(id, "nodrive"),
        other => panic!(
            "expected NotDrivable, got {:?}",
            other.map(|r| format!("{r:?}"))
        ),
    }
    assert_eq!(reg.count(), 0, "no connection on a non-drivable trigger");
}

// ---- the real adapter ------------------------------------------------------------

#[test]
fn system_spawner_runs_a_real_process() {
    let s = SystemSpawner;
    let spec = |code: &str| SpawnSpec {
        program: fixture_program::path(),
        args: vec!["--exit".into(), code.into()],
        cwd: std::env::temp_dir(),
        stdin: None,
        env: Vec::new(),
        stderr_tail: false,
    };
    assert_eq!(s.spawn(&spec("0")).unwrap().wait(), 0);
    assert_eq!(s.spawn(&spec("7")).unwrap().wait(), 7);
}

// ---- BackingService accessor (HS2-V5Z2EY) ----------------------------------------

#[test]
fn spawn_and_channel_drives_have_no_backing_service() {
    // A generic caller sees `None` and warms nothing — the process is owned per turn.
    assert!(SpawnDrive::codex().service().is_none());
    assert!(ClaudeChannelDrive.service().is_none());
    assert!(AppServerDrive::new().service().is_none());
}

#[test]
fn app_server_drive_exposes_its_daemon_as_a_backing_service() {
    // `with_daemon` surfaces the Codex daemon through the tool-id-free accessor, so a
    // caller prestarts it without importing `codex`. `true`/`false` stand in for the
    // real `codex` binary: they ignore the `app-server daemon start` args and exit 0/1.
    let drive = AppServerDrive::with_daemon("true");
    let svc = drive
        .service()
        .expect("app-server drive has a backing service");
    assert_eq!(svc.name(), "codex-app-server");
    assert!(svc.prestart().is_ok(), "`true` prestart exits 0 → Ok");

    let failing = AppServerDrive::with_daemon("false");
    assert!(
        failing.service().unwrap().prestart().is_err(),
        "`false` prestart exits 1 → Err"
    );
}

#[test]
fn drive_for_app_server_plugin_carries_the_daemon_service() {
    // The host builds the daemon accessor from the plugin's `program` (`true` stands in
    // for a real `codex`: it ignores the daemon-start args and exits 0).
    let dir = std::env::temp_dir().join(format!("hs2-appsvc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        r#"id = "appsvc"
display_name = "App Svc"
product_name = "App Svc"
tier = "cli-agent"
[detection]
binaries = ["true"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{store}"]
[drive]
transport = "app-server"
program = "true"
interrupt = true
"#,
    )
    .unwrap();
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    let plugin = hotsheet_plugins::Plugin::from_fs_dir(&dir).unwrap();

    let drive = drive_for(&plugin).expect("app-server is drivable");
    let svc = drive.service().expect("drive_for wired the daemon service");
    assert_eq!(svc.name(), "codex-app-server");
    assert!(svc.prestart().is_ok());
    std::fs::remove_dir_all(&dir).ok();
}

/// HS2-SPVT6W: the server and the headless `sync --run-repair` record a repair session's
/// end from the same mapping.
#[test]
fn hs2_spvt6w_session_result_names_why_a_turn_did_not_complete() {
    assert_eq!(DoneReason::Completed.session_result(), Ok(()));
    assert_eq!(
        DoneReason::Interrupted.session_result(),
        Err("the session was interrupted".to_string())
    );
    assert_eq!(
        DoneReason::Failed {
            exit_code: 3,
            message: None,
            error_type: None,
            provider_limit: None,
        }
        .session_result(),
        Err("the tool exited with status 3".to_string())
    );
    assert_eq!(
        DoneReason::failed(1, "  credentials rejected ").session_result(),
        Err("credentials rejected".to_string())
    );
}

/// A stand-in `codex app-server` (a shell script speaking the JSON-RPC stdio protocol):
/// it records the `thread/start` request, raises one command approval during the turn,
/// records Hot Sheet's reply, then completes the turn (HS2-0G1FP6).
#[cfg(unix)]
fn fake_codex_app_server_plugin(dir: &std::path::Path) -> hotsheet_plugins::Plugin {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("fake-codex.sh");
    std::fs::write(
        &script,
        r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
    *'"method":"initialized"'*) : ;;
    *'"method":"thread/start"'*)
      printf '%s\n' "$line" > "$FAKE_CODEX_OUT.thread"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"thread":{"id":"thread-1"}}}\n' "$id" ;;
    *'"method":"turn/start"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"turn":{"id":"turn-1"}}}\n' "$id"
      printf '%s\n' '{"jsonrpc":"2.0","id":"approval-1","method":"item/commandExecution/requestApproval","params":{"threadId":"thread-1","turnId":"turn-1","command":["rm","-rf","build"]}}'
      IFS= read -r reply
      printf '%s\n' "$reply" > "$FAKE_CODEX_OUT.reply"
      printf '%s\n' '{"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"turn-1","status":"completed"}}}' ;;
    *)
      if [ -n "$id" ]; then printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"; fi ;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plugin_dir = dir.join("fakecodex");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    std::fs::write(
        plugin_dir.join("manifest.toml"),
        format!(
            r#"id = "fakecodex"
display_name = "Fake Codex"
product_name = "Fake Codex"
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
transport = "app-server"
program = "{}"
interrupt = true
"#,
            script.display()
        ),
    )
    .unwrap();
    std::fs::write(plugin_dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    hotsheet_plugins::Plugin::from_fs_dir(&plugin_dir).unwrap()
}

/// Drive one turn of the fake app-server through the live trigger and return why it
/// ended, the `thread/start` request, and the approval reply the fake recorded.
#[cfg(unix)]
fn drive_fake_codex_approval(
    tmp: &std::path::Path,
    bridge: Option<std::sync::Arc<crate::permission::SharedPermissionBridge>>,
) -> (DoneReason, serde_json::Value, serde_json::Value) {
    let plugin = fake_codex_app_server_plugin(tmp);
    let out = tmp.join("fake-codex-out");
    let mut t = live("work", tmp);
    t.permission_mode = Some("on-request".into());
    t.env = vec![
        ("FAKE_CODEX_OUT".into(), out.display().to_string()),
        ("HOTSHEET_PERMISSION_PROJECT".into(), "proj-0g1fp6".into()),
        ("HOTSHEET_NATIVE_SECRETS".into(), "deny".into()),
        ("HOME".into(), tmp.display().to_string()),
    ];
    t.permission_bridge = bridge;
    let mut reg = ConnectionRegistry::new(5_000);
    let done = run_trigger(&plugin, &t, &mut reg, &mut |_| {}).expect("fake codex turn");
    let read = |suffix: &str| -> serde_json::Value {
        let text = std::fs::read_to_string(format!("{}.{suffix}", out.display()))
            .unwrap_or_else(|e| panic!("fake codex wrote no {suffix}: {e}"));
        serde_json::from_str(text.trim()).unwrap()
    };
    (done.reason, read("thread"), read("reply"))
}

/// HS2-0G1FP6: a bare headless run (`hotsheet-cli trigger --permission-mode on-request`
/// with no server) attaches no permission bridge, so a Codex approval is declined over
/// the real stdio transport, never granted, and the turn still completes.
#[cfg(unix)]
#[test]
fn hs2_0g1fp6_a_headless_codex_turn_without_a_bridge_declines_its_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let (reason, thread, reply) = drive_fake_codex_approval(tmp.path(), None);
    assert_eq!(reason, DoneReason::Completed);
    assert_eq!(thread["params"]["approvalPolicy"], "on-request");
    assert_eq!(reply["id"], "approval-1");
    assert_eq!(
        reply["result"],
        serde_json::json!({ "decision": "decline" })
    );
}

/// HS2-0G1FP6: with a permission bridge attached the decision is the bridge's, unchanged:
/// a remembered allow rule for the project grants the same approval.
#[cfg(unix)]
#[test]
fn hs2_0g1fp6_a_codex_turn_with_a_bridge_answers_from_its_rules() {
    use crate::permission::{Decision, PermissionBridge, Rule, SharedPermissionBridge};

    let tmp = tempfile::tempdir().unwrap();
    let bridge = std::sync::Arc::new(SharedPermissionBridge::new(PermissionBridge::with_rules(
        vec![Rule {
            project: "proj-0g1fp6".into(),
            tool: "item/commandExecution/requestApproval".into(),
            action: "rm -rf build".into(),
            exact_action: None,
            pattern: None,
            description: None,
            decision: Decision::Allow,
            persist: false,
            connection: None,
            tool_wide: false,
        }],
    )));
    let (reason, _, reply) = drive_fake_codex_approval(tmp.path(), Some(bridge.clone()));
    assert_eq!(reason, DoneReason::Completed);
    assert_eq!(reply["id"], "approval-1");
    assert_eq!(reply["result"], serde_json::json!({ "decision": "accept" }));
    assert!(bridge.pending().is_empty());
}
