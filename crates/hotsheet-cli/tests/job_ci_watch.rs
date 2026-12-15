//! HS2-3R9V0R end to end: the built `hotsheet-cli` watches a commit's CI gate through its
//! real HTTP client against a loopback fixture server. Nothing reaches the network, and
//! the token is synthetic. The fixture answers with the REST shapes, ETags and status
//! codes of the provider's endpoints.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use hotsheet_jobs::{
    ChangeWaiter, CiTarget, CiWatchOptions, GateState, Job, JobStore, MonitorSlot, Status,
    StepStatus, ensure_ci_watch, gate_state,
};
use serde_json::{Value, json};

const SHA: &str = "1111111111111111111111111111111111111111";
const TOKEN: &str = "synthetic-token-for-tests";
const RUNS: &str = "/repos/acme/widgets/actions/runs?branch=main&per_page=30";
const JOBS: &str = "/repos/acme/widgets/actions/runs/9/jobs?per_page=100";
const DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    status: u16,
    authorization: Option<String>,
    accept: Option<String>,
}

#[derive(Default)]
struct Provider {
    routes: BTreeMap<String, (String, String)>,
    versions: u64,
    seen: Vec<Seen>,
}

/// A minimal HTTP/1.1 server on a loopback port.
#[derive(Clone)]
struct Fake {
    state: Arc<Mutex<Provider>>,
    answered: Arc<Condvar>,
    url: String,
}

impl Fake {
    fn start(auth_header: &'static str, authorization: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(Provider::default()));
        let shared = state.clone();
        let answered = Arc::new(Condvar::new());
        let notify = answered.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let mut headers = BTreeMap::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
                    }
                }
                let mut parts = request_line.split_whitespace();
                let (method, path) = (
                    parts.next().unwrap_or("").to_owned(),
                    parts.next().unwrap_or("").to_owned(),
                );
                let mut provider = shared.lock().unwrap();
                let authorized = headers.get(auth_header) == Some(&authorization);
                let (status, etag, body) = match provider.routes.get(&path) {
                    _ if !authorized => {
                        (401, None, json!({"message": "Bad credentials"}).to_string())
                    }
                    Some((etag, _)) if headers.get("if-none-match") == Some(etag) => {
                        (304, Some(etag.clone()), String::new())
                    }
                    Some((etag, body)) => (200, Some(etag.clone()), body.clone()),
                    None => (404, None, json!({"message": "Not Found"}).to_string()),
                };
                provider.seen.push(Seen {
                    method,
                    path,
                    status,
                    authorization: headers.get("authorization").cloned(),
                    accept: headers.get("accept").cloned(),
                });
                drop(provider);
                notify.notify_all();
                let reason = match status {
                    200 => "OK",
                    304 => "Not Modified",
                    401 => "Unauthorized",
                    _ => "Not Found",
                };
                let etag = etag.map_or(String::new(), |etag| format!("ETag: {etag}\r\n"));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n{etag}\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Self {
            state,
            answered,
            url,
        }
    }

    /// Block until the provider has answered a request that `check` accepts.
    fn until_seen(&self, what: &str, check: impl Fn(&Seen) -> bool) {
        self.until_responses(what, |seen| seen.iter().any(&check));
    }

    fn until_responses(&self, what: &str, check: impl Fn(&[Seen]) -> bool) {
        let guard = self.state.lock().unwrap();
        let (_guard, timeout) = self
            .answered
            .wait_timeout_while(guard, DEADLINE, |provider| !check(&provider.seen))
            .unwrap();
        assert!(!timeout.timed_out(), "timed out waiting for {what}");
    }

    fn serve(&self, path: &str, body: Value) {
        let mut provider = self.state.lock().unwrap();
        provider.versions += 1;
        let etag = format!("W/\"v{}\"", provider.versions);
        provider
            .routes
            .insert(path.to_owned(), (etag, body.to_string()));
    }

    fn run(&self, status: &str, conclusion: Option<&str>) {
        self.serve(
            RUNS,
            json!({"total_count": 1, "workflow_runs": [{
                "id": 9, "name": "CI", "head_branch": "main", "head_sha": SHA, "event": "push",
                "status": status, "conclusion": conclusion, "run_attempt": 1,
                "html_url": "https://github.example.test/acme/widgets/actions/runs/9",
                "created_at": "2026-11-01T10:09:00Z", "updated_at": "2026-11-01T10:09:30Z",
                "run_started_at": "2026-11-01T10:09:00Z"
            }]}),
        );
    }

    fn seen(&self) -> Vec<Seen> {
        self.state.lock().unwrap().seen.clone()
    }
}

