//! Real separate-process batch integration (HS2-9G0M3V): collect, open, push once, CI
//! result, follow-ups, circuit breaker and recovery. Every pool here is a disposable,
//! independently initialized project, remote and ticket store.

#[allow(dead_code)] // HS2-9G0M3V: shared process fixture also provides unused waiter helpers.
#[path = "support/coordination.rs"]
mod support;

use std::fs;

use hotsheet_ticketing::git_connection_id;
use support::{Fixture, git};

fn output(f: &Fixture, args: &[&str]) -> std::process::Output {
    let args = f.coord(args);
    f.command(&args.iter().map(String::as_str).collect::<Vec<_>>())
        .output()
        .unwrap()
}

fn json(f: &Fixture, args: &[&str]) -> serde_json::Value {
    let out = output(f, args);
    assert!(
        out.status.success(),
        "CLI failed for {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn refused(f: &Fixture, args: &[&str], reason: &str) {
    let out = output(f, args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "expected refusal for {args:?}");
    assert!(stderr.contains(reason), "{stderr}");
}

const ID: [&str; 4] = ["--id", "integrator", "--session", "integrator-session"];

fn with_id<'a>(command: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    [&[command][..], &ID[..], extra].concat()
}

/// A reviewed code handoff by its own worker: a commit on a worker branch that changes
/// `path`, assigned, claimed, released and handed off.
fn handoff(
    f: &Fixture,
    worker: &str,
    operation: &str,
    path: &str,
) -> (hotsheet_model::Ticket, String) {
    handoff_of(f, f.ticket(), worker, operation, path)
}

/// [`handoff`] of a ticket the caller created, for example one with a dependency.
fn handoff_of(
    f: &Fixture,
    ticket: hotsheet_model::Ticket,
    worker: &str,
    operation: &str,
    path: &str,
) -> (hotsheet_model::Ticket, String) {
    let base = git(&f.project, &["rev-parse", "main"]);
    let worktree = f.root.path().join(format!("worktree-{worker}"));
    git(
        &f.project,
        &[
            "worktree",
            "add",
            "-qb",
            &format!("work-{worker}"),
            worktree.to_str().unwrap(),
            &base,
        ],
    );
    fs::write(worktree.join(path), format!("{operation}\n")).unwrap();
    git(&worktree, &["add", path]);
    git(
        &worktree,
        &[
            "commit",
            "-qm",
            &format!("{} synthetic change", ticket.slug),
        ],
    );
    let commit = git(&worktree, &["rev-parse", "HEAD"]);
    json(
        f,
        &[
            "register",
            "--role",
            "worker",
            "--id",
            worker,
            "--session",
            "worker-session",
        ],
    );
    json(
        f,
        &with_id(
            "assign",
            &[
                "--worker",
                worker,
                "--worker-session",
                "worker-session",
                "--operation",
                operation,
                "--connection",
                &git_connection_id(&f.store),
                "--native-id",
                &ticket.id.to_string(),
                "--slug",
                &ticket.slug,
                "--base",
                &base,
            ],
        ),
    );
    f.cli(&["claim", &ticket.slug, "--worker", worker, "--eta", "10m"]);
    let worker_args = [
        "--id",
        worker,
        "--session",
        "worker-session",
        "--assignment",
        operation,
    ];
    json(
        f,
        &[&["worker"][..], &worker_args, &["--phase", "accepted"]].concat(),
    );
    f.cli(&["release", &ticket.slug, "--worker", worker]);
    f.cli(&[
        "edit",
        &ticket.slug,
        "--note",
        &format!("## Integration handoff\nVerified synthetic commit {commit}"),
    ]);
    json(
        f,
        &[
            &["worker"][..],
            &worker_args,
            &["--phase", "handoff", "--commit", &commit],
        ]
        .concat(),
    );
    (ticket, commit)
}

fn batch_fixture(max_red_batches: &str) -> Fixture {
    let f = Fixture::new();
    let remote = f.root.path().join("remote.git");
    git(
        &f.project,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        &f.project,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&f.project, &["push", "-q", "-u", "origin", "main"]);
    let report = json(
        &f,
        &[
            "strategy-allow",
            "--strategy",
            "batch",
            "--reason",
            "maintainer-approved throughput",
            "--max-red-batches",
            max_red_batches,
        ],
    );
    assert_eq!(
        report["policy"]["allowed"][0]["circuit_breaker"],
        serde_json::json!({"max_red_batches": max_red_batches.parse::<u32>().unwrap(), "max_red_minutes": 120})
    );
    json(
        &f,
        &with_id(
            "register",
            &[
                "--role",
                "integrator",
                "--strategy",
                "batch",
                "--all-participants-upgraded",
                "--lease-seconds",
                "3600",
            ],
        ),
    );
    f
}

