//! Ticket groups over the real router (HS2-PDSHNN, HS2-44W3TP, HS2-8CDFKR, HS2-9KZSD4):
//! the `group` field on create, update, and batch; the `group` / `has_group` list
//! filters; the `/groups` routes for the default store, a hosted store, a provider
//! connection, and a checkout (one namespace across its Git sources, named by the
//! checkout's group registry); the explicit migration; and the explicit refusal from a
//! provider without the `groups` capability. Synthetic tickets only.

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

fn authed(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap()
}

async fn send(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(authed(method, uri, body))
        .await
        .unwrap();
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

fn sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values
}

fn default_store() -> (tempfile::TempDir, axum::Router) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let router = app(AppState::new(store, SECRET.into())
        .unwrap()
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(dir.path().join("checkouts.json")));
    (dir, router)
}

async fn create(router: &axum::Router, uri: &str, title: &str, group: Option<&str>) -> Value {
    let mut body = json!({ "title": title });
    if let Some(group) = group {
        body["group"] = json!(group);
    }
    let (status, value) = send(router, "POST", uri, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    value
}

const ID: &str = "7K3M9P2QXA";
const OTHER_ID: &str = "0000000001";

#[tokio::test]
async fn hs2_9kzsd4_a_store_takes_group_ids_and_refuses_names() {
    let (dir, router) = default_store();
    let first = create(&router, "/tickets", "first", Some(&format!(" {ID} "))).await;
    assert_eq!(first["group"], ID);
    let second = create(&router, "/tickets", "second", None).await;
    assert_eq!(
        second["group"],
        Value::Null,
        "detail serializes null like blocked_reason"
    );
    assert!(second.as_object().unwrap().contains_key("group"));
    let slug = |value: &Value| value["slug"].as_str().unwrap().to_owned();
    // A store has no registry: a name is refused, never stored as a name.
    for (method, uri, body) in [
        (
            "POST",
            "/tickets".to_string(),
            json!({ "title": "named", "group": "Sprint" }),
        ),
        (
            "PATCH",
            format!("/tickets/{}", slug(&second)),
            json!({ "group": "Sprint" }),
        ),
        (
            "POST",
            "/batch".to_string(),
            json!({ "ids": [slug(&second)], "group": "Sprint" }),
        ),
    ] {
        let (status, error) = send(&router, method, &uri, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {uri}: {error}");
        assert_eq!(error["code"], "group_registry_required", "{method} {uri}");
    }
    let (status, error) = send(
        &router,
        "PATCH",
        &format!("/tickets/{}", slug(&second)),
        Some(json!({ "group": "a\nb" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let joined = ok(
        &router,
        "PATCH",
        &format!("/tickets/{}", slug(&second)),
        Some(json!({ "group": ID })),
    )
    .await;
    assert_eq!(joined["group"], ID);
    assert_eq!(
        joined["updated_at"], second["updated_at"],
        "regrouping keeps updated_at"
    );
    let rows = ok(&router, "GET", &format!("/tickets?group={ID}"), None).await;
    assert_eq!(slugs(&rows), sorted(vec![slug(&first), slug(&second)]));
    let rows = ok(&router, "GET", "/tickets?group=Sprint", None).await;
    assert!(slugs(&rows).is_empty(), "a name alone finds no id: {rows}");
    let rows = ok(&router, "GET", "/tickets?has_group=false", None).await;
    assert!(slugs(&rows).is_empty());

    // The list shows the id under a placeholder; rename needs a project.
    assert_eq!(
        ok(&router, "GET", "/groups", None).await,
        json!({ "registry": false, "groups": [{
            "id": ID, "name": format!("Group {ID}"), "count": 2,
            "named": false, "legacy": false, "duplicate": false,
        }] })
    );
    let (status, error) = send(
        &router,
        "POST",
        "/groups/rename",
        Some(json!({ "group": ID, "to": "Sprint" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "group_registry_required");

    // Merge and ungroup work by id.
    ok(
        &router,
        "POST",
        "/batch",
        Some(json!({ "ids": [slug(&second)], "group": OTHER_ID })),
    )
    .await;
    let (status, error) = send(
        &router,
        "POST",
        "/groups/merge",
        Some(json!({ "from": ID, "into": ID })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "invalid_group_merge");
    assert_eq!(
        ok(
            &router,
            "POST",
            "/groups/merge",
            Some(json!({ "from": OTHER_ID, "into": ID })),
        )
        .await,
        json!({ "id": ID, "name": format!("Group {ID}"), "updated": 1 })
    );
    let rows = ok(&router, "GET", &format!("/tickets?group={ID}"), None).await;
    assert_eq!(slugs(&rows).len(), 2);
    assert_eq!(
        ok(
            &router,
            "POST",
            "/groups/ungroup",
            Some(json!({ "group": ID }))
        )
        .await,
        json!({ "updated": 2 })
    );
    let (status, error) = send(
        &router,
        "POST",
        "/groups/ungroup",
        Some(json!({ "name": ID })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "group_not_found");
    assert_eq!(
        ok(&router, "GET", "/groups", None).await,
        json!({ "registry": false, "groups": [] })
    );
    // Both files keep their updated_at and no registry appeared beside the store.
    assert!(!dir.path().join("store/.hotsheet2/groups").exists());
    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/groups")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
}

/// A GitHub issue the routes can resolve; no group write may reach it.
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
    checkout: String,
    /// The code checkout, whose `.hotsheet2/groups` is the project's group registry.
    root: std::path::PathBuf,
    /// The server state behind `router`, for driving the sync loop's passes.
    state: AppState,
    /// Connection ids of the two Git sources, in link order.
    git: Vec<String>,
    transport: Arc<OneIssue>,
}

/// A checkout linking two Git stores and one GitHub connection.
fn project() -> Project {
    project_with(|_| {})
}

/// [`project`], with `seed` writing to the two Git stores before the server starts.
fn project_with(seed: impl FnOnce(&[std::path::PathBuf])) -> Project {
    let dir = tempfile::tempdir().unwrap();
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
    seed(&store_roots);
    let registry = dir.path().join("checkouts.json");
    let registered = CheckoutRegistry::new(&registry)
        .register(&root, Some("project"), None, store_roots.clone())
        .unwrap();
    let git: Vec<String> = registered
        .sources
        .iter()
        .map(|source| source.connection_id.clone())
        .collect();
    assert_eq!(git.len(), 2);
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
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(&registry)
        .with_ticket_provider(Arc::new(provider));
    let router = app(state.clone());
    Project {
        _dir: dir,
        router,
        checkout: registered.id,
        root,
        state,
        git,
        transport,
    }
}

#[tokio::test]
async fn hs2_9kzsd4_a_checkout_names_groups_through_its_registry_across_git_sources() {
    let project = project();
    let router = &project.router;
    let base = format!("/checkouts/{}", project.checkout);
    let create_in = |source: usize, title: &'static str, group: Option<&'static str>| {
        let uri = format!("{base}/tickets?source={}", project.git[source]);
        let router = router.clone();
        async move { create(&router, &uri, title, group).await }
    };
    // A name creates one registry entry; another spelling in another store reuses it.
    let a = create_in(0, "first store", Some("Sprint")).await;
    let sprint = ticket(&a)["group"].as_str().unwrap().to_owned();
    assert!(hotsheet_model::is_group_id(&sprint), "{a}");
    let entry = project
        .root
        .join(".hotsheet2/groups")
        .join(format!("{sprint}.json"));
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&entry).unwrap()).unwrap(),
        json!({ "name": "Sprint" })
    );
    let b = create_in(1, "second store", Some("  SPRINT ")).await;
    assert_eq!(ticket(&b)["group"], sprint.as_str(), "{b}");
    let c = create_in(1, "loose", None).await;
    let d = create_in(0, "other", Some("Backlog cleanup")).await;
    let backlog = ticket(&d)["group"].as_str().unwrap().to_owned();
    let qualified = |value: &Value| ticket(value)["qualified_id"].as_str().unwrap().to_owned();

    let patched = ok(
        router,
        "PATCH",
        &format!("{base}/tickets/{}", qualified(&c)),
        Some(json!({ "group": "sprint" })),
    )
    .await;
    assert_eq!(ticket(&patched)["group"], sprint.as_str(), "{patched}");
    let summary = |id: &str, name: &str, count: usize| {
        json!({ "id": id, "name": name, "count": count,
                "named": true, "legacy": false, "duplicate": false })
    };
    assert_eq!(
        ok(router, "GET", &format!("{base}/groups"), None).await,
        json!({ "registry": true, "groups": [
            summary(&backlog, "Backlog cleanup", 1),
            summary(&sprint, "Sprint", 3),
        ] }),
        "counts merge by id across the Git sources"
    );
    // The checkout filter resolves a name to its id across every source.
    let rows = ok(router, "GET", &format!("{base}/tickets?group=SPRINT"), None).await;
    assert_eq!(slugs(&rows).len(), 3, "{rows}");
    let rows = ok(
        router,
        "GET",
        &format!("{base}/tickets?group={sprint}"),
        None,
    )
    .await;
    assert_eq!(slugs(&rows).len(), 3, "{rows}");
    let ungrouped = ok(
        router,
        "GET",
        &format!("{base}/tickets?has_group=false"),
        None,
    )
    .await;
    assert_eq!(
        slugs(&ungrouped),
        vec!["acme/repo#42".to_string()],
        "{ungrouped}"
    );

    // The checkout batch resolves one name to one id for the whole selection.
    let batch = ok(
        router,
        "POST",
        &format!("{base}/batch"),
        Some(json!({ "updates": [
            { "id": qualified(&a), "group": "Release" },
            { "id": qualified(&b), "group": "RELEASE" },
        ] })),
    )
    .await;
    let release = ticket(&batch[0])["group"].as_str().unwrap().to_owned();
    assert!(
        batch
            .as_array()
            .unwrap()
            .iter()
            .all(|row| ticket(row)["group"] == release.as_str()),
        "{batch}"
    );
    let (status, error) = send(
        router,
        "POST",
        &format!("{base}/batch"),
        Some(json!({ "updates": [
            { "id": qualified(&a), "title": "must not apply" },
            { "id": qualified(&b), "group": "a\nb" },
        ] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let untouched = ok(
        router,
        "GET",
        &format!("{base}/tickets/{}", qualified(&a)),
        None,
    )
    .await;
    assert_eq!(ticket(&untouched)["title"], "first store", "all-or-nothing");
    ok(
        router,
        "POST",
        &format!("{base}/batch"),
        Some(json!({ "updates": [
            { "id": qualified(&a), "group": sprint },
            { "id": qualified(&b), "group": sprint },
        ] })),
    )
    .await;

    // Create is find-or-create by name.
    assert_eq!(
        ok(
            router,
            "POST",
            &format!("{base}/groups"),
            Some(json!({ "name": "sprint" }))
        )
        .await,
        json!({ "id": sprint, "name": "Sprint", "created": false })
    );
    let created = ok(
        router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": " Fresh " })),
    )
    .await;
    assert_eq!(
        (created["name"].clone(), created["created"].clone()),
        (json!("Fresh"), json!(true))
    );
    let (status, error) = send(
        router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": " " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "invalid_group_name");

    // Rename is a registry edit: no ticket changes.
    let (status, error) = send(
        router,
        "POST",
        &format!("{base}/groups/rename"),
        Some(json!({ "group": sprint, "to": "backlog CLEANUP" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "group_name_taken");
    let (status, error) = send(
        router,
        "POST",
        &format!("{base}/groups/rename"),
        Some(json!({ "from": "nope", "to": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    let before = ok(
        router,
        "GET",
        &format!("{base}/tickets/{}", qualified(&a)),
        None,
    )
    .await;
    assert_eq!(
        ok(
            router,
            "POST",
            &format!("{base}/groups/rename"),
            Some(json!({ "group": "sprint", "to": "Sprint 2" })),
        )
        .await,
        json!({ "id": sprint, "name": "Sprint 2", "updated": 0 })
    );
    let after = ok(
        router,
        "GET",
        &format!("{base}/tickets/{}", qualified(&a)),
        None,
    )
    .await;
    assert_eq!(ticket(&after)["group"], sprint.as_str());
    assert_eq!(ticket(&after)["updated_at"], ticket(&before)["updated_at"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(&entry).unwrap()).unwrap(),
        json!({ "name": "Sprint 2" })
    );

    // A store or connection of the project sees ids only.
    assert_eq!(
        ok(
            router,
            "GET",
            &format!("/stores/{}/groups", project.git[1]),
            None
        )
        .await["groups"][0]["name"],
        format!("Group {sprint}")
    );
    let (status, error) = send(
        router,
        "POST",
        &format!("/providers/{}/groups/rename", project.git[0]),
        Some(json!({ "group": sprint, "to": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "group_registry_required");
    let (status, error) = send(
        router,
        "PATCH",
        &format!(
            "/providers/{}/tickets/{}",
            project.git[0],
            ticket(&d)["id"].as_str().unwrap()
        ),
        Some(json!({ "group": "Sprint 2" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "group_registry_required");

    // Two clones created the same name: both are listed and flagged, and merge folds them.
    std::fs::write(
        project
            .root
            .join(".hotsheet2/groups")
            .join(format!("{OTHER_ID}.json")),
        "{\"name\":\"sprint 2\"}",
    )
    .unwrap();
    ok(
        router,
        "PATCH",
        &format!("{base}/tickets/{}", qualified(&c)),
        Some(json!({ "group": OTHER_ID })),
    )
    .await;
    let listed = ok(router, "GET", &format!("{base}/groups"), None).await;
    let duplicates: Vec<String> = listed["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g["duplicate"] == true)
        .map(|g| g["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        sorted(duplicates),
        sorted(vec![OTHER_ID.to_string(), sprint.clone()]),
        "{listed}"
    );
    let (status, error) = send(
        router,
        "POST",
        &format!("{base}/groups/rename"),
        Some(json!({ "group": "SPRINT 2", "to": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "group_ambiguous");
    assert_eq!(
        ok(
            router,
            "POST",
            &format!("{base}/groups/merge"),
            Some(json!({ "from": OTHER_ID, "into": sprint })),
        )
        .await,
        json!({ "id": sprint, "name": "Sprint 2", "updated": 1 })
    );
    assert_eq!(
        ok(router, "GET", &format!("{base}/groups"), None).await,
        json!({ "registry": true, "groups": [
            summary(&backlog, "Backlog cleanup", 1),
            summary(&sprint, "Sprint 2", 3),
        ] })
    );

    // HS2-00K0M0: the project refuses an id its registry never named that no ticket uses,
    // so an invented id never becomes an unnamed group. The ticket is unchanged.
    let (status, error) = send(
        router,
        "PATCH",
        &format!("{base}/tickets/{}", qualified(&c)),
        Some(json!({ "group": ID })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "group_not_found", "{error}");
    assert!(error.to_string().contains("group registry"), "{error}");
    // A store without a project cannot check ids, so it is where an unknown id comes from
    // (a store shared with another project, or a registry not yet pulled).
    ok(
        router,
        "PATCH",
        &format!(
            "/stores/{}/tickets/{}",
            project.git[1],
            ticket(&c)["slug"].as_str().unwrap()
        ),
        Some(json!({ "group": ID })),
    )
    .await;
    // That placeholder is in use, so the project lets a ticket join it.
    ok(
        router,
        "PATCH",
        &format!("{base}/tickets/{}", qualified(&c)),
        Some(json!({ "group": ID })),
    )
    .await;
    // An id this project does not name shows a placeholder until a rename names it.
    let listed = ok(router, "GET", &format!("{base}/groups"), None).await;
    assert!(
        listed["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["id"] == ID && g["name"] == format!("Group {ID}") && g["named"] == false),
        "{listed}"
    );
    assert_eq!(
        ok(
            router,
            "POST",
            &format!("{base}/groups/rename"),
            Some(json!({ "group": ID, "to": "Shared" })),
        )
        .await,
        json!({ "id": ID, "name": "Shared", "updated": 0 })
    );

    // Ungroup by id or name clears every member in every Git source.
    assert_eq!(
        ok(
            router,
            "POST",
            &format!("{base}/groups/ungroup"),
            Some(json!({ "group": "SPRINT 2" }))
        )
        .await,
        json!({ "updated": 2 })
    );
    let (status, _) = send(
        router,
        "POST",
        &format!("{base}/groups/ungroup"),
        Some(json!({ "name": "sprint 2" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(entry.exists(), "the registry entry is never deleted");
    assert_eq!(
        send(router, "GET", "/checkouts/no-such-checkout/groups", None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn hs2_gxkx1q_a_checkout_lists_every_group_deletes_and_merges_removing_the_source() {
    let project = project();
    let router = &project.router;
    let base = format!("/checkouts/{}", project.checkout);
    let create_in = |source: usize, title: &'static str, group: Option<&'static str>| {
        let uri = format!("{base}/tickets?source={}", project.git[source]);
        let router = router.clone();
        async move { create(&router, &uri, title, group).await }
    };
    let a = create_in(0, "launch one", Some("Launch")).await;
    let launch = ticket(&a)["group"].as_str().unwrap().to_owned();
    create_in(1, "launch two", Some("Launch")).await;
    let d = create_in(1, "design", Some("Design")).await;
    let design = ticket(&d)["group"].as_str().unwrap().to_owned();
    let future = ok(
        router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Future work" })),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let names = |listing: &Value| -> Vec<(String, u64)> {
        listing["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                (
                    g["name"].as_str().unwrap().to_owned(),
                    g["count"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    // Ticket views list groups with members; Settings asks for every registry group.
    let live = ok(router, "GET", &format!("{base}/groups"), None).await;
    assert_eq!(names(&live), [("Design".into(), 1), ("Launch".into(), 2)]);
    let all = ok(router, "GET", &format!("{base}/groups?all=true"), None).await;
    assert_eq!(
        names(&all),
        [
            ("Design".into(), 1),
            ("Future work".into(), 0),
            ("Launch".into(), 2)
        ]
    );

    // Merge into…, removing the source: members move across both sources, the entry goes.
    let merged = ok(
        router,
        "POST",
        &format!("{base}/groups/merge"),
        Some(json!({ "from": launch, "into": design, "remove_source": true })),
    )
    .await;
    assert_eq!(merged["updated"], 2, "{merged}");
    assert!(
        !project
            .root
            .join(format!(".hotsheet2/groups/{launch}.json"))
            .exists()
    );
    let all = ok(router, "GET", &format!("{base}/groups?all=true"), None).await;
    assert_eq!(
        names(&all),
        [("Design".into(), 3), ("Future work".into(), 0)]
    );

    // Delete an empty group by id, then a group with members by name.
    let deleted = ok(
        router,
        "POST",
        &format!("{base}/groups/delete"),
        Some(json!({ "group": future })),
    )
    .await;
    assert_eq!(deleted, json!({ "name": "Future work", "updated": 0 }));
    let deleted = ok(
        router,
        "POST",
        &format!("{base}/groups/delete"),
        Some(json!({ "group": "design" })),
    )
    .await;
    assert_eq!(deleted, json!({ "name": "Design", "updated": 3 }));
    assert!(
        !project
            .root
            .join(format!(".hotsheet2/groups/{design}.json"))
            .exists()
    );
    let rows = ok(router, "GET", &format!("{base}/tickets"), None).await;
    let rows = rows
        .as_array()
        .or_else(|| rows["items"].as_array())
        .unwrap()
        .clone();
    // The three Git tickets (the GitHub connection's fixture issue has no group either).
    assert!(rows.len() >= 3, "{rows:?}");
    assert!(
        rows.iter().all(|row| ticket(row)["group"].is_null()),
        "{rows:?}"
    );
    let all = ok(router, "GET", &format!("{base}/groups?all=true"), None).await;
    assert_eq!(names(&all), Vec::<(String, u64)>::new());

    // A deleted group is gone; an unknown field is refused.
    let (status, error) = send(
        router,
        "POST",
        &format!("{base}/groups/delete"),
        Some(json!({ "group": design })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert_eq!(error["code"], "group_not_found");
    let (status, _) = send(
        router,
        "POST",
        &format!("{base}/groups/delete"),
        Some(json!({ "group": "x", "force": true })),
    )
    .await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn hs2_7y4j3e_mcp_group_registry_operations_through_http() {
    let project = project();
    let base = format!("/checkouts/{}", project.checkout);
    let create_in = |source: usize, title: &'static str, group: &'static str| {
        let uri = format!("{base}/tickets?source={}", project.git[source]);
        let router = project.router.clone();
        async move { create(&router, &uri, title, Some(group)).await }
    };
    let older = create_in(0, "older member", "Older").await;
    let first = create_in(0, "first moving member", "Move").await;
    let second = create_in(1, "second moving member", "Move").await;
    let originals = [older, first, second];

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let router = project.router.clone();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let checkout = project.checkout.clone();
    let proof = tokio::task::spawn_blocking(move || {
        let backend = hotsheet_mcp::HttpBackend::new(&origin, SECRET);
        let groups = |mut args: Value| {
            args["checkout"] = json!(checkout);
            args["actor_role"] = json!("human");
            args["actor_id"] = json!("group-mcp-fixture");
            let reply = hotsheet_mcp::handle_message(
                &json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": "hotsheet_groups", "arguments": args}
                }),
                &backend,
            )
            .unwrap();
            assert_eq!(reply["result"]["isError"], false, "{reply}");
            serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap()
        };
        let counts = |result: Value| {
            result["groups"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| {
                    (
                        entry["name"].as_str().unwrap().to_owned(),
                        entry["count"].as_u64().unwrap(),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let target = groups(json!({ "action": "create", "name": "Destination" }))["id"].clone();
        assert!(!counts(groups(json!({}))).contains_key("Destination"));
        assert_eq!(counts(groups(json!({ "all": true })))["Destination"], 0);
        let older = groups(json!({ "action": "list" }))["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["name"] == "Older")
            .unwrap()["id"]
            .clone();
        assert_eq!(
            groups(json!({ "action": "merge", "from": older, "into": target }))["updated"],
            1
        );
        assert_eq!(counts(groups(json!({ "all": true })))["Older"], 0);
        assert_eq!(
            groups(
                json!({ "action": "merge", "from": "Move", "into": target, "remove_source": true })
            ),
            json!({ "id": target, "name": "Destination", "updated": 2 })
        );
        assert_eq!(
            counts(groups(json!({ "all": true }))),
            [("Destination".to_owned(), 3), ("Older".to_owned(), 0)]
                .into_iter()
                .collect()
        );
        assert_eq!(
            groups(json!({ "action": "delete", "group": older })),
            json!({ "name": "Older", "updated": 0 })
        );
        assert_eq!(
            groups(json!({ "action": "delete", "group": target })),
            json!({ "name": "Destination", "updated": 3 })
        );
        assert!(counts(groups(json!({ "all": true }))).is_empty());
    })
    .await;
    server.abort();
    proof.unwrap();

    let rows = ok(&project.router, "GET", &format!("{base}/tickets"), None).await;
    let rows = rows
        .as_array()
        .or_else(|| rows["items"].as_array())
        .unwrap();
    for original in &originals {
        let slug = &ticket(original)["slug"];
        let current = rows
            .iter()
            .map(ticket)
            .find(|row| &row["slug"] == slug)
            .unwrap_or_else(|| panic!("missing ticket {slug}"));
        assert!(current["group"].is_null(), "{current}");
    }
    assert_eq!(*project.transport.writes.lock().unwrap(), 0);
}

#[tokio::test]
async fn hs2_9kzsd4_the_checkout_migration_is_explicit_and_idempotent() {
    let project = project_with(|stores| {
        // Pre-registry name values, mixed spellings, across both stores and Trash.
        let seed = |store: &FsStore, title: &str, group: &str, status| {
            let ticket = hotsheet_ticketing::ops::create(
                store,
                hotsheet_model::Ulid::new(),
                store.metadata().unwrap().ticket_prefix.as_str(),
                hotsheet_model::Timestamp::new("2026-11-01T00:00:00Z"),
                hotsheet_ticketing::ops::NewTicket {
                    title: title.into(),
                    category: "task".into(),
                    group: Some(group.into()),
                    status,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                ticket.group.as_deref(),
                Some(group),
                "a legacy value is kept as is"
            );
        };
        let first = FsStore::open(&stores[0]).unwrap();
        let second = FsStore::open(&stores[1]).unwrap();
        seed(
            &first,
            "a",
            "Board Drag",
            hotsheet_model::Status::NotStarted,
        );
        seed(
            &second,
            "b",
            "board drag",
            hotsheet_model::Status::NotStarted,
        );
        seed(
            &second,
            "trashed",
            "BOARD DRAG",
            hotsheet_model::Status::Deleted,
        );
        seed(&first, "c", "Search", hotsheet_model::Status::NotStarted);
    });
    let router = &project.router;
    let base = format!("/checkouts/{}", project.checkout);
    let listed = ok(router, "GET", &format!("{base}/groups"), None).await;
    assert_eq!(
        listed["groups"],
        json!([
            { "id": "Board Drag", "name": "Board Drag", "count": 2,
              "named": true, "legacy": true, "duplicate": false },
            { "id": "Search", "name": "Search", "count": 1,
              "named": true, "legacy": true, "duplicate": false },
        ]),
        "legacy names are read and listed by name until migrated"
    );
    // The unfiltered checkout list includes Trash, whose member keeps its group.
    let rows = ok(
        router,
        "GET",
        &format!("{base}/tickets?group=board%20drag"),
        None,
    )
    .await;
    assert_eq!(slugs(&rows).len(), 3, "{rows}");
    // A store has no registry to migrate into.
    let (status, error) = send(
        router,
        "POST",
        &format!("/checkouts/{}/groups/migrate", "no-such-checkout"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");

    assert_eq!(
        ok(
            router,
            "POST",
            &format!("{base}/groups/migrate"),
            Some(json!({}))
        )
        .await,
        json!({ "created": 2, "reused": 0, "updated": 4 })
    );
    let listed = ok(router, "GET", &format!("{base}/groups"), None).await;
    let groups = listed["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2, "{listed}");
    for (group, name, count) in [(&groups[0], "Board Drag", 2), (&groups[1], "Search", 1)] {
        assert!(
            hotsheet_model::is_group_id(group["id"].as_str().unwrap()),
            "{group}"
        );
        assert_eq!(
            (group["name"].as_str(), group["count"].as_u64()),
            (Some(name), Some(count))
        );
        assert_eq!(group["legacy"], false);
    }
    let board = groups[0]["id"].as_str().unwrap();
    let rows = ok(
        router,
        "GET",
        &format!("{base}/tickets?group={board}"),
        None,
    )
    .await;
    assert_eq!(slugs(&rows).len(), 3, "{rows}");
    let rows = ok(
        router,
        "GET",
        &format!("{base}/tickets?group=BOARD%20DRAG"),
        None,
    )
    .await;
    assert_eq!(
        slugs(&rows).len(),
        3,
        "a name now finds the migrated ids: {rows}"
    );
    // Rerun: nothing left to migrate, nothing written.
    assert_eq!(
        ok(router, "POST", &format!("{base}/groups/migrate"), None).await,
        json!({ "created": 0, "reused": 0, "updated": 0 })
    );
    assert_eq!(
        ok(router, "GET", &format!("{base}/groups"), None).await,
        listed
    );
}

#[tokio::test]
async fn hs2_pdshnn_a_provider_without_groups_refuses_explicitly() {
    let project = project();
    let router = &project.router;
    let base = format!("/checkouts/{}", project.checkout);

    // The capability is reported per connection.
    let providers = ok(router, "GET", &format!("{base}/providers"), None).await;
    let capability = |connection: &str| {
        providers
            .as_array()
            .unwrap()
            .iter()
            .find(|provider| provider["connection_id"] == connection)
            .unwrap_or_else(|| panic!("{connection} in {providers}"))["capabilities"]["groups"]
            .clone()
    };
    assert_eq!(capability("github-main"), false);
    assert_eq!(capability(&project.git[0]), true);

    let unsupported = "provider connection 'github-main' does not support 'groups'";
    for (method, uri, body) in [
        (
            "PATCH",
            format!("{base}/tickets/github-main:42"),
            json!({ "group": "Sprint" }),
        ),
        (
            "PATCH",
            format!("{base}/tickets/github-main:42"),
            json!({ "group": null }),
        ),
        (
            "PATCH",
            "/providers/github-main/tickets/42".to_string(),
            json!({ "group": "Sprint" }),
        ),
        (
            "POST",
            format!("{base}/tickets?source=github-main"),
            json!({ "title": "new", "group": "Sprint" }),
        ),
        (
            "POST",
            "/providers/github-main/groups/rename".to_string(),
            json!({ "from": "a", "to": "b" }),
        ),
        (
            "POST",
            "/providers/github-main/groups/ungroup".to_string(),
            json!({ "name": "a" }),
        ),
        (
            "POST",
            "/providers/github-main/groups/merge".to_string(),
            json!({ "from": "a", "into": "b" }),
        ),
    ] {
        let (status, error) = send(router, method, &uri, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {uri}: {error}");
        assert_eq!(error["error"], unsupported, "{method} {uri}");
    }
    let (status, error) = send(router, "GET", "/providers/github-main/groups", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"], unsupported);
    // An invalid name is the caller's error whatever the provider.
    let (status, _) = send(
        router,
        "PATCH",
        "/providers/github-main/tickets/42",
        Some(json!({ "group": "a\nb" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        *project.transport.writes.lock().unwrap(),
        0,
        "nothing was sent to the tracker"
    );

    // The checkout namespace simply excludes it, and its tickets read as ungrouped.
    assert_eq!(
        ok(router, "GET", &format!("{base}/groups"), None).await,
        json!({ "registry": true, "groups": [] })
    );
    let issue = ok(
        router,
        "GET",
        &format!("{base}/tickets/github-main:42"),
        None,
    )
    .await;
    assert_eq!(ticket(&issue)["group"], Value::Null);
}

/// Run `git -C root <args>` and return its trimmed output.
fn run_git(root: &std::path::Path, args: &[&str]) -> String {
    let output = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// HS2-9EGWC4: a group created through the server is committed in the code checkout and
/// pushed to a (local, bare) upstream, and a sync-loop pass shows groups another clone
/// pushed, without moving the checkout's branch.
#[tokio::test]
async fn hs2_9egwc4_a_server_group_write_is_committed_and_pushed_and_the_sync_loop_pulls() {
    let project = project();
    let root = &project.root;
    let parent = root.parent().unwrap();
    run_git(parent, &["init", "-q", "--bare", "-b", "main", "code.git"]);
    let remote = parent.join("code.git");
    run_git(root, &["init", "-q", "-b", "main"]);
    std::fs::write(
        root.join(".gitignore"),
        "/.hotsheet2/*\n!/.hotsheet2/groups/\n",
    )
    .unwrap();
    std::fs::write(root.join("README.md"), "code\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "Seed"]);
    run_git(root, &["remote", "add", "origin", remote.to_str().unwrap()]);
    run_git(root, &["push", "-q", "-u", "origin", "main"]);
    // The user's own uncommitted work in the checkout.
    std::fs::write(root.join("README.md"), "unsaved edit\n").unwrap();

    let base = format!("/checkouts/{}", project.checkout);
    let created = ok(
        &project.router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Sprint" })),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(
        run_git(&remote, &["log", "-1", "--format=%s", "main"]),
        "Create group Sprint"
    );
    assert_eq!(
        run_git(&remote, &["show", "--name-only", "--format=", "main"]),
        format!(".hotsheet2/groups/{id}.json")
    );
    assert_eq!(run_git(root, &["status", "--porcelain"]), "M README.md");
    let listed = ok(&project.router, "GET", &format!("{base}/groups"), None).await;
    assert_eq!(listed["registry_sync"]["state"], "synced", "{listed}");

    // Another clone creates a group and publishes it.
    run_git(parent, &["clone", "-q", remote.to_str().unwrap(), "other"]);
    let (theirs, _, _) =
        hotsheet_ticketing::groups::GroupRegistry::for_checkout(&parent.join("other"))
            .find_or_create("Elsewhere")
            .unwrap();
    let head = run_git(root, &["rev-parse", "HEAD"]);
    let statuses = hotsheet_server::sync_loop::sync_group_registries(&project.state);
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(
        statuses[0].1.state,
        hotsheet_ticketing::groups::git_sync::RegistrySyncState::Synced
    );
    assert_eq!(run_git(root, &["rev-parse", "HEAD"]), head);
    // The server now resolves that name to the other clone's group instead of a duplicate.
    let again = ok(
        &project.router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "ELSEWHERE" })),
    )
    .await;
    assert_eq!(again["id"], theirs.as_str(), "{again}");
    assert_eq!(again["created"], false);
}

/// The change events the channels published after `cursor` (from now when `None`), and the new
/// mark (HS2-WFNQKA).
#[cfg_attr(not(unix), allow(dead_code))] // HS2-WFNQKA: the sync test below is Unix only.
async fn feed_since(
    router: &axum::Router,
    cursor: Option<&change_feed::Mark>,
) -> (Vec<Value>, change_feed::Mark) {
    let get = |uri: String| async move { ok(router, "GET", &uri, None).await };
    match cursor {
        Some(cursor) => change_feed::since(get, cursor).await,
        None => (Vec::new(), change_feed::mark(get).await),
    }
}

/// The `group_registry_sync` events replayed by the channels after `cursor`, as
/// `(id, slug)`, and the new cursor.
#[cfg(unix)] // HS2-652GYE: used only by the Unix permission test below.
async fn registry_sync_events(
    router: &axum::Router,
    cursor: Option<&change_feed::Mark>,
) -> (Vec<(String, String)>, change_feed::Mark) {
    let (polled, cursor) = feed_since(router, cursor).await;
    let events = polled
        .iter()
        .filter(|event| event["kind"] == "group_registry_sync")
        .map(|event| {
            (
                event["id"].as_str().unwrap().to_owned(),
                event["slug"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    (events, cursor)
}

/// HS2-1CWD0H: a change of the group registry's publication state is announced once as a
/// replayable `group_registry_sync` event for the checkout, from a group write and from a
/// sync-loop pass that recovers it; a repeat of the same state announces nothing, and
/// nothing is announced once the watch guard drops.
#[cfg(unix)]
#[tokio::test]
async fn hs2_1cwd0h_registry_publication_changes_are_announced_on_the_change_stream() {
    use std::os::unix::fs::PermissionsExt;

    let project = project();
    let root = &project.root;
    let parent = root.parent().unwrap();
    run_git(parent, &["init", "-q", "--bare", "-b", "main", "code.git"]);
    let remote = parent.join("code.git");
    run_git(root, &["init", "-q", "-b", "main"]);
    std::fs::write(
        root.join(".gitignore"),
        "/.hotsheet2/*\n!/.hotsheet2/groups/\n",
    )
    .unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "Seed"]);
    run_git(root, &["remote", "add", "origin", remote.to_str().unwrap()]);
    run_git(root, &["push", "-q", "-u", "origin", "main"]);
    let hook = root.join(".git/hooks/pre-push");
    std::fs::write(&hook, "#!/bin/sh\necho 'gate refused' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let watch = project.state.watch_group_registry_sync();
    let (_, cursor) = registry_sync_events(&project.router, None).await;
    let base = format!("/checkouts/{}", project.checkout);
    ok(
        &project.router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Sprint" })),
    )
    .await;
    let (events, cursor) = registry_sync_events(&project.router, Some(&cursor)).await;
    assert_eq!(events, [(project.checkout.clone(), "failed".to_owned())]);

    // Still refused: a pass and another write record the same state and announce nothing.
    hotsheet_server::sync_loop::sync_group_registries(&project.state);
    ok(
        &project.router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Later" })),
    )
    .await;
    let (events, cursor) = registry_sync_events(&project.router, Some(&cursor)).await;
    assert_eq!(events, []);

    // The sync loop publishes once the hook passes; no group operation is involved.
    std::fs::remove_file(&hook).unwrap();
    hotsheet_server::sync_loop::sync_group_registries(&project.state);
    hotsheet_server::sync_loop::sync_group_registries(&project.state);
    let (events, cursor) = registry_sync_events(&project.router, Some(&cursor)).await;
    assert_eq!(events, [(project.checkout.clone(), "synced".to_owned())]);
    let listed = ok(&project.router, "GET", &format!("{base}/groups"), None).await;
    assert_eq!(listed["registry_sync"]["state"], "synced", "{listed}");

    drop(watch);
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    ok(
        &project.router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Unwatched" })),
    )
    .await;
    assert_eq!(
        hotsheet_ticketing::groups::GroupRegistry::for_checkout(root)
            .sync_status()
            .map(|status| status.state),
        Some(hotsheet_ticketing::groups::git_sync::RegistrySyncState::Failed)
    );
    let (events, _) = registry_sync_events(&project.router, Some(&cursor)).await;
    assert_eq!(events, []);
}

/// The `group_registry_changed` events replayed by the channels after `cursor`, as checkout
/// ids, and the new cursor.
async fn registry_changed_events(
    router: &axum::Router,
    cursor: Option<&change_feed::Mark>,
) -> (Vec<String>, change_feed::Mark) {
    let (polled, cursor) = feed_since(router, cursor).await;
    let events = polled
        .iter()
        .filter(|event| event["kind"] == "group_registry_changed")
        .map(|event| {
            assert_eq!(event["slug"], "", "{event}");
            event["id"].as_str().unwrap().to_owned()
        })
        .collect();
    (events, cursor)
}

/// HS2-70JS8B: a registry edit through the server changes no ticket, so it is announced as a
/// replayable `group_registry_changed` event for the checkout: creating a group (once, not
/// again for the same name), renaming it, merging, and ungrouping. A failed edit announces
/// nothing. The checkout has no Git repository, so these come from the routes, not a watcher.
#[tokio::test]
async fn hs2_70js8b_registry_edits_are_announced_to_every_client() {
    let project = project();
    let router = &project.router;
    let base = format!("/checkouts/{}", project.checkout);
    let (_, cursor) = registry_changed_events(router, None).await;

    let sprint = ok(
        router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Sprint" })),
    )
    .await;
    let (events, cursor) = registry_changed_events(router, Some(&cursor)).await;
    assert_eq!(events, std::slice::from_ref(&project.checkout));
    // The same name again reuses the entry and writes nothing.
    ok(
        router,
        "POST",
        &format!("{base}/groups"),
        Some(json!({ "name": "Sprint" })),
    )
    .await;
    let (events, cursor) = registry_changed_events(router, Some(&cursor)).await;
    assert!(events.is_empty(), "{events:?}");
    // A group is renamed or ungrouped through its member tickets.
    create(
        router,
        &format!("{base}/tickets?source={}", project.git[0]),
        "member",
        Some(sprint["id"].as_str().unwrap()),
    )
    .await;
    let (_, cursor) = registry_changed_events(router, Some(&cursor)).await;

    ok(
        router,
        "POST",
        &format!("{base}/groups/rename"),
        Some(json!({ "group": sprint["id"], "to": "Sprint 2" })),
    )
    .await;
    let (events, cursor) = registry_changed_events(router, Some(&cursor)).await;
    assert_eq!(events, std::slice::from_ref(&project.checkout));

    // A refused rename (to an empty name) announces nothing.
    let (status, _) = send(
        router,
        "POST",
        &format!("{base}/groups/rename"),
        Some(json!({ "group": sprint["id"], "to": "" })),
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    let (events, cursor) = registry_changed_events(router, Some(&cursor)).await;
    assert!(events.is_empty(), "{events:?}");

    ok(
        router,
        "POST",
        &format!("{base}/groups/ungroup"),
        Some(json!({ "group": sprint["id"] })),
    )
    .await;
    let (events, _) = registry_changed_events(router, Some(&cursor)).await;
    assert_eq!(events, std::slice::from_ref(&project.checkout));
}
