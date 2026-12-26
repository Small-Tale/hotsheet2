//! HS2-V4Q2MA: real headless CLI, isolated machine homes and synthetic producers.
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use hotsheet_jobs::JobStore;
use serde_json::{Value, json};
use std::process::{Command, Output};

struct Fixture {
    home: tempfile::TempDir,
    checkout: tempfile::TempDir,
    checkout_id: String,
    store: JobStore,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        Self::with_dirs(home, checkout)
    }

    fn with_dirs(home: tempfile::TempDir, checkout: tempfile::TempDir) -> Self {
        Self {
            store: JobStore::at(home.path()),
            checkout_id: hotsheet_ticketing::checkouts::checkout_id(checkout.path()).unwrap(),
            home,
            checkout,
        }
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .args(args)
            .current_dir(self.checkout.path())
            .env("HOTSHEET_HOME", self.home.path())
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID");
        command
    }
    fn cli(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
    fn json(&self, args: &[&str]) -> Value {
        let output = self.cli(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
    fn start(&self, extra: &[&str]) -> Value {
        let mut args = vec!["job", "start", "--title", "Synthetic reported work"];
        args.extend_from_slice(extra);
        self.json(&args)
    }
    fn report(&self, job: &Value, verb: &str, extra: &[&str]) -> Output {
        let mut args = vec![
            "job",
            verb,
            job["id"].as_str().unwrap(),
            "--owner",
            job["producer_token"]["owner"].as_str().unwrap(),
            "--generation",
            "1",
        ];
        args.extend_from_slice(extra);
        self.cli(&args)
    }
    fn accepted(&self, job: &Value, verb: &str, extra: &[&str]) -> Value {
        let output = self.report(job, verb, extra);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

#[test]
fn hs2_v4q2ma_report_steps_feed_and_finish_through_the_real_cli() {
    let fx = Fixture::new();
    let job = fx.start(&[
        "--ticket",
        "synthetic-connection:synthetic-ticket",
        "--pid",
        "1",
    ]);
    let id = job["id"].as_str().unwrap();
    assert_eq!(job["ticket"]["native_id"], "synthetic-ticket");
    assert_eq!(job["capabilities"]["cancel"], false);
    assert!(!fx.cli(&["jobs", "cancel", id]).status.success());
    fx.accepted(
        &job,
        "step",
        &[
            "--step",
            "root",
            "--label",
            "Synthetic root",
            "--report-seq",
            "1",
        ],
    );
    fx.accepted(
        &job,
        "step",
        &[
            "--step",
            "child",
            "--parent",
            "root",
            "--label",
            "Synthetic child",
            "--total",
            "10",
            "--done",
            "0",
            "--report-seq",
            "2",
        ],
    );
    let progress = fx.accepted(
        &job,
        "progress",
        &["--step", "child", "--done", "4", "--report-seq", "3"],
    );
    assert_eq!(progress["steps"][0]["children"][0]["done"], 4);
    assert!(
        !fx.report(
            &job,
            "progress",
            &["--step", "child", "--done", "2", "--report-seq", "2"]
        )
        .status
        .success()
    );
    fx.accepted(&job, "feed", &["synthetic detail", "--stream", "out"]);
    let page = fx.json(&["jobs", "tail", id, "--after", "0"]);
    assert_eq!(page["entries"][0]["text"], "synthetic detail");
    assert_eq!(
        fx.json(&["jobs", "tail", id, "--after", "1"])["entries"],
        json!([])
    );
    assert_eq!(fx.json(&["jobs", "ls"])["jobs"][0]["id"], id);
    let final_args = ["--status", "succeeded", "--summary", "Synthetic success"];
    let done = fx.accepted(&job, "finish", &final_args);
    assert_eq!(done["status"], "succeeded");
    assert_eq!(
        fx.accepted(&job, "finish", &final_args)["revision"],
        done["revision"]
    );
    assert!(
        !fx.report(&job, "finish", &["--status", "failed"])
            .status
            .success()
    );
    assert!(!fx.report(&job, "feed", &["late detail"]).status.success());
    assert_eq!(fx.json(&["jobs", "dismiss", id])["dismissed"], true);
    assert!(!fx.cli(&["jobs", "show", id]).status.success());
}

#[test]
fn hs2_v9jf3z_cli_preserves_long_checkout_identity() {
    let home = tempfile::tempdir().unwrap();
    let checkout = tempfile::Builder::new()
        .prefix(&"x".repeat(116))
        .rand_bytes(0)
        .tempdir_in(home.path())
        .unwrap();
    let fx = Fixture::with_dirs(home, checkout);
    assert_eq!(fx.checkout_id.len(), 129);
    let missing = ulid::Ulid::new().to_string();
    assert!(
        !fx.cli(&["jobs", "tail", &missing, "--follow"])
            .status
            .success()
    );
    assert!(!fx.store.checkout_dir(&fx.checkout_id).unwrap().exists());
    let job = fx.start(&[]);
    assert_eq!(job["checkout_id"], fx.checkout_id);
    let done = fx.accepted(&job, "finish", &["--status", "succeeded"]);
    assert_eq!(done["checkout_id"], fx.checkout_id);
    assert_eq!(
        fx.json(&["jobs", "ls"])["jobs"][0]["checkout_id"],
        fx.checkout_id
    );
    assert_eq!(
        fx.store.checkouts().unwrap(),
        std::slice::from_ref(&fx.checkout_id)
    );
}

/// HS2-3HV327: `job feed` appends a whole report past the store's 256-line update batch,
/// in order, like MCP and REST.
#[test]
fn hs2_3hv327_job_feed_appends_300_lines_in_one_report() {
    let fx = Fixture::new();
    let job = fx.start(&[]);
    let id = job["id"].as_str().unwrap();
    let text: String = (1..=300)
        .map(|line| format!("synthetic {line}\n"))
        .collect();
    let fed = fx.accepted(&job, "feed", &[text.as_str(), "--stream", "out"]);
    assert_eq!(fed["feed"]["next_seq"], 301);
    let page = fx.json(&["jobs", "tail", id, "--after", "0", "--limit", "1000"]);
    let entries = page["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 300);
    assert_eq!(entries[0]["text"], "synthetic 1");
    assert_eq!(entries[299]["text"], "synthetic 300");
}

#[test]
fn hs2_v4q2ma_rejects_invalid_registration_without_creating_a_job() {
    let fx = Fixture::new();
    for extra in [
        vec!["--pid", "0"],
        vec!["--launch-id", "missing"],
        vec!["--cancel-hook", "[]"],
        vec!["--ticket", "unqualified"],
    ] {
        let mut args = vec!["job", "start", "--title", "Synthetic invalid registration"];
        args.extend(extra);
        assert!(!fx.cli(&args).status.success());
    }
    assert!(fx.store.list(&fx.checkout_id).unwrap().jobs.is_empty());
}

#[test]
fn hs2_v4q2ma_a_failed_owned_launch_records_a_failed_job() {
    let fx = Fixture::new();
    let output = fx.cli(&[
        "job",
        "run",
        "--title",
        "Synthetic missing program",
        "--",
        "missing-synthetic-job-program",
    ]);
    assert!(!output.status.success());
    // Windows starts an ownership helper before the requested executable; it emits
    // the initial running snapshot before observing that executable's failure.
    let job: Value = serde_json::from_str(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(job["status"], "failed");
    if cfg!(unix) {
        assert!(
            job["outcome"]["summary"]
                .as_str()
                .unwrap()
                .contains("could not start")
        );
    }
}

#[test]
fn hs2_v4q2ma_owned_command_output_uses_the_platform_process_boundary() {
    let fx = Fixture::new();
    let mut args = vec!["job", "run", "--title", "Synthetic platform command", "--"];
    if cfg!(windows) {
        args.extend(["cmd", "/C", "echo synthetic-platform-output"]);
    } else {
        args.extend(["sh", "-c", "echo synthetic-platform-output"]);
    }
    let output = fx.cli(&args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let done: Value = serde_json::from_str(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(done["status"], "succeeded");
    let page = fx.json(&["jobs", "tail", done["id"].as_str().unwrap()]);
    assert!(
        page["entries"][0]["text"]
            .as_str()
            .unwrap()
            .contains("synthetic-platform-output")
    );
}

#[cfg(unix)]
mod processes {
    use super::*;
    use hotsheet_jobs::{ChangeWaiter, ManualClock, NoProbe, Status, StoreConfig, UlidSource};
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    struct Running(Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn until<T>(fx: &Fixture, mut read: impl FnMut() -> Option<T>) -> T {
        let waiter = ChangeWaiter::starting(&[fx.home.path(), fx.checkout.path()]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(value) = read() {
                return value;
            }
            assert!(
                Instant::now() < deadline,
                "synthetic producer did not reach expected state"
            );
            waiter.wait(Duration::from_millis(20));
        }
    }

    #[test]
    fn hs2_v4q2ma_owned_commands_capture_streams_and_exit_outcomes() {
        let fx = Fixture::new();
        for (script, status, success) in [
            (
                "printf 'synthetic out\\n'; printf 'synthetic err\\n' >&2",
                "succeeded",
                true,
            ),
            ("exit 7", "failed", false),
        ] {
            let output = fx.cli(&[
                "job",
                "run",
                "--title",
                "Synthetic command",
                "--",
                "sh",
                "-c",
                script,
            ]);
            assert_eq!(
                output.status.success(),
                success,
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let rows: Vec<Value> = String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0]["status"], "running");
            assert_eq!(rows[1]["status"], status);
            let id = rows[0]["id"].as_str().unwrap();
            let page = fx.json(&["jobs", "tail", id]);
            if success {
                assert_eq!(page["entries"].as_array().unwrap().len(), 2);
                assert!(
                    page["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|entry| entry["stream"] == "err")
                );
            } else {
                assert_eq!(rows[1]["outcome"]["refs"]["exit_code"], "7");
            }
            let records = hotsheet_process_journal::ProcessJournal::at(fx.home.path())
                .list()
                .unwrap();
            let launch = rows[0]["lease"]["launch_id"].as_str().unwrap();
            assert!(
                records
                    .iter()
                    .any(|record| record.launch_id == launch && record.ended_ms.is_some())
            );
        }
    }

    #[test]
    fn hs2_v4q2ma_cancellation_stops_the_owned_process_tree() {
        let fx = Fixture::new();
        let mut runner = Running(
            fx.command(&[
                "job",
                "run",
                "--title",
                "Synthetic held command",
                "--",
                "sh",
                "-c",
                "sleep 120 & echo $! > descendant.pid; wait",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        );
        let stdout = runner.0.stdout.take().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            sender.send(lines.next().unwrap().unwrap()).unwrap();
            lines.collect::<std::io::Result<Vec<_>>>().unwrap()
        });
        let first: Value =
            serde_json::from_str(&receiver.recv_timeout(Duration::from_secs(30)).unwrap()).unwrap();
        let id = first["id"].as_str().unwrap();
        let descendant: u32 = until(&fx, || {
            std::fs::read_to_string(fx.checkout.path().join("descendant.pid"))
                .ok()
                .and_then(|text| text.trim().parse().ok())
        });
        fx.json(&["jobs", "cancel", id]);
        until(&fx, || {
            (fx.store.get(&fx.checkout_id, id).unwrap().status == Status::Cancelled).then_some(())
        });
        until(&fx, || runner.0.try_wait().unwrap());
        reader.join().unwrap();
        until(&fx, || {
            let output = Command::new("ps")
                .args(["-o", "stat=", "-p", &descendant.to_string()])
                .output()
                .unwrap();
            let state = String::from_utf8_lossy(&output.stdout);
            (state.trim().is_empty() || state.trim().starts_with('Z')).then_some(())
        });
        assert_eq!(fx.json(&["jobs", "cancel", id])["status"], "cancelled");
    }

    #[test]
    fn hs2_v4q2ma_relative_cancel_hook_runs_in_its_registration_directory() {
        use std::os::unix::fs::PermissionsExt;
        let fx = Fixture::new();
        let hook = fx.checkout.path().join("cancel-hook");
        std::fs::write(&hook, "#!/bin/sh\nprintf synthetic > cancelled-here\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
        let job = fx.start(&["--cancel-hook", r#"["./cancel-hook"]"#]);
        let elsewhere = tempfile::tempdir().unwrap();
        let output = fx
            .command(&[
                "job",
                "cancel",
                job["id"].as_str().unwrap(),
                "--checkout",
                fx.checkout.path().to_str().unwrap(),
            ])
            .current_dir(elsewhere.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["status"], "cancelled");
        assert_eq!(
            std::fs::read_to_string(fx.checkout.path().join("cancelled-here")).unwrap(),
            "synthetic"
        );
        assert!(!elsewhere.path().join("cancelled-here").exists());
    }

    #[test]
    fn hs2_v4q2ma_reported_cancel_hooks_confirm_failure_and_idempotency() {
        let fx = Fixture::new();
        let hook = json!(["sh", "-c", "echo synthetic >> hook-calls"]).to_string();
        let job = fx.start(&["--cancel-hook", &hook]);
        let id = job["id"].as_str().unwrap();
        assert_eq!(fx.json(&["jobs", "cancel", id])["status"], "cancelled");
        assert_eq!(fx.json(&["jobs", "cancel", id])["status"], "cancelled");
        assert_eq!(
            std::fs::read_to_string(fx.checkout.path().join("hook-calls"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        for hook in [
            json!(["sh", "-c", "exit 1"]),
            json!(["sh", "-c", "sleep 120"]),
        ] {
            let job = fx.start(&[
                "--cancel-hook",
                &hook.to_string(),
                "--cancel-timeout-seconds",
                "1",
            ]);
            let cancelled = fx.json(&["jobs", "cancel", job["id"].as_str().unwrap()]);
            assert_eq!(cancelled["status"], "running");
            assert!(cancelled["cancel_requested_ms"].is_null());
            assert!(cancelled["cancel_failure"].is_string());
            // HS2-FTC4FX: recording the failure is not a producer report, so it never renews.
            assert_eq!(cancelled["lease"]["expires_ms"], job["lease"]["expires_ms"]);
        }
    }

    #[test]
    fn hs2_v4q2ma_large_output_is_bounded_and_tail_reports_the_retention_gap() {
        let fx = Fixture::new();
        let output = fx.cli(&["job", "run", "--title", "Synthetic noisy command", "--", "sh", "-c",
            "line=$(printf '%5000s' ''); i=0; while [ $i -lt 600 ]; do printf '%s\\n' \"$line\"; i=$((i+1)); done"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let done: Value = serde_json::from_str(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .last()
                .unwrap(),
        )
        .unwrap();
        let id = done["id"].as_str().unwrap();
        assert_eq!(done["feed"]["next_seq"], 601);
        let page = fx.json(&["jobs", "tail", id]);
        assert!(page["gap"].is_object());
        assert_eq!(page["cursor"], 600);
        assert!(
            page["entries"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["text"].as_str().unwrap().len() <= 4096)
        );
        let feed = fx
            .store
            .checkout_dir(&fx.checkout_id)
            .unwrap()
            .join(id)
            .join("feed.jsonl");
        assert!(std::fs::metadata(feed).unwrap().len() <= 256 * 1024);
    }

    #[test]
    fn hs2_v4q2ma_unavailable_journal_keeps_command_outcome_and_lease_recovery() {
        let fx = Fixture::new();
        std::fs::write(fx.home.path().join("processes"), "synthetic obstruction").unwrap();
        let output = fx.cli(&[
            "job",
            "run",
            "--title",
            "Synthetic journal failure",
            "--",
            "sh",
            "-c",
            "exit 0",
        ]);
        assert!(output.status.success());
        let done: Value = serde_json::from_str(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .last()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(done["status"], "succeeded");
        assert!(done["lease"]["launch_id"].is_null());
        assert!(String::from_utf8_lossy(&output.stderr).contains("journal unavailable"));
    }

    #[test]
    fn hs2_v4q2ma_follow_replays_new_feed_and_exits_after_finish() {
        let fx = Fixture::new();
        let job = fx.start(&[]);
        let id = job["id"].as_str().unwrap();
        fx.accepted(&job, "feed", &["first synthetic line"]);
        let mut follower = Running(
            fx.command(&["jobs", "tail", id, "--follow"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let stdout = follower.0.stdout.take().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                sender
                    .send(serde_json::from_str::<Value>(&line.unwrap()).unwrap())
                    .unwrap();
            }
        });
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(30)).unwrap()["cursor"],
            1
        );
        fx.accepted(&job, "feed", &["second synthetic line"]);
        // Finish immediately after appending; the follower must drain the last
        // page even when completion races its empty-page read.
        fx.accepted(&job, "finish", &["--status", "succeeded"]);
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(30)).unwrap()["cursor"],
            2
        );
        until(&fx, || follower.0.try_wait().unwrap());
        reader.join().unwrap();
    }

    #[test]
    fn hs2_v4q2ma_overlapping_cancellations_execute_one_hook() {
        let fx = Fixture::new();
        let hook = json!([
            "sh",
            "-c",
            "echo synthetic >> hook-calls; while [ ! -f hook-release ]; do sleep 0.02; done"
        ])
        .to_string();
        let job = fx.start(&["--cancel-hook", &hook]);
        let id = job["id"].as_str().unwrap();
        let mut first = Running(
            fx.command(&["jobs", "cancel", id])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        until(&fx, || {
            fx.checkout.path().join("hook-calls").exists().then_some(())
        });
        let second = fx.json(&["jobs", "cancel", id]);
        assert_eq!(second["status"], "running");
        assert!(second["cancel_requested_ms"].is_number());
        std::fs::write(fx.checkout.path().join("hook-release"), "synthetic").unwrap();
        assert!(until(&fx, || first.0.try_wait().unwrap()).success());
        assert_eq!(fx.json(&["jobs", "show", id])["status"], "cancelled");
        assert_eq!(
            std::fs::read_to_string(fx.checkout.path().join("hook-calls"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }

    #[test]
    fn hs2_v4q2ma_an_uncertain_hook_attempt_is_not_replayed() {
        let fx = Fixture::new();
        let hook = json!(["sh", "-c", "echo synthetic > should-not-exist"]).to_string();
        let job = fx.start(&["--cancel-hook", &hook]);
        let id = job["id"].as_str().unwrap();
        let requested = fx.store.request_cancel(&fx.checkout_id, id).unwrap();
        let path = fx
            .store
            .checkout_dir(&fx.checkout_id)
            .unwrap()
            .join(id)
            .join("producer-control.json");
        let mut control: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        control["attempted_request_ms"] = json!(requested.cancel_requested_ms);
        std::fs::write(path, serde_json::to_vec(&control).unwrap()).unwrap();
        let result = fx.json(&["jobs", "cancel", id]);
        assert_eq!(result["status"], "running");
        assert!(result["cancel_failure"].is_string());
        assert!(!fx.checkout.path().join("should-not-exist").exists());
    }

    #[test]
    fn hs2_v4q2ma_a_dead_external_producer_is_lost_without_an_outcome() {
        let fx = Fixture::new();
        let output_path = fx.checkout.path().join("registration.json");
        let mut producer = Running(Command::new("sh").arg("-c")
            .arg("\"$1\" job start --title 'Synthetic outside producer' --pid $$ > \"$2\"; exec sleep 120")
            .arg("synthetic").arg(workspace_bin::path("hotsheet-cli")).arg(&output_path)
            .current_dir(fx.checkout.path()).env("HOTSHEET_HOME", fx.home.path())
            .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
        let job: Value = until(&fx, || {
            std::fs::read(&output_path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        });
        producer.0.kill().unwrap();
        producer.0.wait().unwrap();
        let id = job["id"].as_str().unwrap();
        let now =
            job["lease"]["expires_ms"].as_u64().unwrap() + StoreConfig::default().lost_after_ms;
        let restarted = JobStore::with(
            fx.home.path(),
            Arc::new(ManualClock::at(now)),
            Arc::new(UlidSource),
            StoreConfig::default(),
        );
        restarted.reconcile(&fx.checkout_id, &NoProbe).unwrap();
        let lost = fx.json(&["jobs", "show", id]);
        assert_eq!(lost["status"], "lost");
        assert!(lost["outcome"].is_null());
        assert!(
            !fx.report(&job, "finish", &["--status", "succeeded"])
                .status
                .success()
        );
    }
}

fn last_snapshot(output: &Output) -> Value {
    serde_json::from_slice(
        output
            .stdout
            .split(|byte| *byte == b'\n')
            .rfind(|line| !line.is_empty())
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn hs2_yd292m_synthetic_runner_child() {
    if std::env::var_os("HOTSHEET_SYNTHETIC_JOB_RUNNER").is_none() {
        return;
    }
    println!();
    for seq in [1, 3, 2, 3] {
        println!(
            "HOTSHEET_JOB_V1 {}",
            json!({
                "id": "synthetic-suite", "label": "Synthetic suite", "seq": seq,
                "status": if seq == 3 { "succeeded" } else { "active" },
                "total": 2, "passed": if seq == 3 { 2 } else { 1 }
            })
        );
    }
    println!("synthetic ordinary output");
}

#[test]
fn hs2_yd292m_real_owned_runner_parses_and_retries_a_fresh_specialization() {
    let fx = Fixture::new();
    let executable = std::env::current_exe().unwrap();
    let output = fx
        .command(&[
            "job",
            "run",
            "--title",
            "Synthetic test run",
            "--kind",
            "vitest",
            "--retryable",
            "--",
            executable.to_str().unwrap(),
            "--exact",
            "hs2_yd292m_synthetic_runner_child",
            "--nocapture",
        ])
        .env("HOTSHEET_SYNTHETIC_JOB_RUNNER", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let old = last_snapshot(&output);
    assert_eq!(old["kind"]["name"], "vitest");
    assert!(old["job_key"].as_str().unwrap().starts_with("vitest@"));
    assert_eq!(old["steps"][0]["done"], 2);
    assert_eq!(old["latest"]["passed"], "2");
    let id = old["id"].as_str().unwrap();
    let feed = fx.json(&["job", "tail", id]);
    assert!(!feed.to_string().contains("HOTSHEET_JOB_V1"));
    assert!(feed.to_string().contains("synthetic ordinary output"));
    let retry = fx
        .command(&["job", "retry", id])
        .env("HOTSHEET_SYNTHETIC_JOB_RUNNER", "1")
        .output()
        .unwrap();
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let fresh = last_snapshot(&retry);
    assert_eq!(fresh["retry_of"], old["id"]);
    assert_eq!(fresh["job_key"], old["job_key"]);
    assert_eq!(fresh["latest"]["passed"], "2");
    assert_ne!(fresh["id"], old["id"]);
}

#[test]
fn hs2_tf6azt_owned_retry_links_fresh_producers_and_preserves_old_outcomes() {
    let fx = Fixture::new();
    let mut args = vec![
        "job",
        "run",
        "--retryable",
        "--title",
        "Synthetic retry",
        "--",
    ];
    if cfg!(windows) {
        args.extend(["cmd", "/C", "echo synthetic-replay"]);
    } else {
        args.extend(["sh", "-c", "echo synthetic-replay"]);
    }
    let first = fx.cli(&args);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let old = last_snapshot(&first);
    let old_id = old["id"].as_str().unwrap();
    assert_eq!(old["capabilities"]["retry"], true);
    let before = fx.store.get(&fx.checkout_id, old_id).unwrap();
    let recipe = fx
        .store
        .checkout_dir(&fx.checkout_id)
        .unwrap()
        .join(old_id)
        .join("command-retry.json");
    assert!(recipe.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&recipe).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    assert!(!old.to_string().contains("synthetic-replay"));
    for parent in [old_id.to_owned(), old_id.to_owned()] {
        let output = fx.cli(&["job", "retry", &parent]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let new = last_snapshot(&output);
        assert_ne!(new["id"], old["id"]);
        assert_eq!(new["retry_of"], old["id"]);
        assert_eq!(new["status"], "succeeded");
        assert_eq!(new["capabilities"]["retry"], true);
        let late = fx.cli(&[
            "job",
            "feed",
            old_id,
            "late synthetic output",
            "--owner",
            before.lease.as_ref().unwrap().owner.as_str(),
            "--generation",
            "1",
        ]);
        assert!(!late.status.success());
        assert_eq!(fx.store.get(&fx.checkout_id, old_id).unwrap(), before);
    }
}

#[test]
fn hs2_tf6azt_retry_refuses_missing_invalid_and_unregistered_recipes() {
    let fx = Fixture::new();
    let first = fx.cli(&[
        "job",
        "run",
        "--retryable",
        "--title",
        "Synthetic missing",
        "--",
        "missing-synthetic-retry-program",
    ]);
    let old = last_snapshot(&first);
    let id = old["id"].as_str().unwrap();
    let recipe = fx
        .store
        .checkout_dir(&fx.checkout_id)
        .unwrap()
        .join(id)
        .join("command-retry.json");
    let count = fx.store.list(&fx.checkout_id).unwrap().jobs.len();
    for bytes in [
        b"synthetic-private-argument-not-json".to_vec(),
        vec![b'x'; 65_537],
    ] {
        std::fs::write(&recipe, bytes).unwrap();
        let output = fx.cli(&["job", "retry", id]);
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("synthetic-private-argument"));
        assert_eq!(fx.store.list(&fx.checkout_id).unwrap().jobs.len(), count);
    }
    std::fs::remove_file(recipe).unwrap();
    assert!(!fx.cli(&["job", "retry", id]).status.success());
    assert_eq!(fx.store.list(&fx.checkout_id).unwrap().jobs.len(), count);
    let reported = fx.start(&[]);
    let reported_id = reported["id"].as_str().unwrap();
    assert!(!fx.cli(&["job", "retry", reported_id]).status.success());
    fx.accepted(&reported, "finish", &["--status", "failed"]);
    assert!(!fx.cli(&["job", "retry", reported_id]).status.success());
    let ordinary = fx.cli(&[
        "job",
        "run",
        "--title",
        "Synthetic ordinary",
        "--",
        "missing-synthetic-retry-program",
    ]);
    let ordinary = last_snapshot(&ordinary);
    assert_eq!(ordinary["capabilities"]["retry"], false);
    assert!(
        !fx.cli(&["job", "retry", ordinary["id"].as_str().unwrap()])
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn hs2_tf6azt_retry_uses_saved_directory_and_new_invocation_environment() {
    let fx = Fixture::new();
    let first = fx
        .command(&[
            "job",
            "run",
            "--retryable",
            "--title",
            "Synthetic cwd",
            "--",
            "sh",
            "-c",
            "printf '%s' \"$SYNTHETIC_REPLAY_VALUE\" > replay-result; exit 7",
        ])
        .env("SYNTHETIC_REPLAY_VALUE", "first")
        .output()
        .unwrap();
    assert!(!first.status.success());
    let old = last_snapshot(&first);
    let elsewhere = tempfile::tempdir().unwrap();
    let output = fx
        .command(&[
            "job",
            "retry",
            old["id"].as_str().unwrap(),
            "--checkout",
            fx.checkout.path().to_str().unwrap(),
        ])
        .current_dir(elsewhere.path())
        .env("SYNTHETIC_REPLAY_VALUE", "second")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let new = last_snapshot(&output);
    assert_eq!(new["status"], "failed");
    assert_eq!(new["retry_of"], old["id"]);
    assert_eq!(
        std::fs::read_to_string(fx.checkout.path().join("replay-result")).unwrap(),
        "second"
    );
    assert!(!elsewhere.path().join("replay-result").exists());
}

#[test]
fn hs2_tf6azt_declared_capability_does_not_invent_a_producer_contract() {
    use hotsheet_jobs::{
        Acquire, ActiveStatus, Capabilities, FinalStatus, JobKind, NewJob, Outcome, ProducerFamily,
    };
    let fx = Fixture::new();
    for (family, name) in [
        (ProducerFamily::Reported, "reported"),
        (ProducerFamily::Owned, "unknown"),
        (ProducerFamily::Watch, "unknown"),
    ] {
        let job = fx
            .store
            .create(NewJob {
                checkout_id: fx.checkout_id.clone(),
                kind: JobKind {
                    family,
                    name: name.into(),
                },
                job_key: "synthetic".into(),
                title: "Synthetic capability".into(),
                capabilities: Capabilities {
                    retry: true,
                    ..Capabilities::default()
                },
                ticket: None,
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let before = fx.store.list(&fx.checkout_id).unwrap().jobs.len();
        assert!(!fx.cli(&["job", "retry", &job.id]).status.success());
        let (_, token) = fx
            .store
            .acquire(
                &fx.checkout_id,
                &job.id,
                Acquire {
                    owner: "synthetic".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        assert!(!fx.cli(&["job", "retry", &job.id]).status.success());
        fx.store
            .finish(
                &fx.checkout_id,
                &job.id,
                &token,
                FinalStatus::Failed,
                Outcome::default(),
            )
            .unwrap();
        assert!(!fx.cli(&["job", "retry", &job.id]).status.success());
        assert_eq!(fx.store.list(&fx.checkout_id).unwrap().jobs.len(), before);
    }
}

/// HS2-BDH12X: a headless finish writes one result note on the spawning ticket through
/// its exact linked source; `job results` recovers a lost capture and repeats safely.
#[test]
fn hs2_bdh12x_headless_finish_writes_one_result_note_on_the_exact_source() {
    use hotsheet_jobs::{FinalStatus, Outcome};
    use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};

    let fx = Fixture::new();
    let stores: Vec<FsStore> = (0..2)
        .map(|i| {
            FsStore::init_git(
                fx.home.path().join(format!("source-{i}")),
                &StoreMetadata::new("HS"),
            )
            .unwrap()
        })
        .collect();
    let registered = CheckoutRegistry::new(fx.home.path().join("checkouts.json"))
        .register(
            fx.checkout.path(),
            Some("synthetic"),
            None,
            stores.iter().map(|s| s.root().to_owned()).collect(),
        )
        .unwrap();
    // The same native id in both sources: only the connection id routes the note.
    let ticket = hotsheet_model::Ulid::new();
    for store in &stores {
        ops::create(
            store,
            ticket,
            "HS",
            hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            NewTicket {
                title: "Synthetic spawning ticket".into(),
                ..NewTicket::default()
            },
        )
        .unwrap();
    }
    let link = format!(
        "{}:{ticket}",
        TicketSource::git(stores[1].root()).connection_id
    );
    let job = fx.start(&["--ticket", &link, "--pid", "1"]);
    assert_eq!(job["checkout_id"], registered.id.as_str());
    let id = job["id"].as_str().unwrap().to_owned();
    fx.accepted(
        &job,
        "finish",
        &["--status", "failed", "--summary", "Synthetic private text"],
    );
    let notes = |store: &FsStore| store.read_ticket(&ticket).unwrap().notes;
    assert!(notes(&stores[0]).is_empty());
    let written = notes(&stores[1]);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].id.to_string(), id);
    assert!(written[0].text.contains("## Job result: failed"));
    assert!(!written[0].text.contains("Synthetic private"));

    // A second Job finishes outside the CLI and a crash loses its queue record: the
    // explicit drain recovers it; repeating the drain writes nothing more.
    let second = fx.start(&["--ticket", &link, "--pid", "1"]);
    let second_id = second["id"].as_str().unwrap().to_owned();
    let token = hotsheet_jobs::LeaseToken {
        owner: second["producer_token"]["owner"].as_str().unwrap().into(),
        generation: 1,
    };
    fx.store
        .finish(
            &registered.id,
            &second_id,
            &token,
            FinalStatus::Succeeded,
            Outcome::default(),
        )
        .unwrap();
    std::fs::remove_file(
        fx.home
            .path()
            .join("job-results")
            .join(&registered.id)
            .join(format!("{second_id}.json")),
    )
    .unwrap();
    let rows = fx.json(&["job", "results", "--checkout", "synthetic"]);
    assert_eq!(rows[0]["checkout_id"], registered.id.as_str());
    assert_eq!(rows[0]["delivered"], json!([second_id]));
    assert_eq!(fx.json(&["job", "results"])[0]["delivered"], json!([]));
    assert_eq!(fx.json(&["jobs", "dismiss", &id])["dismissed"], true);
    assert_eq!(notes(&stores[1]).len(), 2);
    assert!(notes(&stores[0]).is_empty());
    assert!(fx.store.pending_results(&registered.id).unwrap().is_empty());
}

/// HS2-R31A38: `job stop-watching` ends a queued watch Job that has no `cancel` capability, as
/// `cancelled` with `stopped_watching`; a repeat answers the same; other Job kinds are refused.
#[test]
fn hs2_r31a38_stop_watching_ends_a_watch_job_that_cannot_be_cancelled() {
    let fx = Fixture::new();
    let watch = fx
        .store
        .create(hotsheet_jobs::NewJob {
            checkout_id: fx.checkout_id.clone(),
            title: "Synthetic watch".into(),
            job_key: "synthetic-watch".into(),
            kind: hotsheet_jobs::JobKind {
                family: hotsheet_jobs::ProducerFamily::Watch,
                name: "synthetic".into(),
            },
            capabilities: hotsheet_jobs::Capabilities::default(),
            ticket: None,
            external: None,
            retry_of: None,
            url: None,
        })
        .unwrap();
    assert!(!fx.cli(&["job", "cancel", &watch.id]).status.success());
    for _ in 0..2 {
        let stopped = fx.json(&["job", "stop-watching", &watch.id]);
        assert_eq!(stopped["status"], "cancelled");
        assert_eq!(stopped["outcome"]["refs"]["cancel"], "stopped_watching");
    }
    let reported = fx.start(&[]);
    let refused = fx.cli(&["job", "stop-watching", reported["id"].as_str().unwrap()]);
    assert!(!refused.status.success());
}

/// HS2-GM3FJJ: a GitHub Issues fake on a local socket with GitHub's shapes: issue 42 and its
/// comments (listed, created); any other issue is a 404. Every request line is recorded.
#[derive(Default)]
struct FakeGitHub {
    comments: std::sync::Mutex<Vec<Value>>,
    requests: std::sync::Mutex<Vec<String>>,
}

impl FakeGitHub {
    fn answer(&self, method: &str, target: &str, body: Option<Value>) -> (u16, Value) {
        self.requests
            .lock()
            .unwrap()
            .push(format!("{method} {target}"));
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let rest = path.strip_prefix("/repos/acme/repo/issues/").unwrap_or("-");
        let mut parts = rest.split('/');
        if parts.next() != Some("42") {
            return (404, json!({ "message": "Not Found" }));
        }
        match (method, parts.next()) {
            ("GET", None) => (
                200,
                json!({
                    "number": 42, "node_id": "I_fake42", "title": "Synthetic issue",
                    "body": "Synthetic.", "state": "open", "state_reason": null,
                    "html_url": "https://github.test/acme/repo/issues/42",
                    "created_at": "2026-11-01T00:00:00Z", "updated_at": "2026-11-01T00:01:00Z",
                    "closed_at": null, "labels": [], "assignees": [], "pull_request": null
                }),
            ),
            ("GET", Some("comments")) => {
                let first = !query.contains("page=") || query.ends_with("page=1");
                let comments = self.comments.lock().unwrap().clone();
                (200, if first { json!(comments) } else { json!([]) })
            }
            ("POST", Some("comments")) => {
                let mut comments = self.comments.lock().unwrap();
                let comment = json!({
                    "id": 1000 + comments.len() as u64, "body": body.unwrap()["body"].clone(),
                    "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z",
                    "user": { "login": "synthetic-bot" }
                });
                comments.push(comment.clone());
                (201, comment)
            }
            ("GET", Some(_)) => (200, json!([])),
            _ => (404, json!({ "message": "Not Found" })),
        }
    }

    /// Serve on a background thread for the rest of the test; returns the base URL.
    fn serve(self: &std::sync::Arc<Self>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let fake = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut request = Vec::new();
                let mut buf = [0; 4096];
                let (method, target, body) = loop {
                    if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&request[..end]).into_owned();
                        let length = head
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length {
                            let mut first = head.lines().next().unwrap().split_whitespace();
                            let body = (length > 0)
                                .then(|| {
                                    serde_json::from_slice(&request[end + 4..end + 4 + length]).ok()
                                })
                                .flatten();
                            break (
                                first.next().unwrap().to_owned(),
                                first.next().unwrap().to_owned(),
                                body,
                            );
                        }
                    }
                    let Ok(read) = stream.read(&mut buf) else {
                        break Default::default();
                    };
                    if read == 0 {
                        break Default::default();
                    }
                    request.extend_from_slice(&buf[..read]);
                };
                if method.is_empty() {
                    continue;
                }
                let (status, reply) = fake.answer(&method, &target, body);
                let reply = reply.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        base
    }

    fn bodies(&self) -> Vec<String> {
        self.comments
            .lock()
            .unwrap()
            .iter()
            .map(|comment| comment["body"].as_str().unwrap().to_owned())
            .collect()
    }
}

/// HS2-GM3FJJ: the headless CLI delivers a Job result to a GitHub Issues ticket through the
/// machine provider catalog and key registry: one comment carrying the Job id marker, none
/// on a repeat, a disabled linked connection never contacted and its result kept pending.
#[test]
fn hs2_gm3fjj_headless_job_results_comment_once_on_a_github_issue() {
    let fx = Fixture::new();
    let github = std::sync::Arc::new(FakeGitHub::default());
    let base = github.serve();
    let registered =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(fx.home.path().join("checkouts.json"))
            .register(fx.checkout.path(), Some("synthetic"), None, Vec::new())
            .unwrap();
    // Link the connections, as `provider connect` does, and configure them on this machine.
    let registry = fx.home.path().join("checkouts.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    for id in ["github-main", "github-off"] {
        saved["checkouts"][0]["sources"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "connection_id": id, "provider": "github", "locator": "acme/repo" }));
    }
    std::fs::write(&registry, saved.to_string()).unwrap();
    let connection = |id: &str, disabled: bool| {
        json!({
            "id": id, "provider": "github", "locator": "acme/repo", "disabled": disabled,
            "settings": { "api_base": base, "credential": { "secret": "cli-github-fixture" } }
        })
    };
    std::fs::write(
        fx.home.path().join("providers.json"),
        json!({ "connections": [connection("github-main", false), connection("github-off", true)] })
            .to_string(),
    )
    .unwrap();
    let cli = |args: &[&str]| {
        let output = fx
            .command(args)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HOTSHEET_API_KEY_CLI_GITHUB_FIXTURE", "fixture-token")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let start = |link: &str| {
        let job = cli(&[
            "job",
            "start",
            "--title",
            "Synthetic private title",
            "--ticket",
            link,
            "--pid",
            "1",
        ]);
        assert_eq!(job["checkout_id"], registered.id.as_str());
        job
    };
    let finish = |job: &Value| {
        cli(&[
            "job",
            "finish",
            job["id"].as_str().unwrap(),
            "--owner",
            job["producer_token"]["owner"].as_str().unwrap(),
            "--generation",
            "1",
            "--status",
            "succeeded",
            "--summary",
            "Synthetic private text",
        ])
    };
    let off = start("github-off:42");
    finish(&off);
    let job = start("github-main:42");
    let id = job["id"].as_str().unwrap().to_owned();
    finish(&job);
    let bodies = github.bodies();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains("## Job result: succeeded"));
    assert!(bodies[0].contains(&format!("<!-- hotsheet-note-id:{id} -->")));
    assert!(!bodies[0].contains("Synthetic private"));

    // The explicit drain repeats safely; the disabled connection keeps its result pending.
    let rows = cli(&["job", "results", "--checkout", "synthetic"]);
    assert_eq!(rows[0]["delivered"], json!([]));
    assert_eq!(
        rows[0]["pending"],
        json!([{ "job_id": off["id"], "code": "disabled" }])
    );
    assert_eq!(github.bodies().len(), 1);
    let requests = github.requests.lock().unwrap().clone();
    assert_eq!(
        requests
            .iter()
            .filter(|line| line.starts_with("POST"))
            .count(),
        1
    );
}
