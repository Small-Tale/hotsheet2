//! Drive conformance (`docs/13` §13.7), minus the `hs-fake-agent` parts (HS2-64):
//! `run` with an injected spawner reports the exact command; the `TurnHandle` goes
//! busy → done; interrupt acts; absent caps are false. Plus a real-process check of the
//! `SystemSpawner` adapter.

use super::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

// ---- spawn shapes of the shipped tools (test fixtures, HS2-HSPDJM) ---------------

/// A `codex exec <prompt>` drive: the spawn fallback shape (Codex's real drive is the
/// app-server in `hotsheet-ai-drive`).
fn codex_exec_drive() -> SpawnDrive {
    SpawnDrive::new(SpawnConfig {
        program: "codex".into(),
        args: vec!["exec".into()],
        content: ContentMode::Arg,
        interrupt: true,
        resume_flag: None,
        model_flag: None,
        effort_flag: None,
        model_catalog: None,
        error_line: None,
        output: None,
    })
}

/// An `agy ... --print=<prompt>` drive with `--conversation <id>` resume, the best a
/// no-daemon tool can do (`docs/13` §13.0). Mirrors `plugins/antigravity/manifest.toml`.
fn agy_print_drive() -> SpawnDrive {
    SpawnDrive::new(SpawnConfig {
        program: "agy".into(),
        args: vec![
            "--output-format".into(),
            "stream-json".into(),
            "--print".into(),
        ],
        content: ContentMode::Flag,
        interrupt: true,
        resume_flag: Some("--conversation".into()),
        model_flag: Some("--model".into()),
        effort_flag: Some("--effort".into()),
        model_catalog: Some(
            CommandModelCatalog::new(
                "agy".into(),
                vec!["models".into()],
                // HS2-1W3FKC: every agy model id names its own effort.
                Vec::new(),
                None,
            )
            .with_identity_policy(Some("native-default-install".into())),
        ),
        error_line: Some("AGY_ERROR: ".into()),
        output: Some(crate::spawn::SpawnOutput::StepStreamJson),
    })
}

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

// ---- the checklist ---------------------------------------------------------------

#[test]
fn spawn_drive_reports_the_exact_command_and_completes() {
    let spawner = FakeSpawner::new(0);
    let drive = codex_exec_drive();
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
    selected.model = Some("gemini-helium-high".into());
    selected.effort = Some("high".into());
    let _turn = agy_print_drive()
        .run(&Target::default(), "work", &selected)
        .unwrap();
    // HS2-EX0RKJ: agy's `--print` takes the prompt attached and last, so it never reads
    // `--model` as its prompt (agy 1.5.10 exited 2 on `--print --model …`).
    assert_eq!(
        spawner.last().args,
        [
            "--output-format",
            "stream-json",
            "--model",
            "gemini-helium-high",
            "--effort",
            "high",
            "--print=work"
        ]
    );
}

/// HS2-EX0RKJ: a declared `content = "flag"` keeps the other fixed args first, attaches a
/// prompt that itself starts with `-`, and falls back to a positional prompt when a
/// declaration has no flag to attach it to.
#[test]
fn hs2_ex0rkj_flag_content_is_attached_after_every_per_turn_flag() {
    let config = |args: Vec<String>| SpawnConfig {
        program: "tool".into(),
        args,
        content: ContentMode::Flag,
        interrupt: false,
        resume_flag: Some("--conversation".into()),
        model_flag: Some("--model".into()),
        effort_flag: None,
        model_catalog: None,
        error_line: None,
        output: None,
    };
    let drive = SpawnDrive::new(config(vec!["--quiet".into(), "-p".into()]));
    let spawner = FakeSpawner::new(0);
    let mut selected = ctx(&spawner, "/w");
    selected.model = Some("m".into());
    let _turn = drive
        .run(
            &Target(Some("c-1".into())),
            "--model is a word here",
            &selected,
        )
        .unwrap();
    assert_eq!(
        spawner.last().args,
        [
            "--quiet",
            "--conversation",
            "c-1",
            "--model",
            "m",
            "-p=--model is a word here"
        ]
    );
    assert_eq!(spawner.last().stdin, None);
    let bare = SpawnDrive::new(config(Vec::new()));
    assert_eq!(
        bare.spec("hi", std::path::Path::new("/w"), None).args,
        ["hi"]
    );
}

