//! `hs-fake-agent` (HS2-1GJY50) — a **deterministic PTY-byte emulator** for terminal E2E
//! tests. It emits the exact escape sequences a real AI tool would (OSC-133 command markers
//! for busy/idle, OSC-7 cwd, OSC-9 progress, braille spinner glyphs), prints text, holds, and
//! exits with a chosen code — so a test can drive the terminal-inference stack (busy detector,
//! OSC scanner, scrollback, exit) without a real tool or brittle `cat`/`printf` tricks.
//!
//! Flags are a **script**, executed left-to-right:
//!
//! ```text
//! hs-fake-agent \
//!   --cwd /work/proj      # OSC 7  (report cwd)
//!   --busy                # OSC 133;C (command output begins → busy)
//!   --print "building…"   # write a line of output
//!   --spinner             # a braille spinner glyph
//!   --progress 42         # OSC 9;4 progress = 42%
//!   --hold-ms 500         # stay alive (still "busy") this long
//!   --idle                # OSC 133;D (finished → idle)
//!   --exit 0              # exit with this status
//!   --permission Bash "rm x" # ask HOTSHEET_SERVER and print its allow/deny decision
//!   --probe AGENTS.md     # note whether this file exists in the working directory
//!   --report /tmp/seen    # write what the agent saw at this point, as JSON (HS2-WEFJV8)
//!   --report-dir /tmp/r   # the same, to <dir>/<HOTSHEET_TERMINAL_ID>.json
//!   --serve-opencode 1500 # after this many ms, answer as an OpenCode session API (HS2-2DPGDY)
//!   --version             # report v1 for the push-capable fleet fixture (HS2-2TT0YG)
//!   --prompt "text"       # a first prompt given at launch, recorded like a pushed one
//!   -i "text"             # the same, spelled as Antigravity's `agy -i` (HS2-KK3CCE)
//!   --print-template "t"  # write t without a newline, expanding {env:NAME} and {arg:N} (HS2-6EW369)
//!   --require-env N v     # exit 1 at once unless environment variable N equals v (HS2-6EW369)
//!   --run "--exit 3"      # run the whitespace-separated flags of one argument (HS2-6EW369)
//!   --wait-line           # block until one line (or end of input) arrives on stdin (HS2-YM55P3)
//!   --print-stderr "t"    # write t to stderr without a newline (HS2-5E0D96)
//!   --append f "t"        # append the line t to file f, created if missing (HS2-5E0D96)
//!   --write-cwd f         # write the working directory to file f (HS2-5E0D96)
//!   --wait-file f         # block until file f exists (HS2-5E0D96); give up with status 125
//!                         # when f's directory is removed, the owner has exited or after
//!                         # ten minutes (HS2-CS791H)
//!   --owner-pid 4242      # later waits give up once process 4242 has exited (HS2-CS791H)
//!   --require-file f      # exit 1 at once unless file f exists (HS2-5E0D96)
//!   --fail-once f 3       # if file f is missing, create it and exit 3 at once (HS2-5E0D96)
//!   --flood "t"           # write the line t forever, until the output is closed (HS2-5E0D96)
//!   --print-zeros 4096    # write this many zero bytes to stdout (HS2-5E0D96)
//!   --spawn-hold-ms 500   # start a child that holds the inherited streams this long (HS2-5E0D96)
//!   --require-unset N     # exit 1 at once if environment variable N is set (HS2-5E0D96)
//!   --require-set N       # exit 1 at once unless environment variable N is set and non-empty
//!   --claude-init s1      # print a Claude stream-json `system/init` for session s1 (HS2-8Q4K4S)
//!   --claude-reply text   # print a Claude stream-json assistant message with this text
//!   --claude-result 0.25  # print a successful Claude `result` with fixed usage and this cost
//!   --claude-error        # print a failed Claude `result` (`error_during_execution`)
//!   --codex-app-server    # serve one scripted Codex app-server session on stdio (HS2-MP8ZRQ):
//!   --codex-approval m:a,b  # during the turn, ask approval method m for command `a b`
//!   --codex-record f      # append every JSON-RPC message the client sends to file f
//!   --codex-reply text    # the turn's agent message, streamed after every approval is answered
//!   --                    # end of the script; later arguments are positional ({arg:1}, …)
//! ```
//!
//! HS2-EX0RKJ: a first argument `--agy` makes the rest of the command line agy 1.5.10's
//! print mode instead of a script (see [`agy_print`]), so a spawn drive's real command line
//! meets that CLI's parser.
//!
//! HS2-86W6R9: when `HS_FAKE_AGENT_CODEX` is `1`, the program is a stand-in `codex` CLI
//! instead of a script (see [`codex_cli`]), so a test that copies it as `codex[.exe]` onto
//! a server's `PATH` runs unchanged on Windows.
//!
//! HS2-8Q4K4S: when `HS_FAKE_AGENT_SCRIPT` is set, its whitespace-separated flags are the
//! whole script and the command line is ignored. A host that launches a tool with a fixed
//! argument list (the Claude stream-json channel) can then script this program as that
//! tool through the environment alone.
//!
//! HS2-6EW369: tests that spawned `/bin/sh -c …`, `/bin/echo` or `/bin/sleep` use this program
//! instead, through `crates/test-support/fixture_program.rs`, so they run unchanged on Windows.
//! `--run` stands in for `sh -c <script>` where a host appends one argument (a spawn drive's
//! prompt), and `--` stands in for `"$@"`, the arguments a host appends after the configured
//! ones (a push mechanism's `--port <p>`).
//!
//! HS2-5E0D96: the orchestration validation suites script their steps with the file, stream,
//! environment and process-tree flags above instead of `sh` lines, so their sequences
//! (retries, cancel, held steps, timeouts ending the whole tree) also run on Windows.
//!
//! `--serve-opencode` makes the agent push-capable the way the `opencode-http` mechanism
//! expects: it listens on the `--port` its host appends, behind HTTP Basic auth with
//! `OPENCODE_SERVER_PASSWORD`, then ends a turn (busy, then idle) so its host knows it
//! is ready. Each prompt it receives is appended to
//! `<report-dir>/<HOTSHEET_TERMINAL_ID>.prompts`, one JSON line each.

