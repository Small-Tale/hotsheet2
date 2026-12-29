//! HS2-J3N1TR: signed Jira and GitLab change delivery through the real router.
//!
//! Synthetic provider fakes only. Their shapes follow the public documentation: Jira
//! Cloud REST v3 issue and comment reads plus admin webhooks signed as
//! `X-Hub-Signature: sha256=<hex>` with `X-Atlassian-Webhook-Identifier`; GitLab REST v4
//! issue and note reads plus project webhooks carrying `X-Gitlab-Token`,
//! `X-Gitlab-Event` and `webhook-id`. No real account, credential or customer content.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_extsync::{
    GitHubTransport, GitLabConfig, GitLabProvider, HttpResponse, JiraConfig, JiraProvider,
};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[path = "support/change_feed.rs"]
mod change_feed;

const SECRET: &str = "hs2-j3n1tr-local-bearer";

fn reply(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: HashMap::from([("x-next-page".to_string(), String::new())]),
        body: body.to_string(),
    }
}

/// One mutable synthetic issue: revision, summary, comment list and existence.
#[derive(Default)]
struct Issue {
    revision: Mutex<u32>,
    comments: Mutex<Vec<(u32, u32)>>,
    deleted: Mutex<bool>,
    fail_next: Mutex<bool>,
    reads: AtomicUsize,
}

impl Issue {
    fn bump(&self) {
        *self.revision.lock().unwrap() += 1;
    }
    fn revision(&self) -> u32 {
        *self.revision.lock().unwrap()
    }
}

struct FakeJira(Arc<Issue>);

impl GitHubTransport for FakeJira {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        _: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let issue = &self.0;
        let path = url.split('?').next().unwrap_or(url);
        if method != "GET" || !path.contains("/rest/api/3/issue/SYN-7") {
            return Err(format!("unexpected Jira request: {method} {url}"));
        }
        if path.ends_with("/issue/SYN-7") {
            issue.reads.fetch_add(1, Ordering::SeqCst);
        }
        if std::mem::take(&mut *issue.fail_next.lock().unwrap()) {
            return Ok(reply(503, json!({"errorMessages":["Service unavailable"]})));
        }
        if *issue.deleted.lock().unwrap() {
            return Ok(reply(
                404,
                json!({"errorMessages":["Issue does not exist or you do not have permission to see it."],"errors":{}}),
            ));
        }
        if path.ends_with("/comment") {
            let comments = issue.comments.lock().unwrap();
            let rows = comments
                .iter()
                .map(|(id, edit)| {
                    json!({"id": id.to_string(),
                        "body": {"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Synthetic comment"}]}]},
                        "created": "2026-11-01T00:00:00.000+0000",
                        "updated": format!("2026-11-01T00:{edit:02}:30.000+0000")})
                })
                .collect::<Vec<_>>();
            return Ok(reply(
                200,
                json!({"startAt":0,"maxResults":100,"total":rows.len(),"comments":rows}),
            ));
        }
        Ok(reply(
            200,
            json!({"id":"10007","key":"SYN-7","fields":{
                "summary": format!("Synthetic issue r{}", issue.revision()),
                "description": null,
                "project": {"id":"10000","key":"SYN"},
                "status": {"statusCategory": {"key": "new"}},
                "priority": {"name":"Medium"}, "issuetype": {"name":"Task"},
                "labels": [], "assignee": null, "attachment": [],
                "created": "2026-11-01T00:00:00.000+0000",
                "updated": format!("2026-11-01T00:{:02}:00.000+0000", issue.revision()),
                "resolutiondate": null
            }}),
        ))
    }
}

struct FakeGitLab(Arc<Issue>);