#[test]
fn hs2_9g0m3v_batch_flow_collects_pushes_once_and_gates_red_completion_on_follow_ups() {
    let f = batch_fixture("1");
    let (first, first_sha) = handoff(&f, "worker-1", "op-1", "first.txt");
    let (second, second_sha) = handoff(&f, "worker-2", "op-2", "second.txt");
    let (_third, _) = handoff(&f, "worker-3", "op-3", "first.txt");
    // The second ticket is more urgent, so it integrates first.
    f.cli(&["edit", &second.slug, "--priority", "high"]);
    let plan = json(&f, &["batch-plan"]);
    let selected: Vec<&str> = plan["selected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["assignment"].as_str().unwrap())
        .collect();
    assert_eq!(selected, ["op-2", "op-1"]);
    assert_eq!(plan["deferred"][0]["assignment"], "op-3");
    assert!(
        plan["deferred"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("overlap")
    );
    // Opening the conflicting pair is refused; the planned pair opens atomically.
    refused(
        &f,
        &with_id(
            "batch-open",
            &[
                "--batch",
                "batch-1",
                "--assignment",
                "op-1",
                "--assignment",
                "op-3",
            ],
        ),
        "overlapping paths",
    );
    let opened = json(
        &f,
        &with_id(
            "batch-open",
            &[
                "--batch",
                "batch-1",
                "--assignment",
                "op-2",
                "--assignment",
                "op-1",
            ],
        ),
    );
    assert_eq!(opened["state"], "integrating");
    assert_eq!(opened["tickets"][1]["source_commit"], first_sha.as_str());
    assert_eq!(
        opened["tickets"][1]["paths"],
        serde_json::json!(["first.txt"])
    );
    // Integrate both onto main in batch order and push once.
    git(&f.project, &["cherry-pick", &second_sha]);
    git(&f.project, &["cherry-pick", &first_sha]);
    let main = git(&f.project, &["rev-parse", "HEAD"]);
    let second_shipping = git(&f.project, &["rev-parse", "HEAD~1"]);
    let push = [
        "--batch",
        "batch-1",
        "--main-commit",
        &main,
        "--shipping",
        &format!("op-1={main}"),
        "--shipping",
        &format!("op-2={second_shipping}"),
        "--smoke-check",
        "cargo lint",
    ];
    refused(&f, &with_id("batch-pushed", &push), "upstream");
    git(&f.project, &["push", "-q", "origin", "main"]);
    refused(
        &f,
        &with_id(
            "batch-pushed",
            &[
                "--batch",
                "batch-1",
                "--main-commit",
                &main,
                "--shipping",
                &format!("op-1={first_sha}"),
                "--shipping",
                &format!("op-2={second_shipping}"),
                "--smoke-check",
                "cargo lint",
            ],
        ),
        "not contained in the batch main commit",
    );
    let pushed = json(&f, &with_id("batch-pushed", &push));
    assert_eq!(pushed["state"], "ci");
    assert_eq!(pushed["main_commit"], main.as_str());
    let status = f.run(&["status"]);
    assert_eq!(
        status.state.assignments["op-1"].phase,
        hotsheet_cli::coordination::Phase::Ci
    );
    let batches = status.batches.unwrap();
    assert_eq!(batches.active[0].id, "batch-1");
    // Red CI trips the one-batch breaker and names the fallback.
    let red = json(
        &f,
        &with_id(
            "batch-result",
            &[
                "--batch",
                "batch-1",
                "--run",
                "77",
                "--conclusion",
                "failure",
            ],
        ),
    );
    assert!(
        red["notify"]
            .as_str()
            .unwrap()
            .contains("fell back to serial")
    );
    refused(
        &f,
        &with_id("mark", &["--assignment", "op-1", "--phase", "done"]),
        "record a follow-up for each failure",
    );
    // Follow-ups must exist in the store, then unblock completion.
    let attribution = f.root.path().join("attribution.json");
    fs::write(
        &attribution,
        r#"{"filed":[{"key":"k-missing","kind":"failure","slug":"HS-999","links":[]}]}"#,
    )
    .unwrap();
    refused(
        &f,
        &with_id(
            "batch-follow-ups",
            &[
                "--batch",
                "batch-1",
                "--attribution-file",
                attribution.to_str().unwrap(),
            ],
        ),
        "not in the selected ticket store",
    );
    let bug = f.ticket();
    fs::write(
        &attribution,
        format!(
            r#"{{"filed":[{{"key":"k-1","kind":"failure","slug":"{}","links":["{}"]}},{{"key":"k-flaky","kind":"flaky","slug":"{}","links":[]}}]}}"#,
            bug.slug, first.slug, bug.slug
        ),
    )
    .unwrap();
    let recorded = json(
        &f,
        &with_id(
            "batch-follow-ups",
            &[
                "--batch",
                "batch-1",
                "--attribution-file",
                attribution.to_str().unwrap(),
            ],
        ),
    );
    assert_eq!(recorded["failures"].as_array().unwrap().len(), 1);
    assert_eq!(
        recorded["failures"][0]["follow_up_ticket"]["native_id"],
        bug.id.to_string().as_str()
    );
    for operation in ["op-1", "op-2"] {
        f.run(&with_id(
            "mark",
            &["--assignment", operation, "--phase", "done"],
        ));
    }
    // The tripped breaker refuses the next batch and reports serial in status.
    refused(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-2", "--assignment", "op-3"],
        ),
        "circuit breaker is tripped",
    );
    let status = f.run(&["status"]);
    assert_eq!(
        status.batches.unwrap().effective_strategy,
        hotsheet_cli::coordination::IntegrationStrategy::Serial
    );
    // A green run must contain the last red push before the breaker clears.
    refused(
        &f,
        &with_id(
            "batch-recover",
            &[
                "--run",
                "78",
                "--main-commit",
                &git(&f.project, &["rev-parse", "HEAD~2"]),
            ],
        ),
        "does not contain the last red batch push",
    );
    let recovered = json(
        &f,
        &with_id("batch-recover", &["--run", "78", "--main-commit", &main]),
    );
    assert!(recovered.get("tripped").is_none());
    let ledger = json(&f, &["batch-status"]);
    assert_eq!(ledger["version"], 1);
    assert_eq!(ledger["batches"]["batch-1"]["state"], "red");
    assert_eq!(
        ledger["batches"]["batch-1"]["smoke_checks"],
        serde_json::json!(["cargo lint"])
    );
    let opened = json(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-2", "--assignment", "op-3"],
        ),
    );
    assert_eq!(opened["state"], "integrating");
}

