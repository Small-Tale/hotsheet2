//! HS2-2CR7H3 (docs/38 §38.8): a milestone as an orchestration prerequisite on a real
//! server. Steps require a milestone by title under both rules; the server's target
//! follower re-reads it when a ticket of the target or the milestone registry changes,
//! and each level change is awaited on the run event stream by cursor (never polled):
//! a member linked and finished, a member added and unlinked, a member reopened, the
//! milestone emptied and refilled, closed, reopened and closed as not planned, and a
//! member's CI gate turning red. The CLI and the stdio MCP tool read the same plan.
//! Synthetic stores, titles and identities only.
use super::orchestration::api;
use super::*;
use hotsheet_jobs::{Acquire, ActiveStatus, FinalStatus, JobStore, Outcome};
use hotsheet_ticketing::checkouts::CheckoutRegistry;

const TARGET: &str = "01ARZ3NDEKTSV4RRFFQ69G5FM1";

struct World {
    _root: tempfile::TempDir,
    home: std::path::PathBuf,
    router: axum::Router,
    host: hotsheet_server::AppState,
    owner: String,
    connection: String,
    store_path: std::path::PathBuf,
}

impl World {
    async fn new(actions: &[&str]) -> Self {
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
        let (status, bound) = api(
            router.clone(),
            "PUT",
            &format!("{base}/targets/{TARGET}/binding"),
            json!({"target":{"owner_checkout_id":checkout.id,"target_id":TARGET},
                "expected_manifest_revision":added["revision"],"expected_binding_revision":0,
                "previous_destination":null,"destination":candidate["destination"]}),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{bound}");
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            + 3_600_000;
        let (status, granted) = super::orchestration::remember_rules(
            router.clone(),
            &format!("{base}/targets/{TARGET}"),
            json!({"actor_id":"scheduler-1","actions":actions,"expires_at_ms":expires,
                "actor":{"role":"human","id":"maintainer"}}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{granted}");
        Self {
            _root: root,
            home,
            router,
            host,
            owner: checkout.id.clone(),
            connection: checkout.sources[0].connection_id.clone(),
            store_path: source,
        }
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, value) = api(self.router.clone(), method, path, body, true).await;
        assert!(status.is_success(), "{method} {path}: {status} {value}");
        value
    }

    async fn plan(&self, operation: &str, mut body: Value) -> (StatusCode, Value) {
        body["actor"] = json!({"role":"ai","id":"scheduler-1"});
        api(
            self.router.clone(),
            "POST",
            &format!(
                "/checkouts/{}/orchestration/readiness/{operation}",
                self.owner
            ),
            body,
            true,
        )
        .await
    }

    async fn ticket(&self, title: &str) -> Value {
        let created = self
            .ok(
                "POST",
                &format!(
                    "/checkouts/{}/tickets?source={}",
                    self.owner, self.connection
                ),
                json!({"title": title, "details": "Synthetic details."}),
            )
            .await;
        created.get("ticket").unwrap_or(&created).clone()
    }

    /// Change a ticket through the server, so the change is on its event stream.
    async fn patch(&self, ticket: &Value, body: Value) {
        self.ok(
            "PATCH",
            &format!(
                "/checkouts/{}/tickets/{}",
                self.owner,
                ticket["qualified_id"].as_str().unwrap()
            ),
            body,
        )
        .await;
    }

    async fn milestone(&self, operation: &str, id: &str, body: Value) {
        self.ok(
            "POST",
            &format!("/checkouts/{}/milestones/{id}/{operation}", self.owner),
            body,
        )
        .await;
    }

    async fn define(&self, work: &Value, prerequisite: Value) -> (String, Value) {
        let orchestration = self.ticket("Coordinate the synthetic milestone").await;
        let (status, step) = self
            .plan(
                "define",
                json!({"ticket":{"native_id":orchestration["slug"]},"target_id":TARGET,
                    "connection_id":self.connection,"native_id":work["slug"],
                    "prerequisites":[prerequisite]}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{step}");
        (step["step"]["step_id"].as_str().unwrap().to_owned(), step)
    }

    /// The step's event cursor now.
    async fn cursor(&self, step: &str) -> u64 {
        self.events(step, 0, 0).await["cursor"].as_u64().unwrap()
    }

    async fn events(&self, step: &str, after: u64, wait_ms: u64) -> Value {
        self.ok(
            "GET",
            &format!(
                "/checkouts/{}/orchestration/run-events?after={after}&wait_ms={wait_ms}&run={step}",
                self.owner
            ),
            Value::Null,
        )
        .await
    }

    /// Wait on the run event stream, by cursor, for the step's next published level;
    /// returns it and the new cursor. Each request waits for the next event.
    async fn next_level(&self, step: &str, mut cursor: u64) -> (String, u64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(40);
        loop {
            let page = self.events(step, cursor, 8_000).await;
            cursor = page["cursor"].as_u64().unwrap_or(cursor);
            if let Some(level) = page["entries"].as_array().and_then(|entries| {
                entries
                    .iter()
                    .filter(|entry| entry["kind"] == "readiness")
                    .filter_map(|entry| entry["reason"].as_str())
                    .next_back()
            }) {
                return (level.to_owned(), cursor);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no readiness event for {step}"
            );
        }
    }

    async fn show(&self, step: &str) -> Value {
        let (status, shown) = self.plan("show", json!({"step_id": step})).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        shown
    }

    async fn refreshed(&self, step: &str) -> Value {
        let (status, refreshed) = self.plan("refresh", json!({"step_id": step})).await;
        assert_eq!(status, StatusCode::OK, "{refreshed}");
        refreshed["steps"][0].clone()
    }
}

fn code(view: &Value) -> &str {
    view["reasons"][0]["code"].as_str().unwrap_or("")
}

/// Both rules follow the milestone and its members live on a real server.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_2cr7h3_server_follows_a_milestone_under_both_rules() {
    let world = World::new(&["tickets_read"]).await;
    let created = world
        .ok(
            "POST",
            &format!("/checkouts/{}/milestones", world.owner),
            json!({"title": "Toolchain 2.0", "due_on": "2026-12-04"}),
        )
        .await;
    let milestone = created["milestone"]["id"].as_str().unwrap().to_owned();
    let hosted = format!(
        "/checkouts/{}/target-milestones?milestone={milestone}",
        world.owner
    );
    assert_eq!(
        api(world.router.clone(), "GET", &hosted, Value::Null, false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let hosted = world.ok("GET", &hosted, Value::Null).await;
    assert_eq!(hosted["milestone_id"], milestone);
    assert_eq!(hosted["member_count"], 0);
    let work = world.ticket("Ship after the milestone").await;
    let wait = world.ticket("Ship once it closes").await;
    let first = world.ticket("First member").await;
    let second = world.ticket("Second member").await;

    // A title nothing names is refused, and the closed rule names no gates.
    let orchestration = world.ticket("Coordinate refusals").await;
    for (prerequisite, expected) in [
        (
            json!({"kind":"milestone","target_id":TARGET,"milestone_id":"No such title"}),
            StatusCode::NOT_FOUND,
        ),
        (
            json!({"kind":"milestone","target_id":TARGET,"milestone_id":milestone,
                "rule":"closed","gates":"ci"}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (status, refused) = world
            .plan(
                "define",
                json!({"ticket":{"native_id":orchestration["slug"]},"target_id":TARGET,
                    "connection_id":world.connection,"native_id":work["slug"],
                    "prerequisites":[prerequisite]}),
            )
            .await;
        assert_eq!(status, expected, "{refused}");
    }

    // Defined by title (any case): stored by id, empty, so blocked.
    let (finished, step) = world
        .define(
            &work,
            json!({"kind":"milestone","target_id":TARGET,"milestone_id":"toolchain 2.0",
                "gates":"none"}),
        )
        .await;
    assert_eq!(step["level"], "blocked", "{step}");
    assert_eq!(code(&step), "milestone_empty");
    assert_eq!(
        step["step"]["prerequisites"][0],
        json!({"kind":"milestone","target_id":TARGET,"milestone_id":milestone,
            "rule":"members_finished","gates":"none"})
    );
    assert_eq!(step["reasons"][0]["milestone"]["title"], "Toolchain 2.0");
    assert_eq!(step["reasons"][0]["milestone"]["due_on"], "2026-12-04");
    let (closed, step) = world
        .define(
            &wait,
            json!({"kind":"milestone","target_id":TARGET,"milestone_id":milestone,
                "rule":"closed"}),
        )
        .await;
    assert_eq!(code(&step), "milestone_open");

    // A member linked (still open: no level change), then finished: confirmed.
    let mut cursor = world.cursor(&finished).await;
    world
        .patch(&first, json!({"milestone": milestone.as_str()}))
        .await;
    world.patch(&first, json!({"status": "completed"})).await;
    let (level, next) = world.next_level(&finished, cursor).await;
    cursor = next;
    assert_eq!(level, "confirmed");
    // A member added after confirmation: blocked again, naming it.
    world
        .patch(&second, json!({"milestone": milestone.as_str()}))
        .await;
    let (level, next) = world.next_level(&finished, cursor).await;
    cursor = next;
    assert_eq!(level, "blocked");
    let shown = world.show(&finished).await;
    assert_eq!(code(&shown), "milestone_member_open");
    let detail = &shown["reasons"][0]["milestone"];
    assert_eq!(detail["member_count"], 2);
    assert_eq!(detail["members"][0]["slug"], second["slug"]);
    assert_eq!(detail["members"][0]["code"], "prerequisite_not_finished");
    // It is unlinked again: confirmed.
    world.patch(&second, json!({"milestone": null})).await;
    let (level, next) = world.next_level(&finished, cursor).await;
    cursor = next;
    assert_eq!(level, "confirmed");
    // The finished member reopened: blocked.
    world.patch(&first, json!({"status": "started"})).await;
    let (level, next) = world.next_level(&finished, cursor).await;
    cursor = next;
    assert_eq!(level, "blocked");
    // Unlinked: the milestone is empty again, which never holds.
    world.patch(&first, json!({"milestone": null})).await;
    assert_eq!(code(&world.refreshed(&finished).await), "milestone_empty");
    // Refilled with a finished member: confirmed.
    world.patch(&second, json!({"status": "completed"})).await;
    world
        .patch(&second, json!({"milestone": milestone.as_str()}))
        .await;
    let (level, _) = world.next_level(&finished, cursor).await;
    assert_eq!(level, "confirmed");

    // The closed rule follows the registry: closed, reopened, closed as not planned.
    let mut cursor = world.cursor(&closed).await;
    world.milestone("close", &milestone, json!({})).await;
    let (level, next) = world.next_level(&closed, cursor).await;
    cursor = next;
    assert_eq!(level, "confirmed");
    world.milestone("reopen", &milestone, json!({})).await;
    let (level, _) = world.next_level(&closed, cursor).await;
    assert_eq!(level, "blocked");
    world
        .milestone("close", &milestone, json!({"reason": "not_planned"}))
        .await;
    assert_eq!(
        code(&world.refreshed(&closed).await),
        "milestone_not_planned"
    );

    // The rebuilt CLI reads and defines from the same home as the server.
    let store_arg = world.store_path.to_str().unwrap();
    let prefix = [
        "--actor-role",
        "ai",
        "--actor-id",
        "scheduler-1",
        "-C",
        store_arg,
        "orchestration",
    ];
    let shown = cli_named(
        &world.home,
        &prefix,
        &["readiness", "show", &closed, "--project", &world.owner],
    );
    assert_eq!(code(&shown), "milestone_not_planned");
    let after_cli = world.ticket("Define another step from the CLI").await;
    let defined = cli_named(
        &world.home,
        &prefix,
        &[
            "readiness",
            "define",
            "--project",
            &world.owner,
            "--ticket",
            orchestration["slug"].as_str().unwrap(),
            "--target",
            TARGET,
            "--connection",
            &world.connection,
            "--id",
            after_cli["slug"].as_str().unwrap(),
            "--requires-milestone",
            &format!("{TARGET}:Toolchain 2.0"),
            "--milestone-rule",
            "closed",
        ],
    );
    assert_eq!(code(&defined), "milestone_not_planned");
    assert_eq!(
        defined["step"]["prerequisites"][0],
        json!({"kind":"milestone","target_id":TARGET,"milestone_id":milestone,"rule":"closed"})
    );
    let mcp = mcp_named(
        &world.home,
        &["--path", store_arg],
        "hotsheet_targets",
        json!({"action":"readiness_show","checkout":world.owner,
            "step_id":defined["step"]["step_id"],"actor_role":"ai","actor_id":"scheduler-1"}),
    );
    assert_eq!(
        mcp["step"]["prerequisites"],
        defined["step"]["prerequisites"]
    );
    assert_eq!(code(&mcp), "milestone_not_planned");
    drop(world.host);
}

/// Fail a watch Job with the verdict a monitor would record.
fn judge_red(home: &std::path::Path, owner: &str, job_id: &str, head: &str) {
    let store = JobStore::at(home);
    let (_, token) = store
        .acquire(
            owner,
            job_id,
            Acquire {
                owner: "monitor:test".into(),
                status: ActiveStatus::Running,
                launch_id: None,
                external: None,
            },
        )
        .unwrap();
    let refs = [
        ("gate", "red"),
        ("run_id", "9001"),
        ("run_attempt", "1"),
        ("run_head_sha", head),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    store
        .finish(
            owner,
            job_id,
            &token,
            FinalStatus::Failed,
            Outcome {
                summary: None,
                refs,
            },
        )
        .unwrap();
}

/// A member's run integrates a commit whose CI pends (provisional), then the CI fails:
/// the step is blocked with the red gate, naming the member.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_2cr7h3_server_blocks_on_a_members_red_gate() {
    let world = World::new(&["tickets_read", "work_start", "gates_observe"]).await;
    let created = world
        .ok(
            "POST",
            &format!("/checkouts/{}/milestones", world.owner),
            json!({"title": "Gated milestone"}),
        )
        .await;
    let milestone = created["milestone"]["id"].as_str().unwrap().to_owned();
    let work = world.ticket("Waits for the gated milestone").await;
    let member = world.ticket("Gated member").await;
    world
        .patch(&member, json!({"milestone": milestone.as_str()}))
        .await;
    let (step, defined) = world
        .define(
            &work,
            json!({"kind":"milestone","target_id":TARGET,"milestone_id":milestone}),
        )
        .await;
    assert_eq!(defined["step"]["prerequisites"][0]["gates"], "ci");
    assert_eq!(defined["level"], "blocked");
    let mut cursor = world.cursor(&step).await;

    let base = format!("/checkouts/{}/orchestration", world.owner);
    let orchestration = world.ticket("Coordinate the member's run").await;
    let run = world
        .ok(
            "POST",
            &format!("{base}/runs"),
            json!({"actor":{"role":"ai","id":"scheduler-1"},
                "ticket":{"native_id":orchestration["slug"]},"target_id":TARGET,
                "connection_id":world.connection,"native_id":member["slug"],
                "operation_id":"op-member","worker_id":"worker-member"}),
        )
        .await;
    let run_id = run["run_id"].as_str().unwrap().to_owned();
    let commit = "c".repeat(40);
    let linked = world
        .ok(
            "POST",
            &format!("{base}/runs/{run_id}/gates"),
            json!({"actor":{"role":"ai","id":"scheduler-1"},"commit":commit,
                "repository":"example/widgets"}),
        )
        .await;
    assert_eq!(linked["gate"]["state"], "pending");
    let job_id = linked["gate"]["watch_ref"].as_str().unwrap().to_owned();
    // The member's run drives the level; its pending gate makes it provisional.
    let mut level = String::new();
    while level != "provisional" {
        let (next_level, next) = world.next_level(&step, cursor).await;
        (level, cursor) = (next_level, next);
        assert!(
            ["blocked", "provisional"].contains(&level.as_str()),
            "{level}"
        );
    }
    let shown = world.show(&step).await;
    assert_eq!(code(&shown), "milestone_member_provisional");
    assert_eq!(shown["base_commits"], json!([commit]));

    // Its CI fails: blocked on the member's red gate.
    judge_red(&world.home, &world.owner, &job_id, &commit);
    world
        .ok(
            "POST",
            &format!("{base}/runs/{run_id}/gate-sync"),
            json!({"actor":{"role":"ai","id":"scheduler-1"}}),
        )
        .await;
    let (level, _) = world.next_level(&step, cursor).await;
    assert_eq!(level, "blocked");
    let shown = world.show(&step).await;
    assert_eq!(code(&shown), "milestone_member_red_gate");
    assert_eq!(
        shown["reasons"][0]["milestone"]["members"][0]["code"],
        "gate_failed"
    );
    drop(world.host);
}