use std::io::{Read as _, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hotsheet_process_journal::process_liveness::pid_alive;

/// HS2-CS791H: the exit status of a `--wait-file` that gave up instead of seeing its file.
const WAIT_ABANDONED_EXIT: i32 = 125;

/// HS2-CS791H: the longest a `--wait-file` holds. nextest terminates a test after ten minutes
/// (`.config/nextest.toml`), so no test still waits on a fixture held longer. A test process
/// killed that way never removes its directory; this bound ends the fixture anyway.
const WAIT_FILE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// HS2-8Q4K4S: a script that replaces the command line (see the module docs).
const SCRIPT_VARIABLE: &str = "HS_FAKE_AGENT_SCRIPT";

/// HS2-86W6R9: `1` makes the program a stand-in `codex` CLI (see [`codex_cli`]).
const CODEX_VARIABLE: &str = "HS_FAKE_AGENT_CODEX";

/// HS2-CS791H: a test may shorten [`WAIT_FILE_LIMIT`] (milliseconds) to prove the bound.
const WAIT_FILE_LIMIT_VARIABLE: &str = "HS_FAKE_AGENT_WAIT_LIMIT_MS";

/// Block until `path` exists (HS2-5E0D96). HS2-CS791H: a fixture held for a test must never
/// outlive it, so the wait gives up when the file's directory is removed (the test's
/// temporary directory went away, as it does when the test fails or panics), when the
/// `owner` process (the test, named by `--owner-pid`) has exited, killed before it removed
/// anything, or when the bound passes. The directory is fixed by absolute path first: a
/// removed working directory can still be reached as `.`. The owner is a pid a test names,
/// not this process's parent: a host that ran the step may die while its test lives on
/// and still expects to find, and stop, the orphaned step.
fn wait_for_file(path: &Path, owner: Option<u32>) -> Result<(), String> {
    let absolute =
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path));
    let directory = absolute.parent().map(Path::to_path_buf).unwrap_or_default();
    let limit = std::env::var(WAIT_FILE_LIMIT_VARIABLE)
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map_or(WAIT_FILE_LIMIT, Duration::from_millis);
    let deadline = Instant::now() + limit;
    while !absolute.exists() {
        if directory != PathBuf::new() && !directory.is_dir() {
            return Err(format!("{} was removed", directory.display()));
        }
        if let Some(pid) = owner.filter(|pid| !pid_alive(*pid)) {
            return Err(format!("owner {pid} exited"));
        }
        if Instant::now() >= deadline {
            return Err(format!("{} ms passed", limit.as_millis()));
        }
        // The fixture has no other way to learn of the file; the test creates it.
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// HS2-EX0RKJ: agy 1.5.10's `--print` mode, as far as Hot Sheet's spawn drive depends on
/// it. Every flag but the listed booleans takes a value: the next word, or one attached
/// with `=`. When `--print` (`-p`, `--prompt`) takes a flag as its prompt it exits 2 with
/// agy's own message, as agy 1.5.10 did for `agy --print --model m <prompt>`. A word that
/// is not a flag or a flag's value is ignored, as agy ignores it. A turn prints
/// `HS_FAKE_AGY_REPLY` (default `ok`). With `HS_FAKE_AGY_ARGS` set, every run appends its
/// parsed flags to that file as one JSON line.
fn agy_print(args: &[String]) -> i32 {
    const BOOLEANS: &[&str] = &[
        "-c",
        "--continue",
        "--dangerously-skip-permissions",
        "--disable-slash-commands",
        "--new-project",
        "--remote-agent",
        "--remote-control",
        "--sandbox",
    ];
    let mut flags = serde_json::Map::new();
    let mut i = 0;
    while i < args.len() {
        let word = args[i].as_str();
        i += 1;
        if !word.starts_with('-') || word == "-" {
            continue;
        }
        let (name, attached) = match word.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (word, None),
        };
        if BOOLEANS.contains(&name) {
            flags.insert(name.into(), true.into());
            continue;
        }
        let value = match attached {
            Some(value) => value,
            None => {
                let Some(next) = args.get(i) else {
                    eprintln!("flag needs an argument: {name}");
                    return 2;
                };
                i += 1;
                if matches!(name, "--print" | "-p" | "--prompt") && next.starts_with('-') {
                    eprintln!(
                        "Error: {name} took \"{next}\" as its prompt, so the intended prompt was left as an argument and ignored."
                    );
                    return 2;
                }
                next.clone()
            }
        };
        let name = if matches!(name, "-p" | "--prompt") {
            "--print"
        } else {
            name
        };
        flags.insert(name.into(), value.into());
    }
    if !flags.contains_key("--print") {
        eprintln!("Error: no prompt");
        return 2;
    }
    if let Some(path) = std::env::var_os("HS_FAKE_AGY_ARGS") {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("HS_FAKE_AGY_ARGS file");
        writeln!(file, "{}", serde_json::Value::Object(flags.clone())).expect("record agy args");
    }
    let reply = std::env::var("HS_FAKE_AGY_REPLY").unwrap_or_else(|_| "ok".into());
    if flags
        .get("--output-format")
        .and_then(serde_json::Value::as_str)
        != Some("stream-json")
    {
        println!("{reply}");
        return 0;
    }
    // HS2-93YCV5: agy 1.5.10's stream-json events, in its observed order and shape. A new
    // conversation is `HS_FAKE_AGY_CONVERSATION` (default `agy-conv-new`); `--conversation`
    // resumes the named one. `HS_FAKE_AGY_HOLD_MS` holds after the first reply delta.
    let conversation = flags
        .get("--conversation")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| std::env::var("HS_FAKE_AGY_CONVERSATION").ok())
        .unwrap_or_else(|| "agy-conv-new".into());
    let mut out = std::io::stdout();
    let mut emit = |event: serde_json::Value| {
        writeln!(out, "{event}").expect("stdout");
        out.flush().expect("stdout");
    };
    let step = |index: u32, state: &str, kind: &str| {
        serde_json::json!({
            "conversation_id": conversation, "step_index": index, "state": state,
            "step_type": kind,
        })
    };
    emit(serde_json::json!({
        "event": "init", "conversation_id": conversation,
        "init": { "model": "fake", "cwd": ".", "tools": [], "permission_mode": "default" },
    }));
    emit(
        serde_json::json!({ "event": "step_update", "step_update": step(0, "DONE", "user_input") }),
    );
    let middle = reply
        .char_indices()
        .nth(reply.chars().count() / 2)
        .map_or(reply.len(), |(at, _)| at);
    let (head, tail) = reply.split_at(middle);
    for (state, delta) in [("ACTIVE", head), ("DONE", tail)] {
        let mut update = step(1, state, "agent_response");
        update["text_delta"] = delta.into();
        emit(serde_json::json!({ "event": "step_update", "step_update": update }));
        if let Some(ms) = std::env::var("HS_FAKE_AGY_HOLD_MS")
            .ok()
            .and_then(|ms| ms.parse().ok())
        {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }
    emit(serde_json::json!({
        "event": "result",
        "result": { "conversation_id": conversation, "status": "SUCCESS", "response": reply,
                    "duration_seconds": 0.1, "num_turns": 1 },
    }));
    0
}