/// HS2-EX0RKJ: the bundled Antigravity manifest builds the same command as
/// the `agy_print_drive` fixture through the production manifest-to-drive mapping.
#[test]
fn hs2_ex0rkj_bundled_antigravity_manifest_attaches_the_prompt_to_print() {
    let plugin = hotsheet_plugins::builtin_plugins()
        .into_iter()
        .find(|plugin| plugin.id() == "antigravity")
        .unwrap();
    assert_eq!(plugin.manifest.drive.as_ref().unwrap().content, "flag");
    let drive = crate::host::drive_for(&plugin).unwrap();
    let spawner = FakeSpawner::new(0);
    let mut selected = ctx(&spawner, "/w");
    selected.model = Some("gemini-helium-low".into());
    let _turn = drive
        .run(&Target(Some("conv-7".into())), "go on", &selected)
        .unwrap();
    assert_eq!(
        spawner.last().args,
        [
            "--output-format",
            "stream-json",
            "--conversation",
            "conv-7",
            "--model",
            "gemini-helium-low",
            "--print=go on"
        ]
    );
}

#[test]
fn a_nonzero_exit_is_failed() {
    let spawner = FakeSpawner::new(3);
    let mut turn = codex_exec_drive()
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
    let mut turn = codex_exec_drive()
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
        output: None,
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
    let drive = agy_print_drive();
    assert_eq!(drive.info().transport, Transport::Spawn);
    // Fresh conversation → no --conversation.
    let fresh = drive.spec("do it", std::path::Path::new("/w"), None);
    assert_eq!(fresh.program, "agy");
    assert_eq!(
        fresh.args,
        vec!["--output-format", "stream-json", "--print=do it"]
    );
    assert!(fresh.capture_stdout, "agy's stdout is read (HS2-93YCV5)");
    // Resume → inject `--conversation <id>` before the prompt (continuous thread). The
    // prompt stays attached to `--print`, last (HS2-EX0RKJ).
    let resumed = drive.spec("keep going", std::path::Path::new("/w"), Some("conv-7"));
    assert_eq!(
        resumed.args,
        vec![
            "--output-format",
            "stream-json",
            "--conversation",
            "conv-7",
            "--print=keep going"
        ]
    );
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

/// HS2-EX0RKJ: a plugin shaped like the bundled Antigravity `[drive]`, whose program is
/// `hs-fake-agent --agy`, a stand-in that parses its command line like agy 1.5.10.
fn write_agy_parser_plugin(dir: &std::path::Path, content: &str) -> hotsheet_plugins::Plugin {
    write_agy_like_plugin(dir, r#"["--agy", "--print"]"#, content, "")
}

/// HS2-93YCV5: the same stand-in declaring agy's stream-json stdout, as the bundled
/// Antigravity manifest does.
fn write_agy_stream_plugin(dir: &std::path::Path) -> hotsheet_plugins::Plugin {
    write_agy_like_plugin(
        dir,
        r#"["--agy", "--output-format", "stream-json", "--print"]"#,
        "flag",
        "output = \"step-stream-json\"\n",
    )
}

fn write_agy_like_plugin(
    dir: &std::path::Path,
    args: &str,
    content: &str,
    extra: &str,
) -> hotsheet_plugins::Plugin {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"id = "agylike"
display_name = "Agy Like"
product_name = "Agy Like"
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
args = {args}
content = "{content}"
interrupt = true
resume_flag = "--conversation"
model_flag = "--model"
effort_flag = "--effort"
{extra}"#,
            fixture_program::path()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    hotsheet_plugins::Plugin::from_fs_dir(dir).unwrap()
}

/// HS2-EX0RKJ: a resumed, model- and effort-selected turn reaches an agy 1.5.10 parser
/// intact through the real spawner, while the earlier positional order fails as it did.
#[test]
fn hs2_ex0rkj_selected_and_resumed_turns_parse_under_the_agy_print_flag() {
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("agy-args.jsonl");
    let mut turn = live("-n is not a flag here", tmp.path());
    turn.model = Some("model-a".into());
    turn.effort = Some("low".into());
    turn.resume = Some("conv-1".into());
    turn.env = vec![("HS_FAKE_AGY_ARGS".into(), seen.display().to_string())];
    let mut reg = ConnectionRegistry::new(5_000);

    let attached = write_agy_parser_plugin(&tmp.path().join("attached"), "flag");
    let reason = run_trigger(&attached, &turn, &mut reg, &mut |_| {})
        .unwrap()
        .reason;
    assert_eq!(reason, DoneReason::Completed);
    let recorded: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&seen).unwrap().trim()).unwrap();
    assert_eq!(
        recorded,
        serde_json::json!({
            "--conversation": "conv-1",
            "--model": "model-a",
            "--effort": "low",
            "--print": "-n is not a flag here",
        })
    );

    // The order before the fix: `--print` first, the prompt last.
    let positional = write_agy_parser_plugin(&tmp.path().join("positional"), "arg");
    let reason = run_trigger(&positional, &turn, &mut reg, &mut |_| {})
        .unwrap()
        .reason;
    assert!(
        matches!(reason, DoneReason::Failed { exit_code: 2, .. }),
        "{reason:?}"
    );
}

