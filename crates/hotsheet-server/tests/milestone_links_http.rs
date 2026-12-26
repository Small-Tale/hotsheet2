//! Ticket milestone links and due dates over the real router (HS2-A820C1, docs/38 §38.2-§38.6):
//! the `milestone` and `due_on` fields on create, update and batch through a checkout (titles
//! resolved by its registry) and a store (ids only); the list filters; roll-ups in the
//! milestone list and show; Delete Milestone… (clears members first) and Move Open Tickets
//! to…; the explicit refusal from a provider without the capability before any request; and
//! ticket change events naming the old and new milestone. Synthetic tickets only.

#[path = "../../test-support/git_failure.rs"]
mod git_failure;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_extsync::{GitHubConfig, GitHubProvider, GitHubTransport, HttpResponse};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[path = "support/change_feed.rs"]
mod change_feed;

const SECRET: &str = "synthetic-secret";

async fn send(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn ok(router: &axum::Router, method: &str, uri: &str, body: Option<Value>) -> Value {
    let (status, value) = send(router, method, uri, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {value}");
    value
}

async fn refused(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
    status: StatusCode,
    code: &str,
) {
    let (got, value) = send(router, method, uri, body).await;
    assert_eq!(got, status, "{method} {uri}: {value}");
    assert_eq!(value["code"], code, "{value}");
}

/// Checkout responses wrap the ticket as `{store, ticket}`; store routes return it bare.
fn ticket(value: &Value) -> &Value {
    value.get("ticket").unwrap_or(value)
}

fn slugs(rows: &Value) -> Vec<String> {
    let rows = rows
        .as_array()
        .or_else(|| rows["items"].as_array())
        .unwrap_or_else(|| panic!("rows: {rows}"));
    let mut slugs: Vec<String> = rows
        .iter()
        .map(|row| ticket(row)["slug"].as_str().unwrap().to_owned())
        .collect();
    slugs.sort();
    slugs
}

/// A GitHub fake that serves one issue and counts writes.
#[derive(Default)]
struct OneIssue {
    writes: Mutex<usize>,
}

impl GitHubTransport for OneIssue {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        _: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let path = url.split('?').next().unwrap_or(url);
        let reply = |status: u16, body: Value| HttpResponse {
            status,
            headers: HashMap::new(),
            body: body.to_string(),
        };
        if method != "GET" {
            *self.writes.lock().unwrap() += 1;
            return Ok(reply(500, json!({ "message": "no write expected" })));
        }
        let issue = json!({
            "number": 42, "title": "Synthetic issue", "body": "body",
            "state": "open", "state_reason": null,
            "html_url": "https://github.test/acme/repo/issues/42",
            "created_at": "2026-11-03T00:00:00Z", "updated_at": "2026-11-03T00:01:00Z",
            "closed_at": null, "labels": [], "assignees": [], "pull_request": null
        });
        if path.ends_with("/repos/acme/repo/issues/42") {
            return Ok(reply(200, issue));
        }
        if path.ends_with("/repos/acme/repo/issues") {
            return Ok(reply(200, json!([issue])));
        }
        if path.ends_with("/comments") || path.ends_with("/events") || path.ends_with("/timeline") {
            return Ok(reply(200, json!([])));
        }
        Ok(reply(404, json!({ "message": "Not Found" })))
    }
}

struct Project {
    _dir: tempfile::TempDir,
    router: axum::Router,
    /// `/checkouts/{id}`.
    base: String,
    root: std::path::PathBuf,
    git: Vec<String>,
    transport: Arc<OneIssue>,
}

/// HS2-6WW0JV: this test's own uniquely named directory, kept in [`Project`] so it lives
/// exactly as long as the test. It stays under the system temp directory: a folder inside the
/// build tree would sit inside the source checkout's Git repository, and the folders this test
/// opens must start outside any repository.
fn test_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("hs2-milestone-links-{}-", std::process::id()))
        .tempdir()
        .unwrap()
}

/// HS2-6WW0JV: `git init` with no template directory, so it copies nothing from the shared
/// Git installation. Under a loaded full run, copying the template's `info/exclude` failed and
/// left a half-made repository.
const INIT_WITHOUT_TEMPLATE: &str = "--template=";