/// HS2-86W6R9: the part of codex-cli's command line Hot Sheet runs, for a stand-in `codex`.
/// `codex queue --thread=<id> --message=<text>` writes each argument as one line to
/// `$CODEX_HOME/queued.txt` and confirms the way codex-cli does; `--version` reports a
/// codex-cli release; any other launch (the Codex TUI in a terminal) echoes its input until
/// end of input, as `cat` does.
fn codex_cli(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("codex-cli 0.171.0");
            0
        }
        Some("queue") => {
            let Some(home) = std::env::var_os("CODEX_HOME") else {
                eprintln!("Error: CODEX_HOME is not set");
                return 1;
            };
            let mut recorded = String::new();
            for arg in args {
                recorded.push_str(arg);
                recorded.push('\n');
            }
            if let Err(e) = std::fs::write(PathBuf::from(home).join("queued.txt"), recorded) {
                eprintln!("Error: could not record the queued message: {e}");
                return 1;
            }
            let thread = args
                .iter()
                .find_map(|arg| arg.strip_prefix("--thread="))
                .unwrap_or_default();
            println!("Queued message m-1 for thread {thread}.");
            0
        }
        _ => match std::io::copy(&mut std::io::stdin(), &mut std::io::stdout()) {
            Ok(_) => 0,
            Err(_) => 1,
        },
    }
}

