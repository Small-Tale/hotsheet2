//! HS2-ZYWCKS: `hotsheet-cli commands schedule` against real processes in an isolated home:
//! first with no server (the checkout's settings, same rules), then through a running
//! `hotsheet-server`, which reads what the CLI wrote. Synthetic names only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn isolated(binary: &str, home: &Path) -> Command {
    let mut command = Command::new(workspace_bin::path(binary));
    command
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_HOST_HEALTH_SAMPLER", "off")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .env_remove("HOTSHEET_STORE")
        .stdin(Stdio::null());
    command
}

fn schedule(home: &Path, store: &Path, args: &[&str]) -> Output {
    isolated("hotsheet-cli", home)
        .arg("-C")
        .arg(store)
        .args(["commands", "schedule"])
        .args(args)
        .output()
        .unwrap()
}

fn ok(output: Output) -> (Value, String) {
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{stderr}");
    (serde_json::from_slice(&output.stdout).unwrap(), stderr)
}

fn failed(output: Output) -> String {
    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const HOURLY: &[&str] = &[
    "set",
    "demo",
    "review",
    "--repeats",
    "hourly",
    "--every",
    "37",
    "--at",
    "09:00",
    "--time-zone",
    "UTC",
    "--start",
    "2031-01-01",
];

#[test]
fn hs2_zywcks_cli_sets_previews_lists_and_deletes_schedules_with_and_without_a_server() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    let project = root.path().join("demo");
    std::fs::create_dir_all(project.join(".hotsheet2")).unwrap();
    let tickets = FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    std::fs::write(
        project.join(".hotsheet2/settings.json"),
        json!({
            "$hotsheetSchema": 1,
            "commands": [
                {"id": "review", "kind": "ai", "title": "Review synthetic plan", "prompt": "Review a synthetic plan."},
                {"id": "manual-review", "kind": "ai", "title": "Review on demand", "prompt": "Review a synthetic plan.", "action": "create_ticket"},
                {"id": "build", "kind": "shell", "title": "Build", "command": "true"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    // HS2-SAFSHN: these commands are shared with the project; their schedules are not.
    let committed = std::fs::read(project.join(".hotsheet2/settings.json")).unwrap();
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, Some("demo"), None, vec![store.clone()])
        .unwrap();
    let stored = || -> Value {
        let text = std::fs::read_to_string(project.join(".hotsheet2/settings.local.json")).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()["command_schedules"].clone()
    };
    let ai_run = |id| {
        isolated("hotsheet-cli", &home)
            .arg("-C")
            .arg(&store)
            .args(["commands", "ai-run", "demo", id])
            .output()
            .unwrap()
    };
    let list_tickets = || {
        hotsheet_ticketing::ops::query(&tickets, &hotsheet_ticketing::TicketQuery::default())
            .unwrap()
    };

    // HS2-PYYY35: the live action requires a host and supplies the usual recovery command.
    let error = failed(ai_run("manual-review"));
    assert!(error.contains("no running Hot Sheet host found"), "{error}");
    assert!(error.contains("hotsheet-cli serve"), "{error}");
    assert!(list_tickets().is_empty());

    // No server: the checkout's settings, with the server's validation and cursor.
    let (saved, note) = ok(schedule(&home, &store, HOURLY));
    assert!(
        note.contains("No local Hot Sheet server is running"),
        "{note}"
    );
    assert_eq!(
        saved["next_runs"],
        json!([
            "2031-01-01T09:00:00Z",
            "2031-01-02T22:00:00Z",
            "2031-01-04T11:00:00Z"
        ])
    );
    let first = stored();
    assert_eq!(first[0]["schedule"]["recurrence"]["every"], 37);
    assert!(first[0]["last_processed_date"].is_string());
    assert!(first[0]["last_processed_time"].is_string());
    // The same command again changes nothing.
    ok(schedule(&home, &store, HOURLY));
    assert_eq!(stored(), first);
    let (preview, _) = ok(schedule(
        &home,
        &store,
        &[
            "preview",
            "demo",
            "--repeats",
            "monthly",
            "--days",
            "1,3-5",
            "--at",
            "08:00",
            "--time-zone",
            "UTC",
            "--start",
            "2031-01-01",
        ],
    ));
    assert_eq!(
        preview["next_runs"],
        json!([
            "2031-01-01T08:00:00Z",
            "2031-01-03T08:00:00Z",
            "2031-01-04T08:00:00Z"
        ])
    );
    assert!(
        failed(schedule(
            &home,
            &store,
            &[
                "set",
                "demo",
                "build",
                "--repeats",
                "daily",
                "--at",
                "09:00",
                "--time-zone",
                "UTC",
                "--action",
                "new-ai-session"
            ],
        ))
        .contains("a shell or program schedule runs the command or creates its ticket only")
    );
    assert!(
        failed(schedule(
            &home,
            &store,
            &[
                "set",
                "demo",
                "missing",
                "--repeats",
                "daily",
                "--at",
                "09:00",
                "--time-zone",
                "UTC"
            ],
        ))
        .contains("schedules require an existing command")
    );
    assert!(
        failed(schedule(
            &home,
            &store,
            &[
                "set",
                "demo",
                "review",
                "--repeats",
                "hourly",
                "--every",
                "8761",
                "--at",
                "09:00",
                "--time-zone",
                "UTC",
            ],
        ))
        .contains("between 1 and 8760")
    );
    assert_eq!(stored(), first);

    // A server anchored on the store reads the same schedule; the CLI now goes through it.
    let mut server = Server(
        isolated("hotsheet-server", &home)
            .arg("-C")
            .arg(&store)
            .args(["--bind", "127.0.0.1:0", "--no-terminal-broker"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    let listed = loop {
        assert!(server.0.try_wait().unwrap().is_none(), "server exited");
        let output = schedule(&home, &store, &["list", "demo"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() && !stderr.contains("No local Hot Sheet server") {
            break serde_json::from_slice::<Value>(&output.stdout).unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "the CLI never reached the server"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(listed[0]["schedule"]["command_id"], "review");
    assert_eq!(listed[0]["next_runs"], saved["next_runs"]);
    assert_eq!(listed[0]["effective_action"], "create_ticket");

    let (monthly, note) = ok(schedule(
        &home,
        &store,
        &[
            "set",
            "demo",
            "review",
            "--repeats",
            "monthly",
            "--days",
            "1,3-5",
            "--at",
            "08:00",
            "--time-zone",
            "UTC",
            "--start",
            "2031-01-01",
            "--exclude",
            "2031-01-03 - 2031-01-04",
            "--action",
            "create-ticket",
        ],
    ));
    assert!(!note.contains("No local Hot Sheet server"), "{note}");
    assert_eq!(
        monthly["next_runs"],
        json!([
            "2031-01-01T08:00:00Z",
            "2031-01-05T08:00:00Z",
            "2031-02-01T08:00:00Z"
        ])
    );
    assert_eq!(
        stored()[0]["schedule"]["recurrence"]["on"],
        json!({"kind": "day_of_month", "days": [1, 3, 4, 5]})
    );
    assert_eq!(
        stored()[0]["schedule"]["recurrence"]["exclude_dates"],
        json!(["2031-01-03/2031-01-04"])
    );
    let (selected, _) = ok(schedule(
        &home,
        &store,
        &[
            "preview",
            "demo",
            "--repeats",
            "selected-dates",
            "--dates",
            "2031-03-01 - 2031-03-02",
            "--at",
            "07:00",
            "--time-zone",
            "UTC",
        ],
    ));
    assert_eq!(
        selected["next_runs"],
        json!(["2031-03-01T07:00:00Z", "2031-03-02T07:00:00Z"])
    );
    assert!(
        failed(schedule(
            &home,
            &store,
            &[
                "set",
                "demo",
                "review",
                "--repeats",
                "hourly",
                "--every",
                "8761",
                "--at",
                "09:00",
                "--time-zone",
                "UTC",
            ],
        ))
        .contains("between 1 and 8760")
    );
    // HS2-8J7ZRF: a shell command schedules through the server too and runs by default.
    let build = [
        "set",
        "demo",
        "build",
        "--repeats",
        "once",
        "--date",
        "2031-06-01",
        "--at",
        "09:00",
        "--time-zone",
        "UTC",
    ];
    let (shell, _) = ok(schedule(&home, &store, &build));
    assert_eq!(shell["effective_action"], "run_command");
    assert!(shell["schedule"].get("action").is_none());
    let mut refused = build.to_vec();
    refused.extend(["--action", "reuse-or-new-ai-session"]);
    assert!(
        failed(schedule(&home, &store, &refused))
            .contains("a shell or program schedule runs the command or creates its ticket only")
    );
    let mut ai_refused = build.to_vec();
    ai_refused[2] = "review";
    ai_refused.extend(["--action", "run-command"]);
    assert!(
        failed(schedule(&home, &store, &ai_refused))
            .contains("Run Command is for shell and program commands")
    );
    ok(schedule(&home, &store, &["delete", "demo", "build"]));
    ok(schedule(&home, &store, &["delete", "demo", "review"]));
    assert_eq!(ok(schedule(&home, &store, &["list", "demo"])).0, json!([]));
    // Deleting again changes nothing.
    ok(schedule(&home, &store, &["delete", "demo", "review"]));
    // HS2-SAFSHN: every set and delete above, with and without the server, stayed on this
    // machine; the committed project settings are byte-for-byte unchanged.
    assert_eq!(
        std::fs::read(project.join(".hotsheet2/settings.json")).unwrap(),
        committed
    );

    // The configured Create Ticket Only action uses the same server receipt as the
    // application. No automated AI process should start in this fixture.
    let (receipt, _) = ok(ai_run("manual-review"));
    assert_eq!(receipt["action"], "create_ticket");
    assert_eq!(receipt["delivery"], "queued");
    assert!(receipt.get("reason").is_none());
    assert!(receipt["run"]["launch"].get("tool").is_none());
    let rows = list_tickets();
    assert_eq!(rows.len(), 1);
    assert_eq!(receipt["ticket"]["slug"], rows[0].slug);
    assert!(rows[0].up_next);
    assert!(rows[0].claimed_by.is_none());
    for id in ["build", "missing"] {
        let error = failed(ai_run(id));
        assert!(
            error.contains("only an existing AI command can run an AI action"),
            "{error}"
        );
    }
    assert_eq!(list_tickets().len(), 1);
}