/// HS2-93YCV5: a driven agy turn streams its reply as output events and reports its
/// conversation, and the next turn resumes that conversation (HS2-WXM1WD), through the
/// real spawner against agy 1.5.10's stream-json shape.
#[test]
fn hs2_93ycv5_spawn_turn_streams_the_reply_and_resumes_its_conversation() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin = write_agy_stream_plugin(&tmp.path().join("agy"));
    let seen = tmp.path().join("agy-args.jsonl");
    let mut reg = ConnectionRegistry::new(5_000);
    let mut turn = live("first", tmp.path());
    turn.env = vec![
        ("HS_FAKE_AGY_ARGS".into(), seen.display().to_string()),
        ("HS_FAKE_AGY_REPLY".into(), "pong reply".into()),
        ("HS_FAKE_AGY_CONVERSATION".into(), "conv-synthetic".into()),
    ];
    let mut events = Vec::new();
    let first = run_trigger(&plugin, &turn, &mut reg, &mut |event| {
        events.push(event.clone())
    })
    .unwrap();
    assert_eq!(first.reason, DoneReason::Completed);
    assert_eq!(first.session_id.as_deref(), Some("conv-synthetic"));
    let output: String = events
        .iter()
        .filter_map(|event| match event {
            TurnEvent::Output(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(output, "pong reply");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, TurnEvent::Output(_)))
            .count(),
        2,
        "each reply delta is its own event"
    );
    assert_eq!(events.last(), Some(&TurnEvent::Done(DoneReason::Completed)));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, TurnEvent::Done(_)))
            .count(),
        1
    );

    turn.prompt = "second".into();
    turn.resume = first.session_id.clone();
    let second = run_trigger(&plugin, &turn, &mut reg, &mut |_| {}).unwrap();
    assert_eq!(second.reason, DoneReason::Completed);
    assert_eq!(second.session_id.as_deref(), Some("conv-synthetic"));
    let runs: Vec<serde_json::Value> = std::fs::read_to_string(&seen)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].get("--conversation"), None);
    assert_eq!(runs[0]["--output-format"], "stream-json");
    assert_eq!(runs[1]["--conversation"], "conv-synthetic");
    assert_eq!(runs[1]["--print"], "second");
}