fn main() {
    let command_line: Vec<String> = std::env::args().skip(1).collect();
    if std::env::var(CODEX_VARIABLE).as_deref() == Ok("1") {
        std::process::exit(codex_cli(&command_line));
    }
    if command_line.first().map(String::as_str) == Some("--agy") {
        std::process::exit(agy_print(&command_line[1..]));
    }
    let all = match std::env::var(SCRIPT_VARIABLE) {
        Ok(script) => expand_runs(vec!["--run".to_string(), script]),
        Err(_) => expand_runs(std::env::args().skip(1).collect()),
    };
    // HS2-8Q4K4S: the session the last `--claude-init` reported.
    let mut claude_session = String::new();
    // HS2-6EW369: everything after `--` is positional, like a shell's `"$@"`.
    let (args, positional) = match all.iter().position(|arg| arg == "--") {
        Some(end) => (all[..end].to_vec(), all[end + 1..].to_vec()),
        None => (all.clone(), Vec::new()),
    };
    // Not held locked: a `--serve-opencode` thread writes to the terminal too.
    let mut w = std::io::stdout();
    let mut exit_code = 0;
    let mut probes: Vec<String> = Vec::new();
    // HS2-CS791H: the test process whose exit ends a held wait (`--owner-pid`).
    let mut owner: Option<u32> = None;
    // Flags its host appends after the script are read up front.
    let flag_value = |name: &str| {
        all.iter()
            .position(|arg| arg == name)
            .and_then(|index| all.get(index + 1).cloned())
    };
    let prompts = flag_value("--report-dir").map(|dir| {
        let id = std::env::var("HOTSHEET_TERMINAL_ID").unwrap_or_default();
        std::path::PathBuf::from(dir).join(format!("{id}.prompts"))
    });
    // HS2-2DPGDY: a first prompt its host put on the command line.
    // HS2-KK3CCE: `-i` is how Antigravity's `agy` takes it.
    if let (Some(text), Some(path)) = (
        flag_value("--prompt").or_else(|| flag_value("-i")),
        &prompts,
    ) {
        record_prompt(path, &text);
    }

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        // Does this flag take a value?
        let val = |i: usize| args.get(i + 1).map(String::as_str).unwrap_or("");
        match flag {
            "--busy" => {
                let _ = write!(w, "\x1b]133;C\x07");
            }
            "--idle" => {
                let _ = write!(w, "\x1b]133;D\x07");
            }
            "--cwd" => {
                let _ = write!(w, "\x1b]7;file://host{}\x07", val(i));
                i += 1;
            }
            "--progress" => {
                let _ = write!(w, "\x1b]9;4;1;{}\x07", val(i));
                i += 1;
            }
            "--spinner" => {
                // A braille-pattern glyph (U+280B) — `contains_spinner` detects the block.
                let _ = write!(w, "⠋");
            }
            "--print" => {
                let _ = writeln!(w, "{}", val(i));
                i += 1;
            }
            "--hold-ms" => {
                let _ = w.flush();
                if let Ok(ms) = val(i).parse::<u64>() {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                i += 1;
            }
            "--permission" => {
                let tool = val(i).to_string();
                let action = args.get(i + 2).cloned().unwrap_or_default();
                match ask_permission(&tool, &action) {
                    Ok(decision) => {
                        let _ = writeln!(w, "permission:{decision}");
                    }
                    Err(e) => {
                        eprintln!("hs-fake-agent: permission request failed: {e}");
                        exit_code = 2;
                    }
                }
                i += 2;
            }
            "--probe" => {
                probes.push(val(i).to_string());
                i += 1;
            }
            "--report" | "--report-dir" => {
                let mut path = std::path::PathBuf::from(val(i));
                if flag == "--report-dir" {
                    let id = std::env::var("HOTSHEET_TERMINAL_ID").unwrap_or_default();
                    path = path.join(format!("{id}.json"));
                }
                // Written whole and then renamed, so a reader never sees half of it.
                let partial = path.with_extension("partial");
                if let Err(e) = std::fs::write(&partial, report(&probes))
                    .and_then(|()| hotsheet_sync::files::replace(&partial, &path))
                {
                    eprintln!("hs-fake-agent: report failed: {e}");
                    exit_code = 2;
                }
                i += 1;
            }
            "--port" | "--prompt" | "-i" => i += 1,
            "--version" => {
                // HS2-2TT0YG: push-capable fleet fixtures use the v1 launch protocol.
                let _ = writeln!(w, "hs-fake-agent 1.0.0");
            }
            "--serve-opencode" => {
                let delay = val(i).parse::<u64>().unwrap_or(0);
                let port = flag_value("--port").and_then(|port| port.parse::<u16>().ok());
                let prompts = prompts.clone();
                match port {
                    Some(port) => start_opencode(port, delay, prompts),
                    None => eprintln!("hs-fake-agent: --serve-opencode needs --port"),
                }
                i += 1;
            }
            "--exit" => {
                exit_code = val(i).parse::<i32>().unwrap_or(0);
                i += 1;
            }
            "--print-template" => {
                let _ = write!(w, "{}", expand_template(val(i), &positional));
                i += 1;
            }
            "--wait-line" => {
                // HS2-YM55P3: a test decides when a turn ends by typing a line, on any OS.
                let _ = w.flush();
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
            }
            "--require-env" => {
                let expected = args.get(i + 2).map(String::as_str).unwrap_or("");
                if std::env::var(val(i)).ok().as_deref() != Some(expected) {
                    let _ = w.flush();
                    std::process::exit(1);
                }
                i += 2;
            }
            "--print-stderr" => {
                let _ = write!(std::io::stderr(), "{}", val(i));
                i += 1;
            }
            "--append" => {
                let text = args.get(i + 2).map(String::as_str).unwrap_or("");
                let appended = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(val(i))
                    .and_then(|mut file| writeln!(file, "{text}"));
                if let Err(e) = appended {
                    eprintln!("hs-fake-agent: append failed: {e}");
                    exit_code = 2;
                }
                i += 2;
            }
            "--write-cwd" => {
                let cwd = std::env::current_dir().unwrap_or_default();
                if let Err(e) = std::fs::write(val(i), cwd.to_string_lossy().as_bytes()) {
                    eprintln!("hs-fake-agent: write-cwd failed: {e}");
                    exit_code = 2;
                }
                i += 1;
            }
            "--wait-file" => {
                let _ = w.flush();
                if let Err(reason) = wait_for_file(Path::new(val(i)), owner) {
                    eprintln!("hs-fake-agent: --wait-file abandoned: {reason}");
                    std::process::exit(WAIT_ABANDONED_EXIT);
                }
                i += 1;
            }
            "--owner-pid" => {
                owner = val(i).parse().ok();
                i += 1;
            }
            "--require-file" => {
                if !std::path::Path::new(val(i)).exists() {
                    let _ = w.flush();
                    std::process::exit(1);
                }
                i += 1;
            }
            "--fail-once" => {
                if !std::path::Path::new(val(i)).exists() {
                    let _ = std::fs::write(val(i), "");
                    let _ = w.flush();
                    std::process::exit(args.get(i + 2).and_then(|c| c.parse().ok()).unwrap_or(1));
                }
                i += 2;
            }
            "--print-zeros" => {
                let count = val(i).parse::<u64>().unwrap_or(0);
                if std::io::copy(&mut std::io::repeat(0).take(count), &mut w).is_err() {
                    exit_code = 2;
                }
                i += 1;
            }
            "--flood" => {
                let line = val(i);
                while writeln!(w, "{line}").is_ok() {}
                std::process::exit(2);
            }
            "--spawn-hold-ms" => {
                let _ = w.flush();
                // The child inherits this process's streams, as a shell's `sleep &` would.
                if let Err(e) = std::env::current_exe().and_then(|program| {
                    std::process::Command::new(program)
                        .args(["--hold-ms", val(i)])
                        .spawn()
                }) {
                    eprintln!("hs-fake-agent: spawn failed: {e}");
                    exit_code = 2;
                }
                i += 1;
            }
            "--require-unset" => {
                if std::env::var_os(val(i)).is_some() {
                    let _ = w.flush();
                    std::process::exit(1);
                }
                i += 1;
            }
            "--require-set" => {
                if std::env::var_os(val(i)).is_none_or(|value| value.is_empty()) {
                    let _ = w.flush();
                    std::process::exit(1);
                }
                i += 1;
            }
            "--claude-init" => {
                claude_session = val(i).to_string();
                let record = serde_json::json!({
                    "type": "system", "subtype": "init", "session_id": claude_session,
                });
                let _ = writeln!(w, "{record}");
                i += 1;
            }
            "--claude-reply" => {
                let record = serde_json::json!({
                    "type": "assistant",
                    "message": {
                        "role": "assistant", "id": "msg-fake-agent",
                        "content": [{ "type": "text", "text": val(i) }],
                    },
                    "session_id": claude_session,
                });
                let _ = writeln!(w, "{record}");
                i += 1;
            }
            "--claude-result" => {
                let record = serde_json::json!({
                    "type": "result", "subtype": "success", "is_error": false,
                    "result": "done", "session_id": claude_session,
                    "total_cost_usd": val(i).parse::<f64>().unwrap_or(0.0),
                    "usage": {
                        "input_tokens": 120, "cache_read_input_tokens": 30, "output_tokens": 40,
                    },
                });
                let _ = writeln!(w, "{record}");
                i += 1;
            }
            "--codex-app-server" => {
                let _ = w.flush(); // the session owns stdout from here
                std::process::exit(serve_codex_app_server(&all));
            }
            "--codex-approval" | "--codex-record" | "--codex-reply" => i += 1,
            "--claude-error" => {
                let record = serde_json::json!({
                    "type": "result", "subtype": "error_during_execution", "is_error": true,
                    "result": "the fake turn failed", "session_id": claude_session,
                });
                let _ = writeln!(w, "{record}");
            }
            other => {
                eprintln!("hs-fake-agent: unknown flag {other}");
            }
        }
        let _ = w.flush();
        i += 1;
    }
    let _ = w.flush();
    std::process::exit(exit_code);
}

