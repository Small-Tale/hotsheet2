//! HS2-GSAA65 headless E2E: `claim-next --connection` and `claim-run --connection` through
//! the real binary. A synthetic GitHub API on a loopback port serves the connection's Up
//! Next label; the claims go through a project-scoped `local` claim backend shared by
//! every worker on this machine. Native credential storage is denied; the token is a
//! synthetic bundle in the environment. Synthetic names only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const CONNECTION: &str = "github-demo";
/// The upper bound of a wait on state that should arrive, never a timing window under test.
const SAFETY_BOUND: Duration = Duration::from_secs(60);

/// Synthetic issues: #41 high and #42 default are Up Next; #43 is not; #44 is closed.
const ISSUES: &str = r#"[
  {"number":41,"title":"Synthetic high","body":"","state":"open","state_reason":null,"html_url":"https://github.test/acme/repo/issues/41","created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z","closed_at":null,"labels":[{"name":"priority:high"},{"name":"up-next"}],"assignees":[],"pull_request":null},
  {"number":42,"title":"Synthetic default","body":"","state":"open","state_reason":null,"html_url":"https://github.test/acme/repo/issues/42","created_at":"2026-12-01T00:00:01Z","updated_at":"2026-12-01T00:00:01Z","closed_at":null,"labels":[{"name":"up-next"}],"assignees":[],"pull_request":null},
  {"number":43,"title":"Synthetic idle","body":"","state":"open","state_reason":null,"html_url":"https://github.test/acme/repo/issues/43","created_at":"2026-12-01T00:00:02Z","updated_at":"2026-12-01T00:00:02Z","closed_at":null,"labels":[{"name":"priority:highest"}],"assignees":[],"pull_request":null},
  {"number":44,"title":"Synthetic closed","body":"","state":"closed","state_reason":"completed","html_url":"https://github.test/acme/repo/issues/44","created_at":"2026-12-01T00:00:03Z","updated_at":"2026-12-01T00:00:03Z","closed_at":"2026-12-02T00:00:00Z","labels":[{"name":"priority:highest"},{"name":"up-next"}],"assignees":[],"pull_request":null}
]"#;

