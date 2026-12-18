//! HTTP contract for opt-in Jira write-behind admission and provisional reads.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_extsync::{GitHubTransport, HttpResponse, JiraConfig, JiraProvider};
use hotsheet_server::{AppState, app, provider_write_behind::dispatch_jira_at};
use hotsheet_ticketing::{FsStore, StoreMetadata, provider_outbox::ProviderOutbox};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const SECRET: &str = "jira-outbox-test";
const CONNECTION: &str = "jira-eng";
const NATIVE_ID: &str = "ENG-9";

struct FakeJira {
    requests: Mutex<Vec<(String, String)>>,
    title: Mutex<String>,
    revision: Mutex<u32>,
    timeout_after_write: AtomicBool,
    acknowledge_without_write_once: AtomicBool,
    rate_limit_once: AtomicBool,
    reject_once: AtomicBool,
    offline_once: AtomicBool,
    offline: AtomicBool,
    /// Runs once on the next readback and fails it with the returned message (HS2-N1987W).
    on_readback: Mutex<Option<ReadbackHook>>,
}

type ReadbackHook = Box<dyn FnOnce() -> String + Send>;

impl Default for FakeJira {
    fn default() -> Self {
        Self {
            requests: Mutex::default(),
            title: Mutex::new("Remote title".into()),
            revision: Mutex::new(1),
            timeout_after_write: AtomicBool::default(),
            acknowledge_without_write_once: AtomicBool::default(),
            rate_limit_once: AtomicBool::default(),
            reject_once: AtomicBool::default(),
            offline_once: AtomicBool::default(),
            offline: AtomicBool::default(),
            on_readback: Mutex::default(),
        }
    }
}

impl GitHubTransport for FakeJira {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        self.requests
            .lock()
            .unwrap()
            .push((method.into(), url.into()));
        if method == "GET" && url.ends_with("/issue/ENG-9") {
            let hook = self.on_readback.lock().unwrap().take();
            if let Some(hook) = hook {
                return Err(hook());
            }
        }
        if self.offline.load(Ordering::SeqCst) || self.offline_once.swap(false, Ordering::SeqCst) {
            return Err("Jira network unavailable".into());
        }
        if method == "PUT" && url.ends_with("/issue/ENG-9") {
            if self.reject_once.swap(false, Ordering::SeqCst) {
                return Ok(HttpResponse {
                    status: 403,
                    headers: HashMap::new(),
                    body: "permission denied".into(),
                });
            }
            if self.rate_limit_once.swap(false, Ordering::SeqCst) {
                return Ok(HttpResponse {
                    status: 429,
                    headers: HashMap::from([("retry-after".into(), "1".into())]),
                    body: "rate limited".into(),
                });
            }
            if self
                .acknowledge_without_write_once
                .swap(false, Ordering::SeqCst)
            {
                return Ok(HttpResponse {
                    status: 204,
                    headers: HashMap::new(),
                    body: String::new(),
                });
            }
            *self.title.lock().unwrap() =
                body.unwrap()["fields"]["summary"].as_str().unwrap().into();
            *self.revision.lock().unwrap() += 1;
            if self.timeout_after_write.swap(false, Ordering::SeqCst) {
                return Err("timed out after Jira applied the edit".into());
            }
            return Ok(HttpResponse {
                status: 204,
                headers: HashMap::new(),
                body: String::new(),
            });
        }
        let issue = json!({
            "key":NATIVE_ID,
            "fields":{
                "summary":self.title.lock().unwrap().clone(),"description":null,
                "status":{"statusCategory":{"key":"new"}},
                "priority":{"name":"Medium"},"issuetype":{"name":"Task"},
                "labels":["remote"],"assignee":null,
                "created":"2026-08-26T00:00:00Z","updated":format!("2026-08-26T00:{:02}:00Z", *self.revision.lock().unwrap()),
                "resolutiondate":null
            }
        });
        let body = if method == "POST" && url.contains("search/jql") {
            json!({"isLast":true,"issues":[issue]})
        } else if method == "GET" && url.contains("/comment?") {
            json!({"comments":[],"total":0})
        } else if method == "GET" && url.ends_with("/issue/ENG-9") {
            issue
        } else {
            return Err(format!("unexpected Jira request: {method} {url}"));
        };
        Ok(HttpResponse {
            status: 200,
            headers: HashMap::new(),
            body: body.to_string(),
        })
    }
}

fn provider(fake: Arc<FakeJira>) -> JiraProvider {
    JiraProvider::new(
        JiraConfig {
            connection_id: CONNECTION.into(),
            project_key: "ENG".into(),
            base_url: "https://jira.test".into(),
            email: "dev@example.com".into(),
            api_root: None,
            token: "fixture".into(),
            default: false,
            up_next_label: "up-next".into(),
        },
        fake,
    )
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("x-hotsheet-secret", SECRET);
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap()
}

async fn json_body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

fn edit(id: &str, title: &str) -> Value {
    json!({"operation_id":id,"native_id":NATIVE_ID,"patch":{"title":title}})
}