/// HS2-MP8ZRQ: a scripted Codex app-server session over stdio JSON-RPC lines, shaped like
/// codex-cli 0.172: `initialize`, `thread/start` or `thread/resume`, then `turn/start`.
/// The turn streams one agent-message delta and raises every `--codex-approval` as a
/// server request (`approval-1`, …), interleaved with deltas; once each is answered it
/// streams `--codex-reply`, token usage and `turn/completed`. `turn/interrupt` completes the
/// turn as interrupted. Every client message is appended to `--codex-record`. Returns the
/// exit status.
fn serve_codex_app_server(all: &[String]) -> i32 {
    use serde_json::{Value, json};
    use std::io::BufRead;

    let values = |name: &str| -> Vec<String> {
        all.windows(2)
            .filter(|pair| pair[0] == name)
            .map(|pair| pair[1].clone())
            .collect()
    };
    let approvals: Vec<(String, Vec<String>)> = values("--codex-approval")
        .into_iter()
        .map(|spec| {
            let (method, command) = spec.split_once(':').unwrap_or((spec.as_str(), ""));
            (
                method.to_string(),
                command.split(',').map(str::to_string).collect(),
            )
        })
        .collect();
    let record = values("--codex-record").pop();
    let reply = values("--codex-reply")
        .pop()
        .unwrap_or_else(|| "done".to_string());
    let mut out = std::io::stdout();
    let mut send = |message: Value| {
        // A closed client ends the session at its next read.
        let _ = writeln!(out, "{message}").and_then(|()| out.flush());
    };
    let mut thread = "thread-1".to_string();
    let mut answered = 0usize;
    let mut turn_running = false;
    let delta = |thread: &str, text: &str| {
        json!({ "jsonrpc": "2.0", "method": "item/agentMessage/delta",
            "params": { "threadId": thread, "turnId": "turn-1", "itemId": "item-answer",
                "delta": text } })
    };
    let completed = |thread: &str, status: &str| {
        json!({ "jsonrpc": "2.0", "method": "turn/completed",
            "params": { "threadId": thread, "turn": { "id": "turn-1", "status": status } } })
    };
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if let Some(path) = &record
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            // The recording is what the test reads; a failed write shows as a missing line.
            let _ = writeln!(file, "{line}");
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let id = message.get("id").cloned();
        let respond = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        match method {
            "initialize" => send(respond(json!({ "userAgent": "hs-fake-agent" }))),
            "initialized" => {}
            "thread/start" => send(respond(json!({ "thread": { "id": thread } }))),
            "thread/resume" => {
                if let Some(resumed) = message.pointer("/params/threadId").and_then(Value::as_str) {
                    thread = resumed.to_string();
                }
                send(respond(json!({ "thread": { "id": thread } })));
            }
            "turn/start" => {
                send(respond(
                    json!({ "turn": { "id": "turn-1", "status": "inProgress" } }),
                ));
                turn_running = true;
                send(delta(&thread, "asking"));
                for (n, (approval, command)) in approvals.iter().enumerate() {
                    send(
                        json!({ "jsonrpc": "2.0", "id": format!("approval-{}", n + 1),
                        "method": approval,
                        "params": { "threadId": thread, "turnId": "turn-1",
                            "itemId": format!("item-{}", n + 1), "command": command } }),
                    );
                }
            }
            "turn/interrupt" => {
                send(respond(json!({})));
                if turn_running {
                    turn_running = false;
                    send(completed(&thread, "interrupted"));
                }
            }
            "" if id
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|id| id.starts_with("approval-")) =>
            {
                answered += 1;
            }
            _ => {
                if id.is_some() {
                    send(respond(json!({})));
                }
            }
        }
        if turn_running && answered == approvals.len() {
            turn_running = false;
            send(delta(&thread, &reply));
            send(
                json!({ "jsonrpc": "2.0", "method": "thread/tokenUsage/updated",
                "params": { "threadId": thread, "turnId": "turn-1",
                    "tokenUsage": { "last": { "inputTokens": 1200, "cachedInputTokens": 250,
                        "outputTokens": 340, "totalTokens": 1540 } } } }),
            );
            send(completed(&thread, "completed"));
        }
    }
    0
}