/// HS2-93YCV5: a failed streaming turn still ends with one Done carrying its exit status,
/// and a tool without a declared protocol keeps streaming nothing.
#[test]
fn hs2_93ycv5_failed_and_undeclared_turns_end_with_their_exit_status() {
    let tmp = tempfile::tempdir().unwrap();
    let mut reg = ConnectionRegistry::new(5_000);
    // The positional order makes `--print` consume `--model`: exit 2 before any event.
    let mut turn = live("hi", tmp.path());
    let mut events = Vec::new();
    let failed = write_agy_like_plugin(
        &tmp.path().join("bad"),
        r#"["--agy", "--output-format", "stream-json", "--print"]"#,
        "arg",
        "output = \"step-stream-json\"\n",
    );
    turn.model = Some("m".into());
    let done = run_trigger(&failed, &turn, &mut reg, &mut |event| {
        events.push(event.clone())
    })
    .unwrap();
    assert!(
        matches!(done.reason, DoneReason::Failed { exit_code: 2, .. }),
        "{:?}",
        done.reason
    );
    assert_eq!(done.session_id, None);
    assert_eq!(events, vec![TurnEvent::Done(done.reason.clone())]);

    let plain = write_agy_parser_plugin(&tmp.path().join("plain"), "flag");
    let mut events = Vec::new();
    let done = run_trigger(&plain, &live("hi", tmp.path()), &mut reg, &mut |event| {
        events.push(event.clone())
    })
    .unwrap();
    assert_eq!(done.session_id, None);
    assert_eq!(events, vec![TurnEvent::Done(DoneReason::Completed)]);
}

/// HS2-93YCV5: a Stop requested while the turn blocks on a quiet tool's stdout reaches
/// it through the waker and kills the process.
#[test]
fn hs2_93ycv5_stop_reaches_a_turn_blocked_on_stdout() {
    struct Quiet;
    impl std::io::Read for Quiet {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            // A tool that prints nothing; the reader thread stays parked here, as on a
            // real quiet pipe.
            loop {
                std::thread::park();
            }
        }
    }
    struct QuietProc {
        killed: Rc<Cell<bool>>,
        stdout: Option<Box<dyn std::io::Read + Send>>,
    }
    impl SpawnedProcess for QuietProc {
        fn is_running(&mut self) -> bool {
            !self.killed.get()
        }
        fn wait(&mut self) -> i32 {
            0
        }
        fn kill(&mut self) {
            self.killed.set(true);
        }
        fn take_stdout(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
            self.stdout.take()
        }
    }
    struct QuietSpawner(Rc<Cell<bool>>, RefCell<Option<SpawnSpec>>);
    impl ProcessSpawner for QuietSpawner {
        fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Box<dyn SpawnedProcess>> {
            *self.1.borrow_mut() = Some(spec.clone());
            Ok(Box::new(QuietProc {
                killed: self.0.clone(),
                stdout: Some(Box::new(Quiet)),
            }))
        }
    }
    let killed = Rc::new(Cell::new(false));
    let spawner = QuietSpawner(killed.clone(), RefCell::new(None));
    let drive = agy_print_drive();
    let ctx = DriveCtx {
        cwd: PathBuf::from("/w"),
        model: None,
        effort: None,
        spawner: &spawner,
        env: Vec::new(),
        app_server: None,
        channel: None,
        acp: None,
    };
    let mut turn = drive.run(&Target::default(), "x", &ctx).unwrap();
    assert!(spawner.1.borrow().as_ref().unwrap().capture_stdout);
    let control = TurnControl::default();
    turn.wake_on_interrupt(&control);
    control.request_interrupt();
    assert_eq!(
        turn.next_event(),
        Some(TurnEvent::Done(DoneReason::Interrupted))
    );
    assert!(killed.get());
    assert_eq!(turn.next_event(), None, "one Done, then nothing");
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
        capture_stdout: false,
    };
    assert_eq!(s.spawn(&spec("0")).unwrap().wait(), 0);
    assert_eq!(s.spawn(&spec("7")).unwrap().wait(), 7);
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
