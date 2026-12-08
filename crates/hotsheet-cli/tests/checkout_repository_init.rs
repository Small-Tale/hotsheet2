//! HS2-BHF2K5 headless E2E: `hotsheet-cli checkout repository-init` is the idempotent
//! headless twin of Repository Status's Initialize and Add origin steps (docs/06 §6.10).
//! It initializes only the registered checkout root, never commits, refuses to replace an
//! existing origin, and defers to a running server so that server starts monitoring.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use assert_cmd::Command;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use serde_json::Value;

const ORIGIN: &str = "git@example.com:team/project.git";

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let f = Self {
            root: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(f.project()).unwrap();
        std::fs::write(f.project().join("notes.txt"), "synthetic\n").unwrap();
        f.run(&["checkout", "register", f.project().to_str().unwrap()])
            .assert()
            .success();
        f
    }
    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }
    fn project(&self) -> PathBuf {
        self.root.path().join("app")
    }
    fn run(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.env("HOTSHEET_HOME", self.home())
            .env_remove("HOTSHEET_STORE")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .arg("-C")
            .arg(self.root.path())
            .args(args);
        cmd
    }
    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args).arg("--json").assert().success();
        serde_json::from_slice(&output.get_output().stdout).unwrap()
    }
}

fn git(root: &Path, args: &[&str]) -> (bool, String) {
    let output = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    )
}

#[test]
fn hs2_bhf2k5_initializes_the_checkout_root_idempotently_without_committing() {
    let f = Fixture::new();
    let first = f.json(&["checkout", "repository-init", "app"]);
    assert_eq!(first["created"], true, "{first}");
    assert_eq!(first["origin"], Value::Null);
    assert_eq!(first["origin_added"], false);
    assert_eq!(first["server"], Value::Null, "no server is registered");
    assert!(f.project().join(".git").is_dir());
    assert!(
        !git(&f.project(), &["rev-parse", "--verify", "-q", "HEAD"]).0,
        "nothing is committed"
    );
    assert_eq!(
        git(&f.project(), &["status", "--porcelain"]).1,
        "?? notes.txt",
        "existing files stay untracked"
    );

    // A repeat, by alias or by path, changes nothing.
    let again = f.json(&["checkout", "repository-init", f.project().to_str().unwrap()]);
    assert_eq!(again["created"], false, "{again}");
    assert_eq!(again["checkout_id"], first["checkout_id"]);
    f.run(&["checkout", "repository-init", "app"])
        .assert()
        .success()
        .stdout(contains(
            "is already a Git repository; nothing to initialize.",
        ))
        .stdout(contains(
            "repository monitoring starts when a server next opens",
        ))
        .stdout(contains("Create an empty repository with your Git host"))
        .stdout(contains("--remote <url>"))
        .stdout(contains("push -u origin HEAD"));
}

#[test]
fn hs2_bhf2k5_adds_origin_once_and_refuses_to_replace_it() {
    let f = Fixture::new();
    // One run can initialize and add origin together.
    let added = f.json(&["checkout", "repository-init", "app", "--remote", ORIGIN]);
    assert_eq!(added["created"], true, "{added}");
    assert_eq!(added["origin"], ORIGIN);
    assert_eq!(added["origin_added"], true);

    let same = f.json(&["checkout", "repository-init", "app", "--remote", ORIGIN]);
    assert_eq!(same["created"], false, "{same}");
    assert_eq!(same["origin"], ORIGIN);
    assert_eq!(same["origin_added"], false, "the same URL is a no-op");
    f.run(&["checkout", "repository-init", "app"])
        .assert()
        .success()
        .stdout(contains(format!("origin is {ORIGIN}.")))
        .stdout(contains("push -u origin HEAD"))
        .stdout(contains("Create an empty repository").not());

    f.run(&[
        "checkout",
        "repository-init",
        "app",
        "--remote",
        "git@example.com:team/other.git",
    ])
    .assert()
    .failure()
    .stderr(contains(format!(
        "origin is already configured as {ORIGIN}; refusing to replace existing user configuration"
    )));
    assert_eq!(
        git(&f.project(), &["remote", "get-url", "origin"]).1,
        ORIGIN
    );
}

#[test]
fn hs2_bhf2k5_rejects_unsafe_remotes_and_unknown_checkouts_before_any_change() {
    let f = Fixture::new();
    for remote in ["--upload-pack=bad", "good\nbad", " "] {
        f.run(&[
            "checkout",
            "repository-init",
            "app",
            &format!("--remote={remote}"),
        ])
        .assert()
        .failure()
        .stderr(contains("enter a valid Git remote URL"));
    }
    assert!(
        !f.project().join(".git").exists(),
        "an invalid remote never leaves a half-done run"
    );

    f.run(&["checkout", "repository-init", "never-registered"])
        .assert()
        .failure();
    assert!(!f.project().join(".git").exists());
}

/// A minimal HTTP responder standing in for a running server's repository setup routes.
fn fake_server(status: u16, body: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let (mut secret, mut length) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("x-hotsheet-secret:") {
                    secret = value.trim().to_owned();
                }
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut payload = vec![0; length];
            reader.read_exact(&mut payload).unwrap();
            record.lock().unwrap().push(format!(
                "{} secret={secret} body={}",
                request.trim(),
                String::from_utf8_lossy(&payload)
            ));
            let reason = if status == 200 { "OK" } else { "Conflict" };
            write!(
                stream,
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (url, seen)
}

fn register_server(f: &Fixture, url: &str) {
    let instances = f.home().join("instances");
    std::fs::create_dir_all(&instances).unwrap();
    std::fs::write(
        instances.join("fixture.json"),
        serde_json::json!({
            "pid": std::process::id(), "url": url, "secret": "fixture-only",
            "store_path": f.root.path(), "started_at": "2026-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .unwrap();
}

#[test]
fn hs2_bhf2k5_a_running_server_performs_the_steps_and_its_refusal_is_reported() {
    let f = Fixture::new();
    let resolved = f.run(&["checkout", "resolve", "app"]).assert().success();
    let resolved: Value = serde_json::from_slice(&resolved.get_output().stdout).unwrap();
    let id = resolved["id"].as_str().unwrap().to_owned();
    let (url, seen) = fake_server(200, "{}");
    register_server(&f, &url);
    let report = f.json(&["checkout", "repository-init", "app", "--remote", ORIGIN]);
    assert_eq!(report["server"], url.as_str(), "{report}");
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            format!("POST /checkouts/{id}/repository/init HTTP/1.1 secret=fixture-only body="),
            format!(
                "POST /checkouts/{id}/repository/remote HTTP/1.1 secret=fixture-only body={{\"remote\":\"{ORIGIN}\"}}"
            ),
        ]
    );
    assert!(
        !f.project().join(".git").exists(),
        "the server, not the CLI, ran the workflow"
    );

    let (url, _) = fake_server(
        409,
        r#"{"error":"origin is already configured as git@example.com:team/project.git; refusing to replace existing user configuration"}"#,
    );
    register_server(&f, &url);
    f.run(&[
        "checkout",
        "repository-init",
        "app",
        "--remote",
        "git@example.com:x/y.git",
    ])
    .assert()
    .failure()
    .stderr(contains("refusing to replace existing user configuration"));
}