/// HS2-6EW369: replace each `--run <text>` with the whitespace-separated words of `<text>`.
fn expand_runs(args: Vec<String>) -> Vec<String> {
    let mut expanded = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--run" {
            let text = args.next().unwrap_or_default();
            expanded.extend(text.split_whitespace().map(str::to_owned));
        } else {
            expanded.push(arg);
        }
    }
    expanded
}

/// HS2-6EW369: expand `{env:NAME}` (empty when unset) and `{arg:N}` (the Nth positional
/// argument, from 1; empty when absent) in `template`.
fn expand_template(template: &str, positional: &[String]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find('}') else {
            out.push_str(tail);
            return out;
        };
        let key = &tail[1..end];
        if let Some(name) = key.strip_prefix("env:") {
            out.push_str(&std::env::var(name).unwrap_or_default());
        } else if let Some(index) = key
            .strip_prefix("arg:")
            .and_then(|n| n.parse::<usize>().ok())
        {
            let value = index
                .checked_sub(1)
                .and_then(|index| positional.get(index))
                .map(String::as_str);
            out.push_str(value.unwrap_or(""));
        } else {
            out.push_str(&tail[..=end]);
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// HS2-WEFJV8: what a launched tool sees at its start: its working directory, the
/// `HOTSHEET_*` environment its host gave it, whether each probed file exists there, and
/// its command line (HS2-KK3CCE).
fn report(probes: &[String]) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    let env: serde_json::Map<String, serde_json::Value> = std::env::vars()
        // The bearer secret is named, never written out.
        .filter(|(key, _)| key.starts_with("HOTSHEET_"))
        .map(|(key, value)| {
            let shown = if key == "HOTSHEET_SECRET" {
                "<set>".to_string()
            } else {
                value
            };
            (key, serde_json::Value::String(shown))
        })
        .collect();
    let files: serde_json::Map<String, serde_json::Value> = probes
        .iter()
        .map(|probe| (probe.clone(), cwd.join(probe).is_file().into()))
        .collect();
    let args: Vec<String> = std::env::args().skip(1).collect();
    serde_json::json!({ "cwd": cwd, "env": env, "files": files, "args": args }).to_string()
}

/// HS2-H41MBC: append one session API request line (or the ready moment) with the
/// milliseconds since launch, to `<report-dir>/<HOTSHEET_TERMINAL_ID>.requests`.
fn record_request(path: Option<&Path>, started: Instant, request: &str, ready: bool) {
    let Some(path) = path else { return };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let at_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let _ = writeln!(
            file,
            "{}",
            serde_json::json!({ "at_ms": at_ms, "request": request, "ready": ready })
        );
    }
}

