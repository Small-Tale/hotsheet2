//! Integrated terminal E2E (HS2-1GJY50): drive the whole terminal-inference stack —
//! OSC-133 busy/idle, OSC-7 cwd, OSC-9 progress, the spinner hint, scrollback, and exit —
//! with the deterministic `hs-fake-agent` emulator, in one realistic multi-step sequence
//! (not isolated single-op tests).

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use hotsheet_terminals::{Activity, TermSpec, Terminal, contains_spinner};

#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

/// The `hs-fake-agent` binary, launched once to completion before a test times anything
/// (HS2-W00050, HS2-04D6DW). macOS assesses a newly linked executable on its first launch
/// through one queue for the whole host; under load that queue exceeded the 5 s windows
/// below, so the agent printed nothing and never exited in time although its PTY plumbing
/// was fine.
fn fake_agent() -> String {
    first_launch::launched(workspace_bin::path("hs-fake-agent"), &["--exit", "0"])
        .into_os_string()
        .into_string()
        .expect("UTF-8 target directory")
}

fn wait_until(mut cond: impl FnMut() -> bool, secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cond()
}

#[test]
fn hs2_2tt0yg_fake_agent_reports_v1_for_push_capable_fleet_launches() {
    let output = std::process::Command::new(fake_agent())
        .arg("--version")
        .output()
        .expect("probe fake agent version");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hs-fake-agent 1.0.0\n"
    );
}

#[test]
fn hs2_9yxck1_fake_agent_reserves_its_port_while_the_session_api_is_unavailable() {
    let mut spec = TermSpec::new(fake_agent());
    spec.env
        .push(("OPENCODE_SERVER_PASSWORD".into(), String::new()));
    let available = TcpListener::bind(("127.0.0.1", 0)).expect("select a synthetic loopback port");
    let address = available.local_addr().unwrap();
    spec.args = vec![
        "--busy".into(),
        "--serve-opencode".into(),
        "30000".into(),
        "--print".into(),
        "synthetic launch barrier".into(),
        "--wait-line".into(),
        "--port".into(),
        address.port().to_string(),
    ];
    drop(available);
    let term = Terminal::spawn(spec).expect("spawn hs-fake-agent");
    // The drain publishes scrollback before it updates activity (HS2-B8C33Y).
    let busy_at_barrier = wait_until(
        || {
            String::from_utf8_lossy(&term.scrollback()).contains("synthetic launch barrier")
                && term.activity() == Activity::Busy
        },
        5,
    );
    let bind_failed = String::from_utf8_lossy(&term.scrollback()).contains("cannot listen on");
    let probe = (|| -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.write_all(
            b"GET /session HTTP/1.1\r\nHost: localhost\r\nAuthorization: Basic b3BlbmNvZGU6\r\n\r\n",
        )?;
        let mut status = String::new();
        BufReader::new(stream).read_line(&mut status)?;
        Ok(status)
    })();
    let bind = TcpListener::bind(address);
    term.write(b"done\r").expect("release fake agent");
    if !wait_until(|| !term.is_alive(), 5) {
        term.kill().expect("stop unresponsive fake agent");
        panic!("fake agent did not exit after the launch barrier");
    }

    assert!(
        busy_at_barrier,
        "the tool should reach the barrier while busy"
    );
    assert!(!bind_failed, "the tool could not reserve its assigned port");
    assert!(
        bind.is_err(),
        "another listener obtained the fixture's port"
    );
    assert_eq!(probe.unwrap(), "", "the early probe should see EOF");
}

#[test]
fn fake_agent_drives_busy_cwd_progress_output_then_idle_and_exit() {
    let mut spec = TermSpec::new(fake_agent());
    spec.args = vec![
        "--cwd".into(),
        "/work/proj".into(),
        "--busy".into(),
        "--print".into(),
        "building the thing".into(),
        "--progress".into(),
        "42".into(),
        "--hold-ms".into(),
        "600".into(), // stay busy while holding
        "--idle".into(),
        "--exit".into(),
        "0".into(),
    ];
    let term = Terminal::spawn(spec).expect("spawn hs-fake-agent");

    // OSC-133 C → busy (observable during the 600ms hold).
    assert!(
        wait_until(|| term.activity() == Activity::Busy, 5),
        "OSC-133 command-start should mark the terminal busy"
    );
    // OSC-7 cwd + OSC-9 progress parsed off the same stream.
    assert!(
        wait_until(|| term.term_state().cwd.as_deref() == Some("/work/proj"), 5),
        "OSC-7 should surface the cwd"
    );
    assert!(
        wait_until(|| term.term_state().progress == Some(42), 5),
        "OSC-9;4 should surface progress"
    );
    // The printed line reached the scrollback.
    assert!(
        wait_until(
            || String::from_utf8_lossy(&term.scrollback()).contains("building the thing"),
            5
        ),
        "printed output should reach the scrollback"
    );

    // OSC-133 D → idle, then the process exits with the chosen code.
    assert!(wait_until(|| !term.is_alive(), 5), "the agent should exit");
    assert_eq!(
        term.activity(),
        Activity::Idle,
        "OSC-133 command-finish should leave the terminal idle"
    );
}