impl GitHubTransport for FakeGitLab {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        _: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let issue = &self.0;
        let path = url.split('?').next().unwrap_or(url);
        let Some(rest) = path.split("/projects/acme%2Frepo/issues/").nth(1) else {
            return Err(format!("unexpected GitLab request: {method} {url}"));
        };
        if method != "GET" {
            return Err(format!("unexpected GitLab request: {method} {url}"));
        }
        if *issue.deleted.lock().unwrap() {
            return Ok(reply(404, json!({"message":"404 Issue Not Found"})));
        }
        if rest.ends_with("/notes") || rest.ends_with("/resource_state_events") {
            return Ok(reply(200, json!([])));
        }
        if rest != "5" {
            return Ok(reply(404, json!({"message":"404 Issue Not Found"})));
        }
        issue.reads.fetch_add(1, Ordering::SeqCst);
        Ok(reply(
            200,
            json!({"id": 9005, "iid": 5, "project_id": 42,
                "title": format!("Synthetic issue r{}", issue.revision()), "description": "Synthetic.",
                "state": "opened", "web_url": "https://gitlab.test/acme/repo/-/issues/5",
                "created_at": "2026-11-01T00:00:00.000Z",
                "updated_at": format!("2026-11-01T00:{:02}:00.000Z", issue.revision()),
                "closed_at": null, "labels": [], "assignees": [], "type": "ISSUE"}),
        ))
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    router: axum::Router,
    jira: Arc<Issue>,
    gitlab: Arc<Issue>,
}

fn authed(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-hotsheet-secret", SECRET)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap()
}

