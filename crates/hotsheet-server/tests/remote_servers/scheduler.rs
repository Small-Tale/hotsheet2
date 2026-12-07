//! HS2-ECWG50: the scheduler through the owned CLI process, the authenticated routes
//! of a real server with its event-driven loop, and the stdio MCP tool on a live
//! service. Synthetic stores, tools and identities only.
use super::orchestration::api;
use super::*;
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{NewTicket, StoreMetadata, ops};

const TARGET: &str = "01ARZ3NDEKTSV4RRFFQ69G5FF2";
const NOW: &str = "2026-10-15T00:00:00Z";
/// A tool no machine has: a start for it is refused the same way everywhere, so the
/// answers do not depend on the machine the test runs on.
const TOOL: &str = "synthetic-tool";

fn ticket(store: &FsStore, title: &str) -> hotsheet_model::Ticket {
    ops::create(
        store,
        hotsheet_model::Ulid::new(),
        "TST",
        NOW.into(),
        NewTicket {
            title: title.into(),
            ..Default::default()
        },
    )
    .unwrap()
}
fn policy(automatic: bool, enabled: bool) -> Value {
    json!({
        "tools": [{"tool": TOOL, "max_sessions": 2}],
        "targets": [{"target_id": TARGET, "enabled": enabled,
            "actions": ["tickets_read", "gates_observe", "sessions_manage"],
            "tools": [{"tool": TOOL}], "max_sessions": 2}],
        "placement": {"automatic": automatic, "actor": "scheduler-1"}
    })
}
fn kinds(page: &Value) -> Vec<(String, String)> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["trigger"].as_str().unwrap().to_owned(),
                entry["kind"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The bare CLI, with no server running: plan, explain, tick and the decision log,
/// dry by default and applying only under an automatic policy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_ecwg50_cli_plans_explains_ticks_and_reads_the_decision_log() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let source = root.path().join("store");
    let store = FsStore::init_git(&source, &StoreMetadata::new("TST")).unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let owner = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![source.clone()])
        .unwrap();
    let connection = owner.sources[0].connection_id.clone();
    let orchestration = ticket(&store, "Coordinate the synthetic schedule");
    let work = ticket(&store, "Synthetic ready work");
    let store_arg = source.to_str().unwrap();
    let targets = [
        "-C",
        store_arg,
        "orchestration",
        "target",
        "--project",
        &owner.id,
    ];
    let inspected = cli_named(&home, &targets, &["inspect", &owner.id]);
    let added = cli_named(
        &home,
        &targets,
        &["add", "--target-id", TARGET, "--label", "Self"],
    );
    cli_named(
        &home,
        &targets,
        &[
            "bind",
            TARGET,
            "--expected-manifest-revision",
            added["revision"].as_str().unwrap(),
            "--expected-binding-revision",
            "0",
            "--destination",
            &inspected["destination"].to_string(),
        ],
    );
    let human = [
        "--actor-role",
        "human",
        "--actor-id",
        "maintainer",
        "-C",
        store_arg,
        "orchestration",
    ];
    let worker = [
        "--actor-role",
        "ai",
        "--actor-id",
        "scheduler-1",
        "-C",
        store_arg,
        "orchestration",
    ];
    // HS2-XHQ1EH: reading and observing need no rule.
    let scheduler = |arguments: &[&str]| {
        let mut all = vec!["scheduler"];
        all.extend_from_slice(arguments);
        all.extend_from_slice(&["--project", &owner.id]);
        cli_named(&home, &worker, &all)
    };
    let set_policy = |body: Value| {
        let file = root.path().join("policy.json");
        std::fs::write(&file, serde_json::to_vec(&body).unwrap()).unwrap();
        cli_named(
            &home,
            &human,
            &[
                "policy",
                "set",
                "--project",
                &owner.id,
                "--file",
                file.to_str().unwrap(),
            ],
        )
    };
    let step = cli_named(
        &home,
        &worker,
        &[
            "readiness",
            "define",
            "--ticket",
            &orchestration.slug,
            "--target",
            TARGET,
            "--connection",
            &connection,
            "--id",
            &work.slug,
            "--project",
            &owner.id,
        ],
    );
    assert_eq!(step["level"], "confirmed", "{step}");
    let step_id = step["step"]["step_id"].as_str().unwrap().to_owned();

    // No policy: nothing is scheduled, and nothing is logged.
    let plan = scheduler(&["plan"]);
    assert_eq!(plan["enabled"], false);
    assert_eq!(plan["placements"], json!([]));
    assert_eq!(scheduler(&["tick"])["logged"], 0);
    assert_eq!(scheduler(&["decisions"])["entries"], json!([]));

    // A policy that does not enable automatic placement: the plan ranks the work
    // and says why it is not placed. With no server on this machine its capacity is
    // unknown, and nothing is assumed in its place.
    let stored = set_policy(policy(false, true));
    assert_eq!(stored["policy"]["placement"]["automatic"], false);
    assert_eq!(stored["policy"]["placement"]["aging_minutes"], 60);
    let plan = scheduler(&["plan"]);
    assert_eq!(
        (&plan["enabled"], &plan["mode"]),
        (&json!(true), &json!("dry_run"))
    );
    assert_eq!(plan["ranking"][0]["step_id"], step_id);
    assert_eq!(plan["ranking"][0]["score"]["priority"], 2000);
    assert_eq!(plan["placements"], json!([]));
    assert_eq!(plan["unplaced"][0]["reason"], "machine_refused", "{plan}");
    assert_eq!(plan["unplaced"][0]["detail"], "capacity_unknown");
    // HS2-95SWQ4: a headless process has the executor too; it has nothing to list.
    assert_eq!(plan["inputs"]["executor"], "available");
    assert_eq!(plan["inputs"]["sessions"], 0);
    assert_eq!(
        scheduler(&["decisions"])["entries"],
        json!([]),
        "a plan logs nothing"
    );

    // Explain, by step and by the exact ticket.
    let by_step = scheduler(&["explain", &step_id]);
    assert_eq!(
        (
            &by_step["running"],
            &by_step["standing"],
            &by_step["reason"]
        ),
        (
            &json!(false),
            &json!("not_placed"),
            &json!("machine_refused")
        )
    );
    let canonical = work.id.to_string();
    let by_ticket = scheduler(&[
        "explain",
        "--target",
        TARGET,
        "--connection",
        &connection,
        "--id",
        &canonical,
    ]);
    assert_eq!(by_ticket["step_id"], step_id);
    assert_eq!(by_ticket["detail"], "capacity_unknown");
    let unplanned = scheduler(&[
        "explain",
        "--target",
        TARGET,
        "--connection",
        &connection,
        "--id",
        "no-such-ticket",
    ]);
    assert_eq!(unplanned["standing"], "not_planned");
    for bad in [
        vec!["scheduler", "explain", "--project", &owner.id],
        vec![
            "scheduler",
            "explain",
            &step_id,
            "--target",
            TARGET,
            "--project",
            &owner.id,
        ],
        vec![
            "scheduler",
            "decisions",
            "--limit",
            "0",
            "--project",
            &owner.id,
        ],
    ] {
        cli_failure(&home, &worker, &bad);
    }

    // A tick is a dry run that logs: one record for the pass, one per decision.
    let tick = scheduler(&["tick"]);
    assert_eq!(
        (&tick["mode"], &tick["logged"]),
        (&json!("dry_run"), &json!(2))
    );
    assert_eq!(tick["outcomes"], json!([]));
    let log = scheduler(&["decisions"]);
    assert_eq!(
        kinds(&log),
        [
            ("manual".into(), "tick".into()),
            ("manual".into(), "unplaced".into())
        ]
    );
    assert_eq!(log["entries"][0]["tick"]["automatic"], false);
    assert_eq!(log["entries"][0]["actor_id"], "scheduler-1");
    assert_eq!(log["entries"][1]["step_id"], step_id);
    assert_eq!(log["entries"][1]["reason"], "machine_refused");
    assert_eq!(log["entries"][1]["mode"], "dry_run");
    let cursor = log["cursor"].to_string();
    assert_eq!(
        scheduler(&["decisions", "--after", &cursor])["entries"],
        json!([])
    );
    assert_eq!(
        scheduler(&["decisions", "--limit", "1"])["more"],
        json!(true)
    );
    // HS2-77SRHC: the CLI reads the newest decision first and pages back from it.
    let newest = scheduler(&["decisions", "--newest", "--limit", "1"]);
    assert_eq!(newest["entries"][0]["kind"], "unplaced");
    assert_eq!(newest["more"], json!(true));
    let before = newest["cursor"].to_string();
    let earlier = scheduler(&["decisions", "--newest", "--before", &before]);
    assert_eq!(earlier["entries"][0]["kind"], "tick");
    assert_eq!(earlier["more"], json!(false));
    assert!(!home.join("orchestration-scheduler.json").exists());

    // Automatic placement: the pass is applied. The machine could not be read, so
    // nothing is started, and the target is left alone for a bounded time.
    set_policy(policy(true, true));
    let applied = scheduler(&["tick"]);
    assert_eq!(applied["mode"], "applied");
    assert_eq!(applied["outcomes"], json!([]));
    let backed_off = scheduler(&["plan"]);
    assert_eq!(backed_off["unplaced"][0]["reason"], "refusal_backoff");
    assert_eq!(backed_off["unplaced"][0]["detail"], "capacity_unknown");
    assert!(backed_off["retry_at_ms"].as_u64().unwrap() > 0);
    // An explicit dry run applies nothing whatever the policy says.
    assert_eq!(scheduler(&["tick", "--dry-run"])["mode"], "dry_run");

    // The policy disables the target: the reason changes with it.
    set_policy(policy(true, false));
    let denied = scheduler(&["explain", &step_id]);
    assert_eq!(
        (&denied["reason"], &denied["detail"]),
        (&json!("policy_denied"), &json!("policy_target_disabled"))
    );
}