/// A loopback GitHub API that answers every issue-list read with [`ISSUES`].
struct FakeGitHub {
    addr: String,
    reads: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeGitHub {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let reads = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (seen, done) = (reads.clone(), stop.clone());
        let thread = thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => answer(stream, &seen),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::park_timeout(Duration::from_millis(5));
                    }
                    Err(error) => panic!("synthetic accept failed: {error}"),
                }
            }
        });
        Self {
            addr,
            reads,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for FakeGitHub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

fn answer(stream: std::net::TcpStream, reads: &AtomicUsize) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    reader.read_line(&mut request_line).unwrap();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
            break;
        }
    }
    let mut stream = stream;
    let (status, body) = if request_line.starts_with("GET /repos/acme/repo/issues?") {
        reads.fetch_add(1, Ordering::SeqCst);
        ("200 OK", ISSUES)
    } else {
        ("404 Not Found", r#"{"message":"Not Found"}"#)
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

struct Fixture {
    root: tempfile::TempDir,
    github: FakeGitHub,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let github = FakeGitHub::start();
        let fixture = Self { root, github };
        std::fs::create_dir_all(fixture.store()).unwrap();
        std::fs::create_dir_all(fixture.project()).unwrap();
        fixture.ok(&["init"]);
        std::fs::write(
            fixture.store().join("providers.json"),
            format!(
                r#"{{"connections":[{{"id":"{CONNECTION}","provider":"github","locator":"acme/repo","settings":{{"api_base":"http://{}","credential":{{"secret":"cli-bundle"}}}}}}]}}"#,
                fixture.github.addr
            ),
        )
        .unwrap();
        fixture
    }

    fn store(&self) -> PathBuf {
        self.root.path().join("store")
    }

    fn project(&self) -> PathBuf {
        self.root.path().join("project")
    }

    fn command(&self, args: &[&str]) -> Command {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let bundle = serde_json::json!({"kind":"github_app","client_id":"IvTest12345678","web_base":"https://github.com","obtained_at":now,"token":{"access_token":"synthetic-access","refresh_token":"synthetic-refresh","expires_in":28800}});
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .args(args)
            .env("HOTSHEET_HOME", self.root.path().join("home"))
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HOTSHEET_API_KEY_CLI_BUNDLE", bundle.to_string())
            .env_remove("HOTSHEET_STORE")
            .env_remove("HOTSHEET_WORKER_ID")
            .current_dir(self.store())
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn bind(&self) {
        let project = self.project();
        let project = project.to_str().unwrap();
        self.ok(&[
            "resource",
            "backend",
            "add",
            "team",
            "--kind",
            "local",
            "--project",
            project,
        ]);
        self.ok(&[
            "resource",
            "source",
            "bind",
            CONNECTION,
            "--backend",
            "team",
            "--project",
            project,
        ]);
    }

    fn claim_next(&self, worker: &str) -> Output {
        let project = self.project();
        self.run(&[
            "claim-next",
            "--connection",
            CONNECTION,
            "--claim-project",
            project.to_str().unwrap(),
            "--worker",
            worker,
            "--label",
            worker,
        ])
    }

    /// `claim-run <native> --connection` around this test binary's [`guarded_child`].
    fn guard(&self, native: &str, worker: &str, wait_for_go: bool) -> Command {
        let project = self.project();
        let mut command = self.command(&[
            "claim-run",
            native,
            "--connection",
            CONNECTION,
            "--claim-project",
            project.to_str().unwrap(),
            "--worker",
            worker,
            "--lease-seconds",
            "60",
            "--",
        ]);
        command
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "guarded_child", "--nocapture"])
            .env("HS2_GSAA65_STARTED", self.marker("started"))
            .env("HS2_GSAA65_DONE", self.marker("done"))
            .env("HOTSHEET_TEST_CLAIM_RUN_RENEWAL_MARGIN_SECONDS", "59")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if wait_for_go {
            command.env("HS2_GSAA65_GO", self.marker("go"));
        }
        command
    }

    fn marker(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn wait_for(path: &Path) {
    let deadline = Instant::now() + SAFETY_BOUND;
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// The guarded command: marks its start, optionally waits for a go file, marks done.
#[test]
fn guarded_child() {
    let Ok(started) = std::env::var("HS2_GSAA65_STARTED") else {
        return;
    };
    std::fs::write(started, "started").unwrap();
    if let Ok(go) = std::env::var("HS2_GSAA65_GO") {
        wait_for(Path::new(&go));
    }
    std::fs::write(std::env::var("HS2_GSAA65_DONE").unwrap(), "done").unwrap();
}

#[test]
fn hs2_gsaa65_provider_claim_next_and_claim_run_route_through_the_bound_backend() {
    let f = Fixture::new();

    // Unbound: the explicit unsupported error, and the provider is never read.
    let refused = f.claim_next("worker-a");
    assert!(!refused.status.success());
    let message = text(&refused);
    assert!(message.contains("unsupported"), "{message}");
    assert!(message.contains("resource source bind"), "{message}");
    assert_eq!(f.github.reads.load(Ordering::SeqCst), 0);

    f.bind();

    // Two sessions contend: each gets a different Up Next ticket, highest priority first.
    let a = f.claim_next("worker-a");
    let a = text(&a);
    assert!(
        a.contains(&format!("Claimed {CONNECTION}/41 for worker-a")),
        "{a}"
    );
    assert!(a.contains("exclusive via 'team'"), "{a}");
    assert!(f.github.reads.load(Ordering::SeqCst) > 0);
    let b = text(&f.claim_next("worker-b"));
    assert!(
        b.contains(&format!("Claimed {CONNECTION}/42 for worker-b")),
        "{b}"
    );
    assert!(b.contains("Skipped (held by another holder): 41"), "{b}");
    // #43 is not Up Next and #44 is closed: nothing is left.
    let c = f.claim_next("worker-c");
    assert!(c.status.success(), "{}", text(&c));
    assert!(
        text(&c).contains("No claimable Up Next tickets"),
        "{}",
        text(&c)
    );
    // A worker already holding a ticket is not handed it again.
    assert!(text(&f.claim_next("worker-a")).contains("No claimable Up Next tickets"));

    // claim-run refuses a worker without the claim, before the command starts.
    let refused = f.guard("42", "worker-a", false).output().unwrap();
    assert!(!refused.status.success());
    assert!(text(&refused).contains("not_held"), "{}", text(&refused));
    assert!(!f.marker("started").exists());

    // The holder's command runs under its confirmed exclusive claim.
    let guarded = f.guard("42", "worker-b", false).output().unwrap();
    assert!(guarded.status.success(), "{}", text(&guarded));
    assert!(f.marker("done").exists());
    std::fs::remove_file(f.marker("started")).unwrap();
    std::fs::remove_file(f.marker("done")).unwrap();

    // A claim lost while the command runs stops the tree before it finishes.
    let child = f.guard("42", "worker-b", true).spawn().unwrap();
    wait_for(&f.marker("started"));
    let project = f.project();
    f.ok(&[
        "release",
        "42",
        "--connection",
        CONNECTION,
        "--claim-project",
        project.to_str().unwrap(),
        "--worker",
        "worker-b",
    ]);
    let stopped = child.wait_with_output().unwrap();
    std::fs::write(f.marker("go"), "go").unwrap();
    assert!(!stopped.status.success(), "{}", text(&stopped));
    assert!(
        text(&stopped).contains("tree stopped"),
        "{}",
        text(&stopped)
    );
    assert!(!f.marker("done").exists());

    // The released ticket is free again for the next caller.
    let next = text(&f.claim_next("worker-c"));
    assert!(
        next.contains(&format!("Claimed {CONNECTION}/42 for worker-c")),
        "{next}"
    );
}

/// HS2-SFQ7C0: the coordinator covers the bound GitHub source only once a live server
/// published a watch proof for its exact webhook configuration, and `finish drained` then
/// reads the provider's Up Next once through the real binary instead of trusting it.
#[test]
fn hs2_sfq7c0_coordinator_covers_a_verified_bound_source_and_reads_it_to_finish() {
    let f = Fixture::new();
    let project = f.project();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=Synthetic",
            "-c",
            "user.email=synthetic@example.test",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "synthetic",
        ][..],
    ] {
        let status = hotsheet_ticketing::git::command()
            .args(args)
            .current_dir(&project)
            .status()
            .unwrap();
        assert!(status.success());
    }
    std::fs::write(
        f.store().join("providers.json"),
        format!(
            r#"{{"connections":[{{"id":"{CONNECTION}","provider":"github","locator":"acme/repo","settings":{{"api_base":"http://{}","credential":{{"secret":"cli-bundle"}},"webhook":{{"secret":"hs2-sfq7c0-hook"}}}}}}]}}"#,
            f.github.addr
        ),
    )
    .unwrap();
    let project_arg = project.to_str().unwrap();
    let coordination = |args: &[&str]| -> Output {
        let mut all = vec!["coordination", "--project", project_arg];
        all.extend_from_slice(args);
        f.run(&all)
    };
    let status = |label: &str| -> serde_json::Value {
        let output = coordination(&["status"]);
        assert!(output.status.success(), "{label}: {}", text(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let registered = coordination(&[
        "register",
        "--role",
        "integrator",
        "--id",
        "integrator",
        "--session",
        "s1",
    ]);
    assert!(registered.status.success(), "{}", text(&registered));
    assert_eq!(
        status("unbound")["uncovered_sources"],
        serde_json::json!([CONNECTION])
    );

    // Bound, but no server verified a delivery: still uncovered.
    f.bind();
    assert_eq!(
        status("unproven")["uncovered_sources"],
        serde_json::json!([CONNECTION])
    );

    // A live server (this test process) published a proof for the exact source.
    let home = f.root.path().join("home");
    let instances = home.join("instances");
    std::fs::create_dir_all(&instances).unwrap();
    let record = instances.join("synthetic.json");
    std::fs::write(
        &record,
        serde_json::json!({"pid": std::process::id(), "url": "http://127.0.0.1:9",
            "secret": "synthetic-bearer", "store_path": "/nonexistent-synthetic-store"})
        .to_string(),
    )
    .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&record)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
        .unwrap();
    hotsheet_ticketing::watch_proofs::publish(
        &home,
        std::process::id(),
        &[hotsheet_ticketing::watch_proofs::WatchProof {
            connection_id: CONNECTION.into(),
            provider: "github".into(),
            locator: "acme/repo".into(),
            secret_ref: "hs2-sfq7c0-hook".into(),
            verified_at: "2026-12-19T00:00:00Z".into(),
        }],
    )
    .unwrap();
    let covered = status("covered");
    assert_eq!(covered["uncovered_sources"], serde_json::json!([]));
    let support = covered["source_support"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["connection_id"] == CONNECTION)
        .unwrap()
        .clone();
    assert_eq!(support["queue_observed"], true, "{support}");
    assert_eq!(support["event_subscription"], true, "{support}");
    assert_eq!(support["claim_verification"], true, "{support}");
    // Snapshots never read the provider.
    assert_eq!(f.github.reads.load(Ordering::SeqCst), 0);

    // The synthetic Up Next still holds #41 and #42: drained is refused after one read.
    let refused = coordination(&[
        "finish",
        "--id",
        "integrator",
        "--session",
        "s1",
        "--reason",
        "drained",
    ]);
    assert!(!refused.status.success());
    assert!(
        text(&refused).contains(&format!("Up Next is not drained in source '{CONNECTION}'")),
        "{}",
        text(&refused)
    );
    assert_eq!(f.github.reads.load(Ordering::SeqCst), 1);

    // The publishing server stopped: the source is uncovered again.
    std::fs::remove_file(&record).unwrap();
    assert_eq!(
        status("stopped")["uncovered_sources"],
        serde_json::json!([CONNECTION])
    );
}