/// A checkout linking two Git stores and one GitHub connection.
fn project() -> Project {
    let dir = test_dir();
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let store_roots: Vec<_> = ["AA", "BB"]
        .into_iter()
        .map(|prefix| {
            let store_root = dir.path().join(format!("{prefix}.hs2"));
            FsStore::init_git(&store_root, &StoreMetadata::new(prefix)).unwrap();
            store_root
        })
        .collect();
    let registry = dir.path().join("checkouts.json");
    let registered = CheckoutRegistry::new(&registry)
        .register(&root, Some("project"), None, store_roots.clone())
        .unwrap();
    let git: Vec<String> = registered
        .sources
        .iter()
        .map(|source| source.connection_id.clone())
        .collect();
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    let entry = saved["checkouts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["id"] == registered.id)
        .unwrap();
    entry["sources"].as_array_mut().unwrap().push(
        json!({ "connection_id": "github-main", "provider": "github", "locator": "acme/repo" }),
    );
    std::fs::write(&registry, serde_json::to_vec(&saved).unwrap()).unwrap();
    let transport = Arc::new(OneIssue::default());
    let provider = GitHubProvider::new(
        GitHubConfig::new("github-main", "acme/repo", "fixture-token"),
        transport.clone(),
    );
    let state = AppState::new(FsStore::open(&store_roots[0]).unwrap(), SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(&registry)
        .with_ticket_provider(Arc::new(provider));
    Project {
        _dir: dir,
        router: app(state),
        base: format!("/checkouts/{}", registered.id),
        root,
        git,
        transport,
    }
}

impl Project {
    async fn create(&self, source: usize, title: &str, extra: Value) -> Value {
        let mut body = json!({ "title": title, "details": "Synthetic details." });
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        let (status, value) = send(
            &self.router,
            "POST",
            &format!("{}/tickets?source={}", self.base, self.git[source]),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        ticket(&value).clone()
    }

    async fn patch(&self, t: &Value, body: Value) -> Value {
        let uri = format!(
            "{}/tickets/{}",
            self.base,
            t["qualified_id"].as_str().unwrap()
        );
        ticket(&ok(&self.router, "PATCH", &uri, Some(body)).await).clone()
    }

    async fn milestone(&self, title: &str, due: Option<&str>) -> String {
        let (status, created) = send(
            &self.router,
            "POST",
            &format!("{}/milestones", self.base),
            Some(json!({ "title": title, "due_on": due })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created["milestone"]["id"].as_str().unwrap().to_owned()
    }

    async fn list(&self, query: &str) -> Vec<String> {
        slugs(
            &ok(
                &self.router,
                "GET",
                &format!("{}/tickets?{query}", self.base),
                None,
            )
            .await,
        )
    }

    /// The ticket events after `cursor` with a milestone move, and the new mark.
    async fn moves(&self, cursor: &change_feed::Mark) -> (Vec<(String, Value)>, change_feed::Mark) {
        let (polled, cursor) = self.poll_changes(cursor, 0).await;
        (milestone_moves(&polled), cursor)
    }

    async fn change_mark(&self) -> change_feed::Mark {
        change_feed::mark(|uri: String| async move { ok(&self.router, "GET", &uri, None).await })
            .await
    }

    /// HS2-WFNQKA: read change events with the fixture's own channel mark. A `timeout_ms`
    /// wait applies to the `tickets` channel.
    async fn poll_changes(
        &self,
        cursor: &change_feed::Mark,
        timeout_ms: u64,
    ) -> (Value, change_feed::Mark) {
        let (events, next) = change_feed::since_waiting(
            |uri: String| async move { ok(&self.router, "GET", &uri, None).await },
            cursor,
            Some("tickets"),
            timeout_ms,
        )
        .await;
        (json!({ "events": events }), next)
    }

    /// Follow the returned cursor when the watcher has not published all expected moves yet.
    async fn awaited_moves(
        &self,
        cursor: &change_feed::Mark,
        count: usize,
    ) -> (Vec<(String, Value)>, change_feed::Mark) {
        let (first, mut cursor) = self.poll_changes(cursor, 0).await;
        let mut pages = vec![first];
        let mut moves = milestone_moves(&pages[0]);
        let elapsed = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while moves.len() < count {
                let (page, next) = self.poll_changes(&cursor, 500).await;
                cursor = next;
                moves.extend(milestone_moves(&page));
                pages.push(page);
            }
        })
        .await;
        assert!(
            elapsed.is_ok(),
            "missing expected milestone moves: {moves:?}; pages: {pages:?}"
        );
        (moves, cursor)
    }
}

fn milestone_moves(polled: &Value) -> Vec<(String, Value)> {
    polled["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event.get("milestone").is_some())
        .map(|event| {
            (
                event["slug"].as_str().unwrap().to_owned(),
                event["milestone"].clone(),
            )
        })
        .collect()
}

fn slug(t: &Value) -> String {
    t["slug"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn hs2_a820c1_checkout_links_resolve_titles_keep_updated_at_and_announce_moves() {
    let p = project();
    let router = &p.router;
    let alpha = p.milestone("Alpha Release", Some("2026-12-04")).await;
    let beta = p.milestone("Beta", None).await;
    let cursor = p.change_mark().await;

    // Create into a milestone by title, in either store; a title never creates one.
    let a = p
        .create(
            0,
            "a",
            json!({ "milestone": "alpha  release", "due_on": "2026-11-20" }),
        )
        .await;
    assert_eq!(a["milestone"], alpha.as_str());
    assert_eq!(a["due_on"], "2026-11-20");
    let b = p.create(1, "b", json!({ "milestone": alpha })).await;
    let c = p.create(1, "c", json!({})).await;
    assert!(
        c.get("milestone").is_none(),
        "an unlinked ticket omits the key"
    );
    refused(
        router,
        "POST",
        &format!("{}/tickets?source={}", p.base, p.git[0]),
        Some(json!({ "title": "x", "milestone": "No Such Milestone" })),
        StatusCode::NOT_FOUND,
        "milestone_not_found",
    )
    .await;
    refused(
        router,
        "POST",
        &format!("{}/tickets?source={}", p.base, p.git[0]),
        Some(json!({ "title": "x", "due_on": "2026-02-30" })),
        StatusCode::BAD_REQUEST,
        "invalid_due_on",
    )
    .await;
    assert_eq!(
        ok(
            router,
            "GET",
            &format!("{}/milestones?all=true", p.base),
            None
        )
        .await["milestones"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "no milestone was created by a link"
    );

    // Relink c, then b; neither changes updated_at; each change event names from and to.
    let (created_moves, cursor) = p.awaited_moves(&cursor, 2).await;
    assert_eq!(
        created_moves,
        vec![
            (slug(&a), json!({ "from": null, "to": alpha })),
            (slug(&b), json!({ "from": null, "to": alpha })),
        ]
    );
    let linked = p.patch(&c, json!({ "milestone": "Beta" })).await;
    assert_eq!(linked["milestone"], beta.as_str());
    assert_eq!(
        linked["updated_at"], c["updated_at"],
        "a link is not content"
    );
    let moved = p
        .patch(&b, json!({ "milestone": beta, "due_on": "2026-12-01" }))
        .await;
    assert_eq!(moved["updated_at"], b["updated_at"]);
    let (moves, cursor) = p.awaited_moves(&cursor, 2).await;
    assert_eq!(
        moves,
        vec![
            (slug(&c), json!({ "from": null, "to": beta })),
            (slug(&b), json!({ "from": alpha, "to": beta })),
        ]
    );
    // Repeating a link changes nothing and names no move; a title edit names none either.
    p.patch(&b, json!({ "milestone": "beta" })).await;
    p.patch(&b, json!({ "title": "b renamed" })).await;
    let (moves, cursor) = p.moves(&cursor).await;
    assert!(moves.is_empty(), "{moves:?}");
    // Clearing with null names the move to none.
    let cleared = p.patch(&c, json!({ "milestone": null })).await;
    assert!(cleared.get("milestone").is_none());
    let (moves, _) = p.awaited_moves(&cursor, 1).await;
    assert_eq!(moves, vec![(slug(&c), json!({ "from": beta, "to": null }))]);

    // List filters across both stores: by title, by id, has/none, effective due.
    assert_eq!(p.list("milestone=alpha%20release").await, vec![slug(&a)]);
    assert_eq!(p.list(&format!("milestone={beta}")).await, vec![slug(&b)]);
    // Unlinked: c, and the GitHub issue (a source without the capability reads unlinked).
    let unlinked = p.list("has_milestone=false").await;
    assert!(unlinked.contains(&slug(&c)), "{unlinked:?}");
    assert!(!unlinked.contains(&slug(&a)) && !unlinked.contains(&slug(&b)));
    assert_eq!(unlinked.len(), 2, "{unlinked:?}");
    assert!(p.list("milestone=nothing").await.is_empty());
    // a is due 2026-11-20 (own date, earlier than Alpha's); b is due 2026-12-01.
    assert_eq!(p.list("due_before=2026-11-30").await, vec![slug(&a)]);
    let mut both = vec![slug(&a), slug(&b)];
    both.sort();
    assert_eq!(p.list("due_before=2026-12-01").await, both);
    refused(
        router,
        "GET",
        &format!("{}/tickets?due_before=soon", p.base),
        None,
        StatusCode::BAD_REQUEST,
        "invalid_due_on",
    )
    .await;
    // The milestone's own date lends itself to an undated member.
    let d = p
        .create(0, "d", json!({ "milestone": "Alpha Release" }))
        .await;
    assert!(
        p.list("due_before=2026-12-04").await.contains(&slug(&d)),
        "effective due from the open milestone"
    );
    ok(
        router,
        "POST",
        &format!("{}/milestones/{alpha}/close", p.base),
        None,
    )
    .await;
    assert!(
        !p.list("due_before=2026-12-04").await.contains(&slug(&d)),
        "a closed milestone lends no date"
    );
}

#[tokio::test]
async fn hs2_g07kzx_shared_settings_change_rollups_and_reset_to_defaults() {
    let p = project();
    let router = &p.router;
    let setting = format!("{}/settings/milestone_rollup_thresholds", p.base);
    let id = p.milestone("Thresholds", Some("2099-01-01")).await;
    let milestone = format!("{}/milestones/{id}", p.base);
    let started = p.create(0, "In progress", json!({ "milestone": id })).await;
    p.patch(&started, json!({ "status": "started" })).await;
    let done = p.create(1, "Finished", json!({ "milestone": id })).await;
    p.patch(
        &done,
        json!({
            "status": "completed", "note": "## Confidence\n75",
            "note_confidence": 75, "actor_role": "ai", "actor_id": "test", "no_commit": true
        }),
    )
    .await;

    let read = || ok(router, "GET", &milestone, None);
    let write = |thresholds| {
        ok(
            router,
            "PUT",
            &setting,
            Some(json!({ "scope": "shared", "value": thresholds })),
        )
    };
    let initial = read().await;
    assert_eq!(initial["rollup"]["risk"], json!([]));
    assert_eq!(initial["rollup"]["progress"]["percent"], 50);
    assert_eq!(initial["rollup"]["health"], "on_track");

    write(json!({ "stale_hours": 0, "confidence_floor": 76 })).await;
    let changed = read().await;
    let risk = changed["rollup"]["risk"].as_array().unwrap();
    assert!(risk.iter().any(|signal| signal["code"] == "stale"));
    assert!(risk.iter().any(|signal| signal["code"] == "low_confidence"));

    for floor in [49, 50, 51] {
        write(json!({
            "confidence_floor": 75,
            "due_soon_days": u32::MAX,
            "due_soon_percent": floor
        }))
        .await;
        let shown = read().await;
        assert_eq!(shown["rollup"]["risk"], json!([]));
        assert_eq!(
            shown["rollup"]["health"],
            if floor > 50 { "at_risk" } else { "on_track" }
        );
    }

    for value in [
        json!([48, 70, 7, 80]),
        json!({ "stale_hours": -1 }),
        json!({ "due_soon_days": 1.5 }),
        json!({ "confidence_floor": 101 }),
        json!({ "due_soon_percent": 101 }),
        json!({ "unknown": 10 }),
    ] {
        let (status, _) = send(
            router,
            "PUT",
            &setting,
            Some(json!({ "scope": "shared", "value": value })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    refused(
        router,
        "PUT",
        &setting,
        Some(json!({ "scope": "local", "value": {} })),
        StatusCode::BAD_REQUEST,
        "scope_not_allowed",
    )
    .await;
    assert_eq!(read().await["rollup"]["health"], "at_risk");
    ok(router, "DELETE", &format!("{setting}?scope=shared"), None).await;
    assert_eq!(read().await["rollup"], initial["rollup"]);
}

#[tokio::test]
async fn hs2_zaf8av_threshold_writes_and_reset_replay_only_effective_checkout_changes() {
    let p = project();
    let router = &p.router;
    let threshold = format!("{}/settings/milestone_rollup_thresholds", p.base);
    let reset = format!("{threshold}?scope=shared");
    let checkout_id = p.base.strip_prefix("/checkouts/").unwrap();
    let other_root = p._dir.path().join("other-project");
    std::fs::create_dir(&other_root).unwrap();
    let other = ok(
        router,
        "POST",
        "/checkouts",
        Some(json!({"root": other_root})),
    )
    .await;
    assert_ne!(other["id"], checkout_id);
    let cursor = p.change_mark().await;
    let put = |value| {
        ok(
            router,
            "PUT",
            &threshold,
            Some(json!({"scope": "shared", "value": value})),
        )
    };
    let changes = async |cursor: &change_feed::Mark| {
        let (page, next) = p.poll_changes(cursor, 0).await;
        let ids = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == "milestones_changed")
            .map(|event| {
                assert_eq!(event["id"], event["store"], "{event}");
                assert!(event["message"].is_null(), "{event}");
                event["id"].as_str().unwrap().to_owned()
            })
            .collect::<Vec<_>>();
        (ids, next)
    };

    put(json!({})).await;
    let (events, cursor) = changes(&cursor).await;
    assert!(events.is_empty(), "{events:?}");
    put(json!({"stale_hours": 0})).await;
    let (events, cursor) = changes(&cursor).await;
    assert_eq!(events, [checkout_id]);

    put(json!({"stale_hours": 0, "confidence_floor": 70})).await;
    let (status, _) = send(
        router,
        "PUT",
        &threshold,
        Some(json!({"scope":"shared", "value":{"confidence_floor":101}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (events, cursor) = changes(&cursor).await;
    assert!(events.is_empty(), "{events:?}");

    ok(router, "DELETE", &reset, None).await;
    ok(router, "DELETE", &reset, None).await;
    let (events, _) = changes(&cursor).await;
    assert_eq!(events, [checkout_id]);
}

#[tokio::test]
async fn hs2_zaf8av_reopening_a_folder_after_git_init_upgrades_its_watcher() {
    let p = project();
    let root = p._dir.path().join("upgradable-folder");
    std::fs::create_dir(&root).unwrap();
    let open = || {
        ok(
            &p.router,
            "POST",
            "/projects/open",
            Some(json!({"root": root, "stores": []})),
        )
    };
    let first = open().await;
    let id = first["checkout"]["id"].as_str().unwrap();
    let status_path = format!("/checkouts/{id}/repository/status");
    let settings_path = format!("/checkouts/{id}/settings/milestone_rollup_thresholds");
    let status = || ok(&p.router, "GET", &status_path, None);
    let put = |value| {
        ok(
            &p.router,
            "PUT",
            &settings_path,
            Some(json!({"scope": "shared", "value": value})),
        )
    };
    let count_events = |page: &Value, kind: &str| {
        page["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == kind && event["store"] == id && event["id"] == id)
            .count()
    };
    assert_eq!(status().await["initialized"], false);
    let cursor = p.change_mark().await;
    put(json!({"stale_hours": 0})).await;
    let (page, mut cursor) = p.poll_changes(&cursor, 0).await;
    assert_eq!(count_events(&page, "milestones_changed"), 1);

    let git = |args: &[&str]| {
        let result = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(&root)
            .args(args)
            .output();
        // HS2-1M55MT: a failure reports git's whole stderr, errno and directory state.
        git_failure::expect_success(args, &root, result);
    };
    git(&["init", INIT_WITHOUT_TEMPLATE, "--initial-branch=main"]);
    git(&[
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.test",
        "commit",
        "--allow-empty",
        "-m",
        "Initialize synthetic checkout",
    ]);
    assert_eq!(open().await["checkout"]["id"], id);
    assert_eq!(status().await["branch"], "main");
    put(json!({"stale_hours": 0, "confidence_floor": 70})).await;

    // The watcher starts off the request path. Each attempted branch change gives it
    // another opportunity after its baseline read, and a replay page confirms detection.
    let mut detected = false;
    for branch in ["after-init", "another-branch", "final-branch"] {
        git(&["switch", "-c", branch]);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline {
            let (page, next) = p.poll_changes(&cursor, 500).await;
            cursor = next;
            assert_eq!(count_events(&page, "milestones_changed"), 0);
            if count_events(&page, "repository_changed") > 0 {
                assert_eq!(status().await["branch"], branch);
                detected = true;
                break;
            }
        }
        if detected {
            break;
        }
    }
    assert!(
        detected,
        "the reopened checkout never reported a Git branch change"
    );

    put(json!({"stale_hours": 24})).await;
    let (page, cursor) = p.poll_changes(&cursor, 0).await;
    assert_eq!(count_events(&page, "milestones_changed"), 1);
    let (page, _) = p.poll_changes(&cursor, 500).await;
    assert_eq!(count_events(&page, "milestones_changed"), 0);
}

#[tokio::test]
async fn hs2_p6y5bn_checkout_settings_publish_only_shared_changes() {
    let p = project();
    let alpha = p.milestone("Alpha", None).await;
    let beta = p.milestone("Beta", None).await;
    let settings = format!("{}/milestone-settings", p.base);
    let order = format!("{settings}/order");
    let pin = format!("{settings}/{beta}/pin");
    let denied = p
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(settings.as_str())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    let initial = ok(&p.router, "GET", &settings, None).await;
    assert_eq!(
        initial,
        json!({"milestones":[{"id":alpha, "title":"Alpha"},{"id":beta,"title":"Beta"}],"pinned_ids":[]})
    );
    let cursor = p.change_mark().await;
    let (status, _) = send(
        &p.router,
        "PUT",
        &pin,
        Some(json!({"pinned":true,"requester":"other"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let pinned = ok(&p.router, "PUT", &pin, Some(json!({"pinned":true}))).await;
    assert_eq!(pinned["pinned_ids"], json!([beta]));
    let remote = p
        .router
        .clone()
        .layer(axum::Extension(
            hotsheet_server::tls::CertificateAuthenticated,
        ))
        .layer(axum::Extension(
            hotsheet_server::tls::CertificateFingerprint("synthetic-other-device".to_owned()),
        ));
    assert_eq!(ok(&remote, "GET", &settings, None).await, initial);
    assert_eq!(
        ok(&p.router, "PUT", &pin, Some(json!({"pinned":true}))).await,
        pinned
    );
    let (quiet, _) = p.poll_changes(&cursor, 0).await;
    assert_eq!(quiet["events"], json!([]));

    let movement = json!({"milestone_id":beta,"target_id":alpha,"placement":"before"});
    let moved = ok(&p.router, "PATCH", &order, Some(movement.clone())).await;
    assert_eq!(moved["milestones"][0]["id"], beta);
    assert_eq!(moved["pinned_ids"], json!([beta]));
    let remote_moved = ok(&remote, "GET", &settings, None).await;
    assert_eq!(remote_moved["milestones"], moved["milestones"]);
    assert_eq!(remote_moved["pinned_ids"], json!([]));
    let (page, cursor) = p.poll_changes(&cursor, 0).await;
    let checkout = p.base.strip_prefix("/checkouts/").unwrap();
    assert!(
        page["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["kind"] == "milestones_changed" && event["store"] == checkout)
    );
    assert_eq!(ok(&p.router, "PATCH", &order, Some(movement)).await, moved);
    assert_eq!(p.poll_changes(&cursor, 0).await.0["events"], json!([]));
    assert_eq!(ok(&p.router, "GET", &settings, None).await, moved);
    let unpinned = ok(&p.router, "PUT", &pin, Some(json!({"pinned":false}))).await;
    assert_eq!(unpinned["pinned_ids"], json!([]));
    refused(
        &p.router,
        "PUT",
        &format!("{settings}/ZZZZZZZZZZ/pin"),
        Some(json!({"pinned":true})),
        StatusCode::NOT_FOUND,
        "milestone_not_found",
    )
    .await;
}

#[tokio::test]
async fn hs2_p6y5bn_settings_and_order_stay_addressable_as_milestone_titles() {
    let p = project();
    for (title, reference) in [("Settings", "settings"), ("Order", "order")] {
        let id = p.milestone(title, None).await;
        let uri = format!("{}/milestones/{reference}", p.base);
        assert_eq!(ok(&p.router, "GET", &uri, None).await["id"], id);
        let edited = ok(
            &p.router,
            "PATCH",
            &uri,
            Some(json!({"description": "Synthetic description"})),
        )
        .await;
        assert_eq!(edited["milestone"]["id"], id);
        assert_eq!(edited["changed"], true);
        assert_eq!(ok(&p.router, "DELETE", &uri, None).await["changed"], true);
        refused(
            &p.router,
            "GET",
            &uri,
            None,
            StatusCode::NOT_FOUND,
            "milestone_not_found",
        )
        .await;
    }
}

#[tokio::test]
async fn hs2_a820c1_rollups_close_move_open_and_delete_through_the_routes() {
    let p = project();
    let router = &p.router;
    let base = format!("{}/milestones", p.base);
    let alpha = p.milestone("Alpha", Some("2026-01-15")).await;
    let beta = p.milestone("Beta", None).await;
    let a = p.create(0, "a", json!({ "milestone": alpha })).await;
    let b = p.create(1, "b", json!({ "milestone": alpha })).await;
    let done = p.create(1, "done", json!({ "milestone": alpha })).await;
    p.patch(&done, json!({ "status": "completed" })).await;
    // An id another project's registry holds: listed as unknown, never dropped.
    // (the default store is the checkout's first store and takes ids as given).
    let (status, foreign) = send(
        router,
        "POST",
        "/tickets",
        Some(json!({ "title": "foreign", "details": "x", "milestone": "ZZZZZZZZZZ" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{foreign}");
    refused(
        router,
        "POST",
        &format!("{}/tickets?source={}", p.base, p.git[0]),
        Some(json!({ "title": "x", "milestone": "ZZZZZZZZZY" })),
        StatusCode::NOT_FOUND,
        "milestone_not_found",
    )
    .await;

    let listed = ok(router, "GET", &base, None).await;
    assert_eq!(listed["time_zone"], "UTC");
    let rows = listed["milestones"].as_array().unwrap();
    let ids: Vec<&str> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec![alpha.as_str(), beta.as_str(), "ZZZZZZZZZZ"]);
    let rollup = &rows[0]["rollup"];
    assert_eq!(rollup["progress"]["members"], 3);
    assert_eq!(rollup["progress"]["finished"], 1);
    assert_eq!(rollup["progress"]["percent"], 33);
    assert_eq!(rollup["health"], "off_track", "{rollup}");
    assert_eq!(rollup["overdue"], true);
    assert_eq!(rows[1]["rollup"]["progress"]["members"], 0);
    assert!(rows[1]["rollup"]["progress"].get("percent").is_none());
    assert_eq!(rows[2]["state"], "unknown");
    assert_eq!(rows[2]["named"], false);
    assert_eq!(rows[2]["title"], "Milestone ZZZZZZZZZZ");
    let shown = ok(router, "GET", &format!("{base}/ZZZZZZZZZZ"), None).await;
    assert_eq!(shown["rollup"]["progress"]["members"], 1);

    // Closing with open members is allowed; the response names them.
    let closed = ok(router, "POST", &format!("{base}/{alpha}/close"), None).await;
    let open: Vec<&str> = closed["open_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["slug"].as_str().unwrap())
        .collect();
    let mut expected = vec![a["slug"].as_str().unwrap(), b["slug"].as_str().unwrap()];
    expected.sort_unstable();
    assert_eq!(open, expected);
    assert_eq!(closed["milestone"]["rollup"]["health"], "done");

    // Move Open Tickets to…: the open ones move, the finished one stays.
    let moved = ok(
        router,
        "POST",
        &format!("{base}/{alpha}/move-open"),
        Some(json!({ "to": "beta" })),
    )
    .await;
    assert_eq!(
        (moved["updated"].as_u64(), moved["changed"].as_bool()),
        (Some(2), Some(true))
    );
    assert_eq!(p.list(&format!("milestone={beta}")).await, expected);
    assert_eq!(
        p.list(&format!("milestone={alpha}")).await,
        vec![slug(&done)]
    );
    let again = ok(
        router,
        "POST",
        &format!("{base}/{alpha}/move-open"),
        Some(json!({ "to": beta })),
    )
    .await;
    assert_eq!(again["changed"], false);
    refused(
        router,
        "POST",
        &format!("{base}/{alpha}/move-open"),
        Some(json!({ "to": "gamma" })),
        StatusCode::NOT_FOUND,
        "milestone_not_found",
    )
    .await;

    // Delete Milestone…: every member is cleared first, then the file goes.
    let deleted = ok(router, "DELETE", &format!("{base}/beta"), None).await;
    assert_eq!(deleted["updated"], 2);
    assert!(
        !p.root
            .join(format!(".hotsheet2/milestones/{beta}.json"))
            .exists()
    );
    assert!(
        p.list("has_milestone=true").await.len() == 2,
        "done and foreign remain"
    );
    refused(
        router,
        "DELETE",
        &format!("{base}/{beta}"),
        None,
        StatusCode::NOT_FOUND,
        "milestone_not_found",
    )
    .await;
    // Deleting an unknown id clears its members only.
    let cleared = ok(router, "DELETE", &format!("{base}/ZZZZZZZZZZ"), None).await;
    assert_eq!(cleared["updated"], 1);
    let refreshed = ok(
        router,
        "GET",
        &format!("/tickets/{}", foreign["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert!(ticket(&refreshed).get("milestone").is_none());
    // A conflicted file refuses delete before any ticket changes.
    std::fs::write(
        p.root.join(format!(".hotsheet2/milestones/{alpha}.json")),
        "{\n<<<<<<< HEAD\n  \"title\": \"A\",\n=======\n  \"title\": \"B\",\n>>>>>>> x\n}\n",
    )
    .unwrap();
    refused(
        router,
        "DELETE",
        &format!("{base}/{alpha}"),
        None,
        StatusCode::CONFLICT,
        "milestone_registry_conflict",
    )
    .await;
    assert_eq!(
        p.list(&format!("milestone={alpha}")).await,
        vec![slug(&done)]
    );
}

#[tokio::test]
async fn hs2_a820c1_stores_take_ids_and_external_sources_refuse_before_any_request() {
    let p = project();
    let router = &p.router;
    // The default store (no registry) takes ids and refuses titles.
    let (status, created) = send(
        router,
        "POST",
        "/tickets",
        Some(json!({ "title": "store", "milestone": "7K3M9P2QXA", "due_on": "2026-12-04" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["milestone"], "7K3M9P2QXA");
    let id = created["id"].as_str().unwrap().to_owned();
    refused(
        router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({ "milestone": "Alpha" })),
        StatusCode::BAD_REQUEST,
        "milestone_registry_required",
    )
    .await;
    let cleared = ok(
        router,
        "PATCH",
        &format!("/tickets/{id}"),
        Some(json!({ "milestone": null, "due_on": null })),
    )
    .await;
    assert!(cleared.get("milestone").is_none() && cleared.get("due_on").is_none());
    // The batch route validates once for the selection.
    refused(
        router,
        "POST",
        "/batch",
        Some(json!({ "ids": [id], "milestone": "Alpha" })),
        StatusCode::BAD_REQUEST,
        "milestone_registry_required",
    )
    .await;
    // A connection route takes ids, as a store does.
    let linked = p.create(0, "connection", json!({})).await;
    refused(
        router,
        "PATCH",
        &format!(
            "/providers/{}/tickets/{}",
            p.git[0],
            linked["id"].as_str().unwrap()
        ),
        Some(json!({ "milestone": "Alpha" })),
        StatusCode::BAD_REQUEST,
        "milestone_registry_required",
    )
    .await;
    let relinked = ok(
        router,
        "PATCH",
        &format!(
            "/providers/{}/tickets/{}",
            p.git[0],
            linked["id"].as_str().unwrap()
        ),
        Some(json!({ "milestone": "7K3M9P2QXA", "due_on": "2027-01-04" })),
    )
    .await;
    assert_eq!(ticket(&relinked)["milestone"], "7K3M9P2QXA");
    assert_eq!(ticket(&relinked)["due_on"], "2027-01-04");

    // Capabilities: Git sources have both; GitHub has neither and refuses before a request.
    let providers = ok(router, "GET", "/providers", None).await;
    let capabilities = |connection: &str| {
        providers
            .as_array()
            .or_else(|| providers["providers"].as_array())
            .unwrap()
            .iter()
            .find(|provider| provider["connection_id"] == connection)
            .map(|provider| provider["capabilities"].clone())
            .unwrap_or_else(|| panic!("{connection}: {providers}"))
    };
    let github = capabilities("github-main");
    assert_eq!(
        (github["milestones"].clone(), github["due_dates"].clone()),
        (json!(false), json!(false))
    );
    for (body, capability) in [
        (json!({ "milestone": "7K3M9P2QXA" }), "milestones"),
        (json!({ "milestone": null }), "milestones"),
        (json!({ "due_on": "2026-12-04" }), "due_dates"),
    ] {
        let (status, value) = send(
            router,
            "PATCH",
            "/providers/github-main/tickets/42",
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}: {value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap()
                .contains(&format!("does not support '{capability}'")),
            "{value}"
        );
    }
    assert_eq!(
        *p.transport.writes.lock().unwrap(),
        0,
        "no request was made"
    );
}

#[tokio::test]
async fn hs2_54pcwk_negated_milestone_title_keeps_unassigned_tickets() {
    let p = project();
    let launch = p.milestone("Launch", None).await;
    let later = p.milestone("Later", None).await;
    let assigned = p
        .create(
            0,
            "Launch work",
            json!({ "milestone": launch, "tags": ["ready"] }),
        )
        .await;
    let other = p
        .create(1, "Later work", json!({ "milestone": later }))
        .await;
    let unassigned = p
        .create(0, "Unassigned work", json!({ "tags": ["ready"] }))
        .await;

    assert_eq!(
        p.list("expr=milestone%3ALaunch").await,
        vec![slug(&assigned)]
    );
    let query = "expr=NOT%20milestone%3ALaunch";
    let page = ok(
        &p.router,
        "GET",
        &format!("{}/tickets?{query}&page_size=10", p.base),
        None,
    )
    .await;
    assert_eq!(page["expression_applied"], true, "{page}");
    let mut expected = vec![slug(&other), slug(&unassigned), "acme/repo#42".into()];
    expected.sort();
    assert_eq!(slugs(&page), expected);

    assert_eq!(
        p.list("expr=NOT%20%28milestone%3ALaunch%20OR%20milestone%3ALater%29%20AND%20tag%3Aready")
            .await,
        vec![slug(&unassigned)]
    );
}

#[tokio::test]
async fn hs2_95heeq_checkout_expressions_combine_due_dates_and_commit_evidence_before_paging() {
    let p = project();
    let milestone = p.milestone("Synthetic release", Some("2001-01-02")).await;
    let inherited = p
        .create(0, "Inherits date", json!({ "milestone": milestone }))
        .await;
    let earlier = p
        .create(
            1,
            "Own date wins",
            json!({ "milestone": milestone, "due_on": "2001-01-01" }),
        )
        .await;
    let future = p
        .create(0, "Future", json!({ "due_on": "2099-01-01" }))
        .await;
    let unassigned = p.create(0, "Missing date", json!({})).await;
    let git = |args: &[&str]| {
        let output = hotsheet_ticketing::git::command()
            .args(args)
            .current_dir(&p.root)
            .env("GIT_AUTHOR_NAME", "Synthetic author")
            .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
            .env("GIT_COMMITTER_NAME", "Synthetic author")
            .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
            .output();
        // HS2-1M55MT: a failure reports git's whole stderr, errno and directory state.
        git_failure::expect_success(args, &p.root, output);
    };
    git(&["init", "--quiet", INIT_WITHOUT_TEMPLATE]);
    git(&[
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        &format!("{} add fixture", slug(&inherited)),
        "-m",
        "Refs: acme/repo#42",
    ]);
    let expr = |raw: &str| {
        use std::fmt::Write as _;
        let mut query = "expr=".to_owned();
        for byte in raw.bytes() {
            write!(query, "%{byte:02X}").unwrap();
        }
        query
    };
    assert_eq!(
        p.list(&expr("NOT has:commit AND due:<2001-01-02")).await,
        vec![slug(&earlier)]
    );
    let refs_only = expr("has:commit AND NOT due:<=9999-12-31");
    assert_eq!(
        p.list(&format!("{refs_only}&sort=created&direction=ascending"))
            .await,
        vec!["acme/repo#42".to_owned()]
    );
    let query = expr("has:commit OR due:>=2099-01-01");
    let first = ok(
        &p.router,
        "GET",
        &format!("{}/tickets?{query}&page_size=2&counts=false", p.base),
        None,
    )
    .await;
    assert_eq!(first["expression_applied"], true, "{first}");
    assert_eq!(first["items"].as_array().unwrap().len(), 2, "{first}");
    let cursor = first["next_cursor"].as_str().unwrap();
    let second = ok(
        &p.router,
        "GET",
        &format!(
            "{}/tickets?{query}&page_size=2&counts=false&cursor={cursor}",
            p.base
        ),
        None,
    )
    .await;
    let mut found = slugs(&first);
    found.extend(slugs(&second));
    found.sort();
    let mut expected = vec![slug(&inherited), slug(&future), "acme/repo#42".to_owned()];
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(
        p.list(&expr("is:overdue AND NOT has:commit")).await,
        vec![slug(&earlier)]
    );

    ok(
        &p.router,
        "POST",
        &format!("{}/milestones/{milestone}/close", p.base),
        None,
    )
    .await;
    let without_due = p.list(&expr("NOT due:<=9999-12-31")).await;
    assert!(without_due.contains(&slug(&inherited)));
    assert!(without_due.contains(&slug(&unassigned)));
    assert!(!without_due.contains(&slug(&earlier)));
    ok(
        &p.router,
        "POST",
        &format!("{}/milestones/{milestone}/reopen", p.base),
        None,
    )
    .await;
    assert!(
        !p.list(&expr("NOT due:<=9999-12-31"))
            .await
            .contains(&slug(&inherited))
    );
}

/// HS2-FK6PBA: a built-in rule's switch (`PUT /automation-built-ins`) and an edit of the setting
/// by another process announce `automation_changed`, as the project's rules do; the same list
/// again announces nothing.
#[tokio::test]
async fn hs2_fk6pba_built_in_rule_writes_announce_automation_changed() {
    let p = project();
    let router = &p.router;
    let checkout_id = p.base.strip_prefix("/checkouts/").unwrap().to_owned();
    let changes = async |cursor: &change_feed::Mark, timeout_ms: u64| {
        let (page, next) = p.poll_changes(cursor, timeout_ms).await;
        let ids = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == "automation_changed")
            .map(|event| event["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        (ids, next)
    };
    let cursor = p.change_mark().await;
    let built_ins = json!({"enabled": ["built-in-choose-milestone"]});
    let path = format!("{}/automation-built-ins", p.base);
    ok(router, "PUT", &path, Some(built_ins.clone())).await;
    let (events, cursor) = changes(&cursor, 0).await;
    assert_eq!(events, std::slice::from_ref(&checkout_id));
    ok(router, "PUT", &path, Some(built_ins)).await;
    let (events, cursor) = changes(&cursor, 0).await;
    assert!(events.is_empty(), "{events:?}");

    // Another process (the CLI) turns the built-in off: the watcher announces it.
    hotsheet_ticketing::Settings::for_project(&p.root)
        .set(
            hotsheet_ticketing::automation_built_ins::SETTING,
            json!([]),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let mut cursor = cursor;
    let mut seen = Vec::new();
    for _ in 0..20 {
        let (events, next) = changes(&cursor, 500).await;
        cursor = next;
        seen.extend(events);
        if !seen.is_empty() {
            break;
        }
    }
    assert_eq!(seen, [checkout_id]);
}

/// HS2-PV2F9H: automation rule and Group new tickets writes through every route, and an edit of
/// the settings file by another process, announce one replayable `automation_changed` for the
/// checkout; an unchanged write announces nothing.
#[tokio::test]
async fn hs2_pv2f9h_automation_setting_writes_announce_automation_changed() {
    let p = project();
    let router = &p.router;
    let checkout_id = p.base.strip_prefix("/checkouts/").unwrap().to_owned();
    let changes = async |cursor: &change_feed::Mark, timeout_ms: u64| {
        let (page, next) = p.poll_changes(cursor, timeout_ms).await;
        let ids = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["kind"] == "automation_changed")
            .map(|event| {
                assert_eq!(event["id"], event["store"], "{event}");
                assert!(event["message"].is_null(), "{event}");
                event["id"].as_str().unwrap().to_owned()
            })
            .collect::<Vec<_>>();
        (ids, next)
    };
    let rules = json!({"rules": [{"id": "triage", "name": "Triage", "when": "type:bug",
        "action": {"kind": "triage", "instructions": "Set a priority."}}]});
    let cursor = p.change_mark().await;

    ok(
        router,
        "PUT",
        &format!("{}/automation-rules", p.base),
        Some(rules.clone()),
    )
    .await;
    let (events, cursor) = changes(&cursor, 0).await;
    assert_eq!(events, std::slice::from_ref(&checkout_id));
    // The same list again changes nothing.
    ok(
        router,
        "PUT",
        &format!("{}/automation-rules", p.base),
        Some(rules),
    )
    .await;
    let (events, cursor) = changes(&cursor, 0).await;
    assert!(events.is_empty(), "{events:?}");

    ok(
        router,
        "PUT",
        &format!("{}/ticket-creation-settings", p.base),
        Some(json!({"auto_group_new_tickets": false})),
    )
    .await;
    let (events, cursor) = changes(&cursor, 0).await;
    assert_eq!(events, std::slice::from_ref(&checkout_id));

    ok(
        router,
        "PUT",
        &format!("{}/settings/auto_group_new_tickets", p.base),
        Some(json!({"scope": "shared", "value": true})),
    )
    .await;
    let (events, cursor) = changes(&cursor, 0).await;
    assert_eq!(events, std::slice::from_ref(&checkout_id));

    // Another process (the CLI) edits the shared settings file: the watcher announces it.
    hotsheet_ticketing::Settings::for_project(&p.root)
        .set(
            hotsheet_ticketing::automation::SETTING,
            json!([]),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let mut cursor = cursor;
    let mut seen = Vec::new();
    for _ in 0..20 {
        let (events, next) = changes(&cursor, 500).await;
        cursor = next;
        seen.extend(events);
        if !seen.is_empty() {
            break;
        }
    }
    assert_eq!(seen, [checkout_id]);
}