/// Append one received prompt as a JSON line.
fn record_prompt(path: &std::path::Path, text: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{}", serde_json::json!({ "text": text }));
    }
}

/// HS2-9YXCK1: bind at launch, then make the session API available on its ready turn.
fn start_opencode(port: u16, delay_ms: u64, prompts: Option<std::path::PathBuf>) {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("hs-fake-agent: cannot listen on {port}: {:?}", error.kind());
            return;
        }
    };
    let ready = Arc::new(AtomicBool::new(false));
    let serve_ready = Arc::clone(&ready);
    let started = Instant::now();
    let requests = prompts.as_ref().map(|path| path.with_extension("requests"));
    let ready_log = requests.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay_ms));
        let mut out = std::io::stdout().lock();
        ready.store(true, Ordering::Release);
        record_request(ready_log.as_deref(), started, "ready", true);
        let _ = write!(out, "\x1b]133;D\x07");
        let _ = writeln!(out, "listening");
        let _ = out.flush();
    });
    std::thread::spawn(move || {
        serve_opencode(
            listener,
            prompts,
            requests.as_deref(),
            started,
            &serve_ready,
        );
    });
}

/// HS2-2DPGDY: the part of OpenCode's session API the `opencode-http` push adapter
/// uses, enough for a host to deliver prompts into this agent.
fn serve_opencode(
    listener: TcpListener,
    prompts: Option<std::path::PathBuf>,
    requests: Option<&Path>,
    started: Instant,
    ready: &AtomicBool,
) {
    use std::io::{BufRead, BufReader, Read};
    let password = std::env::var("OPENCODE_SERVER_PASSWORD").unwrap_or_default();
    let expected = {
        use base64::Engine as _;
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"))
        )
    };
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(clone) => clone,
            Err(_) => continue,
        });
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).is_err() {
            continue;
        }
        let mut length = 0usize;
        let mut authorization = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap_or((&line, ""));
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "authorization" => authorization = value.trim().to_string(),
                _ => {}
            }
        }
        let mut body = vec![0; length];
        let _ = reader.read_exact(&mut body);
        // HS2-H41MBC: every request, answered or not, is evidence for a test whose
        // prompt never arrived: whether the host pushed at all, and before or after ready.
        let is_ready = ready.load(Ordering::Acquire);
        record_request(requests, started, request_line.trim(), is_ready);
        // A pre-ready probe must remain retryable. An HTTP response would make the
        // OpenCode adapter treat the session as reachable and any error as a refusal.
        if !is_ready {
            continue;
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts
            .next()
            .unwrap_or_default()
            .split('?')
            .next()
            .unwrap_or_default()
            .to_string();
        let (status, reply) = if authorization != expected {
            ("401 Unauthorized", String::new())
        } else {
            match (method.as_str(), path.as_str()) {
                ("GET", "/session") => ("200 OK", "[]".to_string()),
                ("POST", "/session") => ("200 OK", r#"{"id":"ses_fake"}"#.to_string()),
                ("POST", "/tui/select-session" | "/tui/show-toast") => {
                    ("200 OK", "true".to_string())
                }
                ("POST", "/session/ses_fake/prompt_async") => {
                    if let Some(path) = &prompts {
                        let text = serde_json::from_slice::<serde_json::Value>(&body)
                            .ok()
                            .and_then(|value| value["parts"][0]["text"].as_str().map(str::to_owned))
                            .unwrap_or_default();
                        record_prompt(path, &text);
                    }
                    ("204 No Content", String::new())
                }
                _ => ("404 Not Found", String::new()),
            }
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
        let _ = stream.flush();
    }
}

fn ask_permission(tool: &str, action: &str) -> Result<String, Box<dyn std::error::Error>> {
    let url = std::env::var("HOTSHEET_SERVER")?;
    let secret = std::env::var("HOTSHEET_SECRET")?;
    let connection =
        std::env::var("HOTSHEET_CONNECTION").unwrap_or_else(|_| "hs-fake-agent".to_string());
    let project = std::env::var("HOTSHEET_PROJECT").unwrap_or_default();
    let body = serde_json::json!({
        "project": project,
        "connection": connection,
        "tool": tool,
        "action": action,
    })
    .to_string();
    let text = hotsheet_http::agent()
        .post(&format!("{}/permissions/ask", url.trim_end_matches('/')))
        .header("X-Hotsheet-Secret", &secret)
        .header("Content-Type", "application/json")
        .send(&body)?
        .body_mut()
        .read_to_string()?;
    let response: serde_json::Value = serde_json::from_str(&text)?;
    response["decision"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "permission response has no decision".into())
}