struct Fixture {
    home: tempfile::TempDir,
    checkout: tempfile::TempDir,
    checkout_id: String,
    store: JobStore,
    provider: Fake,
}

impl Fixture {
    fn new() -> Self {
        Self::with_credentials("authorization", format!("Bearer {TOKEN}"))
    }

    fn with_credentials(auth_header: &'static str, authorization: String) -> Self {
        let home = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        Self {
            checkout_id: hotsheet_ticketing::checkouts::checkout_id(checkout.path()).unwrap(),
            store: JobStore::at(home.path()),
            provider: Fake::start(auth_header, authorization),
            home,
            checkout,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .args(args)
            .env("HOTSHEET_HOME", self.home.path())
            .env("HOTSHEET_GITHUB_API_URL", &self.provider.url)
            .env("GH_TOKEN", TOKEN)
            // HS2-PGA8Z8: a monitor started here exits with this test process, even when
            // the test is killed before `Drop` stops it.
            .env(
                "HOTSHEET_TEST_SERVER_OWNER_PID",
                std::process::id().to_string(),
            )
            .env_remove("GITHUB_TOKEN")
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
            "{args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn target_args(&self) -> Vec<String> {
        vec![
            "--commit".into(),
            SHA.into(),
            "--repo".into(),
            "acme/widgets".into(),
            "--checkout".into(),
            self.checkout.path().to_string_lossy().into_owned(),
        ]
    }

    fn watch(&self, extra: &[&str]) -> Value {
        let target = self.target_args();
        let mut args = vec!["job", "watch", "ci"];
        args.extend(target.iter().map(String::as_str));
        args.extend_from_slice(extra);
        // HS2-R49D43: the unchanged-poll backoff capped, so a change after a slow step is
        // seen at the next poll rather than up to two minutes later.
        args.extend_from_slice(&[
            "--poll-ms",
            "40",
            "--max-poll-ms",
            "500",
            "--idle-exit-ms",
            "500",
        ]);
        self.json(&args)
    }

    fn gate(&self, extra: &[&str]) -> Value {
        let target = self.target_args();
        let mut args = vec!["job", "watch", "gate"];
        args.extend(target.iter().map(String::as_str));
        args.extend_from_slice(extra);
        self.json(&args)
    }

    fn until_job(&self, id: &str, what: &str, check: impl Fn(&Job) -> bool) -> Job {
        let waiter = ChangeWaiter::starting(&[MonitorSlot::at(self.home.path()).dir()]).unwrap();
        let deadline = Instant::now() + DEADLINE;
        loop {
            let job = self.store.get(&self.checkout_id, id).unwrap();
            if check(&job) {
                return job;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            waiter.wait(Duration::from_millis(50));
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.cli(&["job", "watch", "stop"]);
    }
}

#[test]
fn a_commit_is_watched_to_a_green_gate_through_the_real_http_client() {
    let fx = Fixture::new();
    assert_eq!(
        fx.gate(&[])["state"],
        json!("unknown"),
        "nothing is watched yet"
    );

    fx.provider.run("in_progress", None);
    fx.provider.serve(
        JOBS,
        json!({"total_count": 2, "jobs": [
            {"id": 91, "name": "build", "status": "completed", "conclusion": "success",
             "steps": [{"name": "compile", "status": "completed", "number": 1}]},
            {"id": 92, "name": "test", "status": "in_progress", "conclusion": null,
             "steps": [{"name": "unit", "status": "completed", "number": 1},
                       {"name": "browser", "status": "in_progress", "number": 2}]}
        ]}),
    );
    let ticket = "c5c4d57ccef3d9ba:01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let started = fx.watch(&["--ticket", ticket]);
    assert_eq!(started["checkout_id"], json!(fx.checkout_id));
    assert_eq!(started["monitor"]["running"], json!(true));
    assert_eq!(started["job"]["title"], json!("CI on main for 1111111"));
    assert_eq!(
        started["job"]["ticket"]["native_id"],
        json!("01ARZ3NDEKTSV4RRFFQ69G5FAV")
    );
    assert_eq!(started["job"]["capabilities"]["cancel"], json!(true));
    let job_id = started["job"]["id"].as_str().unwrap().to_owned();

    // Repeating the command finds the same Job.
    let again = fx.watch(&["--ticket", ticket]);
    assert_eq!(again["job"]["id"], json!(job_id));
    assert_eq!(again["monitor"]["started"], json!(false));

    let running = fx.until_job(&job_id, "the run to be reported", |job| {
        job.status == Status::Running && job.steps.len() == 2
    });
    assert_eq!(running.steps[1].label, "test");
    assert_eq!(
        (running.steps[1].done, running.steps[1].total),
        (Some(1), Some(2))
    );
    assert_eq!(running.latest["run_id"], "9");
    assert_eq!(
        running.url.as_deref(),
        Some("https://github.example.test/acme/widgets/actions/runs/9")
    );
    let pending = fx.gate(&[]);
    assert_eq!(pending["state"], json!("pending"));
    assert_eq!(pending["job_id"], json!(job_id));

    // Unchanged answers come back as 304 to the conditional requests the client sends.
    fx.provider
        .until_seen("a conditional request answered 304", |seen| {
            seen.status == 304
        });

    fx.provider.run("completed", Some("success"));
    // The reader blocks on the store and returns as soon as the verdict is written.
    let green = fx.gate(&["--wait-seconds", "30"]);
    assert_eq!(green["state"], json!("green"));
    assert_eq!(green["run"]["id"], json!(9));
    assert_eq!(green["run"]["head_sha"], json!(SHA));
    assert_eq!(
        green["run"]["url"],
        json!("https://github.example.test/acme/widgets/actions/runs/9")
    );
    let done = fx.store.get(&fx.checkout_id, &job_id).unwrap();
    assert_eq!(done.status, Status::Succeeded);
    let outcome = done.outcome.unwrap();
    assert_eq!(
        outcome.summary.as_deref(),
        Some("CI run 9 passed for 1111111")
    );
    assert_eq!(outcome.refs["commit"], SHA);

    // Every request carried the credential and the API media type, and none was a write.
    let seen = fx.provider.seen();
    assert!(seen.iter().all(|request| {
        request.authorization.as_deref() == Some(&format!("Bearer {TOKEN}"))
            && request.accept.as_deref() == Some("application/vnd.github+json")
            && request.method == "GET"
    }));
    assert!(
        seen.iter()
            .any(|request| request.path == RUNS && request.status == 200)
    );
    assert!(seen.iter().any(|request| request.path == JOBS));

    // The token never reaches the machine-local records.
    for entry in walk(fx.home.path()) {
        let bytes = std::fs::read(&entry).unwrap_or_default();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(TOKEN),
            "the token was written to {}",
            entry.display()
        );
    }

    // A green gate is final: asking again starts nothing and keeps the Job.
    let after = fx.watch(&["--rewatch"]);
    assert_eq!(after["job"]["id"], json!(job_id));
    assert_eq!(after["gate"]["state"], json!("green"));
}

fn waiting_tickets(fx: &Fixture, count: usize) -> (tempfile::TempDir, Vec<String>) {
    use hotsheet_model::{NoteKind, StartedPhase, Timestamp, Ulid};
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    let root = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(root.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let checkout =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(fx.home.path().join("checkouts.json"))
            .register(
                fx.checkout.path(),
                None,
                None,
                vec![store.root().to_owned()],
            )
            .unwrap();
    let mut ids = Vec::new();
    for _ in 0..count {
        let now = Timestamp::from_datetime(time::OffsetDateTime::now_utc());
        let mut ticket = ops::create(
            &store,
            Ulid::new(),
            "HS",
            now.clone(),
            NewTicket {
                title: "Synthetic waiting ticket".into(),
                ..NewTicket::default()
            },
        )
        .unwrap();
        ticket.status = hotsheet_model::Status::Started;
        ticket.started_phase = Some(StartedPhase::FinalTesting);
        store.write_ticket(&ticket).unwrap();
        ops::add_note(
            &store,
            &ticket.id,
            Ulid::new(),
            now,
            NoteKind::Regular,
            format!("CI gate commit: {SHA}"),
        )
        .unwrap();
        ids.push(format!(
            "{}:{}",
            checkout.sources[0].connection_id, ticket.id
        ));
    }
    (root, ids)
}

#[test]
fn hs2_yrgd70_real_cli_links_the_unique_waiter_and_preserves_the_watch() {
    let fx = Fixture::new();
    fx.provider.run("in_progress", None);
    fx.provider
        .serve(JOBS, json!({"total_count": 0, "jobs": []}));
    let (_root, ids) = waiting_tickets(&fx, 1);
    let watch = fx.watch(&[]);
    let candidate = &watch["ticket_candidates"][0];
    assert_eq!(
        format!(
            "{}:{}",
            candidate["connection_id"].as_str().unwrap(),
            candidate["native_id"].as_str().unwrap()
        ),
        ids[0]
    );
    assert_eq!(watch["job"]["ticket"]["native_id"], candidate["native_id"]);
    let again = fx.watch(&[]);
    assert_eq!(watch["job"]["id"], again["job"]["id"]);
    assert_eq!(watch["job"]["ticket"], again["job"]["ticket"]);
    std::fs::write(fx.home.path().join("checkouts.json"), "invalid").unwrap();
    let retained = fx.watch(&[]);
    assert_eq!(retained["job"]["id"], watch["job"]["id"]);
    assert_eq!(retained["job"]["ticket"], watch["job"]["ticket"]);
    fx.provider.run("completed", Some("success"));
    assert_eq!(fx.gate(&["--wait-seconds", "30"])["state"], "green");
}

#[test]
fn hs2_yrgd70_real_cli_lists_ambiguity_and_explicit_ticket_bypasses_discovery() {
    let fx = Fixture::new();
    let (_root, ids) = waiting_tickets(&fx, 2);
    let watch = fx.watch(&[]);
    assert!(watch["job"].is_null());
    assert_eq!(watch["ticket_candidates"].as_array().unwrap().len(), 2);
    assert!(watch["next_step"].as_str().unwrap().contains("--ticket"));
    assert!(!fx.home.path().join("jobs").exists());
    let explicit = fx.watch(&["--ticket", &ids[1]]);
    assert_eq!(
        explicit["job"]["ticket"]["native_id"],
        ids[1].split_once(':').unwrap().1
    );
    assert_eq!(explicit["ticket_candidates"], json!([]));
    // Discovery is unnecessary with an explicit qualified id, even if the registry breaks.
    std::fs::write(fx.home.path().join("checkouts.json"), "invalid").unwrap();
    let explicit_again = fx.watch(&["--ticket", &ids[1]]);
    assert_eq!(explicit_again["job"]["id"], explicit["job"]["id"]);
}

#[test]
fn hs2_x9detr_a_configured_jenkins_monitor_reads_the_bounded_history_over_http() {
    let credentials = base64::engine::general_purpose::STANDARD.encode(format!("ci-bot:{TOKEN}"));
    let fx = Fixture::with_credentials("authorization", format!("Basic {credentials}"));
    let target = CiTarget::jenkins("widgets", SHA, "*", "main").unwrap();
    let job = ensure_ci_watch(
        &fx.store,
        &fx.checkout_id,
        &target,
        &CiWatchOptions::default(),
    )
    .unwrap();
    let request = "/job/widgets/api/json?tree=_class%2Cbuilds%5Bnumber%2Cresult%2Cbuilding%2Curl%2Cactions%5BlastBuiltRevision%5BSHA1%2Cbranch%5Bname%5D%5D%5D%5D%7B0%2C100%7D";
    let mut builds: Vec<_> = (110..=150)
        .rev()
        .map(|number| json!({"number": number, "result": "SUCCESS", "building": false}))
        .collect();
    builds[40]["actions"] =
        json!([{"lastBuiltRevision": {"SHA1": SHA, "branch": [{"name": "origin/main"}]}}]);
    fx.provider.serve(
        request,
        json!({"_class": "hudson.model.FreeStyleProject", "builds": builds}),
    );

    let output = fx
        .command(&["job", "watch", "start", "--idle-exit-ms", "500"])
        .env("HOTSHEET_JENKINS_URL", &fx.provider.url)
        .env("HOTSHEET_JENKINS_HISTORY", "bounded-newest-100")
        .env("JENKINS_USER", "ci-bot")
        .env("JENKINS_API_TOKEN", TOKEN)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    fx.until_job(&job.id, "the Jenkins gate to turn green", |job| {
        job.status == Status::Succeeded
    });
    assert!(matches!(
        gate_state(&fx.store, &fx.checkout_id, &target).unwrap().state,
        GateState::Green { run } if run.id == 110 && run.head_sha == SHA
    ));
    let reads: Vec<_> = fx
        .provider
        .seen()
        .into_iter()
        .filter(|seen| seen.path.contains("/api/json?tree="))
        .collect();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].path, request);
    assert_eq!(reads[0].status, 200);
}

#[test]
fn hs2_nx59zs_gitlab_watch_preserves_running_job_through_conditional_reads() {
    const PIPELINES: &str = "/api/v4/projects/acme%2Fwidgets/pipelines?ref=main&source=push&order_by=id&sort=desc&per_page=30";
    const PIPELINE_JOBS: &str = "/api/v4/projects/acme%2Fwidgets/pipelines/9/jobs?per_page=100";

    let fx = Fixture::with_credentials("private-token", TOKEN.to_owned());
    let target = CiTarget::gitlab("acme/widgets", SHA, "*", "main").unwrap();
    let job = ensure_ci_watch(
        &fx.store,
        &fx.checkout_id,
        &target,
        &CiWatchOptions::default(),
    )
    .unwrap();
    let pipeline = |status| json!([{ "id": 9, "sha": SHA, "ref": "main", "source": "push", "status": status }]);
    let steps = |status| json!([{ "id": 91, "stage": "test", "name": "verify", "status": status }]);
    fx.provider.serve(PIPELINES, pipeline("running"));
    fx.provider.serve(PIPELINE_JOBS, steps("running"));

    let home = fx.home.path();
    let mut start = fx.command(&[
        "job",
        "watch",
        "start",
        "--poll-ms",
        "40",
        "--max-poll-ms",
        "500",
        "--idle-exit-ms",
        "500",
    ]);
    start
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .env("TEMP", home)
        .env("TMP", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_LEGACY_HOME", home.join("legacy"))
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .env(
            "HOTSHEET_TEST_SERVER_OWNER_PID",
            std::process::id().to_string(),
        )
        .env(
            "HOTSHEET_GITLAB_API_URL",
            format!("{}/api/v4", fx.provider.url),
        )
        .env("GITLAB_TOKEN", TOKEN)
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("job-gitlab-watch-%p-%m.profraw")),
        );
    for key in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(key) {
            start.env(key, value);
        }
    }
    let output = start.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let running = fx.until_job(&job.id, "the GitLab pipeline and step to run", |job| {
        job.status == Status::Running && job.steps.len() == 1
    });
    assert_eq!(running.latest["run_id"], "9");
    assert_eq!(running.steps[0].label, "test: verify");
    assert_eq!(running.steps[0].status, StepStatus::Active);

    // The second conditional round starts after the first pair has reached the monitor.
    fx.provider
        .until_responses("two GitLab conditional read rounds", |responses| {
            [PIPELINES, PIPELINE_JOBS].into_iter().all(|route| {
                responses
                    .iter()
                    .filter(|seen| seen.path == route && seen.status == 304)
                    .count()
                    >= 2
            })
        });
    let cached = fx.store.get(&fx.checkout_id, &job.id).unwrap();
    assert_eq!(cached.status, Status::Running);
    assert_eq!(cached.steps, running.steps);
    assert!(matches!(
        gate_state(&fx.store, &fx.checkout_id, &target)
            .unwrap()
            .state,
        GateState::Pending
    ));

    fx.provider.serve(PIPELINE_JOBS, steps("success"));
    fx.provider.serve(PIPELINES, pipeline("success"));
    let completed = fx.until_job(&job.id, "the GitLab pipeline to turn green", |job| {
        job.status == Status::Succeeded
    });
    assert_eq!(completed.steps[0].status, StepStatus::Succeeded);
    assert!(matches!(
        gate_state(&fx.store, &fx.checkout_id, &target).unwrap().state,
        GateState::Green { run } if run.id == 9 && run.head_sha == SHA
    ));
    assert!(fx.provider.seen().iter().all(|seen| {
        seen.method == "GET" && [PIPELINES, PIPELINE_JOBS].contains(&seen.path.as_str())
    }));
}

