//! HS2-K6KG1T: over HTTP and through the MCP shim's HTTP backend against a real server
//! socket, a claim starts a Backlog ticket unless it keeps the status (HS2-QZVKDV), a phase
//! update keeps the claim, a phase on closed work is refused with 400 and writes nothing, and
//! an update that ends a claim names it in `warnings`. Automatic claim-next skips Backlog
//! (HS2-K6Q8TW). A starting claim's activity names the claiming actor (HS2-0YMSNB).
//! Synthetic tickets only.

use hotsheet_mcp::{Backend, HttpBackend, handle_message};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const SECRET: &str = "test-secret";

fn request(method: &str, url: &str, body: Value) -> (u16, Value) {
    let mut response = hotsheet_http::run(
        &hotsheet_http::build(hotsheet_http::config().http_status_as_error(false)),
        method,
        url,
        &[
            ("x-hotsheet-secret", SECRET),
            ("content-type", "application/json"),
        ],
        Some(body.to_string().as_bytes()),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let status = response.status().as_u16();
    (
        status,
        serde_json::from_str(&response.body_mut().read_to_string().unwrap()).unwrap(),
    )
}

fn tool(backend: &dyn Backend, name: &str, arguments: Value) -> (bool, Value) {
    let reply = handle_message(
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name": name, "arguments": arguments}}),
        backend,
    )
    .unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    let failed = reply["result"]["isError"] == Value::Bool(true);
    (
        failed,
        serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
    )
}

fn create_backlog(base: &str, title: &str) -> String {
    let (status, created) = request(
        "POST",
        &format!("{base}/tickets"),
        json!({"title": title, "status": "backlog"}),
    );
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["status"], "backlog");
    created["slug"].as_str().unwrap().to_owned()
}

fn create_closed(base: &str, title: &str) -> String {
    let (status, created) = request("POST", &format!("{base}/tickets"), json!({"title": title}));
    assert_eq!(status, 201, "{created}");
    let slug = created["slug"].as_str().unwrap().to_owned();
    let (status, closed) = request(
        "PATCH",
        &format!("{base}/tickets/{slug}"),
        json!({"status": "completed"}),
    );
    assert_eq!(status, 200, "{closed}");
    slug
}