#[test]
fn fake_agent_spinner_is_detected_in_the_output() {
    let mut spec = TermSpec::new(fake_agent());
    spec.args = vec![
        "--spinner".into(),
        "--print".into(),
        "still working".into(),
        "--exit".into(),
        "0".into(),
    ];
    let term = Terminal::spawn(spec).expect("spawn hs-fake-agent");
    assert!(
        wait_until(
            || {
                let sb = term.scrollback();
                contains_spinner(&sb) && String::from_utf8_lossy(&sb).contains("still working")
            },
            5
        ),
        "the spinner glyph + text should reach the scrollback and be detected"
    );
}

#[test]
fn fake_agent_reports_a_nonzero_exit() {
    let mut spec = TermSpec::new(fake_agent());
    spec.args = vec!["--print".into(), "boom".into(), "--exit".into(), "3".into()];
    let term = Terminal::spawn(spec).expect("spawn hs-fake-agent");
    assert!(
        wait_until(|| !term.is_alive(), 5),
        "the agent should exit (non-zero code)"
    );
    assert!(String::from_utf8_lossy(&term.scrollback()).contains("boom"));
}

/// HS2-YM55P3: a program's own OSC-133 output markers drive busy and idle on every PTY,
/// Windows' pseudo console included. Busy holds until a typed line lets the program end its
/// turn.
#[test]
fn hs2_ym55p3_output_markers_hold_busy_until_a_typed_line_ends_the_turn() {
    let mut spec = TermSpec::new(fake_agent());
    spec.args = vec![
        "--busy".into(),
        "--wait-line".into(),
        "--idle".into(),
        "--hold-ms".into(),
        "30000".into(),
    ];
    let term = Terminal::spawn(spec).expect("spawn hs-fake-agent");
    assert!(
        wait_until(|| term.activity() == Activity::Busy, 5),
        "OSC-133 command-start output should mark the terminal busy"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        term.activity(),
        Activity::Busy,
        "busy until a line is typed"
    );
    term.write(b"done\r").expect("type a line");
    assert!(
        wait_until(|| term.activity() == Activity::Idle, 5),
        "OSC-133 command-finished output should mark the terminal idle"
    );
    assert!(term.is_alive(), "the program is still running, only idle");
    let _ = term.kill();
}