#[test]
fn hs2_9g0m3v_smoke_failure_abort_and_serial_sessions_never_batch() {
    let f = batch_fixture("2");
    handoff(&f, "worker-1", "op-1", "first.txt");
    json(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-1", "--assignment", "op-1"],
        ),
    );
    let aborted = json(
        &f,
        &with_id(
            "batch-abort",
            &[
                "--batch",
                "batch-1",
                "--reason",
                "smoke gate failed: cargo lint",
            ],
        ),
    );
    assert_eq!(aborted["state"], "aborted");
    assert!(aborted.get("main_commit").is_none());
    let status = f.run(&["status"]);
    assert_eq!(
        status.state.assignments["op-1"].phase,
        hotsheet_cli::coordination::Phase::Handoff
    );
    // A serial generation of the same integrator cannot open a batch.
    json(
        &f,
        &[
            "leave",
            "--role",
            "integrator",
            "--id",
            "integrator",
            "--session",
            "integrator-session",
        ],
    );
    json(
        &f,
        &[
            "register",
            "--role",
            "integrator",
            "--id",
            "integrator",
            "--session",
            "serial-session",
            "--strategy",
            "serial",
        ],
    );
    refused(
        &f,
        &[
            "batch-open",
            "--id",
            "integrator",
            "--session",
            "serial-session",
            "--batch",
            "batch-2",
            "--assignment",
            "op-1",
        ],
        "this session runs serial",
    );
    let capabilities = json(&f, &["capabilities"]);
    // HS2-GT57BQ: ledger version two adds staged batches.
    // HS2-RCKZSE: version four adds release train departures.
    assert_eq!(capabilities["integration_batches"], 4);
    let strategies = json(&f, &["strategies"]);
    let batch = strategies["registry"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "batch")
        .unwrap()
        .clone();
    assert_eq!(batch["implemented"], true);
}

/// A ci-staged pool (HS2-GT57BQ): a bare remote, the strategy allowed with an explicit
/// staging branch, and a live ci-staged integrator.
fn staged_fixture() -> Fixture {
    let f = Fixture::new();
    let remote = f.root.path().join("remote.git");
    git(
        &f.project,
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        &f.project,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&f.project, &["push", "-q", "-u", "origin", "main"]);
    let report = json(
        &f,
        &[
            "strategy-allow",
            "--strategy",
            "ci-staged",
            "--reason",
            "keep main green",
            "--staging-branch",
            "integration",
        ],
    );
    assert_eq!(
        report["policy"]["allowed"][0]["staging_branch"],
        "integration"
    );
    refused(
        &f,
        &[
            "strategy-allow",
            "--strategy",
            "ci-staged",
            "--reason",
            "x",
            "--staging-branch",
            "main",
        ],
        "must not be main",
    );
    json(
        &f,
        &with_id(
            "register",
            &[
                "--role",
                "integrator",
                "--strategy",
                "ci-staged",
                "--all-participants-upgraded",
                "--lease-seconds",
                "3600",
            ],
        ),
    );
    f
}