#[test]
fn bad_targets_are_refused_with_next_steps_and_create_nothing() {
    let fx = Fixture::new();
    let checkout = fx.checkout.path().to_string_lossy().into_owned();
    let short = fx.cli(&[
        "job",
        "watch",
        "ci",
        "--commit",
        "abc123",
        "--repo",
        "acme/widgets",
        "--checkout",
        &checkout,
    ]);
    assert!(!short.status.success());
    assert!(String::from_utf8_lossy(&short.stderr).contains("full 40-character SHA"));

    // The temporary checkout has no `origin` remote to read a repository from.
    let no_repo = fx.cli(&[
        "job",
        "watch",
        "ci",
        "--commit",
        SHA,
        "--checkout",
        &checkout,
    ]);
    assert!(!no_repo.status.success());
    assert!(String::from_utf8_lossy(&no_repo.stderr).contains("--repo <owner>/<name>"));

    let bad_ticket = fx.cli(&[
        "job",
        "watch",
        "ci",
        "--commit",
        SHA,
        "--repo",
        "acme/widgets",
        "--checkout",
        &checkout,
        "--ticket",
        "no-colon",
    ]);
    assert!(!bad_ticket.status.success());
    assert!(String::from_utf8_lossy(&bad_ticket.stderr).contains("<connection_id>:<native_id>"));

    assert!(!fx.home.path().join("jobs").exists());
    assert!(fx.provider.seen().is_empty());
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn hs2_tf6azt_retry_restarts_monitor_and_preserves_the_judged_run_floor() {
    let fx = Fixture::new();
    fx.provider.run("completed", Some("failure"));
    fx.provider
        .serve(JOBS, json!({"total_count": 0, "jobs": []}));
    let first = fx.watch(&["--no-cancel", "--ticket", "synthetic:ticket"]);
    let id = first["job"]["id"].as_str().unwrap();
    let failed = fx.until_job(id, "failed verdict", |job| job.status == Status::Failed);
    fx.json(&["job", "watch", "stop"]);
    let checkout = fx.checkout.path().to_str().unwrap();
    let retried = fx.json(&["job", "retry", id, "--checkout", checkout]);
    let new_id = retried["id"].as_str().unwrap();
    assert_ne!(new_id, id);
    assert_eq!(retried["retry_of"], id);
    assert_eq!(retried["capabilities"]["cancel"], false);
    assert_eq!(retried["ticket"]["native_id"], "ticket");
    let waiting = fx.until_job(new_id, "old run ignored", |job| {
        job.status == Status::Waiting
    });
    let (_, floor) = CiTarget::parse(waiting.external.as_ref().unwrap()).unwrap();
    let floor = floor.unwrap();
    assert_eq!((floor.run_id, floor.attempt), (9, 1));
    assert_eq!(
        fx.json(&["job", "retry", id, "--checkout", checkout])["id"],
        new_id
    );
    assert!(
        !fx.cli(&["job", "retry", new_id, "--checkout", checkout])
            .status
            .success()
    );

    fx.provider.serve(
        RUNS,
        json!({"total_count": 1, "workflow_runs": [{
            "id": 9, "name": "CI", "head_branch": "main", "head_sha": SHA, "event": "push",
            "status": "completed", "conclusion": "success", "run_attempt": 2,
            "html_url": "https://github.example.test/acme/widgets/actions/runs/9",
            "created_at": "2026-11-01T10:09:00Z", "updated_at": "2026-11-01T10:10:30Z"
        }]}),
    );
    let green = fx.gate(&["--wait-seconds", "30"]);
    assert_eq!(green["state"], "green");
    assert_eq!(green["run"]["attempt"], 2);
    assert_eq!(fx.store.get(&fx.checkout_id, id).unwrap(), failed);
    assert!(
        !fx.cli(&["job", "retry", new_id, "--checkout", checkout])
            .status
            .success()
    );
    assert_eq!(
        fx.json(&["job", "retry", id, "--checkout", checkout])["id"],
        new_id
    );
    assert_eq!(fx.store.list(&fx.checkout_id).unwrap().jobs.len(), 2);
    assert!(
        fx.provider
            .seen()
            .iter()
            .all(|request| request.method == "GET")
    );
}