/// One authenticated request with an owned path, so a closure can hand back its future.
async fn call(
    router: axum::Router,
    method: &'static str,
    path: String,
    body: Value,
) -> (StatusCode, Value) {
    api(router, method, &path, body, true).await
}

/// Waits, woken by the decision log itself changing, for a complete pass of one
/// trigger that read `work` pieces of work, and returns its records, the pass first.
async fn logged(
    router: axum::Router,
    base: &str,
    home: &std::path::Path,
    trigger: &str,
    work: u64,
) -> Vec<Value> {
    let directory = home.join("orchestration-scheduler-decisions");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let waiter = hotsheet_jobs::ChangeWaiter::starting(&[directory.as_path()]).unwrap();
    loop {
        let page = api(
            router.clone(),
            "POST",
            &format!("{base}/scheduler/decisions"),
            json!({"limit": 200}),
            true,
        )
        .await
        .1;
        let entries = page["entries"].as_array().unwrap();
        let pass = entries.iter().find(|entry| {
            entry["trigger"] == trigger && entry["kind"] == "tick" && entry["tick"]["work"] == work
        });
        if let Some(pass) = pass {
            let records: Vec<Value> = entries
                .iter()
                .filter(|entry| entry["tick_id"] == pass["tick_id"])
                .cloned()
                .collect();
            // A pass writes one record for itself and one per decision.
            let decided: u64 = ["starts", "keeps", "wind_downs", "unplaced"]
                .iter()
                .map(|key| pass["tick"][key].as_u64().unwrap())
                .sum();
            if records.len() as u64 == decided + 1 {
                return records;
            }
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!remaining.is_zero(), "no complete {trigger} pass: {page}");
        tokio::task::block_in_place(|| waiter.wait(remaining));
    }
}