/// HS2-QZVKDV: over a real server socket, `start: false` leases a Not Started ticket without
/// starting it (HTTP and MCP through the HTTP backend), claim-next refuses it with 400, and a
/// phase write under the claim starts the ticket. HS2-GC7T9C: it keeps a Backlog ticket
/// Backlog, and that claim survives edits that leave it there.
#[tokio::test]
async fn hs2_qzvkdv_http_and_mcp_claims_can_keep_the_status() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(directory.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(directory.path().join("no-codex-home"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    tokio::task::spawn_blocking(move || {
        let (status, created) = request(
            "POST",
            &format!("{base}/tickets"),
            json!({"title": "prepare only"}),
        );
        assert_eq!(status, 201, "{created}");
        let slug = created["slug"].as_str().unwrap().to_owned();
        let (status, claimed) = request(
            "POST",
            &format!("{base}/tickets/{slug}/claim"),
            json!({"worker": "rule", "start": false}),
        );
        assert_eq!(status, 200, "{claimed}");
        assert_eq!(claimed["status"], "not_started");
        assert!(claimed["started_phase"].is_null(), "{claimed}");
        assert_eq!(claimed["claimed_by"], "rule");
        let (status, edited) = request(
            "PATCH",
            &format!("{base}/tickets/{slug}"),
            json!({"priority": "high"}),
        );
        assert_eq!(status, 200, "{edited}");
        assert_eq!(edited["claimed_by"], "rule");
        let (status, released) = request(
            "POST",
            &format!("{base}/tickets/{slug}/release"),
            json!({"worker": "rule"}),
        );
        assert_eq!(status, 200, "{released}");
        assert_eq!(released["status"], "not_started");

        // claim-next refuses the opt-out rather than ignoring it.
        let (status, refused) = request(
            "POST",
            &format!("{base}/claim-next"),
            json!({"worker": "auto", "start": false}),
        );
        assert_eq!(status, 400, "{refused}");
        let (_, unchanged) = request("GET", &format!("{base}/tickets/{slug}"), json!({}));
        assert!(unchanged["claimed_by"].is_null(), "{unchanged}");

        // HS2-GC7T9C: Backlog stays Backlog under the claim, keeps it through edits that leave
        // it there (an explicit Backlog status included), and is still Backlog on release.
        let parked = create_backlog(&base, "parked");
        let (status, kept) = request(
            "POST",
            &format!("{base}/tickets/{parked}/claim"),
            json!({"worker": "rule", "start": false}),
        );
        assert_eq!(status, 200, "{kept}");
        assert_eq!(kept["status"], "backlog");
        assert!(kept["started_phase"].is_null(), "{kept}");
        assert_eq!(kept["claimed_by"], "rule");
        for patch in [json!({"priority": "high"}), json!({"status": "backlog"})] {
            let (status, edited) = request("PATCH", &format!("{base}/tickets/{parked}"), patch);
            assert_eq!(status, 200, "{edited}");
            assert_eq!(edited["status"], "backlog");
            assert_eq!(edited["claimed_by"], "rule", "{edited}");
        }
        let (status, released) = request(
            "POST",
            &format!("{base}/tickets/{parked}/release"),
            json!({"worker": "rule"}),
        );
        assert_eq!(status, 200, "{released}");
        assert_eq!(released["status"], "backlog");
        assert!(released["claimed_by"].is_null(), "{released}");
        // Leaving Backlog for a closed status still ends a kept claim.
        let (status, _) = request(
            "POST",
            &format!("{base}/tickets/{parked}/claim"),
            json!({"worker": "rule", "start": false}),
        );
        assert_eq!(status, 200);
        let (status, closed) = request(
            "PATCH",
            &format!("{base}/tickets/{parked}"),
            json!({"status": "completed"}),
        );
        assert_eq!(status, 200, "{closed}");
        assert!(closed["claimed_by"].is_null(), "{closed}");
        // MCP through the HTTP backend keeps a Backlog ticket too.
        let other = create_backlog(&base, "parked by mcp");
        let (failed, mcp_kept) = tool(
            &HttpBackend::new(&base, SECRET),
            "hotsheet_claim",
            json!({"id": other, "worker": "mcp-rule", "start": false}),
        );
        assert!(!failed, "{mcp_kept}");
        assert_eq!(mcp_kept["status"], "backlog");
        assert_eq!(mcp_kept["claimed_by"], "mcp-rule");

        // MCP through the HTTP backend: keep, then a phase write starts it under the claim.
        let backend = HttpBackend::new(&base, SECRET);
        let (failed, kept) = tool(
            &backend,
            "hotsheet_claim",
            json!({"id": slug, "worker": "mcp-rule", "start": false}),
        );
        assert!(!failed, "{kept}");
        assert_eq!(kept["status"], "not_started");
        let (failed, working) = tool(
            &backend,
            "hotsheet_update",
            json!({"id": slug, "started_phase": "working"}),
        );
        assert!(!failed, "{working}");
        assert_eq!(working["status"], "started");
        assert_eq!(working["started_phase"], "working");
        assert_eq!(working["claimed_by"], "mcp-rule");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn hs2_k6kg1t_http_and_mcp_claims_start_backlog_and_keep_the_claim() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(directory.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(directory.path().join("no-codex-home"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    tokio::task::spawn_blocking(move || {
        // HS2-K6Q8TW: automatic claim-next skips parked Backlog work over HTTP and MCP.
        let parked = create_backlog(&base, "parked");
        let (status, next) = request(
            "POST",
            &format!("{base}/claim-next"),
            json!({"worker": "auto"}),
        );
        assert_eq!(status, 200);
        assert!(next.is_null(), "HTTP claim-next skips Backlog: {next}");
        let (failed, next) = tool(
            &HttpBackend::new(&base, SECRET),
            "hotsheet_claim_next",
            json!({"worker": "auto"}),
        );
        assert!(
            !failed && next.is_null(),
            "MCP claim-next skips Backlog: {next}"
        );
        let (_, still) = request("GET", &format!("{base}/tickets/{parked}"), json!({}));
        assert_eq!(still["status"], "backlog");
        assert!(still["claimed_by"].is_null());

        // HTTP: a phase on closed work is refused (HS2-QZVKDV: on open work it starts it).
        let closed = create_closed(&base, "http finished");
        let (status, refused) = request(
            "PATCH",
            &format!("{base}/tickets/{closed}"),
            json!({"started_phase": "working"}),
        );
        assert_eq!(status, 400, "{refused}");
        let (_, unchanged) = request("GET", &format!("{base}/tickets/{closed}"), json!({}));
        assert_eq!(unchanged["status"], "completed");

        // HTTP: claim, phase, shelve.
        let slug = create_backlog(&base, "http backlog");

        let (status, claimed) = request(
            "POST",
            &format!("{base}/tickets/{slug}/claim"),
            json!({"worker": "person", "lease_minutes": 15}),
        );
        assert_eq!(status, 200, "{claimed}");
        assert_eq!(claimed["status"], "started");
        assert_eq!(claimed["started_phase"], "analyzing");

        let (status, working) = request(
            "PATCH",
            &format!("{base}/tickets/{slug}"),
            json!({"started_phase": "working"}),
        );
        assert_eq!(status, 200, "{working}");
        assert_eq!(working["claimed_by"], "person");
        assert_eq!(working["started_phase"], "working");
        assert!(working.get("warnings").is_none(), "{working}");

        let (status, shelved) = request(
            "PATCH",
            &format!("{base}/tickets/{slug}"),
            json!({"status": "backlog"}),
        );
        assert_eq!(status, 200, "{shelved}");
        assert!(shelved["claimed_by"].is_null());
        assert!(
            shelved["warnings"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("Released person's claim on {slug}")),
            "{shelved}"
        );

        // MCP through the HTTP backend: the same path.
        let backend = HttpBackend::new(&base, SECRET);
        let mcp_slug = create_backlog(&base, "mcp backlog");
        let (failed, refused) = tool(
            &backend,
            "hotsheet_update",
            json!({"id": closed, "started_phase": "working"}),
        );
        assert!(failed, "{refused}");
        let (failed, claimed) = tool(
            &backend,
            "hotsheet_claim",
            json!({"id": mcp_slug, "worker": "mcp-agent"}),
        );
        assert!(!failed, "{claimed}");
        assert_eq!(claimed["status"], "started");
        let (failed, working) = tool(
            &backend,
            "hotsheet_update",
            json!({"id": mcp_slug, "started_phase": "working"}),
        );
        assert!(!failed, "{working}");
        assert_eq!(working["claimed_by"], "mcp-agent");
        assert_eq!(working["started_phase"], "working");
    })
    .await
    .unwrap();
}

/// HS2-0R7XCR: the provider-connection ticket route answers a refused phase with 400, as
/// the store and checkout routes do, and names a claim its edit released in `warnings`.
#[tokio::test]
async fn hs2_0r7xcr_provider_connection_patch_refuses_a_phase_and_names_a_release() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let store_root = directory.path().join("AA.hs2");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("AA")).unwrap();
    let registry = directory.path().join("checkouts.json");
    let registered = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
        .register(&root, Some("project"), None, vec![store_root.clone()])
        .unwrap();
    let connection = registered.sources[0].connection_id.clone();
    let now = hotsheet_model::Timestamp::new("2026-11-26T00:00:00Z");
    let parked = hotsheet_ticketing::ops::create(
        &store,
        hotsheet_model::Ulid::new(),
        "AA",
        now.clone(),
        hotsheet_ticketing::NewTicket {
            title: "parked".into(),
            status: hotsheet_model::Status::Backlog,
            ..Default::default()
        },
    )
    .unwrap();
    // HS2-QZVKDV: a phase alone starts open work, so closed work carries the refusal.
    let finished = hotsheet_ticketing::ops::create(
        &store,
        hotsheet_model::Ulid::new(),
        "AA",
        now.clone(),
        hotsheet_ticketing::NewTicket {
            title: "finished".into(),
            status: hotsheet_model::Status::Completed,
            ..Default::default()
        },
    )
    .unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(directory.path().join("no-codex-home"))
        .with_checkout_registry(&registry);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    tokio::task::spawn_blocking(move || {
        let finished_uri = format!("{base}/providers/{connection}/tickets/{}", finished.id);
        let (status, refused) =
            request("PATCH", &finished_uri, json!({"started_phase": "working"}));
        assert_eq!(status, 400, "{refused}");
        assert!(
            refused["error"].as_str().unwrap().contains("not Started"),
            "{refused}"
        );
        let (_, unchanged) = request("GET", &finished_uri, json!({}));
        assert_eq!(unchanged["status"], "completed");
        let uri = format!("{base}/providers/{connection}/tickets/{}", parked.id);

        let (status, claimed) = request(
            "POST",
            &format!("{base}/tickets/{}/claim", parked.slug),
            json!({"worker": "person"}),
        );
        assert_eq!(status, 200, "{claimed}");
        assert_eq!(claimed["status"], "started");
        let (status, working) = request("PATCH", &uri, json!({"started_phase": "working"}));
        assert_eq!(status, 200, "{working}");
        assert_eq!(working["claimed_by"], "person");
        assert!(working.get("warnings").is_none(), "{working}");

        let (status, shelved) = request("PATCH", &uri, json!({"status": "backlog"}));
        assert_eq!(status, 200, "{shelved}");
        assert!(shelved["claimed_by"].is_null());
        assert!(
            shelved["warnings"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("Released person's claim on {}", parked.slug)),
            "{shelved}"
        );
        // A later edit does not repeat the notice for the earlier release.
        let (status, titled) = request("PATCH", &uri, json!({"title": "renamed"}));
        assert_eq!(status, 200, "{titled}");
        assert!(titled.get("warnings").is_none(), "{titled}");
    })
    .await
    .unwrap();
}

/// The text and actor of each stored note, read back over HTTP.
fn activity(base: &str, slug: &str) -> Vec<(Value, Value)> {
    let mut response = hotsheet_http::run(
        &hotsheet_http::build(hotsheet_http::config()),
        "GET",
        &format!("{base}/tickets/{slug}"),
        &[("x-hotsheet-secret", SECRET)],
        None,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let ticket: Value =
        serde_json::from_str(&response.body_mut().read_to_string().unwrap()).unwrap();
    ticket["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| (note["text"].clone(), note["actor"].clone()))
        .collect()
}

fn start_activity(actor: &Value) -> Vec<(Value, Value)> {
    vec![
        (
            json!("Status changed from Not Started to Started"),
            actor.clone(),
        ),
        (
            json!("Started phase changed from Unspecified to Analyzing"),
            actor.clone(),
        ),
    ]
}

/// HS2-0YMSNB: over a real server socket, the Started and Analyzing activity a claim writes
/// names the claiming actor: `POST /tickets/{id}/claim` and `POST /claim-next` with an
/// `actor` body, and MCP `hotsheet_claim` through the HTTP backend with `actor_role` /
/// `actor_id`. A claim without an actor stays unattributed, and a malformed actor is a 400
/// that writes nothing.
#[tokio::test]
async fn hs2_0ymsnb_http_and_mcp_claim_activity_names_the_actor() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(directory.path(), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(directory.path().join("no-codex-home"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });

    tokio::task::spawn_blocking(move || {
        let ai = json!({"role": "ai", "id": "synthetic-worker"});
        let create = |title: &str| {
            let (status, created) =
                request("POST", &format!("{base}/tickets"), json!({"title": title}));
            assert_eq!(status, 201, "{created}");
            created["slug"].as_str().unwrap().to_owned()
        };

        // A malformed actor is refused before the claim writes anything.
        let refused = create("refused actor");
        let (status, error) = request(
            "POST",
            &format!("{base}/tickets/{refused}/claim"),
            json!({"worker": "w", "actor": {"role": "robot"}}),
        );
        assert_eq!(status, 400, "{error}");
        assert!(activity(&base, &refused).is_empty());

        let exact = create("exact claim");
        let (status, claimed) = request(
            "POST",
            &format!("{base}/tickets/{exact}/claim"),
            json!({"worker": "synthetic-worker", "actor": ai}),
        );
        assert_eq!(status, 200, "{claimed}");
        assert_eq!(activity(&base, &exact), start_activity(&ai));

        // The refused ticket is next in the queue; claim-next names the actor too.
        let (status, next) = request(
            "POST",
            &format!("{base}/claim-next"),
            json!({"worker": "synthetic-worker", "actor": ai}),
        );
        assert_eq!(status, 200, "{next}");
        assert_eq!(next["slug"], refused.as_str());
        assert_eq!(activity(&base, &refused), start_activity(&ai));

        let over_mcp = create("mcp claim");
        let (failed, claimed) = tool(
            &HttpBackend::new(&base, SECRET),
            "hotsheet_claim",
            json!({"id": over_mcp, "worker": "synthetic-worker",
                   "actor_role": "ai", "actor_id": "synthetic-worker"}),
        );
        assert!(!failed, "{claimed}");
        assert_eq!(activity(&base, &over_mcp), start_activity(&ai));

        // No actor: unattributed, as before.
        let anonymous = create("no actor");
        let (status, claimed) = request(
            "POST",
            &format!("{base}/tickets/{anonymous}/claim"),
            json!({"worker": "w"}),
        );
        assert_eq!(status, 200, "{claimed}");
        assert_eq!(activity(&base, &anonymous), start_activity(&Value::Null));
    })
    .await
    .unwrap();
}
