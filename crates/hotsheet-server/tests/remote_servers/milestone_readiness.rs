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

#[tokio::test]
async fn hs2_qpy06d_saved_milestones_round_trip_through_template_preview_and_apply() {
    let world = World::new(&["tickets_read"]).await;
    let milestone = |title| json!({"title": title});
    let milestone_path = format!("/checkouts/{}/milestones", world.owner);
    let members = world
        .ok("POST", &milestone_path, milestone("Member work"))
        .await;
    let closed = world
        .ok("POST", &milestone_path, milestone("Release close"))
        .await;
    let members_id = &members["milestone"]["id"];
    let closed_id = &closed["milestone"]["id"];
    let goal = world.ticket("Synthetic template goal").await;
    let work = world.ticket("Synthetic step").await;
    let (status, defined) = world.plan("define", json!({
        "ticket":{"native_id":goal["slug"]},"target_id":TARGET,
        "connection_id":world.connection,"native_id":work["slug"],
        "prerequisites":[
            {"kind":"milestone","target_id":TARGET,"milestone_id":"Member work","gates":"review"},
            {"kind":"milestone","target_id":TARGET,"milestone_id":"Release close","rule":"closed"}
        ]
    })).await;
    assert_eq!(status, StatusCode::OK, "{defined}");
    let base = format!("/checkouts/{}/orchestration/templates", world.owner);
    let person = json!({"role":"human","id":"maintainer"});
    let saved = world.ok("POST", &format!("{base}/save_goal"), json!({
        "goal":{"native_id":goal["slug"]},"name":"Milestone work","targets_as_inputs":true,"actor":person
    })).await;
    assert_eq!(
        saved["steps"][0]["milestones"],
        json!([
            {"target":"{{project-1}}","milestone_id":members_id,"rule":"members_finished","gates":"review"},
            {"target":"{{project-1}}","milestone_id":closed_id,"rule":"closed"}
        ])
    );
    let preview = world
        .ok(
            "POST",
            &format!("{base}/preview"),
            json!({
                "template_id":saved["template_id"],"actor":person
            }),
        )
        .await;
    assert_eq!(preview["problems"], json!([]));
    assert_eq!(preview["steps"][0]["milestones"][0]["target"], TARGET);

    let mut bad = saved.clone();
    bad.as_object_mut().unwrap().remove("template_id");
    let mut named = bad.clone();
    named["name"] = json!("Milestone titles");
    named["steps"][0]["milestones"][0]["milestone_id"] = json!("Member work");
    named["steps"][0]["milestones"][1]["milestone_id"] = json!("Release close");
    bad["name"] = json!("An unknown milestone");
    bad["steps"][0]["milestones"][0]["milestone_id"] = json!("No matching milestone title");
    let set = world
        .ok(
            "POST",
            &format!("{base}/set"),
            json!({"templates":[bad,named],"actor":person}),
        )
        .await;
    let named_id = |name| {
        &set["templates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|template| template["name"] == name)
            .unwrap()["template_id"]
    };
    let (status, refused) = api(
        world.router.clone(),
        "POST",
        &format!("{base}/apply"),
        json!({
            "template_id":named_id("An unknown milestone"),"tool":"codex","operation_id":"bad-milestone",
            "actor":person
        }),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert_eq!(
        world.ok("POST", &format!("{base}/list"), json!({})).await["applies"],
        json!([])
    );

    let template_id = named_id("Milestone titles");
    let preview = world
        .ok(
            "POST",
            &format!("{base}/preview"),
            json!({
                "template_id":template_id, "actor":person
            }),
        )
        .await;
    assert_eq!(
        preview["steps"][0]["milestones"][0]["milestone_id"],
        "Member work"
    );
    let request = json!({
        "template_id":template_id,"tool":"codex","operation_id":"good-milestones",
        "actor":{"role":"ai","id":"scheduler-1"}
    });
    let apply_path = format!("{base}/apply");
    let (status, asked) = api(
        world.router.clone(),
        "POST",
        &apply_path,
        request.clone(),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{asked}");
    assert_eq!(asked["code"], "permission_required", "{asked}");
    let permission = asked["request_id"].as_str().unwrap();
    let pending = world
        .ok(
            "POST",
            &format!("{base}/apply_show"),
            json!({
                "operation_id":"good-milestones"
            }),
        )
        .await;
    assert_eq!(pending["state"], "waiting_permission");
    assert!(pending["goal"].is_null());
    assert_eq!(
        pending["resolved_milestones"]["step-1"],
        json!([members_id, closed_id])
    );
    assert_eq!(
        pending["snapshot"]["steps"][0]["milestones"][0]["milestone_id"],
        "Member work"
    );

    // The title can now point at another milestone before the planner sees the goal.
    let former_id = members_id.as_str().unwrap();
    world
        .ok(
            "PATCH",
            &format!("{milestone_path}/{former_id}"),
            milestone("Renamed member work"),
        )
        .await;
    let replacement = world
        .ok("POST", &milestone_path, milestone("Member work"))
        .await;
    let replacement_id = replacement["milestone"]["id"].as_str().unwrap();
    assert_ne!(replacement_id, former_id);
    world
        .ok(
            "POST",
            &format!(
                "/checkouts/{}/orchestration/permissions/{permission}",
                world.owner
            ),
            json!({"answer":"allow_once","actor":person}),
        )
        .await;
    let applied = world.ok("POST", &apply_path, request.clone()).await;
    assert_eq!(applied["goal"]["created"], true);
    let ticket = world
        .ok(
            "GET",
            &format!(
                "/checkouts/{}/tickets/{}:{}",
                world.owner,
                world.connection,
                applied["goal"]["native_id"].as_str().unwrap()
            ),
            Value::Null,
        )
        .await;
    let details = ticket.get("ticket").unwrap_or(&ticket)["details"]
        .as_str()
        .unwrap();
    assert!(details.contains("rule: members_finished, gates: review"));
    assert!(details.contains("rule: closed)"));
    assert!(details.contains(former_id));
    assert!(details.contains(closed_id.as_str().unwrap()));
    assert!(!details.contains(replacement_id));
    assert!(!details.contains("Member work"));
    let repeat = world.ok("POST", &apply_path, request).await;
    assert_eq!(repeat["goal"], applied["goal"]);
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
    let milestone_path = format!("/checkouts/{}/milestones", world.owner);
    let summary_path = format!("{milestone_path}/{milestone}");
    let pending = world.ok("GET", &summary_path, Value::Null).await;
    assert!(!has_red_gate(&pending, &member));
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
    // HS2-DXZRHA: the same typed provider verdict is visible in both milestone roll-ups.
    let summary = world.ok("GET", &summary_path, Value::Null).await;
    assert!(has_red_gate(&summary, &member), "{summary}");
    let listed = world.ok("GET", &milestone_path, Value::Null).await;
    let summary = listed["milestones"]
        .as_array()
        .unwrap()
        .iter()
        .find(|summary| summary["id"] == milestone)
        .unwrap();
    assert!(has_red_gate(summary, &member), "{summary}");
    drop(world.host);
}

fn has_red_gate(summary: &Value, member: &Value) -> bool {
    summary["rollup"]["risk"]
        .as_array()
        .unwrap()
        .iter()
        .any(|signal| {
            signal["code"] == "red_gate"
                && signal["ticket"]["id"] == member["id"]
                && signal["ticket"]["connection_id"] == member["connection_id"]
        })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_fvrrq4_only_the_bound_checkout_replays_direct_run_gate_changes() {
    let world = World::new(&["work_start"]).await;
    let unrelated = world._root.path().join("unrelated");
    std::fs::create_dir(&unrelated).unwrap();
    let unrelated = CheckoutRegistry::new(world.home.join("checkouts.json"))
        .register(&unrelated, None, None, vec![world.store_path.clone()])
        .unwrap();
    let milestone_path = format!("/checkouts/{}/milestones", world.owner);
    let milestone = world
        .ok("POST", &milestone_path, json!({"title":"Release Review"}))
        .await;
    let milestone = milestone["milestone"]["id"].as_str().unwrap();
    let summary = format!("{milestone_path}/{milestone}");
    let goal = world.ticket("Coordinate the synthetic release").await;
    let member = world.ticket("Ship the synthetic installer").await;
    world.patch(&member, json!({"milestone": milestone})).await;
    let base = format!("/checkouts/{}/orchestration", world.owner);
    let run = world
        .ok(
            "POST",
            &format!("{base}/runs"),
            json!({"actor":{"role":"ai","id":"scheduler-1"},
                "ticket":{"native_id":goal["slug"]},"target_id":TARGET,
                "connection_id":world.connection,"native_id":member["slug"],
                "operation_id":"direct-gate","worker_id":"test-worker"}),
        )
        .await;
    let run = run["run_id"].as_str().unwrap();
    let reviews = format!("{base}/runs/{run}/reviews");
    let review = |mark, commit: Option<&str>| {
        world.ok(
            "POST",
            &reviews,
            json!({"actor":{"role":"ai","id":"scheduler-1"},"review":mark,"commit":commit}),
        )
    };
    let since = super::change_mark(&world.router).await;
    world.host.spawn_milestone_gate_follower();

    let sha = "a".repeat(40);
    assert_eq!(
        review("requested", Some(&sha)).await["gate"]["state"],
        "awaiting_approval"
    );
    let pending_cursor = expect_risk_wake(&world, &since, &unrelated.id).await;
    assert!(!has_red_gate(
        &world.ok("GET", &summary, Value::Null).await,
        &member
    ));

    assert_eq!(
        review("changes_requested", None).await["gate"]["state"],
        "failed"
    );
    let red_cursor = expect_risk_wake(&world, &pending_cursor, &unrelated.id).await;
    assert!(has_red_gate(
        &world.ok("GET", &summary, Value::Null).await,
        &member
    ));
    assert_eq!(
        review("changes_requested", None).await["gate"]["state"],
        "failed"
    );
    let (changes, _) = super::changes_since(&world.router, &red_cursor, 1500).await;
    assert!(
        !changes
            .iter()
            .any(|event| event["kind"] == "milestone_risk_changed")
    );

    let sha = "b".repeat(40);
    assert_eq!(
        review("requested", Some(&sha)).await["gate"]["state"],
        "awaiting_approval"
    );
    let cleared_cursor = expect_risk_wake(&world, &red_cursor, &unrelated.id).await;
    assert!(!has_red_gate(
        &world.ok("GET", &summary, Value::Null).await,
        &member
    ));

    assert_eq!(review("approved", None).await["gate"]["state"], "passed");
    expect_risk_wake(&world, &cleared_cursor, &unrelated.id).await;
    let shutdown = world
        .host
        .shutdown_orchestration(std::time::Duration::from_secs(5))
        .await;
    assert!(shutdown.is_complete(), "{shutdown:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_tkqxyq_refusal_keeps_red_and_acknowledged_queueing_replays_the_clear() {
    let world = World::new(&["work_start"]).await;
    let unrelated = world._root.path().join("unrelated-admission");
    std::fs::create_dir(&unrelated).unwrap();
    let unrelated = CheckoutRegistry::new(world.home.join("checkouts.json"))
        .register(&unrelated, None, None, vec![world.store_path.clone()])
        .unwrap();
    let checkout = format!("/checkouts/{}", world.owner);
    let list_path = format!("{checkout}/milestones");
    let milestone = world
        .ok("POST", &list_path, json!({"title":"Synthetic release"}))
        .await;
    let id = milestone["milestone"]["id"].as_str().unwrap();
    let summary_path = format!("{list_path}/{id}");
    let goal = world.ticket("Coordinate the release").await;
    let member = world.ticket("Ship the installer").await;
    world.patch(&member, json!({"milestone":id})).await;
    let member_path = format!(
        "{checkout}/tickets/{}",
        member["qualified_id"].as_str().unwrap()
    );
    let base = format!("{checkout}/orchestration/runs");
    let actor = json!({"role":"ai","id":"scheduler-1"});
    let dispatch = |operation, mode, worker: Option<&str>| {
        json!({"actor":actor,"ticket":{"native_id":goal["slug"]},"target_id":TARGET,
            "connection_id":world.connection,"native_id":member["slug"],
            "operation_id":operation,"mode":mode,"worker_id":worker})
    };
    let old = world
        .ok(
            "POST",
            &base,
            dispatch("older", "direct", Some("run-worker")),
        )
        .await;
    assert_eq!(old["state"], "dispatched");
    let run = old["run_id"].as_str().unwrap();
    let review = format!("{base}/{run}/reviews");
    let cursor = || super::change_mark(&world.router);
    let before_gate = cursor().await;
    world.host.spawn_milestone_gate_follower();
    world
        .ok(
            "POST",
            &review,
            json!({"actor":actor,"review":"requested","commit":"a".repeat(40)}),
        )
        .await;
    let pending_cursor = expect_risk_wake(&world, &before_gate, &unrelated.id).await;
    world
        .ok(
            "POST",
            &review,
            json!({"actor":actor,"review":"changes_requested"}),
        )
        .await;
    expect_risk_wake(&world, &pending_cursor, &unrelated.id).await;
    world
        .ok(
            "POST",
            &format!("{base}/{run}/cancel"),
            json!({"actor":actor}),
        )
        .await;

    let assert_risk = |expected| {
        let world = &world;
        let member = &member;
        let summary_path = &summary_path;
        let list_path = &list_path;
        async move {
            let shown = world.ok("GET", summary_path, Value::Null).await;
            let listed = world.ok("GET", list_path, Value::Null).await;
            let listed = listed["milestones"]
                .as_array()
                .unwrap()
                .iter()
                .find(|listed| listed["id"] == id)
                .unwrap();
            assert_eq!(has_red_gate(&shown, member), expected, "{shown}");
            assert_eq!(has_red_gate(listed, member), expected, "{listed}");
        }
    };
    let worker = json!({"worker":"other-worker"});
    world
        .ok("POST", &format!("{member_path}/claim"), worker.clone())
        .await;
    let before_refusal = world.ok("GET", &member_path, Value::Null).await;
    assert_risk(true).await;
    let refused_cursor = cursor().await;
    let (status, refused) = api(
        world.router.clone(),
        "POST",
        &base,
        dispatch("refused", "direct", Some("rejected-worker")),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        world.ok("GET", &member_path, Value::Null).await,
        before_refusal
    );
    assert_risk(true).await;
    expect_no_risk_wake(&world, &refused_cursor).await;

    world
        .ok("POST", &format!("{member_path}/release"), worker)
        .await;
    world.patch(&member, json!({"up_next":true})).await;
    let before_admission = world.ok("GET", &member_path, Value::Null).await;
    let admission_cursor = cursor().await;
    let queue = dispatch("admitted", "dispatcher", None);
    let admitted = world.ok("POST", &base, queue.clone()).await;
    assert_eq!(admitted["state"], "queued");
    assert_eq!(
        world.ok("GET", &member_path, Value::Null).await,
        before_admission
    );
    assert_risk(false).await;
    let cleared_cursor = expect_risk_wake(&world, &admission_cursor, &unrelated.id).await;

    let repeated = world.ok("POST", &base, queue).await;
    assert_eq!(admitted["run_id"], repeated["run_id"]);
    expect_no_risk_wake(&world, &cleared_cursor).await;
    let shutdown = world
        .host
        .shutdown_orchestration(std::time::Duration::from_secs(5))
        .await;
    assert!(shutdown.is_complete(), "{shutdown:?}");
}

async fn expect_no_risk_wake(world: &World, since: &super::change_feed::Mark) {
    let (events, _) = super::changes_since(&world.router, since, 1500).await;
    assert!(
        !events
            .iter()
            .any(|event| event["kind"] == "milestone_risk_changed"),
        "{events:?}"
    );
}

async fn expect_risk_wake(
    world: &World,
    since: &super::change_feed::Mark,
    unrelated: &str,
) -> super::change_feed::Mark {
    use std::time::Duration;

    let next = tokio::time::timeout(Duration::from_secs(15), async {
        let mut cursor = (*since).clone();
        loop {
            let (events, mark) = super::changes_since(&world.router, &cursor, 5000).await;
            cursor = mark;
            if let Some(event) = events
                .iter()
                .find(|event| event["kind"] == "milestone_risk_changed")
            {
                break event.clone();
            }
        }
    })
    .await
    .expect("gate transition should wake the project stream");
    let (replayed, mark) = super::changes_since(&world.router, since, 0).await;
    let risk_events: Vec<_> = replayed
        .iter()
        .filter(|event| event["kind"] == "milestone_risk_changed")
        .collect();
    assert!(
        risk_events.iter().all(|event| event["id"] != unrelated),
        "{replayed:?}"
    );
    assert!(risk_events.contains(&&next), "{replayed:?}");
    for event in risk_events {
        assert_eq!(event["id"], world.owner);
        assert_eq!(event["store"], world.owner);
        assert_eq!(event["slug"], "");
        assert!(event.get("message").is_none());
    }
    mark
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_vpd0zv_the_hosted_member_event_releases_the_run_and_its_successor() {
    let actions = ["tickets_read", "work_start", "gates_observe"];
    let world = World::new(&actions).await;
    let base = format!("/checkouts/{}/orchestration", world.owner);
    let actor = json!({"role":"human","id":"maintainer"});
    let settings = hotsheet_ticketing::Settings::for_project(world._root.path().join("project"));
    hotsheet_ticketing::provisional::SpeculationPolicy {
        enabled: true,
        integration: hotsheet_ticketing::provisional::IntegrationRule::Parked,
        ..Default::default()
    }
    .write(&settings)
    .unwrap();
    world
        .ok(
            "PUT",
            &format!("{base}/policy"),
            json!({"expected_revision":null,"actor":actor,"policy":{
                "targets":[{"target_id":TARGET,"actions":actions}],
                "placement":{"automatic":false},
                "speculation":{"allowed":true}}}),
        )
        .await;

    let created = world
        .ok(
            "POST",
            &format!("/checkouts/{}/milestones", world.owner),
            json!({"title":"Synthetic release"}),
        )
        .await;
    let milestone = created["milestone"]["id"].as_str().unwrap();
    let member = world.ticket("Synthetic member").await;
    world.patch(&member, json!({"milestone":milestone})).await;
    let work = world.ticket("Synthetic dependent").await;
    let successor = world.ticket("Synthetic successor").await;
    let orchestration = world.ticket("Synthetic coordinator").await;
    let dispatch = |ticket: &Value, operation: &str| {
        json!({"actor":actor,"ticket":{"native_id":orchestration["slug"]},
            "target_id":TARGET,"connection_id":world.connection,"native_id":ticket["slug"],
            "operation_id":operation,"worker_id":format!("worker-{operation}")})
    };
    let run_member = world
        .ok("POST", &format!("{base}/runs"), dispatch(&member, "member"))
        .await;
    let run_member = run_member["run_id"].as_str().unwrap();
    let commit = "d".repeat(40);
    let gate = world
        .ok(
            "POST",
            &format!("{base}/runs/{run_member}/gates"),
            json!({"actor":actor,"commit":commit,"repository":"example/widgets"}),
        )
        .await;
    let job = gate["gate"]["watch_ref"].as_str().unwrap();
    let (step, defined) = world
        .define(
            &work,
            json!({"kind":"milestone","target_id":TARGET,"milestone_id":milestone,"gates":"ci"}),
        )
        .await;
    assert_eq!(defined["level"], "provisional", "{defined}");
    let (after, _) = world
        .define(
            &successor,
            json!({"kind":"ticket","target_id":TARGET,"connection_id":world.connection,
                "native_id":work["slug"],"gates":"none"}),
        )
        .await;
    let mut dependent = dispatch(&work, "work");
    dependent["ticket"] = defined["step"]["ticket"].clone();
    let run_work = world.ok("POST", &format!("{base}/runs"), dependent).await;
    let run_work = run_work["run_id"].as_str().unwrap();
    let mut cursor = world.cursor(&step).await;
    let (_, current) = world.plan("speculation", json!({})).await;
    assert_eq!(current["work"][0]["held"], true, "{current}");

    super::gates::judge(&world.home, &world.owner, job, "green", &commit);
    world
        .ok(
            "POST",
            &format!("{base}/runs/{run_member}/gate-sync"),
            json!({"actor":actor}),
        )
        .await;
    world.patch(&work, json!({"status":"completed"})).await;
    let early = world
        .ok(
            "POST",
            &format!("{base}/runs/{run_work}/sync"),
            json!({"actor":actor}),
        )
        .await;
    assert_ne!(early["state"], "completed", "{early}");
    let (status, correction) = api(
        world.router.clone(),
        "POST",
        &format!("{base}/runs/{run_work}/correct"),
        json!({"actor":actor,"state":"completed","reason":"synthetic_correction"}),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{correction}");
    assert_eq!(correction["code"], "readiness_provisional_refused");
    let held = world.refreshed(&after).await;
    assert_eq!(code(&held), "prerequisite_speculation_held", "{held}");

    // The following fresh source event is the only thing that changes after CI.
    let mut run_cursor = world.cursor(run_work).await;
    world.patch(&member, json!({"status":"completed"})).await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let page = world.events(&step, cursor, 8_000).await;
        cursor = page["cursor"].as_u64().unwrap();
        if page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["kind"] == "provisional" && entry["reason"] == "confirmed")
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no confirmation for {step}"
        );
    }
    assert_eq!(world.refreshed(&after).await["level"], "confirmed");
    loop {
        let page = world.events(run_work, run_cursor, 8_000).await;
        run_cursor = page["cursor"].as_u64().unwrap();
        if page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["kind"] == "state" && entry["state"] == "completed")
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "dependent run stayed held"
        );
    }

    let World {
        _root: mut root,
        home,
        host,
        router,
        ..
    } = world;
    drain_fixture_states(&mut root, &[("milestone host", &host, &home)])
        .await
        .assert_complete();
    drop(router);
    drop(host);
    root.close().expect("remove drained milestone scratch root");
}

#[tokio::test]
async fn hs2_t5e0xx_http_focus_change_replays_readiness_and_mcp_sees_scope() {
    let world = World::new(&["tickets_read", "work_start"]).await;
    let milestone_path = format!("/checkouts/{}/milestones", world.owner);
    let beta = world
        .ok("POST", &milestone_path, json!({"title":"Beta"}))
        .await;
    let future = world
        .ok("POST", &milestone_path, json!({"title":"Future"}))
        .await;
    let beta_id = &beta["milestone"]["id"];
    let future_id = &future["milestone"]["id"];
    let focus_path = format!(
        "/checkouts/{}/settings/coordination.focused_milestones",
        world.owner
    );
    world
        .ok(
            "PUT",
            &focus_path,
            json!({"scope":"shared","value":[beta_id]}),
        )
        .await;
    let goal = world.ticket("Coordinate beta").await;
    let work = world.ticket("Synthetic scoped work").await;
    world.patch(&work, json!({"milestone":beta_id})).await;
    let (status, step) = world.plan("define", json!({"ticket":{"native_id":goal["slug"]},"target_id":TARGET,"connection_id":world.connection,"native_id":work["slug"],"prerequisites":[]})).await;
    assert_eq!(status, StatusCode::OK, "{step}");
    assert_eq!(step["level"], "confirmed");
    let step_id = step["step"]["step_id"].as_str().unwrap();
    let cursor = world.cursor(step_id).await;
    world
        .ok(
            "PUT",
            &focus_path,
            json!({"scope":"shared","value":[future_id]}),
        )
        .await;
    let (level, cursor) = world.next_level(step_id, cursor).await;
    assert_eq!(level, "blocked");
    assert_eq!(
        code(&world.show(step_id).await),
        "outside_focused_milestones"
    );
    let claims = format!("/checkouts/{}/target-claims", world.owner);
    let (status, _) = api(
        world.router.clone(),
        "POST",
        &claims,
        json!({"connection_id":world.connection,"native_id":work["native_id"],"worker":"worker-a"}),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, refused) = api(world.router.clone(), "POST", &format!("/checkouts/{}/orchestration/runs", world.owner), json!({"ticket":{"native_id":goal["slug"]},"target_id":TARGET,"connection_id":world.connection,"native_id":work["native_id"],"operation_id":"excluded-operation","worker_id":"worker-a","override_readiness":true,"actor":{"role":"ai","id":"scheduler-1"}}), true).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "outside_focused_milestones");
    let mcp = mcp_named(
        &world.home,
        &["--path", world.store_path.to_str().unwrap()],
        "hotsheet_targets",
        json!({"action":"readiness_show","checkout":world.owner,"step_id":step_id,"actor_role":"ai","actor_id":"scheduler-1"}),
    );
    assert_eq!(mcp["level"], "blocked");
    assert_eq!(code(&mcp), "outside_focused_milestones");
    world
        .ok("PUT", &focus_path, json!({"scope":"shared","value":[]}))
        .await;
    assert_eq!(world.next_level(step_id, cursor).await.0, "confirmed");
    drop(world.host);
}