/// The authenticated routes, the server's own loop for an automatic policy, and the
/// stdio MCP tool against the live service.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_ecwg50_server_routes_event_loop_and_stdio_mcp_share_the_scheduler() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("store");
    let host = state(&source, &home);
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![source.clone()])
        .unwrap();
    let connection = checkout.sources[0].connection_id.clone();
    let store = FsStore::open(&source).unwrap();
    let orchestration = ticket(&store, "Coordinate through the server");
    let first = ticket(&store, "Synthetic ready work");
    let second = ticket(&store, "Synthetic later work");
    let router = app(host.clone());
    let base = format!("/checkouts/{}/orchestration", checkout.id);
    let added = api(
        router.clone(),
        "POST",
        &format!("{base}/targets"),
        json!({"target_id":TARGET,"label":"Self","expected_revision":null}),
        true,
    )
    .await
    .1;
    let candidate = api(
        router.clone(),
        "POST",
        &format!("{base}/inspect"),
        json!({"destination":{"kind":"local","checkout_id":checkout.id}}),
        true,
    )
    .await
    .1;
    api(
        router.clone(),
        "PUT",
        &format!("{base}/targets/{TARGET}/binding"),
        json!({"target":{"owner_checkout_id":checkout.id,"target_id":TARGET},
            "expected_manifest_revision":added["revision"],"expected_binding_revision":0,
            "previous_destination":null,"destination":candidate["destination"]}),
        true,
    )
    .await;
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 3_600_000;
    super::orchestration::remember_rules(
        router.clone(),
        &format!("{base}/targets/{TARGET}"),
        json!({"actor_id":"scheduler-1","actions":["tickets_read","gates_observe"],
            "expires_at_ms":expires,"actor":{"role":"human","id":"maintainer"}}),
    )
    .await;
    // Every scheduler route needs the bearer.
    for operation in ["plan", "explain", "decisions", "tick"] {
        assert_eq!(
            api(
                router.clone(),
                "POST",
                &format!("{base}/scheduler/{operation}"),
                json!({}),
                false
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED,
            "{operation}"
        );
    }
    let actor = json!({"role":"ai","id":"scheduler-1"});
    let ticket_ref = json!({"native_id": orchestration.slug});
    let define = |native: String| {
        call(
            router.clone(),
            "POST",
            format!("{base}/readiness/define"),
            json!({"actor":actor,"ticket":ticket_ref,"target_id":TARGET,
                "connection_id":connection,"native_id":native}),
        )
    };
    let (status, step) = define(first.slug.clone()).await;
    assert_eq!(status, StatusCode::OK, "{step}");
    let step_id = step["step"]["step_id"].as_str().unwrap().to_owned();
    let send = |operation: &'static str, body: Value| {
        call(
            router.clone(),
            "POST",
            format!("{base}/scheduler/{operation}"),
            body,
        )
    };
    let put_policy = |body: Value, revision: Value| {
        call(
            router.clone(),
            "PUT",
            format!("{base}/policy"),
            json!({"expected_revision":revision,"policy":body,
                "actor":{"role":"human","id":"maintainer"}}),
        )
    };

    // No policy: the scheduler is off and says so.
    let (status, plan) = send("plan", json!({"actor":actor})).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["enabled"], false);

    // A policy without automatic placement: reads and a dry tick, and no loop.
    let (status, stored) = put_policy(policy(false, true), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    let (status, plan) = send("plan", json!({"actor":actor})).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["mode"], "dry_run");
    assert_eq!(plan["ranking"][0]["step_id"], step_id);
    // The server measured its own machine; no machine has the synthetic tool.
    assert_eq!(plan["inputs"]["targets_unavailable"], 0, "{plan}");
    assert_eq!(plan["unplaced"][0]["reason"], "no_tool_available", "{plan}");
    assert_eq!(plan["unplaced"][0]["detail"], "tool_not_installed");
    let (_, explained) = send("explain", json!({"actor":actor,"step_id":step_id})).await;
    assert_eq!(explained["standing"], "not_placed");
    assert_eq!(explained["reason"], "no_tool_available");
    let (status, tick) = send("tick", json!({"actor":actor})).await;
    assert_eq!(status, StatusCode::OK, "{tick}");
    assert_eq!(
        (&tick["mode"], &tick["logged"]),
        (&json!("dry_run"), &json!(2))
    );
    // Malformed bodies and an unknown operation are refused.
    for (operation, body, expected) in [
        ("plan", json!({"extra": true}), StatusCode::BAD_REQUEST),
        ("explain", json!({}), StatusCode::BAD_REQUEST),
        ("explain", json!({"step": step_id}), StatusCode::BAD_REQUEST),
        ("decisions", json!({"limit": 0}), StatusCode::BAD_REQUEST),
        ("tick", json!({"dry": true}), StatusCode::BAD_REQUEST),
        ("apply", json!({}), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(send(operation, body).await.0, expected, "{operation}");
    }
    let (_, log) = send("decisions", json!({})).await;
    assert_eq!(
        kinds(&log),
        [
            ("manual".into(), "tick".into()),
            ("manual".into(), "unplaced".into())
        ],
        "no loop ran: {log}"
    );

    // The policy enables automatic placement: the server starts the owner's loop,
    // whose first pass acts as the policy's actor.
    let (status, enabled) = put_policy(policy(true, true), stored["revision"].clone()).await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    let started = logged(router.clone(), &base, &home, "start", 1).await;
    assert_eq!(started[0]["mode"], "applied");
    assert_eq!(started[0]["actor_id"], "scheduler-1");
    assert_eq!(started[0]["tick"]["automatic"], true);
    assert_eq!(started[1]["kind"], "unplaced");
    assert_eq!(started[1]["step_id"], step_id);
    // More work becomes ready: the readiness event is what makes the loop plan again.
    let (status, later) = define(second.slug.clone()).await;
    assert_eq!(status, StatusCode::OK, "{later}");
    let event = logged(router.clone(), &base, &home, "event", 2).await;
    assert_eq!(
        event
            .iter()
            .filter(|entry| entry["kind"] == "unplaced")
            .count(),
        2,
        "{event:?}"
    );

    // The stdio MCP tool reads the same schedule and log from the live service.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let serving = host.clone();
    let task = tokio::spawn(async move {
        axum::serve(listener, app(serving))
            .with_graceful_shutdown(async move {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    let backend = ["--server", origin.as_str(), "--secret", SECRET];
    let call = |mut arguments: Value| {
        arguments["checkout"] = json!(checkout.id);
        arguments["actor_role"] = json!("ai");
        arguments["actor_id"] = json!("scheduler-1");
        mcp_named(&home, &backend, "hotsheet_targets", arguments)
    };
    let plan = call(json!({"action":"scheduler_plan"}));
    assert_eq!(plan["mode"], "applied");
    // HS2-95SWQ4: the service's scheduler has the executor over its own sessions.
    assert_eq!(plan["inputs"]["executor"], "available");
    assert_eq!(plan["ranking"].as_array().unwrap().len(), 2);
    let explained = call(json!({"action":"scheduler_explain","target_id":TARGET,
        "connection_id":connection,"native_id":first.id.to_string()}));
    assert_eq!(explained["step_id"], step_id);
    assert_eq!(explained["reason"], "no_tool_available");
    let dry = call(json!({"action":"scheduler_tick","dry_run":true}));
    assert_eq!(dry["mode"], "dry_run");
    let page = call(json!({"action":"scheduler_decisions","limit":2}));
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    assert_eq!(page["more"], true);
    let mut refused = json!({"action":"scheduler_explain","checkout":checkout.id});
    refused["actor_role"] = json!("ai");
    refused["actor_id"] = json!("scheduler-1");
    mcp_rejected(&home, &backend, "hotsheet_targets", refused);

    // Automatic placement is turned off: the change wakes the loop, and it ends.
    let (status, _) = put_policy(policy(false, true), enabled["revision"].clone()).await;
    assert_eq!(status, StatusCode::OK);
    let _ = stop.send(());
    tokio::time::timeout(std::time::Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
}

/// HS2-PNCA93: `hotsheet-cli orchestration policy set` turns automatic placement on
/// while a server runs for the owner. The CLI writes the policy itself, with no server
/// request, and the server's wake follower starts the owner's loop without a restart
/// or a client request. The log is read through the CLI, because a scheduler request
/// to the server would itself start the loop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_pnca93_cli_policy_set_starts_the_running_servers_loop() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let mut root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("store");
    let host = state(&source, &home);
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![source.clone()])
        .unwrap();
    let connection = checkout.sources[0].connection_id.clone();
    let store = FsStore::open(&source).unwrap();
    let orchestration = ticket(&store, "Coordinate from the command line");
    let work = ticket(&store, "Synthetic ready work");
    let router = app(host.clone());
    let base = format!("/checkouts/{}/orchestration", checkout.id);
    let added = api(
        router.clone(),
        "POST",
        &format!("{base}/targets"),
        json!({"target_id":TARGET,"label":"Self","expected_revision":null}),
        true,
    )
    .await
    .1;
    let candidate = api(
        router.clone(),
        "POST",
        &format!("{base}/inspect"),
        json!({"destination":{"kind":"local","checkout_id":checkout.id}}),
        true,
    )
    .await
    .1;
    api(
        router.clone(),
        "PUT",
        &format!("{base}/targets/{TARGET}/binding"),
        json!({"target":{"owner_checkout_id":checkout.id,"target_id":TARGET},
            "expected_manifest_revision":added["revision"],"expected_binding_revision":0,
            "previous_destination":null,"destination":candidate["destination"]}),
        true,
    )
    .await;
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 3_600_000;
    super::orchestration::remember_rules(
        router.clone(),
        &format!("{base}/targets/{TARGET}"),
        json!({"actor_id":"scheduler-1","actions":["tickets_read","gates_observe"],
            "expires_at_ms":expires,"actor":{"role":"human","id":"maintainer"}}),
    )
    .await;
    let (status, step) = api(
        router.clone(),
        "POST",
        &format!("{base}/readiness/define"),
        json!({"actor":{"role":"ai","id":"scheduler-1"},
            "ticket":{"native_id": orchestration.slug},"target_id":TARGET,
            "connection_id":connection,"native_id":work.slug}),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{step}");
    let step_id = step["step"]["step_id"].as_str().unwrap().to_owned();
    host.spawn_scheduler_wake_follower();

    let store_arg = source.to_str().unwrap();
    let human = [
        "--actor-role",
        "human",
        "--actor-id",
        "maintainer",
        "-C",
        store_arg,
        "orchestration",
    ];
    let worker = [
        "--actor-role",
        "ai",
        "--actor-id",
        "scheduler-1",
        "-C",
        store_arg,
        "orchestration",
    ];
    let set_policy = |body: Value| {
        let file = root.path().join("policy.json");
        std::fs::write(&file, serde_json::to_vec(&body).unwrap()).unwrap();
        cli_named(
            &home,
            &human,
            &[
                "policy",
                "set",
                "--project",
                &checkout.id,
                "--file",
                file.to_str().unwrap(),
            ],
        )
    };
    let decisions = || {
        cli_named(
            &home,
            &worker,
            &[
                "scheduler",
                "decisions",
                "--project",
                &checkout.id,
                "--limit",
                "200",
            ],
        )
    };
    // A policy without automatic placement starts nothing.
    set_policy(policy(false, true));
    assert_eq!(decisions()["entries"], json!([]));

    // The command line turns automatic placement on: the running server's loop starts
    // and its first pass acts as the policy's actor.
    set_policy(policy(true, true));
    let directory = home.join("orchestration-scheduler-decisions");
    std::fs::create_dir_all(&directory).unwrap();
    let waiter = hotsheet_jobs::ChangeWaiter::starting(&[directory.as_path()]).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    // A pass appends its tick record first and each decision after it, one append at a time,
    // so a read can land between them. Wait for the step's own record too: a Windows runner
    // read the tick alone (`unplaced: 1`) before the unplaced record was written.
    let started = loop {
        let page = decisions();
        let entries = page["entries"].as_array().unwrap();
        let pass = entries
            .iter()
            .find(|entry| entry["trigger"] == "start" && entry["kind"] == "tick")
            .cloned();
        let decided = entries
            .iter()
            .any(|entry| entry["kind"] == "unplaced" && entry["step_id"] == step_id);
        if let (Some(pass), true) = (pass, decided) {
            break (pass, page);
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!remaining.is_zero(), "the loop never started: {page}");
        tokio::task::block_in_place(|| waiter.wait(remaining));
    };
    let (pass, page) = started;
    assert_eq!(pass["mode"], "applied", "{page}");
    assert_eq!(pass["actor_id"], "scheduler-1");
    assert_eq!(pass["tick"]["automatic"], true);
    assert_eq!(pass["tick"]["unplaced"], 1, "{page}");
    drain_fixture_states(&mut root, &[("scheduler", &host, &home)])
        .await
        .assert_complete();
    root.close().expect("remove drained scratch root");
}

/// HS2-2FG91X: scheduling around claimable resources, on the same fixtures.
#[path = "resources.rs"]
mod resources;

/// HS2-QY5YRN (docs/38 §38.8): on a real server, target tickets' effective due dates
/// order the scheduler's ranking (the order work is dispatched in), the plan and
/// explain answers name the date behind the `due` term, and a ticket edit and a
/// milestone edit each re-score the work through the change feed, without polling.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_qy5yrn_due_dates_order_dispatch_and_rescore_on_ticket_and_milestone_changes() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let mut root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("store");
    let host = state(&source, &home);
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![source.clone()])
        .unwrap();
    let connection = checkout.sources[0].connection_id.clone();
    let store = FsStore::open(&source).unwrap();
    let orchestration = ticket(&store, "Coordinate by due date");
    let plain = ticket(&store, "Synthetic work without a date");
    let overdue = ticket(&store, "Synthetic overdue work");
    let release = ticket(&store, "Synthetic release work");
    let router = app(host.clone());
    let base = format!("/checkouts/{}/orchestration", checkout.id);
    bind_due_scheduler(&router, &base, &checkout.id).await;
    // Dates relative to today in UTC (the project's zone, unset): one long past, one
    // within the week.
    let today = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .date();
    let soon = today
        .checked_add(jiff::Span::new().days(2))
        .unwrap()
        .to_string();
    let patch =
        |id: String, body: Value| call(router.clone(), "PATCH", format!("/tickets/{id}"), body);
    let (status, body) = patch(overdue.id.to_string(), json!({"due_on": "2020-01-02"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, created) = call(
        router.clone(),
        "POST",
        format!("/checkouts/{}/milestones", checkout.id),
        json!({"title": "Synthetic release", "due_on": soon.as_str()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let milestone = created["milestone"]["id"].as_str().unwrap().to_owned();
    let (status, body) = patch(release.id.to_string(), json!({"milestone": milestone})).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let actor = json!({"role":"ai","id":"scheduler-1"});
    let ticket_ref = json!({"native_id": orchestration.slug});
    let mut steps = std::collections::BTreeMap::new();
    for (name, work) in [
        ("plain", &plain),
        ("overdue", &overdue),
        ("release", &release),
    ] {
        let (status, step) = call(
            router.clone(),
            "POST",
            format!("{base}/readiness/define"),
            json!({"actor":actor,"ticket":ticket_ref,"target_id":TARGET,
                "connection_id":connection,"native_id":work.slug}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{step}");
        steps.insert(step["step"]["step_id"].as_str().unwrap().to_owned(), name);
    }
    let (status, stored) = call(
        router.clone(),
        "PUT",
        format!("{base}/policy"),
        json!({"expected_revision":null,"policy":policy(false, true),
            "actor":{"role":"human","id":"maintainer"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stored}");
    let send = |operation: &'static str, body: Value| {
        call(
            router.clone(),
            "POST",
            format!("{base}/scheduler/{operation}"),
            body,
        )
    };
    let step_of = |name: &str| {
        steps
            .iter()
            .find(|(_, named)| **named == name)
            .unwrap()
            .0
            .clone()
    };

    // The overdue ticket first, then the one its milestone makes due this week, then
    // the undated one; the `due` term carries the instant it was scored from.
    let (status, plan) = send("plan", json!({"actor":actor})).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(
        ranks(&plan, &steps),
        ["overdue", "release", "plain"],
        "{plan}"
    );
    assert_eq!(plan["ranking"][0]["score"]["due"], 2000);
    assert_eq!(plan["ranking"][1]["score"]["due"], 300);
    assert!(plan["ranking"][2]["score"].get("due_at_ms").is_none());
    // Unplaced work is reported in the same order it would be dispatched.
    let unplaced: Vec<&str> = plan["unplaced"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| steps[entry["step_id"].as_str().unwrap()])
        .collect();
    assert_eq!(unplaced, ["overdue", "release", "plain"], "{plan}");
    // Explain names the date, where it comes from, the zone and the instant.
    let (_, explained) = send(
        "explain",
        json!({"actor":actor,"step_id":step_of("overdue")}),
    )
    .await;
    assert_eq!(
        explained["due"],
        json!({"due_on":"2020-01-02","source":"ticket","time_zone":"UTC",
            "at_ms": 1_578_009_599_999u64}),
        "{explained}"
    );
    assert_eq!(explained["score"]["due_at_ms"], 1_578_009_599_999u64);
    let (_, explained) = send(
        "explain",
        json!({"actor":actor,"step_id":step_of("release")}),
    )
    .await;
    assert_eq!(explained["due"]["source"], "milestone", "{explained}");
    assert_eq!(explained["due"]["milestone"], milestone.as_str());
    assert_eq!(explained["due"]["due_on"], soon.as_str());
    let (_, explained) = send("explain", json!({"actor":actor,"step_id":step_of("plain")})).await;
    assert!(explained.get("due").is_none(), "{explained}");

    // The overdue date is cleared on the ticket: the follower reads it again and the
    // next plan scores it as plain work, behind this week's release.
    let (status, body) = patch(overdue.id.to_string(), json!({"due_on": null})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    plan_until(router.clone(), &base, &home, |plan| {
        ranks(plan, &steps).first() == Some(&"release")
            && score_of(plan, &steps, "overdue")["due"] == 0
            && score_of(plan, &steps, "overdue").get("due_at_ms").is_none()
    })
    .await;
    // The milestone's date moves into the past through its own route: no ticket
    // changed, and the milestone change alone re-scores its ticket as overdue.
    let (status, body) = call(
        router.clone(),
        "PATCH",
        format!("/checkouts/{}/milestones/{milestone}", checkout.id),
        json!({"due_on": "2020-01-01"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    plan_until(router.clone(), &base, &home, |plan| {
        ranks(plan, &steps).first() == Some(&"release")
            && score_of(plan, &steps, "release")["due"] == 2000
            && score_of(plan, &steps, "release")["due_at_ms"] == 1_577_923_199_999u64
    })
    .await;
    // The undated work is set due within the week: it passes the cleared one.
    let (status, body) = patch(plain.id.to_string(), json!({"due_on": soon.as_str()})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    plan_until(router.clone(), &base, &home, |plan| {
        ranks(plan, &steps) == ["release", "plain", "overdue"]
    })
    .await;
    // The project's time zone changes through its settings route: the same date now
    // ends at midnight in UTC+14, and the change alone re-scores the work.
    let (status, body) = call(
        router.clone(),
        "PUT",
        format!("/checkouts/{}/time-zone-settings", checkout.id),
        json!({"time_zone": "Pacific/Kiritimati"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    plan_until(router.clone(), &base, &home, |plan| {
        score_of(plan, &steps, "release")["due_at_ms"] == 1_577_872_799_999u64
    })
    .await;
    let (_, explained) = send(
        "explain",
        json!({"actor":actor,"step_id":step_of("release")}),
    )
    .await;
    assert_eq!(
        explained["due"]["time_zone"], "Pacific/Kiritimati",
        "{explained}"
    );

    drain_fixture_states(&mut root, &[("due-date scheduler", &host, &home)])
        .await
        .assert_complete();
    drop(router);
    drop(host);
    root.close()
        .expect("remove drained due-date scheduler scratch root");
}

/// HS2-WSZ6HY: one scheduler follower, one unchanged dated ticket and no milestone writes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_wsz6hy_offline_and_git_time_zone_edits_wake_the_existing_follower_once() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("store");
    let host = state(&source, &home);
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![source.clone()])
        .unwrap();
    let git = |arguments: &[&str]| {
        let output = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(&project)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let offline_setting = |key: &str, value: &str| {
        let output = isolated_command(&cli_binary(), &home)
            .current_dir(&project)
            .arg("-C")
            .arg(&source)
            .args(["settings", "set", key, value])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "--quiet"]);
    offline_setting("time_zone", "UTC");
    git(&["add", ".hotsheet2/settings.json"]);
    git(&[
        "commit",
        "--quiet",
        "-m",
        "Record synthetic project settings",
    ]);

    let store = FsStore::open(&source).unwrap();
    let orchestration = ticket(&store, "Coordinate the synthetic due date");
    let work = ticket(&store, "Unchanged synthetic work");
    let router = app(host.clone());
    let base = format!("/checkouts/{}/orchestration", checkout.id);
    bind_due_scheduler(&router, &base, &checkout.id).await;
    let (status, body) = call(
        router.clone(),
        "PATCH",
        format!("/tickets/{}", work.id),
        json!({"due_on": "2020-01-01"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, step) = call(
        router.clone(),
        "POST",
        format!("{base}/readiness/define"),
        json!({"actor":{"role":"ai","id":"scheduler-1"},"ticket":{"native_id":orchestration.slug},
            "target_id":TARGET,"connection_id":checkout.sources[0].connection_id,"native_id":work.slug}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{step}");
    let (status, policy) = call(
        router.clone(),
        "PUT",
        format!("{base}/policy"),
        json!({"expected_revision":null,"policy":policy(false, true),
            "actor":{"role":"human","id":"maintainer"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{policy}");
    let deadline_is =
        |at_ms: u64| move |plan: &Value| plan["ranking"][0]["score"]["due_at_ms"] == at_ms;
    plan_until(router.clone(), &base, &home, deadline_is(1_577_923_199_999)).await;

    let mut changes = host.subscribe();
    let (status, start) = api(
        router.clone(),
        "GET",
        &format!("/checkouts/{}/target-events", checkout.id),
        Value::Null,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{start}");
    let start_cursor = start["cursor"].as_u64().unwrap();
    let settings = project.join(".hotsheet2/settings.json");

    // The target feed establishes the checkout observation even before a hosted
    // settings request has ever opened the watcher.
    offline_setting("time_zone", "America/Los_Angeles");
    let offline = resent_zone_change(&mut changes, &checkout.id, &settings).await;
    plan_until(router.clone(), &base, &home, deadline_is(1_577_951_999_999)).await;

    let zone_path = format!("/checkouts/{}/time-zone-settings", checkout.id);
    let (status, body) = call(
        router.clone(),
        "PUT",
        zone_path.clone(),
        json!({"time_zone": "Pacific/Kiritimati"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let hosted = resent_zone_change(&mut changes, &checkout.id, &settings).await;
    plan_until(router.clone(), &base, &home, deadline_is(1_577_872_799_999)).await;

    git(&["restore", "--source=HEAD", "--", ".hotsheet2/settings.json"]);
    let restored = resent_zone_change(&mut changes, &checkout.id, &settings).await;
    plan_until(router.clone(), &base, &home, deadline_is(1_577_923_199_999)).await;

    let (status, body) = call(
        router.clone(),
        "PUT",
        zone_path,
        json!({"time_zone": "UTC"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    offline_setting("fixture_note", "unrelated");
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            receive_zone_change(&mut changes, &checkout.id),
        )
        .await
        .is_err(),
        "a watcher echo, same-zone write or unrelated setting emitted a milestone wake"
    );
    let (status, replay) = call(
        router,
        "GET",
        format!("/ws/poll?since={start_cursor}&timeout_ms=0"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["overflow"], false);
    let wakes = replay["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "milestones_changed" && event["store"] == checkout.id)
        .map(|event| event["cursor"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(wakes, [offline, hosted, restored]);
}

async fn receive_zone_change(
    changes: &mut tokio::sync::broadcast::Receiver<hotsheet_server::ChangeEvent>,
    checkout_id: &str,
) -> u64 {
    loop {
        let change = changes.recv().await.unwrap();
        if change.kind == "milestones_changed" && change.store == checkout_id {
            return change.cursor.unwrap();
        }
    }
}

/// HS2-BCKGBW: a saturated `fseventsd` can drop a project settings event outright, so rewrite
/// the same settings bytes each half second until the zone change is announced (the
/// HS2-G64AHV pattern). An unchanged zone emits nothing, so the rewrites add no wake; a
/// watcher that never announces still fails at the loaded-Mac bound.
async fn resent_zone_change(
    changes: &mut tokio::sync::broadcast::Receiver<hotsheet_server::ChangeEvent>,
    checkout_id: &str,
    settings: &std::path::Path,
) -> u64 {
    let deadline = tokio::time::Instant::now() + hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND;
    loop {
        let wait = std::time::Duration::from_millis(500);
        if let Ok(cursor) =
            tokio::time::timeout(wait, receive_zone_change(changes, checkout_id)).await
        {
            return cursor;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "project time-zone change was never announced"
        );
        let contents = std::fs::read(settings).unwrap();
        std::fs::write(settings, contents).unwrap();
    }
}

async fn bind_due_scheduler(router: &axum::Router, base: &str, checkout_id: &str) {
    let added = api(
        router.clone(),
        "POST",
        &format!("{base}/targets"),
        json!({"target_id":TARGET,"label":"Self","expected_revision":null}),
        true,
    )
    .await
    .1;
    let candidate = api(
        router.clone(),
        "POST",
        &format!("{base}/inspect"),
        json!({"destination":{"kind":"local","checkout_id":checkout_id}}),
        true,
    )
    .await
    .1;
    api(
        router.clone(),
        "PUT",
        &format!("{base}/targets/{TARGET}/binding"),
        json!({"target":{"owner_checkout_id":checkout_id,"target_id":TARGET},
            "expected_manifest_revision":added["revision"],"expected_binding_revision":0,
            "previous_destination":null,"destination":candidate["destination"]}),
        true,
    )
    .await;
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 3_600_000;
    super::orchestration::remember_rules(
        router.clone(),
        &format!("{base}/targets/{TARGET}"),
        json!({"actor_id":"scheduler-1","actions":["tickets_read","gates_observe"],
            "expires_at_ms":expires,"actor":{"role":"human","id":"maintainer"}}),
    )
    .await;
}

/// HS2-QY5YRN: the plan's ranking by the names the test gave its steps.
fn ranks<'a>(plan: &Value, steps: &std::collections::BTreeMap<String, &'a str>) -> Vec<&'a str> {
    plan["ranking"]
        .as_array()
        .map(|ranking| {
            ranking
                .iter()
                .filter_map(|ranked| steps.get(ranked["step_id"].as_str()?).copied())
                .collect()
        })
        .unwrap_or_default()
}

/// HS2-QY5YRN: the score of the step the test named `name` in a plan's ranking.
fn score_of(plan: &Value, steps: &std::collections::BTreeMap<String, &str>, name: &str) -> Value {
    plan["ranking"]
        .as_array()
        .and_then(|ranking| {
            ranking.iter().find(|ranked| {
                ranked["step_id"]
                    .as_str()
                    .and_then(|step| steps.get(step))
                    .is_some_and(|named| *named == name)
            })
        })
        .map_or(Value::Null, |ranked| ranked["score"].clone())
}

/// HS2-QY5YRN: waits, woken by this machine's records changing, until a fresh plan
/// satisfies `check`, and returns it.
async fn plan_until(
    router: axum::Router,
    base: &str,
    home: &std::path::Path,
    check: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let waiter = hotsheet_jobs::ChangeWaiter::starting(&[home]).unwrap();
    loop {
        let (_, plan) = call(
            router.clone(),
            "POST",
            format!("{base}/scheduler/plan"),
            json!({"actor":{"role":"ai","id":"scheduler-1"}}),
        )
        .await;
        if check(&plan) {
            return plan;
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "the plan never changed as expected: {plan}"
        );
        tokio::task::block_in_place(|| waiter.wait(remaining));
    }
}