#[tokio::test]
async fn queued_jira_batch_reads_provisionally_and_survives_server_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let outbox = dir.path().join("jira-outbox.sqlite");
    let checkout = tempfile::tempdir().unwrap();
    let registry = dir.path().join("checkouts.json");
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_checkout_registry(&registry)
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(&outbox, 2)
        .unwrap();
    let server = app(state);
    let uri = format!("/providers/{CONNECTION}/tickets/queued");
    let connection = server
        .clone()
        .oneshot(request(
            "POST",
            "/provider-connections",
            Some(json!({
                "id": CONNECTION, "provider":"jira", "locator":"ENG", "default":false,
                "settings":{"base_url":"https://jira.test","email":"dev@example.com",
                    "credential":{"secret":"fixture"}}
            })),
        ))
        .await
        .unwrap();
    assert_eq!(connection.status(), StatusCode::CREATED);
    let registration = server
        .clone()
        .oneshot(request(
            "POST",
            "/checkouts",
            Some(json!({
                "root": checkout.path(), "alias":"jira-queue",
                "sources":[{"connection_id":CONNECTION,"provider":"jira","locator":"ENG"}],
                "default_source":CONNECTION
            })),
        ))
        .await
        .unwrap();
    let registration_status = registration.status();
    let registration_body = json_body(registration).await;
    assert_eq!(
        registration_status,
        StatusCode::CREATED,
        "{registration_body}"
    );

    let gated = app(
        isolated_state(FsStore::open(dir.path()).unwrap(), SECRET.into())
            .unwrap()
            .with_ticket_provider(Arc::new(provider(fake.clone()))),
    );
    assert_eq!(
        gated
            .oneshot(request(
                "POST",
                &uri,
                Some(json!({"operations":[edit("op-1", "Draft title")]}))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );

    let admitted = server
        .clone()
        .oneshot(request(
            "POST",
            &uri,
            Some(json!({
                "operations":[edit("op-1", "Draft title"), edit("op-2", "Final pending title")]
            })),
        ))
        .await
        .unwrap();
    let admission_status = admitted.status();
    let results = json_body(admitted).await;
    assert_eq!(admission_status, StatusCode::ACCEPTED, "{results}");
    assert_eq!(results.as_array().unwrap().len(), 2);
    assert_eq!(results[1]["ticket"]["title"], "Final pending title");
    assert_eq!(results[1]["state"], "queued");

    let retry = server
        .clone()
        .oneshot(request(
            "POST",
            &uri,
            Some(json!({
                "operations":[edit("op-1", "Draft title")]
            })),
        ))
        .await
        .unwrap();
    let retry_status = retry.status();
    let retry_body = json_body(retry).await;
    assert_eq!(retry_status, StatusCode::ACCEPTED, "{retry_body}");
    assert_eq!(retry_body[0]["ticket"]["title"], "Final pending title");
    let changed = server
        .clone()
        .oneshot(request(
            "POST",
            &uri,
            Some(json!({
                "operations":[edit("op-1", "Changed retry")]
            })),
        ))
        .await
        .unwrap();
    assert_eq!(changed.status(), StatusCode::CONFLICT);

    let full_uri = format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}");
    let full = json_body(
        server
            .clone()
            .oneshot(request("GET", &full_uri, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(full["title"], "Final pending title");
    let list = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/tickets"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "Final pending title");
    let checkout_full = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/checkouts/jira-queue/tickets/{CONNECTION}:{NATIVE_ID}"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(checkout_full["title"], "Final pending title");
    let checkout_page = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                "/checkouts/jira-queue/tickets?page_size=10&sort=title",
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(checkout_page["items"][0]["title"], "Final pending title");
    let checkout_search = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                "/checkouts/jira-queue/tickets?page_size=10&text=Final%20pending%20title",
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(checkout_search["items"][0]["title"], "Final pending title");
    assert_eq!(
        fake.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method != "GET" && method != "POST")
            .count(),
        0
    );

    drop(server);
    let restarted = app(
        isolated_state(FsStore::open(dir.path()).unwrap(), SECRET.into())
            .unwrap()
            .with_checkout_registry(&registry)
            .with_ticket_provider(Arc::new(provider(fake)))
            .with_jira_outbox(&outbox, 2)
            .unwrap(),
    );
    let after_restart = json_body(
        restarted
            .oneshot(request("GET", &full_uri, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(after_restart["title"], "Final pending title");
}

#[tokio::test]
async fn queued_jira_batch_rejects_over_capacity_without_partial_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(Arc::new(FakeJira::default()))))
        .with_jira_outbox(dir.path().join("outbox.sqlite"), 1)
        .unwrap();
    let server = app(state);
    let uri = format!("/providers/{CONNECTION}/tickets/queued");
    let denied = server
        .clone()
        .oneshot(request(
            "POST",
            &uri,
            Some(json!({
                "operations":[edit("op-1", "First"), edit("op-2", "Second")]
            })),
        ))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::TOO_MANY_REQUESTS);
    let full = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(full["title"], "Remote title");
    assert_eq!(
        server
            .oneshot(request(
                "POST",
                &uri,
                Some(json!({"operations":[edit("op-1", "Now pending")]}))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
}

#[tokio::test]
async fn dispatch_rebases_remote_edit_and_confirms_in_ticket_order_for_two_clients() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(dir.path().join("dispatch.sqlite"), 3)
        .unwrap();
    let first_client = app(state.clone());
    let second_client = app(state.clone());
    let queued = first_client
        .clone()
        .oneshot(request(
            "POST",
            &format!("/providers/{CONNECTION}/tickets/queued"),
            Some(
                json!({"operations":[edit("first", "First local"), edit("later", "Latest local")]}),
            ),
        ))
        .await
        .unwrap();
    assert_eq!(queued.status(), StatusCode::ACCEPTED);
    *fake.title.lock().unwrap() = "Concurrent remote title".into();
    *fake.revision.lock().unwrap() = 2;
    let provisional = json_body(
        second_client
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(provisional["title"], "Latest local");
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    let statuses = json_body(
        second_client
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(statuses[1]["state"], "confirmed");
    assert_eq!(statuses[1]["conflict"]["title"], "Concurrent remote title");
    assert_eq!(statuses[0]["state"], "queued");
    fake.reject_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 101).await.unwrap(), 1);
    let partial = json_body(
        first_client
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(partial[1]["state"], "confirmed");
    assert_eq!(partial[0]["state"], "needs_attention");
    assert_eq!(*fake.title.lock().unwrap(), "First local");
    assert_eq!(
        first_client
            .oneshot(request(
                "POST",
                &format!("/providers/{CONNECTION}/outbox/later"),
                None,
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(dispatch_jira_at(&state, 102).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Latest local");
    let authoritative = json_body(
        second_client
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(authoritative["title"], "Latest local");
    assert!(authoritative.get("pending_operation_ids").is_none());
}

#[tokio::test]
async fn compacted_jira_operation_rejects_a_late_http_retry_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outbox.sqlite");
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(&path, 2)
        .unwrap();
    let server = app(state.clone());
    let uri = format!("/providers/{CONNECTION}/tickets/queued");
    let operation = json!({"operations":[edit("settled-http", "Once only")]});
    assert_eq!(
        server
            .oneshot(request("POST", &uri, Some(operation.clone())))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    drop(state);
    let mut outbox = ProviderOutbox::open(&path, 2).unwrap();
    assert_eq!(outbox.compact_terminal_before(i64::MAX).unwrap(), 1);
    drop(outbox);
    let restarted = app(
        isolated_state(FsStore::open(dir.path()).unwrap(), SECRET.into())
            .unwrap()
            .with_ticket_provider(Arc::new(provider(fake.clone())))
            .with_jira_outbox(&path, 2)
            .unwrap(),
    );
    let writes_before = fake
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| method == "PUT")
        .count();
    let retry = restarted
        .oneshot(request("POST", &uri, Some(operation)))
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::CONFLICT);
    assert_eq!(
        fake.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method == "PUT")
            .count(),
        writes_before
    );
}

#[tokio::test]
async fn pruned_v2_jira_operation_rejects_a_late_http_retry_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outbox.sqlite");
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(&path, 2)
        .unwrap();
    let server = app(state.clone());
    let uri = format!("/providers/{CONNECTION}/tickets/queued");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let id = format!("v2:{}:aaaaaaaaaaaaaaaa", (now - 20 * 24 * 60 * 60) * 1000);
    let operation = json!({"operations":[edit(&id, "Once only")]});
    assert_eq!(
        server
            .oneshot(request("POST", &uri, Some(operation.clone())))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    drop(state);
    let mut outbox = ProviderOutbox::open(&path, 2).unwrap();
    assert_eq!(outbox.compact_terminal_before(i64::MAX).unwrap(), 1);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE provider_outbox SET settled_at = ?1 WHERE operation_id = ?2",
        rusqlite::params![now - 31 * 24 * 60 * 60, id],
    )
    .unwrap();
    db.execute(
        "UPDATE provider_outbox_retention SET floor_ms = ?1",
        [(now - 19 * 24 * 60 * 60) * 1000],
    )
    .unwrap();
    drop(db);
    assert_eq!(outbox.prune_terminal_rows().unwrap(), 1);
    drop(outbox);
    let restarted = app(
        isolated_state(FsStore::open(dir.path()).unwrap(), SECRET.into())
            .unwrap()
            .with_ticket_provider(Arc::new(provider(fake.clone())))
            .with_jira_outbox(&path, 2)
            .unwrap(),
    );
    let writes_before = fake
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| method == "PUT")
        .count();
    let retry = restarted
        .oneshot(request("POST", &uri, Some(operation)))
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::CONFLICT);
    assert_eq!(
        fake.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method == "PUT")
            .count(),
        writes_before
    );
}

#[tokio::test]
async fn timeout_after_success_and_rate_limit_reconcile_without_duplicate_write() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(dir.path().join("dispatch.sqlite"), 3)
        .unwrap();
    let server = app(state.clone());
    let uri = format!("/providers/{CONNECTION}/tickets/queued");
    assert_eq!(
        server
            .clone()
            .oneshot(request(
                "POST",
                &uri,
                Some(json!({
                    "operations":[edit("rate", "Local intent")]
                }))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    fake.rate_limit_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    let status_uri = format!("/providers/{CONNECTION}/outbox");
    let limited = json_body(
        server
            .clone()
            .oneshot(request("GET", &status_uri, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(limited[0]["state"], "rate_limited");
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 0);
    fake.timeout_after_write.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 101).await.unwrap(), 1);
    let deferred = json_body(
        server
            .clone()
            .oneshot(request("GET", &status_uri, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(deferred[0]["state"], "queued");
    assert_eq!(*fake.title.lock().unwrap(), "Local intent");
    assert_eq!(dispatch_jira_at(&state, 110).await.unwrap(), 1);
    let confirmed = json_body(
        server
            .oneshot(request("GET", &status_uri, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(confirmed[0]["state"], "confirmed");
    assert_eq!(
        fake.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method == "PUT")
            .count(),
        2
    );
}

#[tokio::test]
async fn attention_retry_and_discard_keep_the_remote_and_projection_honest() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(dir.path().join("dispatch.sqlite"), 3)
        .unwrap();
    let server = app(state.clone());
    let queue_uri = format!("/providers/{CONNECTION}/tickets/queued");
    assert_eq!(
        server
            .clone()
            .oneshot(request(
                "POST",
                &queue_uri,
                Some(json!({"operations":[edit("attention", "Retry me")]}))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    fake.reject_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    let operation_uri = format!("/providers/{CONNECTION}/outbox/attention");
    let attention = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(attention[0]["state"], "needs_attention");
    assert_eq!(*fake.title.lock().unwrap(), "Remote title");
    let retry = json_body(
        server
            .clone()
            .oneshot(request("POST", &operation_uri, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(retry["state"], "queued");
    assert_eq!(dispatch_jira_at(&state, 101).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Retry me");
    assert_eq!(
        server
            .clone()
            .oneshot(request(
                "POST",
                &queue_uri,
                Some(json!({"operations":[edit("discard", "Never send")]}))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    fake.offline_once.store(true, Ordering::SeqCst);
    let discard = json_body(
        server
            .clone()
            .oneshot(request(
                "DELETE",
                &format!("/providers/{CONNECTION}/outbox/discard"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(discard["state"], "discarded");
    // Discarding a never-sent operation does not require an online Jira read.
    assert!(fake.offline_once.swap(false, Ordering::SeqCst));
    assert_eq!(dispatch_jira_at(&state, 102).await.unwrap(), 0);
    assert_eq!(*fake.title.lock().unwrap(), "Retry me");
    let full = json_body(
        server
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(full["title"], "Retry me");
    assert!(full.get("pending_operation_ids").is_none());
}

#[tokio::test]
async fn offline_dispatch_keeps_provisional_intent_until_reconnect() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(dir.path().join("dispatch.sqlite"), 2)
        .unwrap();
    let server = app(state.clone());
    let queue_uri = format!("/providers/{CONNECTION}/tickets/queued");
    assert_eq!(
        server
            .clone()
            .oneshot(request(
                "POST",
                &queue_uri,
                Some(json!({"operations":[edit("offline", "Local offline edit")]}))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    fake.offline_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    let status = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status[0]["state"], "queued");
    let provisional = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(provisional["title"], "Local offline edit");
    assert_eq!(dispatch_jira_at(&state, 110).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Local offline edit");
}

#[tokio::test]
async fn manual_retry_gets_a_new_bounded_attempt_window_after_attention() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(dir.path().join("dispatch.sqlite"), 2)
        .unwrap();
    let server = app(state.clone());
    assert_eq!(
        server
            .clone()
            .oneshot(request(
                "POST",
                &format!("/providers/{CONNECTION}/tickets/queued"),
                Some(json!({"operations":[edit("many-failures", "Retry later")]}))
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    fake.offline.store(true, Ordering::SeqCst);
    for attempt in 1..=8 {
        assert_eq!(dispatch_jira_at(&state, attempt * 100).await.unwrap(), 1);
    }
    let operation_uri = format!("/providers/{CONNECTION}/outbox/many-failures");
    let status = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status[0]["state"], "needs_attention");
    assert_eq!(status[0]["attempts"], 8);
    assert_eq!(
        server
            .clone()
            .oneshot(request("POST", &operation_uri, None))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(dispatch_jira_at(&state, 900).await.unwrap(), 1);
    let status = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status[0]["state"], "queued");
    assert_eq!(status[0]["attempts"], 9);
    fake.offline.store(false, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 1_000).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Retry later");
}

// ---- HS2-699TB6: outbox transition-matrix sequences ----

fn put_count(fake: &FakeJira) -> usize {
    fake.requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| method == "PUT")
        .count()
}

fn outbox_state(dir: &std::path::Path, fake: &Arc<FakeJira>) -> AppState {
    let store = FsStore::open(dir).unwrap();
    isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())))
        .with_jira_outbox(dir.join("dispatch.sqlite"), 4)
        .unwrap()
}

async fn queue(server: &axum::Router, operations: Value) -> (StatusCode, Value) {
    let response = server
        .clone()
        .oneshot(request(
            "POST",
            &format!("/providers/{CONNECTION}/tickets/queued"),
            Some(json!({ "operations": operations })),
        ))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn outbox(server: &axum::Router) -> Vec<(String, String, i64)> {
    let rows = json_body(
        server
            .clone()
            .oneshot(request(
                "GET",
                &format!("/providers/{CONNECTION}/outbox"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    let mut rows: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["operation_id"].as_str().unwrap().to_owned(),
                row["state"].as_str().unwrap().to_owned(),
                row["attempts"].as_i64().unwrap(),
            )
        })
        .collect();
    rows.sort();
    rows
}

#[tokio::test]
async fn hs2_te1pam_rejects_queue_fields_before_outbox_or_jira_access() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let server = app(outbox_state(dir.path(), &fake));

    for (operation, error) in [
        (
            edit("   ", "Title with a blank identity"),
            "operation_id and native_id are required",
        ),
        (
            json!({
                "operation_id": "mixed-fields",
                "native_id": NATIVE_ID,
                "patch": {"title": "Eligible title", "status": "started"},
            }),
            "queued edits support only Jira title, details, category, priority, and tags",
        ),
        (
            json!({"operation_id": "no-fields", "native_id": NATIVE_ID, "patch": {}}),
            "queued edit has no supported field change",
        ),
    ] {
        let (status, body) = queue(&server, json!([operation])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body, json!({"error": error}));
        assert!(outbox(&server).await.is_empty());
        assert!(fake.requests.lock().unwrap().is_empty());
    }

    let title = "Valid queued title";
    let (status, body) = queue(&server, json!([edit("valid-title", title)])).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body[0]["ticket"]["title"], title);
    assert_eq!(
        outbox(&server).await,
        [("valid-title".to_owned(), "queued".to_owned(), 0)]
    );
    let requests = fake.requests.lock().unwrap();
    assert!(
        requests
            .iter()
            .any(|(_, url)| url.ends_with("/issue/ENG-9"))
    );
    assert!(requests.iter().all(|(method, _)| method == "GET"));
}

#[tokio::test]
async fn same_operation_id_retried_across_every_dispatch_state_is_one_remote_write() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    let op = || json!([edit("same", "Retried intent")]);

    // queued -> retry -> still one row
    assert_eq!(queue(&server, op()).await.0, StatusCode::ACCEPTED);
    assert_eq!(queue(&server, op()).await.0, StatusCode::ACCEPTED);
    assert_eq!(outbox(&server).await, [("same".into(), "queued".into(), 0)]);

    // failed dispatch (deferred) -> retry must not reset attempts or add a duplicate
    fake.offline_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    assert_eq!(queue(&server, op()).await.0, StatusCode::ACCEPTED);
    assert_eq!(outbox(&server).await, [("same".into(), "queued".into(), 1)]);

    // confirmed -> retry is idempotent and dispatch has nothing to send
    assert_eq!(dispatch_jira_at(&state, 1_000).await.unwrap(), 1);
    let (status, body) = queue(&server, op()).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(body[0]["state"], "confirmed");
    assert_eq!(dispatch_jira_at(&state, 2_000).await.unwrap(), 0);
    assert_eq!(put_count(&fake), 1, "one remote write for one operation id");

    // the same id with a changed payload is rejected, not silently reapplied
    let (changed, _) = queue(&server, json!([edit("same", "Different")])).await;
    assert!(changed.is_client_error(), "{changed}");
    assert_eq!(*fake.title.lock().unwrap(), "Retried intent");
}

#[tokio::test]
async fn hs2_mx68z0_success_with_stale_readback_requires_an_explicit_retry() {
    const OPERATION: &str = "stale-acknowledgement";
    const INTENT: &str = "Keep this local title";

    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    let operations = || json!([edit(OPERATION, INTENT)]);
    let ticket_uri = format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}");
    let read_ticket = || {
        let server = server.clone();
        let request = request("GET", &ticket_uri, None);
        async move {
            let response = server.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            json_body(response).await
        }
    };

    assert_eq!(queue(&server, operations()).await.0, StatusCode::ACCEPTED);
    fake.acknowledge_without_write_once
        .store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    assert_eq!(put_count(&fake), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Remote title");

    let response = server
        .clone()
        .oneshot(request(
            "GET",
            &format!("/providers/{CONNECTION}/outbox"),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let statuses = json_body(response).await;
    assert_eq!(statuses.as_array().unwrap().len(), 1);
    let attention = &statuses[0];
    assert_eq!(attention["operation_id"], OPERATION);
    assert_eq!(attention["connection_id"], CONNECTION);
    assert_eq!(attention["native_id"], NATIVE_ID);
    assert_eq!(attention["state"], "needs_attention");
    assert_eq!(attention["attempts"], 1);
    assert_eq!(
        attention["last_error"],
        "provider acknowledgement did not contain local intent"
    );
    assert_eq!(attention["conflict"]["title"], "Remote title");
    let pending = read_ticket().await;
    assert_eq!(pending["title"], INTENT);
    assert_eq!(pending["pending_operation_ids"], json!([OPERATION]));

    // A repeat admission leaves the attention row unclaimable, even on a later pass.
    let (status, repeated) = queue(&server, operations()).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(repeated[0]["operation_id"], OPERATION);
    assert_eq!(repeated[0]["state"], "needs_attention");
    assert_eq!(dispatch_jira_at(&state, 10_000).await.unwrap(), 0);
    assert_eq!(put_count(&fake), 1);

    let response = server
        .clone()
        .oneshot(request(
            "POST",
            &format!("/providers/{CONNECTION}/outbox/{OPERATION}"),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let retry = json_body(response).await;
    assert_eq!(retry["operation_id"], OPERATION);
    assert_eq!(retry["state"], "queued");
    assert_eq!(dispatch_jira_at(&state, 10_001).await.unwrap(), 1);
    assert_eq!(put_count(&fake), 2);
    assert_eq!(*fake.title.lock().unwrap(), INTENT);
    assert_eq!(
        outbox(&server).await,
        [(OPERATION.into(), "confirmed".into(), 2)]
    );
    let confirmed = read_ticket().await;
    assert_eq!(confirmed["title"], INTENT);
    assert!(confirmed.get("pending_operation_ids").is_none());
}

#[tokio::test]
async fn failed_dispatch_requeues_with_backoff_and_later_edits_stay_behind_it() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    assert_eq!(
        queue(&server, json!([edit("a", "First")])).await.0,
        StatusCode::ACCEPTED
    );
    fake.offline_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    // An edit to the same ticket arrives while "a" is backed off.
    assert_eq!(
        queue(&server, json!([edit("b", "Second")])).await.0,
        StatusCode::ACCEPTED
    );
    // Before the backoff deadline nothing is claimable: "b" must not overtake "a".
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 0);
    assert_eq!(put_count(&fake), 0);
    // After it, "a" sends first, then "b"; the remote ends at the latest intent.
    assert_eq!(dispatch_jira_at(&state, 1_000).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "First");
    assert_eq!(dispatch_jira_at(&state, 1_001).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Second");
    assert_eq!(
        outbox(&server).await,
        [
            ("a".into(), "confirmed".into(), 2),
            ("b".into(), "confirmed".into(), 1)
        ]
    );
}

#[tokio::test]
async fn interleaved_edits_to_one_native_id_project_and_dispatch_in_admission_order() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    for (id, title) in [("x1", "One"), ("x2", "Two")] {
        assert_eq!(
            queue(&server, json!([edit(id, title)])).await.0,
            StatusCode::ACCEPTED
        );
    }
    // A dispatch confirms x1 while x3 is admitted between passes.
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "One");
    let (_, body) = queue(&server, json!([edit("x3", "Three")])).await;
    assert_eq!(
        body[0]["ticket"]["title"], "Three",
        "projection shows the latest"
    );
    assert_eq!(dispatch_jira_at(&state, 101).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Two");
    assert_eq!(dispatch_jira_at(&state, 102).await.unwrap(), 1);
    assert_eq!(dispatch_jira_at(&state, 103).await.unwrap(), 0);
    assert_eq!(*fake.title.lock().unwrap(), "Three");
    assert_eq!(
        outbox(&server).await,
        [
            ("x1".into(), "confirmed".into(), 1),
            ("x2".into(), "confirmed".into(), 1),
            ("x3".into(), "confirmed".into(), 1)
        ]
    );
    assert_eq!(put_count(&fake), 3);
}

#[tokio::test]
async fn restart_with_pending_and_mid_send_entries_resumes_in_order_without_loss() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    {
        let state = outbox_state(dir.path(), &fake);
        let server = app(state.clone());
        assert_eq!(
            queue(
                &server,
                json!([edit("p1", "Pending one"), edit("p2", "Pending two")])
            )
            .await
            .0,
            StatusCode::ACCEPTED
        );
    }
    // Simulate a crash mid-send: claim p1 (dispatch_state = sending) with no server alive,
    // so neither a provider call nor a settlement follows.
    let claimed = ProviderOutbox::open(dir.path().join("dispatch.sqlite"), 4)
        .unwrap()
        .claim_ready(100, 4)
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].operation_id, "p1");

    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    assert_eq!(
        outbox(&server).await,
        [
            ("p1".into(), "queued".into(), 1),
            ("p2".into(), "queued".into(), 0)
        ],
        "restart recovers sending -> queued and keeps later intent"
    );
    assert_eq!(dispatch_jira_at(&state, 200).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Pending one");
    assert_eq!(dispatch_jira_at(&state, 201).await.unwrap(), 1);
    assert_eq!(dispatch_jira_at(&state, 202).await.unwrap(), 0);
    assert_eq!(*fake.title.lock().unwrap(), "Pending two");
    assert_eq!(put_count(&fake), 2);
}

#[tokio::test]
async fn overlapping_server_start_leaves_a_live_dispatchers_send_alone_hs2_njqvqf() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let path = dir.path().join("dispatch.sqlite");
    {
        let state = outbox_state(dir.path(), &fake);
        assert_eq!(
            queue(&app(state), json!([edit("p1", "Pending one")]))
                .await
                .0,
            StatusCode::ACCEPTED
        );
    }
    // The old server is still mid-send while the new one starts on the same outbox.
    let mut stopping = ProviderOutbox::open(&path, 4).unwrap();
    assert_eq!(stopping.claim_ready(100, 4).unwrap().len(), 1);
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    assert_eq!(
        outbox(&server).await,
        [("p1".into(), "sending".into(), 1)],
        "starting a second server must not requeue a live send"
    );
    assert_eq!(dispatch_jira_at(&state, 200).await.unwrap(), 0);
    assert_eq!(put_count(&fake), 0);

    // The old server stops without settling: its row returns once and is sent once.
    drop(stopping);
    assert_eq!(dispatch_jira_at(&state, 201).await.unwrap(), 1);
    assert_eq!(dispatch_jira_at(&state, 202).await.unwrap(), 0);
    assert_eq!(*fake.title.lock().unwrap(), "Pending one");
    assert_eq!(put_count(&fake), 1);
    assert_eq!(
        outbox(&server).await,
        [("p1".into(), "confirmed".into(), 2)]
    );
}

#[tokio::test]
async fn a_crashed_servers_send_is_retried_by_readback_after_its_lease_hs2_njqvqf() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let path = dir.path().join("dispatch.sqlite");
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    assert_eq!(
        queue(&server, json!([edit("p1", "Pending one")])).await.0,
        StatusCode::ACCEPTED
    );
    // Another server claims and crashes (no destructor runs).
    let mut crashed = ProviderOutbox::open(&path, 4).unwrap();
    assert_eq!(crashed.claim_ready(100, 4).unwrap().len(), 1);
    std::mem::forget(crashed);
    assert_eq!(dispatch_jira_at(&state, 200).await.unwrap(), 0);
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute(
        "UPDATE provider_outbox SET lease_expires_at = 0 WHERE operation_id = 'p1'",
        [],
    )
    .unwrap();
    drop(db);
    assert_eq!(dispatch_jira_at(&state, 201).await.unwrap(), 1);
    assert_eq!(dispatch_jira_at(&state, 202).await.unwrap(), 0);
    assert_eq!(*fake.title.lock().unwrap(), "Pending one");
    assert_eq!(put_count(&fake), 1);
}

#[tokio::test]
async fn stale_dispatchers_provider_error_after_takeover_yields_quietly_hs2_n1987w() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let path = dir.path().join("dispatch.sqlite");
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    assert_eq!(
        queue(&server, json!([edit("p1", "Pending one")])).await.0,
        StatusCode::ACCEPTED
    );
    // While this server's readback is in flight its lease lapses, another dispatcher takes
    // the row over, and only then does the provider fail the stale holder's readback.
    let new_owner: Arc<Mutex<Option<ProviderOutbox>>> = Arc::default();
    let holder = new_owner.clone();
    let takeover_path = path.clone();
    *fake.on_readback.lock().unwrap() = Some(Box::new(move || {
        let db = rusqlite::Connection::open(&takeover_path).unwrap();
        db.execute(
            "UPDATE provider_outbox SET lease_expires_at = 0 WHERE operation_id = 'p1'",
            [],
        )
        .unwrap();
        drop(db);
        let mut owner = ProviderOutbox::open(&takeover_path, 4).unwrap();
        assert_eq!(owner.claim_ready(150, 4).unwrap().len(), 1);
        *holder.lock().unwrap() = Some(owner);
        "Jira network unavailable".into()
    }));

    assert_eq!(
        dispatch_jira_at(&state, 100).await.unwrap(),
        1,
        "a lost lease is a quiet yield, not a dispatch failure"
    );
    assert!(fake.on_readback.lock().unwrap().is_none(), "takeover ran");
    assert_eq!(put_count(&fake), 0, "the stale holder never writes");

    // The new owner's row is exactly as it claimed it: still sending, under its lease,
    // with no deferral or error from the stale holder.
    let mut guard = new_owner.lock().unwrap();
    let owner = guard.as_mut().unwrap();
    let row = owner.get("p1").unwrap().unwrap();
    assert_eq!(row.attempts, 2);
    assert_eq!(row.next_attempt_at, 0);
    assert_eq!(row.last_error, None);
    let db = rusqlite::Connection::open(&path).unwrap();
    let (dispatch_state, dispatcher): (String, Option<String>) = db
        .query_row(
            "SELECT dispatch_state, dispatcher_id FROM provider_outbox WHERE operation_id = 'p1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(dispatch_state, "sending");
    assert_eq!(dispatcher.as_deref(), Some(owner.dispatcher_id()));
    assert!(
        owner.renew_lease("p1").unwrap(),
        "the new owner keeps its lease"
    );
    assert!(owner.confirm("p1").unwrap());
}

// ---- HS2-DEVEYE: typed write-behind-unavailable refusal ----

#[tokio::test]
async fn write_behind_unavailable_refusal_carries_a_typed_code_hs2_deveye() {
    // A Jira connection without a durable outbox refuses the queued batch with 409 plus a
    // stable code; clients branch on the code, not the human-readable message.
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(Arc::new(FakeJira::default()))));
    let (status, body) = queue(&app(state), json!([edit("op-1", "Queued")])).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "write_behind_unavailable", "{body}");
    assert!(body["error"].as_str().is_some_and(|text| !text.is_empty()));
}

#[tokio::test]
async fn unrelated_queued_conflict_has_no_write_behind_unavailable_code_hs2_deveye() {
    // Another 409 on the same route (an operation id reused for a different ticket) must not
    // look like the unavailable refusal, or the client would silently switch edit paths.
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let server = app(outbox_state(dir.path(), &fake));
    let (status, body) = queue(&server, json!([edit("op-1", "First")])).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let (status, body) = queue(
        &server,
        json!([{"operation_id":"op-1","native_id":"ENG-10","patch":{"title":"Other"}}]),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_ne!(body["code"], "write_behind_unavailable", "{body}");
    assert!(body.get("code").is_none(), "{body}");
}

// ---- HS2-YBF6Y3: synchronous provider writes invalidate other clients ----

#[tokio::test]
async fn synchronous_jira_write_invalidates_the_ticket_for_another_client_hs2_ybf6y3() {
    // Jira sends no webhook: the server announces its own synchronous write.
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(fake.clone())));
    let writer = app(state.clone());
    let reader = app(state);
    let ticket = format!("/providers/{CONNECTION}/tickets/{NATIVE_ID}");
    let cursor = json_body(
        reader
            .clone()
            .oneshot(request("GET", "/ws/poll?timeout_ms=0", None))
            .await
            .unwrap(),
    )
    .await["cursor"]
        .as_u64()
        .unwrap();

    let response = writer
        .clone()
        .oneshot(request(
            "PATCH",
            &ticket,
            Some(json!({"title":"Written once"})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(put_count(&fake), 1);

    let polled = json_body(
        reader
            .clone()
            .oneshot(request(
                "GET",
                &format!("/ws/poll?since={cursor}&timeout_ms=0"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    let events: Vec<&Value> = polled["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["store"] == CONNECTION)
        .collect();
    assert_eq!(events.len(), 1, "{polled}");
    assert_eq!(events[0]["kind"], "changed");
    assert_eq!(events[0]["id"], NATIVE_ID);
    assert_eq!(events[0]["slug"], NATIVE_ID);
    let read = json_body(
        reader
            .clone()
            .oneshot(request("GET", &ticket, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(read["title"], "Written once", "{read}");

    // A refused write announces nothing.
    fake.reject_once.store(true, Ordering::SeqCst);
    let cursor = polled["cursor"].as_u64().unwrap();
    let refused = writer
        .clone()
        .oneshot(request("PATCH", &ticket, Some(json!({"title":"Refused"}))))
        .await
        .unwrap();
    assert!(!refused.status().is_success());
    let after = json_body(
        reader
            .oneshot(request(
                "GET",
                &format!("/ws/poll?since={cursor}&timeout_ms=0"),
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(
        after["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["store"] != CONNECTION),
        "{after}"
    );
}

/// `AppState::new` with a machine home of its own beside the store (HS2-7QPJ05). Provider
/// configuration is one file per machine home, so tests never share the test process's
/// home; a restart over the same store finds the same home.
fn isolated_state(
    store: FsStore,
    secret: String,
) -> Result<AppState, Box<dyn std::error::Error + Send + Sync>> {
    let home = store.root().join("machine-home");
    Ok(AppState::new(store, secret)?.with_machine_home(home))
}

// ---- HS2-FGM2K4: idempotent retry and discard for headless callers ----

async fn operation_call(
    server: &axum::Router,
    method: &str,
    operation: &str,
) -> (StatusCode, Value) {
    let response = server
        .clone()
        .oneshot(request(
            method,
            &format!("/providers/{CONNECTION}/outbox/{operation}"),
            None,
        ))
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn jira_calls(fake: &FakeJira) -> usize {
    fake.requests.lock().unwrap().len()
}

fn jira_writes(fake: &FakeJira) -> usize {
    fake.requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(method, _)| method == "PUT")
        .count()
}

#[tokio::test]
async fn repeated_retry_and_discard_keep_one_outcome_hs2_fgm2k4() {
    let dir = tempfile::tempdir().unwrap();
    FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let fake = Arc::new(FakeJira::default());
    let state = outbox_state(dir.path(), &fake);
    let server = app(state.clone());
    let (status, _) = queue(&server, json!([edit("again", "Delivered once")])).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    fake.reject_once.store(true, Ordering::SeqCst);
    assert_eq!(dispatch_jira_at(&state, 100).await.unwrap(), 1);

    // Repeated retry: the first requeues the attention row, the second changes nothing.
    let (status, first) = operation_call(&server, "POST", "again").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["state"], "queued", "{first}");
    let calls = jira_calls(&fake);
    let (status, second) = operation_call(&server, "POST", "again").await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(
        second, first,
        "a repeated retry reports the same queued row"
    );
    assert_eq!(
        jira_calls(&fake),
        calls,
        "a repeated retry never reaches Jira"
    );
    assert_eq!(dispatch_jira_at(&state, 101).await.unwrap(), 1);
    assert_eq!(*fake.title.lock().unwrap(), "Delivered once");

    // Retry after success, then discard after success: both report the confirmed row.
    let writes = jira_writes(&fake);
    let calls = jira_calls(&fake);
    for method in ["POST", "DELETE", "POST"] {
        let (status, settled) = operation_call(&server, method, "again").await;
        assert_eq!(status, StatusCode::OK, "{method} {settled}");
        assert_eq!(settled["state"], "confirmed", "{method} {settled}");
    }
    assert_eq!(jira_calls(&fake), calls, "settled rows need no Jira read");
    assert_eq!(dispatch_jira_at(&state, 102).await.unwrap(), 0);
    assert_eq!(
        jira_writes(&fake),
        writes,
        "nothing was resent after success"
    );

    // Discard, discard again, then retry: the edit stays withdrawn and never reaches Jira.
    let (status, _) = queue(&server, json!([edit("withdrawn", "Never sent")])).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, discarded) = operation_call(&server, "DELETE", "withdrawn").await;
    assert_eq!(status, StatusCode::OK, "{discarded}");
    assert_eq!(discarded["state"], "discarded", "{discarded}");
    let (status, repeated) = operation_call(&server, "DELETE", "withdrawn").await;
    assert_eq!(status, StatusCode::OK, "{repeated}");
    assert_eq!(repeated, discarded);
    let (status, refused) = operation_call(&server, "POST", "withdrawn").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("discarded")),
        "{refused}"
    );
    assert_eq!(dispatch_jira_at(&state, 103).await.unwrap(), 0);
    assert_eq!(*fake.title.lock().unwrap(), "Delivered once");
    assert_eq!(jira_writes(&fake), writes);

    // An unknown operation is still a 404, not a silent success.
    assert_eq!(
        operation_call(&server, "POST", "missing").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn disabled_write_behind_refuses_outbox_controls_with_a_typed_code_hs2_fgm2k4() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let state = isolated_state(store, SECRET.into())
        .unwrap()
        .with_ticket_provider(Arc::new(provider(Arc::new(FakeJira::default()))));
    let server = app(state);
    for method in ["POST", "DELETE"] {
        let (status, body) = operation_call(&server, method, "any").await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "write_behind_unavailable", "{body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("HOTSHEET_JIRA_WRITE_BEHIND=1")),
            "{body}"
        );
    }
    let response = server
        .oneshot(request(
            "GET",
            &format!("/providers/{CONNECTION}/outbox"),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = json_body(response).await;
    assert_eq!(body["code"], "write_behind_unavailable", "{body}");
}