/// HS2-CS791H: a fixture held on `dir/go`, with `flags` before the wait, once it has written
/// its start marker. Absolute paths, not a working directory inside `dir`, so `dir` can be
/// removed on Windows too. The child is killed on drop, so a failing assertion here never
/// leaves it behind either.
struct Held(std::process::Child);
impl Held {
    fn start(dir: &std::path::Path, flags: &[&str], envs: &[(&str, &str)]) -> Self {
        let child = std::process::Command::new(fake_agent())
            .envs(envs.iter().copied())
            .args(flags)
            .arg("--append")
            .arg(dir.join("started"))
            .args(["x", "--wait-file"])
            .arg(dir.join("go"))
            .args(["--exit", "0"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn hs-fake-agent");
        let held = Self(child);
        let marker = dir.join("started");
        assert!(
            wait_until(|| marker.exists(), 30),
            "the fixture never started"
        );
        held
    }
    /// Its exit code once it has ended within `secs`, or `None` while it still holds.
    fn ended(&mut self, secs: u64) -> Option<i32> {
        let mut code = None;
        wait_until(
            || {
                code = self
                    .0
                    .try_wait()
                    .unwrap()
                    .map(|status| status.code().unwrap_or(-1));
                code.is_some()
            },
            secs,
        );
        code
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn hs2_cs791h_a_held_fixture_ends_with_its_file_or_its_tests_directory() {
    // The file it waits for releases it, as before.
    let dir = tempfile::tempdir().unwrap();
    let mut held = Held::start(dir.path(), &[], &[]);
    assert_eq!(held.ended(0), None, "it holds while its file is missing");
    std::fs::write(dir.path().join("go"), "").unwrap();
    assert_eq!(held.ended(30), Some(0));

    // A failed test removes its directory: the fixture gives up instead of polling forever.
    let dir = tempfile::tempdir().unwrap();
    let mut held = Held::start(dir.path(), &[], &[]);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(held.ended(0), None, "it holds while its directory remains");
    dir.close().unwrap();
    assert_eq!(
        held.ended(30),
        Some(125),
        "it outlived its test's directory"
    );
}

#[test]
fn hs2_cs791h_a_held_fixture_ends_when_its_owner_exits() {
    let dir = tempfile::tempdir().unwrap();
    // The owner stands for a test process that is killed and removes nothing.
    let mut owner = std::process::Command::new(fake_agent())
        .args(["--hold-ms", "60000"])
        .spawn()
        .expect("spawn the owner");
    let pid = owner.id().to_string();
    let mut held = Held::start(dir.path(), &["--owner-pid", &pid], &[]);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(held.ended(0), None, "it holds while its owner runs");
    owner.kill().unwrap();
    owner.wait().unwrap();
    assert_eq!(held.ended(30), Some(125), "it outlived its owner");
    assert!(dir.path().is_dir(), "only the owner's exit ended it");
}

#[test]
fn hs2_cs791h_a_held_fixture_ends_after_its_bound() {
    let dir = tempfile::tempdir().unwrap();
    let mut held = Held::start(dir.path(), &[], &[("HS_FAKE_AGENT_WAIT_LIMIT_MS", "1500")]);
    assert_eq!(held.ended(30), Some(125), "it held past its bound");
    assert!(!dir.path().join("go").exists());
}

/// HS2-86W6R9: with `HS_FAKE_AGENT_CODEX=1` the fixture stands in for codex-cli, so a test that
/// copies it as `codex[.exe]` onto a server's `PATH` runs on every platform: `queue` records
/// its arguments under `CODEX_HOME` and confirms, `--version` names a codex-cli release, and
/// any other launch echoes its input until end of input.
#[test]
fn hs2_86w6r9_codex_mode_queues_reports_its_version_and_echoes_otherwise() {
    let home = tempfile::tempdir().unwrap();
    let codex = |args: &[&str]| {
        std::process::Command::new(fake_agent())
            .args(args)
            .env("HS_FAKE_AGENT_CODEX", "1")
            .env("CODEX_HOME", home.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn the codex stand-in")
    };

    let version = codex(&["--version"]).wait_with_output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout),
        "codex-cli 0.171.0\n"
    );

    let message = "--message=line one\nline two";
    let queued = codex(&["queue", "--thread=t-1", message])
        .wait_with_output()
        .unwrap();
    assert!(queued.status.success());
    assert_eq!(
        String::from_utf8_lossy(&queued.stdout),
        "Queued message m-1 for thread t-1.\n"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join("queued.txt")).unwrap(),
        format!("queue\n--thread=t-1\n{message}\n")
    );

    let mut tui = codex(&["--some-tui-flag"]);
    tui.stdin.take().unwrap().write_all(b"typed\n").unwrap();
    let echoed = tui.wait_with_output().unwrap();
    assert!(echoed.status.success());
    assert_eq!(String::from_utf8_lossy(&echoed.stdout), "typed\n");

    // Without CODEX_HOME a queue fails, as codex-cli fails without a home it can use.
    let homeless = std::process::Command::new(fake_agent())
        .args(["queue", "--thread=t-1", "--message=m"])
        .env("HS_FAKE_AGENT_CODEX", "1")
        .env_remove("CODEX_HOME")
        .output()
        .unwrap();
    assert_eq!(homeless.status.code(), Some(1));
    assert!(homeless.stdout.is_empty());
}

/// HS2-86W6R9: without the variable the fixture keeps its script mode, so the HS2-M6VHW4 spec
/// that copies it as `codex` still sees a queue that never confirms.
#[test]
fn hs2_86w6r9_script_mode_is_unchanged_without_the_codex_variable() {
    let output = std::process::Command::new(fake_agent())
        .args(["queue", "--thread=t-1", "--message=m"])
        .env_remove("HS_FAKE_AGENT_CODEX")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("Queued message"));
}