fn stage_args<'a>(batch: &'a str, staged: &'a str, shipping: &'a str) -> Vec<&'a str> {
    vec![
        "--batch",
        batch,
        "--staged-commit",
        staged,
        "--shipping",
        shipping,
        "--smoke-check",
        "cargo lint",
    ]
}

#[test]
fn hs2_gt57bq_staged_flow_stacks_promotes_exact_green_sha_and_keeps_main_on_red() {
    let f = staged_fixture();
    let main = git(&f.project, &["rev-parse", "main"]);
    let (_first, first_sha) = handoff(&f, "worker-1", "op-1", "first.txt");
    let (_second, second_sha) = handoff(&f, "worker-2", "op-2", "second.txt");
    let (third, third_sha) = handoff(&f, "worker-3", "op-3", "third.txt");
    let opened = json(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-1", "--assignment", "op-1"],
        ),
    );
    assert_eq!(opened["staging"]["branch"], "integration");
    assert_eq!(opened["staging"]["base_commit"], main.as_str());
    // Build the integration branch from origin/main and stage it.
    git(&f.project, &["switch", "-qc", "integration", "origin/main"]);
    git(&f.project, &["cherry-pick", &first_sha]);
    let staged_1 = git(&f.project, &["rev-parse", "HEAD"]);
    let shipping_1 = format!("op-1={staged_1}");
    refused(
        &f,
        &with_id(
            "batch-staged",
            &stage_args("batch-1", &staged_1, &shipping_1),
        ),
        "fetch origin first",
    );
    git(&f.project, &["push", "-q", "origin", "integration"]);
    // A staged batch never records a main push.
    refused(
        &f,
        &with_id(
            "batch-pushed",
            &[
                "--batch",
                "batch-1",
                "--main-commit",
                &staged_1,
                "--shipping",
                &shipping_1,
                "--smoke-check",
                "cargo lint",
            ],
        ),
        "",
    );
    let staged = json(
        &f,
        &with_id(
            "batch-staged",
            &stage_args("batch-1", &staged_1, &shipping_1),
        ),
    );
    assert_eq!(staged["state"], "ci");
    assert_eq!(staged["staging"]["staged_commit"], staged_1.as_str());
    assert_eq!(git(&f.project, &["rev-parse", "origin/main"]), main);
    // Stack the next batch on the staged tip while the first is in CI.
    let stacked = json(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-2", "--assignment", "op-2"],
        ),
    );
    assert_eq!(stacked["staging"]["parent"], "batch-1");
    assert_eq!(stacked["staging"]["base_commit"], staged_1.as_str());
    git(&f.project, &["cherry-pick", &second_sha]);
    let staged_2 = git(&f.project, &["rev-parse", "HEAD"]);
    git(&f.project, &["push", "-q", "origin", "integration"]);
    let shipping_2 = format!("op-2={staged_2}");
    json(
        &f,
        &with_id(
            "batch-staged",
            &stage_args("batch-2", &staged_2, &shipping_2),
        ),
    );
    let ledger = json(&f, &["batch-status"]);
    assert_eq!(ledger["version"], 2);
    assert_eq!(
        ledger["staging"]["in_ci"],
        serde_json::json!(["batch-1", "batch-2"])
    );
    assert_eq!(ledger["staging"]["tip"], staged_2.as_str());
    assert_eq!(
        ledger["staging"]["waiting_tickets"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let snapshot = f.run(&["status"]);
    assert_eq!(
        snapshot
            .batches
            .unwrap()
            .staging
            .unwrap()
            .tip_batch
            .as_deref(),
        Some("batch-2")
    );
    // Green on the tip implies its parent; promotion needs main to equal the exact SHA.
    let green = json(
        &f,
        &with_id(
            "batch-result",
            &[
                "--batch",
                "batch-2",
                "--run",
                "91",
                "--conclusion",
                "success",
            ],
        ),
    );
    assert_eq!(green["batch"]["state"], "green");
    let promote = ["--batch", "batch-2", "--main-commit", &staged_2];
    refused(&f, &with_id("batch-promote", &promote), "push.sh --promote");
    refused(
        &f,
        &with_id("mark", &["--assignment", "op-1", "--phase", "done"]),
        "promoted",
    );
    git(
        &f.project,
        &[
            "push",
            "-q",
            "origin",
            &format!("{staged_2}:refs/heads/main"),
        ],
    );
    let promoted = json(&f, &with_id("batch-promote", &promote));
    assert_eq!(promoted["state"], "promoted");
    assert_eq!(promoted["main_commit"], staged_2.as_str());
    let ledger = json(&f, &["batch-status"]);
    assert_eq!(ledger["batches"]["batch-1"]["state"], "promoted");
    assert_eq!(
        ledger["batches"]["batch-1"]["staging"]["implied_by"],
        "batch-2"
    );
    for operation in ["op-1", "op-2"] {
        f.run(&with_id(
            "mark",
            &["--assignment", operation, "--phase", "done"],
        ));
    }
    // Red: main stays at the promoted SHA; the follow-up rule gates re-staging.
    json(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-3", "--assignment", "op-3"],
        ),
    );
    git(&f.project, &["cherry-pick", &third_sha]);
    let staged_3 = git(&f.project, &["rev-parse", "HEAD"]);
    git(&f.project, &["push", "-q", "origin", "integration"]);
    let shipping_3 = format!("op-3={staged_3}");
    json(
        &f,
        &with_id(
            "batch-staged",
            &stage_args("batch-3", &staged_3, &shipping_3),
        ),
    );
    let red = json(
        &f,
        &with_id(
            "batch-result",
            &[
                "--batch",
                "batch-3",
                "--run",
                "92",
                "--conclusion",
                "failure",
            ],
        ),
    );
    assert_eq!(red["batch"]["state"], "red");
    assert!(red["breaker"].get("last_red_main").is_none());
    git(&f.project, &["fetch", "-q", "origin"]);
    assert_eq!(git(&f.project, &["rev-parse", "origin/main"]), staged_2);
    let restage = [
        "--batch",
        "batch-3",
        "--reason",
        "red run 92",
        "--hold",
        "op-3",
    ];
    refused(
        &f,
        &with_id("batch-restage", &restage),
        "follow-up for each failure",
    );
    let bug = f.ticket();
    json(
        &f,
        &with_id(
            "batch-follow-ups",
            &[
                "--batch",
                "batch-3",
                "--failure",
                &format!("k-92={}", bug.slug),
            ],
        ),
    );
    let restaged = json(&f, &with_id("batch-restage", &restage));
    assert_eq!(restaged["state"], "restaged");
    let plan = json(&f, &["batch-plan"]);
    assert_eq!(plan["deferred"][0]["slug"], third.slug.as_str());
    assert!(
        plan["deferred"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("held as a suspect")
    );
    refused(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-4", "--assignment", "op-3"],
        ),
        "held as a suspect",
    );
    // HS2-2N6CZ2: the integrator releases the misattributed hold with a recorded reason;
    // the suspect plans and opens again without a review return.
    let release = [
        "--batch",
        "batch-3",
        "--assignment",
        "op-3",
        "--reason",
        "the follow-up names another ticket",
    ];
    let released = json(&f, &with_id("batch-release-hold", &release));
    assert_eq!(released["staging"]["held"][0], "op-3");
    assert_eq!(released["staging"]["released"][0]["assignment"], "op-3");
    assert_eq!(
        released["staging"]["released"][0]["reason"],
        "the follow-up names another ticket"
    );
    assert_eq!(json(&f, &with_id("batch-release-hold", &release)), released);
    assert!(
        json(&f, &["batch-status"])["staging"]["held"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let plan = json(&f, &["batch-plan"]);
    assert!(plan["deferred"].as_array().unwrap().is_empty(), "{plan}");
    let opened = json(
        &f,
        &with_id(
            "batch-open",
            &["--batch", "batch-4", "--assignment", "op-3"],
        ),
    );
    assert_eq!(opened["tickets"][0]["assignment"], "op-3");
}

#[test]
fn hs2_0bj1a3_headless_status_uses_shared_goal_without_opening_a_batch() {
    let f = staged_fixture();
    json(
        &f,
        &[
            "development-strategy-set",
            "--preset",
            "steady-main",
            "--green-main-goal-minutes",
            "90",
        ],
    );
    let status = json(&f, &["batch-status"]);
    assert_eq!(status["cadence"]["goal_minutes"], 90);
    assert_eq!(
        status["cadence"]["last_green_main_at"],
        serde_json::Value::Null
    );
    assert_eq!(status["cadence"]["action"], "no_ready_work");
    assert!(status["batches"].as_object().unwrap().is_empty());
}

/// HS2-CK4S3F: a batch member is integrated, so provisional work passes the same
/// integration rule as `mark --phase integrating`: `batch-plan` defers parked work with
/// the rule's reason, `batch-open` refuses it, and a green base gate releases it.
#[test]
fn hs2_ck4s3f_batches_hold_back_provisional_work_its_rule_parks() {
    use hotsheet_model::{NoteKind, StartedPhase, Status, Timestamp, Ulid};
    use hotsheet_ticketing::{NewTicket, ops};
    let f = batch_fixture("2");
    let now = || Timestamp::from_datetime(time::OffsetDateTime::now_utc());
    let pushed = git(&f.project, &["rev-parse", "main"]);
    // A prerequisite pushed to main and waiting on CI.
    let prerequisite = f.ticket();
    let mut waiting = f.store.read_ticket(&prerequisite.id).unwrap();
    waiting.status = Status::Started;
    waiting.started_phase = Some(StartedPhase::FinalTesting);
    f.store.write_ticket(&waiting).unwrap();
    ops::add_note(
        &f.store,
        &prerequisite.id,
        Ulid::new(),
        now(),
        NoteKind::Regular,
        format!("Pushed; waiting on CI.\n\nCI gate commit: {pushed}\n"),
    )
    .unwrap();
    let dependent = ops::create(
        &f.store,
        Ulid::new(),
        "HS",
        now(),
        NewTicket {
            title: "synthetic provisional dependent".into(),
            up_next: true,
            blocked_by: vec![prerequisite.id],
            ..NewTicket::default()
        },
    )
    .unwrap();
    json(
        &f,
        &[
            "speculation-policy",
            "--enable",
            "--integration",
            "parked",
            "--base-branch",
            "main",
        ],
    );
    let (parked, _) = handoff_of(&f, dependent, "worker-1", "op-parked", "parked.txt");
    let (plain, _) = handoff(&f, "worker-2", "op-plain", "plain.txt");
    let status = json(&f, &["speculation-status"]);
    assert_eq!(status["status"]["records"][0]["assignment"], "op-parked");
    let plan = json(&f, &["batch-plan"]);
    assert_eq!(plan["selected"][0]["slug"], plain.slug.as_str());
    assert_eq!(plan["selected"].as_array().unwrap().len(), 1);
    assert_eq!(plan["deferred"][0]["slug"], parked.slug.as_str());
    assert!(
        plan["deferred"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("stays parked"),
        "{plan}"
    );
    refused(
        &f,
        &with_id(
            "batch-open",
            &[
                "--batch",
                "batch-1",
                "--assignment",
                "op-plain",
                "--assignment",
                "op-parked",
            ],
        ),
        "stays parked",
    );
    // Nothing moved: both are still ready handoffs.
    let state = json(&f, &["status"]);
    assert_eq!(
        state["state"]["assignments"]["op-plain"]["phase"],
        "handoff"
    );
    assert_eq!(
        state["state"]["assignments"]["op-parked"]["phase"],
        "handoff"
    );
    // The base gate turns green: the parked work joins a batch.
    json(
        &f,
        &[
            "speculation-result",
            "--gate-commit",
            &pushed,
            "--result",
            "green",
        ],
    );
    let plan = json(&f, &["batch-plan"]);
    assert_eq!(plan["selected"].as_array().unwrap().len(), 2, "{plan}");
}

/// HS2-0H90R3: a dependent whose prerequisite is handed off under a pending assignment can be
/// assigned from a base that contains that handoff commit (the same worker continuing, or the
/// next ticket of a batch in order). A base without it, or a dependency that is not handed
/// off, is still refused and named.
#[test]
fn hs2_0h90r3_a_dependent_stacks_on_its_prerequisites_handed_off_commit() {
    use hotsheet_model::{Ticket, Timestamp, Ulid};
    use hotsheet_ticketing::{NewTicket, ops};
    let f = batch_fixture("2");
    let now = || Timestamp::from_datetime(time::OffsetDateTime::now_utc());
    let main = git(&f.project, &["rev-parse", "main"]);
    let (prerequisite, commit) = handoff(&f, "worker-1", "op-pre", "pre.txt");
    let depending_on = |blocked_by: Vec<Ulid>| {
        ops::create(
            &f.store,
            Ulid::new(),
            "HS",
            now(),
            NewTicket {
                title: "synthetic dependent".into(),
                up_next: true,
                blocked_by,
                ..NewTicket::default()
            },
        )
        .unwrap()
    };
    let dependent = depending_on(vec![prerequisite.id]);
    let outside = f.ticket();
    let both = depending_on(vec![prerequisite.id, outside.id]);
    let connection = git_connection_id(&f.store);
    let assign = |worker: &str, operation: &str, ticket: &Ticket, base: &str| -> Vec<String> {
        with_id(
            "assign",
            &[
                "--worker",
                worker,
                "--worker-session",
                "worker-session",
                "--operation",
                operation,
                "--connection",
                &connection,
                "--native-id",
                &ticket.id.to_string(),
                "--slug",
                &ticket.slug,
                "--base",
                base,
            ],
        )
        .into_iter()
        .map(str::to_owned)
        .collect()
    };
    fn strs(args: &[String]) -> Vec<&str> {
        args.iter().map(String::as_str).collect()
    }

    // From main the prerequisite's work is missing: refused, with the stacking option named.
    let from_main = assign("worker-1", "op-dep-main", &dependent, &main);
    refused(
        &f,
        &strs(&from_main),
        &format!(
            "ticket {} depends on {} ({}, ",
            dependent.slug, prerequisite.slug, prerequisite.id
        ),
    );
    refused(
        &f,
        &strs(&from_main),
        "start from a base that contains their handed-off commit",
    );
    // A dependency that is not handed off is still refused, and only it is named.
    json(
        &f,
        &[
            "register",
            "--role",
            "worker",
            "--id",
            "worker-2",
            "--session",
            "worker-session",
        ],
    );
    let out = output(&f, &strs(&assign("worker-2", "op-both", &both, &commit)));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        stderr.contains(&format!("depends on {} (", outside.slug))
            && !stderr.contains(&format!("{} (", prerequisite.slug)),
        "{stderr}"
    );
    // The same worker continues from its own handoff commit: assigned.
    json(
        &f,
        &strs(&assign("worker-1", "op-dep", &dependent, &commit)),
    );
    let status = json(&f, &["status"]);
    let stacked = &status["state"]["assignments"]["op-dep"];
    assert_eq!(stacked["base"], commit.as_str(), "{status}");
    assert_eq!(stacked["slug"], dependent.slug.as_str());
    assert_eq!(stacked["worker"], "worker-1");
    assert!(status["state"]["assignments"].get("op-dep-main").is_none());
    assert!(status["state"]["assignments"].get("op-both").is_none());
}

/// HS2-RCKZSE: a command-only release train headlessly. The custom strategy is written at
/// version three, the status reports the pending train, a departure is recorded once in a
/// version-four ledger, and a project without a train reports none.
#[test]
fn hs2_rckzse_headless_train_status_and_depart() {
    let f = staged_fixture();
    assert_eq!(
        json(&f, &["train-status"])["release_train"],
        serde_json::Value::Null
    );
    refused(&f, &["train-depart"], "no release train");
    fs::create_dir_all(f.project.join(".github/workflows")).unwrap();
    fs::write(
        f.project.join(".github/workflows/ci.yml"),
        "name: CI\non: push\n",
    )
    .unwrap();
    let definition = f.root.path().join("nightly.json");
    fs::write(
        &definition,
        serde_json::json!({
            "integration": "ci-staged",
            "local_gate": "targeted",
            "minimum_tier": "T1",
            "test_plan_timing": "before-work",
            "ci_gate": "CI",
            "staging_branch": "integration",
            "red_ci_recovery": "fallback-to-serial",
            "release_train": {}
        })
        .to_string(),
    )
    .unwrap();
    let report = json(
        &f,
        &[
            "development-custom-set",
            "--name",
            "nightly",
            "--file",
            definition.to_str().unwrap(),
            "--select-default",
        ],
    );
    assert_eq!(report["policy"]["version"], 3);
    assert_eq!(report["effective"]["preset"], "nightly");

    let status = json(&f, &["train-status"])["release_train"].clone();
    assert_eq!(status["scheduled"], false);
    assert_eq!(status["open_departure"], serde_json::Value::Null);
    assert_eq!(status["pending_tickets"], serde_json::json!([]));
    assert_eq!(json(&f, &["batch-status"])["train"]["scheduled"], false);

    let departure = json(
        &f,
        &[
            "train-depart",
            "--requested-by",
            "maintainer",
            "--reason",
            "ship it",
        ],
    );
    assert_eq!(departure["source"], "command");
    assert_eq!(json(&f, &["train-depart"])["id"], departure["id"]);
    let status = json(&f, &["train-status"])["release_train"].clone();
    assert_eq!(status["open_departure"]["id"], departure["id"]);
    assert_eq!(status["blocked"], "no_staged_work");
    let ledger = json(&f, &["batch-status"]);
    assert_eq!(ledger["version"], 4);
    assert_eq!(ledger["train_departures"][0]["reason"], "ship it");
}

/// HS2-H1CBM8: a handoff naming a completion operation is refused unless the ticket
/// remote holds that admission, and the refusal records nothing, so the same worker can
/// still hand off plainly.
#[test]
fn hs2_h1cbm8_an_unadmitted_completion_operation_is_refused_before_the_pool_changes() {
    let f = batch_fixture("2");
    let ticket = f.ticket();
    let base = git(&f.project, &["rev-parse", "main"]);
    fs::write(f.project.join("admitted.txt"), "synthetic\n").unwrap();
    git(&f.project, &["add", "admitted.txt"]);
    git(&f.project, &["commit", "-qm", "synthetic admitted change"]);
    let commit = git(&f.project, &["rev-parse", "HEAD"]);
    git(&f.project, &["reset", "-q", "--hard", &base]);
    json(
        &f,
        &[
            "register",
            "--role",
            "worker",
            "--id",
            "worker-a",
            "--session",
            "worker-session",
        ],
    );
    json(
        &f,
        &with_id(
            "assign",
            &[
                "--worker",
                "worker-a",
                "--worker-session",
                "worker-session",
                "--operation",
                "op-admitted",
                "--connection",
                &git_connection_id(&f.store),
                "--native-id",
                &ticket.id.to_string(),
                "--slug",
                &ticket.slug,
                "--base",
                &base,
            ],
        ),
    );
    f.cli(&[
        "claim",
        &ticket.slug,
        "--worker",
        "worker-a",
        "--eta",
        "10m",
    ]);
    let worker = [
        "--id",
        "worker-a",
        "--session",
        "worker-session",
        "--assignment",
        "op-admitted",
    ];
    json(
        &f,
        &[&["worker"][..], &worker, &["--phase", "accepted"]].concat(),
    );
    f.cli(&["release", &ticket.slug, "--worker", "worker-a"]);
    f.cli(&[
        "edit",
        &ticket.slug,
        "--note",
        &format!("## Integration handoff\nVerified synthetic commit {commit}"),
    ]);
    let operation = hotsheet_model::Ulid::new().to_string();
    refused(
        &f,
        &[
            &["worker"][..],
            &worker,
            &[
                "--phase",
                "handoff",
                "--commit",
                &commit,
                "--completion-operation",
                &operation,
                "--all-participants-upgraded",
            ],
        ]
        .concat(),
        "registered as a checkout",
    );
    // The upgrade acknowledgement is only meaningful with an operation.
    refused(
        &f,
        &[
            &["worker"][..],
            &worker,
            &[
                "--phase",
                "handoff",
                "--commit",
                &commit,
                "--all-participants-upgraded",
            ],
        ]
        .concat(),
        "--completion-operation",
    );
    json(
        &f,
        &[
            &["worker"][..],
            &worker,
            &["--phase", "handoff", "--commit", &commit],
        ]
        .concat(),
    );
}

/// HS2-Z24GMK: `batch-replay --ledger` as a separate process on a pool with no batches.
/// An empty ledger replays nothing; corrupt, future and unreadable files are refused with
/// typed codes; a member whose receipt cannot be read through a registered checkout fails
/// the replay without installing anything; a legacy member's ledger is installed once and
/// a repeat reports it unchanged.
#[test]
fn hs2_z24gmk_headless_batch_replay_installs_a_carried_ledger_once() {
    let f = batch_fixture("3");
    let dir = f.root.path().join("carried");
    fs::create_dir(&dir).unwrap();
    let replay = |name: &str, body: &str| {
        let file = dir.join(name);
        fs::write(&file, body).unwrap();
        with_id("batch-replay", &["--ledger", file.to_str().unwrap()])
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    fn run(args: &[String]) -> Vec<&str> {
        args.iter().map(String::as_str).collect()
    }

    let empty = json(&f, &run(&replay("empty.json", r#"{"version":1}"#)));
    assert_eq!(empty["ledger"], "empty");
    assert_eq!(empty["members"], serde_json::json!([]));
    for (name, body, code) in [
        ("corrupt.json", "not json", "corrupt:"),
        ("future.json", r#"{"version":99}"#, "unsupported_version:"),
    ] {
        refused(&f, &run(&replay(name, body)), code);
    }
    refused(
        &f,
        &with_id("batch-replay", &["--ledger", "/nonexistent/batches.json"]),
        "cannot read the carried ledger",
    );

    let sha = "a".repeat(40);
    let manifest = |operation: Option<&str>| {
        let mut member = serde_json::json!({
            "assignment": "op-carried",
            "ticket": {"connection_id": "unregistered", "native_id": "01KCCCCCCCCCCCCCCCCCCCCCCC"},
            "slug": "HS2-CARRIED",
            "source_commit": sha,
            "paths": ["src/carried.rs"],
            "shipping_commits": [sha],
        });
        if let Some(operation) = operation {
            member["completion_operation"] = operation.into();
        }
        serde_json::json!({
            "version": if operation.is_some() { 3 } else { 1 },
            "batches": {"b1": {
                "id": "b1", "integrator": "integrator", "generation": "integrator-session",
                "state": "green", "opened_at": 1, "main_commit": sha, "run": "run-1",
                "tickets": [member],
            }},
        })
        .to_string()
    };
    let out = output(
        &f,
        &run(&replay(
            "admitted.json",
            &manifest(Some("01KDDDDDDDDDDDDDDDDDDDDDDD")),
        )),
    );
    assert!(!out.status.success(), "an unverifiable receipt must fail");
    assert_eq!(
        json(&f, &["batch-status"])["batches"],
        serde_json::json!({})
    );

    let legacy = replay("legacy.json", &manifest(None));
    let installed = json(&f, &run(&legacy));
    assert_eq!(installed["ledger"], "installed");
    assert_eq!(installed["members"][0]["state"], "legacy");
    assert_eq!(
        installed["members"][0]["assignment_phase"],
        serde_json::Value::Null
    );
    let status = json(&f, &["batch-status"]);
    assert_eq!(status["batches"]["b1"]["state"], "green");
    let again = json(&f, &run(&legacy));
    assert_eq!(again["ledger"], "unchanged");
    assert_eq!(again["moved"], serde_json::json!([]));
}