async fn send(router: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Jira and GitLab sources, each linked to one synthetic checkout, with distinct
/// webhook keys held in unique test-only environment keys (no keychain I/O).
async fn fixture(jira_key: &str, gitlab_key: &str) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let jira = Arc::new(Issue::default());
    let gitlab = Arc::new(Issue::default());
    *jira.revision.lock().unwrap() = 1;
    *gitlab.revision.lock().unwrap() = 1;
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_default_codex_home(dir.path().join("no-codex-home"))
        .with_checkout_registry(dir.path().join("checkouts.json"))
        .with_ticket_provider(Arc::new(JiraProvider::new(
            JiraConfig {
                connection_id: "jira-synthetic".into(),
                project_key: "SYN".into(),
                base_url: "https://synthetic.atlassian.test".into(),
                email: "ai@example.test".into(),
                api_root: None,
                token: "fixture".into(),
                default: false,
                up_next_label: "up-next".into(),
                group_labels: false,
            },
            Arc::new(FakeJira(jira.clone())),
        )))
        .with_ticket_provider(Arc::new(GitLabProvider::new(
            GitLabConfig {
                connection_id: "gitlab-synthetic".into(),
                project: "acme/repo".into(),
                api_base: "https://gitlab.test/api/v4".into(),
                token: "fixture".into(),
                oauth: false,
                default: false,
                group_labels: false,
            },
            Arc::new(FakeGitLab(gitlab.clone())),
        )));
    let router = app(state);
    for connection in [
        json!({"id":"jira-synthetic","provider":"jira","locator":"SYN","default":false,
            "settings":{"base_url":"https://synthetic.atlassian.test","email":"ai@example.test",
                "credential":{"secret":"fixture-token"}}}),
        json!({"id":"gitlab-synthetic","provider":"gitlab","locator":"acme/repo","default":false,
            "settings":{"credential":{"secret":"fixture-token"}}}),
    ] {
        let (status, body) = send(
            &router,
            authed("POST", "/provider-connections", Some(connection)),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let (status, body) = send(
        &router,
        authed(
            "POST",
            "/checkouts",
            Some(json!({
                "root": root, "alias": "hs2-j3n1tr-project",
                "sources": [
                    {"connection_id":"jira-synthetic","provider":"jira","locator":"SYN"},
                    {"connection_id":"gitlab-synthetic","provider":"gitlab","locator":"acme/repo"}
                ],
                "default_source": "jira-synthetic"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    for (id, key) in [
        ("jira-synthetic", jira_key),
        ("gitlab-synthetic", gitlab_key),
    ] {
        for _ in 0..2 {
            let (status, setup) = send(
                &router,
                authed(
                    "PUT",
                    &format!("/providers/{id}/webhook"),
                    Some(json!({"secret_ref": key})),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{setup}");
            assert_eq!(setup["configured"], true);
            assert_eq!(setup["active"], false);
            assert_eq!(setup["secret_ref"], key);
            assert!(setup["path"].as_str().unwrap().ends_with(id));
        }
    }
    Fixture {
        _dir: dir,
        router,
        jira,
        gitlab,
    }
}

fn hmac(secret: &[u8], body: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut key = [0_u8; 64];
    key[..secret.len()].copy_from_slice(secret);
    let mut inner = Sha256::new();
    inner.update(key.map(|byte| byte ^ 0x36));
    inner.update(body);
    let mut outer = Sha256::new();
    outer.update(key.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    format!(
        "sha256={}",
        outer
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

fn jira_body(event: &str, key: &str, project: &str, minute: u32) -> String {
    json!({
        "timestamp": 1_793_491_260_000_u64, "webhookEvent": event,
        "issue_event_type_name": "issue_generic",
        "issue": {"id":"10007","key":key,"fields":{
            "summary":"Synthetic","project":{"id":"10000","key":project},
            "updated": format!("2026-11-01T00:{minute:02}:00.000+0000")}}
    })
    .to_string()
}

fn jira_delivery(signature: &str, delivery: Option<&str>, body: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/webhooks/jira/jira-synthetic")
        .header("x-hub-signature", signature)
        .header("x-atlassian-webhook-flow", "Primary")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(delivery) = delivery {
        builder = builder.header("x-atlassian-webhook-identifier", delivery);
    }
    builder.body(Body::from(body.to_owned())).unwrap()
}

/// HS2-WFNQKA: the change events the real-time channels hold after change-ring cursor
/// `since` (a receipt's `cursor`), as `{events}`.
async fn poll(router: &axum::Router, since: u64) -> Value {
    let events = change_feed::all(|uri: String| async move {
        let (status, body) = send(router, authed("GET", &uri, None)).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    })
    .await;
    let events: Vec<Value> = events
        .into_iter()
        .filter(|event| {
            event["cursor"]
                .as_u64()
                .is_some_and(|cursor| cursor > since)
        })
        .collect();
    json!({ "events": events })
}

/// HS2-SFQ7C0: the metadata-only proof set this server published for the coordinator.
fn published_proofs(fx: &Fixture) -> Value {
    let path = fx
        ._dir
        .path()
        .join("home/coordination-watch")
        .join(format!("{}.json", std::process::id()));
    std::fs::read_to_string(path).map_or(Value::Null, |text| {
        serde_json::from_str::<Value>(&text).unwrap()["proofs"].clone()
    })
}

async fn watch(router: &axum::Router, id: &str) -> Value {
    let (status, providers) = send(router, authed("GET", "/providers", None)).await;
    assert_eq!(status, StatusCode::OK);
    providers
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["connection_id"] == id)
        .unwrap()["capabilities"]["watch"]
        .clone()
}

#[tokio::test]
async fn hs2_j3n1tr_jira_signed_delivery_rereads_and_replays_once() {
    const KEY: &str = "hs2-j3n1tr-jira-hook";
    const VALUE: &str = "synthetic-jira-hook-secret";
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_JIRA_HOOK", VALUE) };
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_GITLAB_UNUSED", "unused") };
    let fx = fixture(KEY, "hs2-j3n1tr-gitlab-unused").await;
    let router = &fx.router;
    assert_eq!(watch(router, "jira-synthetic").await, false);
    let body = jira_body("jira:issue_updated", "SYN-7", "SYN", 1);
    let signature = hmac(VALUE.as_bytes(), body.as_bytes());

    // Unauthenticated, malformed and cross-source deliveries never reach the provider.
    let (status, _) = send(router, jira_delivery("sha256=00", Some("d-1"), &body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let wrong_key = hmac(b"another-secret", body.as_bytes());
    let (status, _) = send(router, jira_delivery(&wrong_key, Some("d-1"), &body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(router, jira_delivery(&signature, None, &body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(router, jira_delivery(&signature, Some("bad id!"), &body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let other = jira_body("jira:issue_updated", "OTH-7", "OTH", 1);
    let (status, _) = send(
        router,
        jira_delivery(
            &hmac(VALUE.as_bytes(), other.as_bytes()),
            Some("d-x"),
            &other,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        router,
        Request::builder()
            .method("POST")
            .uri("/webhooks/jira/gitlab-synthetic")
            .header("x-hub-signature", &signature)
            .header("x-atlassian-webhook-identifier", "d-route")
            .body(Body::from(body.clone()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let future = jira_body("jira:issue_updated", "SYN-7", "SYN", 1)
        .replace("2026-11-01T00:01", "2099-11-01T00:01");
    let (status, _) = send(
        router,
        jira_delivery(
            &hmac(VALUE.as_bytes(), future.as_bytes()),
            Some("d-f"),
            &future,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(fx.jira.reads.load(Ordering::SeqCst), 0);
    assert_eq!(poll(router, 0).await["events"], json!([]));

    // A transient provider failure leaves the delivery retryable under its id.
    *fx.jira.fail_next.lock().unwrap() = true;
    let (status, _) = send(router, jira_delivery(&signature, Some("d-1"), &body)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(watch(router, "jira-synthetic").await, false);

    let (status, receipt) = send(router, jira_delivery(&signature, Some("d-1"), &body)).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["accepted"], true);
    let cursor = receipt["cursor"].as_u64().unwrap();
    let replay = poll(router, 0).await;
    let events = replay["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "changed");
    assert_eq!(events[0]["store"], "jira-synthetic");
    assert_eq!(events[0]["id"], "SYN-7");
    assert_eq!(watch(router, "jira-synthetic").await, true);
    // HS2-SFQ7C0: the verified source is mirrored for the coordinator, metadata only.
    assert_eq!(
        published_proofs(&fx),
        json!([{"connection_id":"jira-synthetic","provider":"jira","locator":"SYN",
            "secret_ref":KEY,"verified_at":published_proofs(&fx)[0]["verified_at"]}])
    );
    assert!(!published_proofs(&fx).to_string().contains(VALUE));
    let (_, setup) = send(
        router,
        authed("GET", "/providers/jira-synthetic/webhook", None),
    )
    .await;
    assert_eq!(setup["active"], true);
    assert_eq!(setup["path"], "/webhooks/jira/jira-synthetic");

    // The same delivery id (a Jira retry) is a duplicate without a provider read.
    let reads = fx.jira.reads.load(Ordering::SeqCst);
    let (_, receipt) = send(router, jira_delivery(&signature, Some("d-1"), &body)).await;
    assert_eq!(receipt["duplicate"], true);
    assert_eq!(fx.jira.reads.load(Ordering::SeqCst), reads);
    // A distinct but stale delivery re-reads the emitted revision: no new event.
    let stale = jira_body("comment_updated", "SYN-7", "SYN", 0);
    let (status, receipt) = send(
        router,
        jira_delivery(
            &hmac(VALUE.as_bytes(), stale.as_bytes()),
            Some("d-2"),
            &stale,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["accepted"], false);
    assert_eq!(receipt["duplicate"], false);
    assert_eq!(receipt["cursor"].as_u64().unwrap(), cursor);

    // A signed revision ahead of the provider read is refused for redelivery.
    let ahead = jira_body("jira:issue_updated", "SYN-7", "SYN", 2);
    let ahead_signature = hmac(VALUE.as_bytes(), ahead.as_bytes());
    let (status, _) = send(router, jira_delivery(&ahead_signature, Some("d-3"), &ahead)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    fx.jira.bump();
    let (_, receipt) = send(router, jira_delivery(&ahead_signature, Some("d-3"), &ahead)).await;
    assert_eq!(receipt["accepted"], true);

    // A comment edit that leaves the issue time alone still invalidates.
    fx.jira.comments.lock().unwrap().push((501, 2));
    let comment = jira_body("comment_created", "SYN-7", "SYN", 2);
    let (_, receipt) = send(
        router,
        jira_delivery(
            &hmac(VALUE.as_bytes(), comment.as_bytes()),
            Some("d-4"),
            &comment,
        ),
    )
    .await;
    assert_eq!(receipt["accepted"], true);

    // Reconnect replay: a client that saw the first event receives exactly the rest.
    let rest = poll(router, cursor).await;
    let kinds = rest["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["kind"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(kinds, ["changed", "changed"]);

    // An authoritative 404 confirms a signed deletion.
    *fx.jira.deleted.lock().unwrap() = true;
    let deleted = jira_body("jira:issue_deleted", "SYN-7", "SYN", 2);
    let (_, receipt) = send(
        router,
        jira_delivery(
            &hmac(VALUE.as_bytes(), deleted.as_bytes()),
            Some("d-5"),
            &deleted,
        ),
    )
    .await;
    assert_eq!(receipt["accepted"], true);
    let last = poll(router, receipt["cursor"].as_u64().unwrap() - 1).await;
    assert_eq!(last["events"][0]["kind"], "deleted");
    assert_eq!(last["events"][0]["id"], "SYN-7");

    // Rotating the key reference revokes the process-local readiness proof.
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_JIRA_ROTATED", "rotated") };
    let (status, setup) = send(
        router,
        authed(
            "PUT",
            "/providers/jira-synthetic/webhook",
            Some(json!({"secret_ref":"hs2-j3n1tr-jira-rotated"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(setup["active"], false);
    // HS2-SFQ7C0: and withdraws the coordinator's proof with it.
    assert_eq!(published_proofs(&fx), Value::Null);
    let (status, _) = send(router, jira_delivery(&signature, Some("d-6"), &body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

fn gitlab_delivery(token: &str, event: &str, delivery: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/webhooks/gitlab/gitlab-synthetic")
        .header("x-gitlab-token", token)
        .header("x-gitlab-event", event)
        .header("webhook-id", delivery)
        .header("idempotency-key", delivery)
        .header(
            "x-gitlab-event-uuid",
            "5f0b2f0e-0000-4000-8000-000000000000",
        )
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn gitlab_issue(project: &str, updated: &str) -> Value {
    json!({
        "object_kind":"issue","event_type":"issue",
        "project":{"id":42,"path_with_namespace":project},
        "object_attributes":{"id":9005,"iid":5,"action":"update","updated_at":updated}
    })
}

#[tokio::test]
async fn hs2_j3n1tr_gitlab_token_delivery_rereads_and_replays_once() {
    const KEY: &str = "hs2-j3n1tr-gitlab-hook";
    const VALUE: &str = "synthetic-gitlab-hook-token";
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_GITLAB_HOOK", VALUE) };
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_JIRA_UNUSED", "unused") };
    let fx = fixture("hs2-j3n1tr-jira-unused", KEY).await;
    let router = &fx.router;
    let body = gitlab_issue("acme/repo", "2026-11-01 00:01:00 UTC");

    let (status, _) = send(router, gitlab_delivery("wrong", "Issue Hook", "g-1", &body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(
        router,
        gitlab_delivery(
            VALUE,
            "Issue Hook",
            "g-x",
            &gitlab_issue("acme/other", "2026-11-01T00:01:00Z"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Unobserved hook kinds answer 200 so GitLab never auto-disables the hook.
    let (status, receipt) = send(
        router,
        gitlab_delivery(VALUE, "Push Hook", "g-p", &json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["accepted"], false);
    assert_eq!(fx.gitlab.reads.load(Ordering::SeqCst), 0);

    let (status, receipt) = send(router, gitlab_delivery(VALUE, "Issue Hook", "g-1", &body)).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["accepted"], true);
    let cursor = receipt["cursor"].as_u64().unwrap();
    let replay = poll(router, 0).await;
    assert_eq!(replay["events"][0]["kind"], "changed");
    assert_eq!(replay["events"][0]["store"], "gitlab-synthetic");
    assert_eq!(replay["events"][0]["id"], "5");
    assert_eq!(watch(router, "gitlab-synthetic").await, true);
    // The Jira source's readiness is independent of GitLab's proof.
    assert_eq!(watch(router, "jira-synthetic").await, false);

    let (_, receipt) = send(router, gitlab_delivery(VALUE, "Issue Hook", "g-1", &body)).await;
    assert_eq!(receipt["duplicate"], true);

    // A note on an issue after the issue changed re-reads the newer revision.
    fx.gitlab.bump();
    let note = json!({
        "object_kind":"note","project":{"id":42,"path_with_namespace":"acme/repo"},
        "object_attributes":{"id":77,"noteable_type":"Issue"},
        "issue":{"iid":5,"updated_at":"2026-11-01T00:02:00.000Z"}
    });
    let (_, receipt) = send(router, gitlab_delivery(VALUE, "Note Hook", "g-2", &note)).await;
    assert_eq!(receipt["accepted"], true);
    let rest = poll(router, cursor).await;
    assert_eq!(rest["events"].as_array().unwrap().len(), 1);

    // GitLab has no deletion hook: an authoritative 404 after a delivery is removal.
    *fx.gitlab.deleted.lock().unwrap() = true;
    let (_, receipt) = send(router, gitlab_delivery(VALUE, "Issue Hook", "g-3", &body)).await;
    assert_eq!(receipt["accepted"], true);
    let last = poll(router, receipt["cursor"].as_u64().unwrap() - 1).await;
    assert_eq!(last["events"][0]["kind"], "deleted");
}

#[tokio::test]
async fn hs2_j3n1tr_unconfigured_or_unlinked_sources_refuse_deliveries() {
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_SETUP_JIRA", "synthetic") };
    unsafe { std::env::set_var("HOTSHEET_API_KEY_HS2_J3N1TR_SETUP_GITLAB", "synthetic") };
    let fx = fixture("hs2-j3n1tr-setup-jira", "hs2-j3n1tr-setup-gitlab").await;
    let router = &fx.router;
    // The webhook key must differ from the provider credential reference.
    let (status, _) = send(
        router,
        authed(
            "PUT",
            "/providers/gitlab-synthetic/webhook",
            Some(json!({"secret_ref":"fixture-token"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        router,
        authed(
            "PUT",
            "/providers/gitlab-synthetic/webhook",
            Some(json!({"secret_ref":"hs2-j3n1tr-never-set"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, setup) = send(
        router,
        authed("GET", "/providers/gitlab-synthetic/webhook", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(setup["path"], "/webhooks/gitlab/gitlab-synthetic");
    assert_eq!(setup["secret_ref"], "hs2-j3n1tr-setup-gitlab");
    assert!(
        setup["events"]
            .as_array()
            .unwrap()
            .contains(&json!("note_events"))
    );
    // The setup route needs the local bearer; the delivery route never accepts it.
    let (status, _) = send(
        router,
        Request::builder()
            .uri("/providers/gitlab-synthetic/webhook")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(
        router,
        authed("POST", "/webhooks/gitlab/gitlab-synthetic", Some(json!({}))),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        router,
        authed("POST", "/webhooks/jira/unknown-source", Some(json!({}))),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A disabled source stops admitting deliveries.
    let (status, body) = send(
        router,
        authed(
            "PUT",
            "/provider-connections/gitlab-synthetic/disabled",
            Some(json!({"disabled": true})),
        ),
    )
    .await;
    assert!(status.is_success(), "{status} {body}");
    let (status, _) = send(
        router,
        gitlab_delivery(
            "synthetic",
            "Issue Hook",
            "g-d",
            &gitlab_issue("acme/repo", "2026-11-01T00:01:00Z"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(fx.gitlab.reads.load(Ordering::SeqCst), 0);
}
