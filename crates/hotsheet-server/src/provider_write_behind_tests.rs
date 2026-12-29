//! HS2-SDDD2A: the Jira write-behind dispatch loop wakes on events instead of a fixed
//! sleep, ends when the server stops, and counts as background work for quiescence.

use super::*;
use axum::body::Body;
use axum::http::{Request, header};
use hotsheet_extsync::{GitHubTransport, HttpResponse, JiraConfig, JiraProvider};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tower::ServiceExt;

const SECRET: &str = "jira-dispatch-loop-test";
const CONNECTION: &str = "jira-eng";

/// A one-issue Jira whose readback can be held until the test releases it.
#[derive(Default)]
struct FakeJira {
    title: Mutex<String>,
    puts: AtomicUsize,
    offline: AtomicBool,
    hold_readback: AtomicBool,
    /// Signalled when a held readback starts; the test answers on `release`.
    entered: tokio::sync::Notify,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    wrote: tokio::sync::Notify,
}

impl GitHubTransport for FakeJira {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        if self.offline.load(Ordering::SeqCst) {
            return Err("Jira network unavailable".into());
        }
        if method == "PUT" && url.ends_with("/issue/ENG-9") {
            *self.title.lock().unwrap() =
                body.unwrap()["fields"]["summary"].as_str().unwrap().into();
            self.puts.fetch_add(1, Ordering::SeqCst);
            self.wrote.notify_one();
            return Ok(HttpResponse {
                status: 204,
                headers: HashMap::new(),
                body: String::new(),
            });
        }
        if method == "GET"
            && url.ends_with("/issue/ENG-9")
            && self.hold_readback.swap(false, Ordering::SeqCst)
        {
            let release = self.release.lock().unwrap().take().unwrap();
            self.entered.notify_one();
            release.recv().unwrap();
        }
        let issue = json!({
            "key":"ENG-9",
            "fields":{
                "summary":self.title.lock().unwrap().clone(),"description":null,
                "status":{"statusCategory":{"key":"new"}},
                "priority":{"name":"Medium"},"issuetype":{"name":"Task"},
                "labels":["remote"],"assignee":null,
                "created":"2026-08-26T00:00:00Z","updated":"2026-08-26T00:01:00Z",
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

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    fake: Arc<FakeJira>,
}

impl Fixture {
    fn new() -> Self {
        Self::build(true)
    }

    /// HS2-50WV61: a server started without `HOTSHEET_JIRA_WRITE_BEHIND` has no outbox.
    fn build(outbox: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
        let fake = Arc::new(FakeJira {
            title: Mutex::new("Remote title".into()),
            ..FakeJira::default()
        });
        let provider = JiraProvider::new(
            JiraConfig {
                connection_id: CONNECTION.into(),
                project_key: "ENG".into(),
                base_url: "https://jira.test".into(),
                email: "dev@example.com".into(),
                api_root: None,
                token: "fixture".into(),
                default: false,
                up_next_label: "up-next".into(),
                group_labels: false,
            },
            fake.clone(),
        );
        let state = AppState::new(store, SECRET.into())
            .unwrap()
            .with_machine_home(dir.path().join("home"))
            .with_ticket_provider(Arc::new(provider));
        let state = if outbox {
            state
                .with_jira_outbox(dir.path().join("dispatch.sqlite"), 8)
                .unwrap()
        } else {
            state
        };
        Self {
            _dir: dir,
            state,
            fake,
        }
    }

    async fn queue(&self, operation_id: &str, title: &str) {
        let response = crate::app(self.state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/providers/{CONNECTION}/tickets/queued"))
                    .header("x-hotsheet-secret", SECRET)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({"operations":[{
                            "operation_id":operation_id,"native_id":"ENG-9",
                            "patch":{"title":title}
                        }]})
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
    }

    fn operation(&self, operation_id: &str) -> OutboxOperation {
        self.state
            .jira_outbox
            .as_ref()
            .unwrap()
            .lock_or_recover()
            .get(operation_id)
            .unwrap()
            .unwrap()
    }

    fn spawn(&self) -> tokio::task::JoinHandle<()> {
        spawn_jira_dispatch_loop(self.state.clone()).expect("the outbox is configured")
    }

    async fn written(&self, puts: usize) {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let wrote = self.fake.wrote.notified();
                if self.fake.puts.load(Ordering::SeqCst) >= puts {
                    return;
                }
                wrote.await;
            }
        })
        .await
        .expect("the dispatcher wrote to Jira");
    }
}

async fn ends(handle: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(Duration::from_secs(10), handle)
        .await
        .expect("the Jira dispatch loop did not stop")
        .unwrap();
}

#[tokio::test]
async fn hs2_sddd2a_dispatch_loop_ends_on_stop_while_idle_or_waiting_for_a_deferred_row() {
    // Idle: nothing is queued, so the loop waits for a wake without any timer.
    let idle = Fixture::new();
    let handle = idle.spawn();
    tokio::task::yield_now().await;
    idle.state.begin_stopping();
    ends(handle).await;

    // Waiting: a transient failure deferred the row into the future.
    let deferred = Fixture::new();
    deferred.queue("p1", "Pending").await;
    deferred.fake.offline.store(true, Ordering::SeqCst);
    let handle = deferred.spawn();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if deferred.operation("p1").attempts == 1
                && deferred.operation("p1").dispatch_state == DispatchState::Queued
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first attempt was deferred");
    deferred.state.begin_stopping();
    ends(handle).await;
    assert_eq!(deferred.fake.puts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn hs2_sddd2a_a_queued_edit_and_a_retry_wake_the_idle_loop() {
    let fixture = Fixture::new();
    let handle = fixture.spawn();
    // The loop is idle with an empty outbox; admission alone wakes it.
    fixture.queue("p1", "First").await;
    fixture.written(1).await;
    assert_eq!(*fixture.fake.title.lock().unwrap(), "First");
    // A second admission after the loop went idle again wakes it again.
    fixture.queue("p2", "Second").await;
    fixture.written(2).await;
    assert_eq!(*fixture.fake.title.lock().unwrap(), "Second");
    fixture.state.begin_stopping();
    ends(handle).await;
}

#[tokio::test]
async fn hs2_sddd2a_a_dispatch_pass_blocks_restart_and_closed_admission_holds_dispatch() {
    let fixture = Fixture::new();
    let (release, held) = std::sync::mpsc::channel();
    *fixture.fake.release.lock().unwrap() = Some(held);
    fixture.queue("p1", "Held").await;
    // Hold the dispatcher's readback, not the admission's base read.
    fixture.fake.hold_readback.store(true, Ordering::SeqCst);
    let entered = fixture.fake.entered.notified();
    let handle = fixture.spawn();
    tokio::time::timeout(Duration::from_secs(20), entered)
        .await
        .expect("the dispatcher reached the held readback");

    // The in-flight pass is server-owned work: a safe restart would refuse.
    let report = fixture.state.quiescence_report();
    assert!(!report.quiescent);
    assert!(
        report
            .blockers
            .iter()
            .any(|blocker| blocker.kind == "background_tasks" && blocker.count == 1),
        "{report:?}"
    );

    // A later edit for the same ticket waits behind the held one. Then a restart check
    // closes admission while the pass is still in flight.
    fixture.queue("p2", "After reopen").await;
    fixture
        .state
        .lifecycle
        .quiescing
        .store(true, Ordering::Release);
    release.send(()).unwrap();
    fixture.written(1).await;
    // The finished pass releases its count, and no new pass starts while admission is
    // closed, so the server becomes quiescent with the later edit still untouched.
    tokio::time::timeout(Duration::from_secs(20), async {
        while !fixture.state.quiescence_report().quiescent {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the finished pass no longer blocks a restart");
    assert_eq!(
        fixture.operation("p1").dispatch_state,
        DispatchState::Confirmed
    );
    fixture.state.wake_jira_dispatch();
    tokio::task::yield_now().await;
    assert_eq!(fixture.operation("p2").attempts, 0, "no pass while closed");
    assert!(fixture.state.quiescence_report().quiescent);

    // Reopening admission resumes dispatch without another wake.
    fixture.state.lifecycle.reopen_admission();
    fixture.written(2).await;
    assert_eq!(*fixture.fake.title.lock().unwrap(), "After reopen");
    fixture.state.begin_stopping();
    ends(handle).await;
}

async fn reported_jira_capabilities(state: &AppState) -> Value {
    let response = crate::app(state.clone())
        .oneshot(
            Request::builder()
                .uri("/providers")
                .header("x-hotsheet-secret", SECRET)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let descriptors: Value = serde_json::from_slice(&bytes).unwrap();
    descriptors
        .as_array()
        .unwrap()
        .iter()
        .find(|descriptor| descriptor["connection_id"] == CONNECTION)
        .unwrap_or_else(|| panic!("no Jira descriptor in {descriptors}"))["capabilities"]
        .clone()
}

#[tokio::test]
async fn hs2_50wv61_providers_report_write_behind_only_with_a_durable_outbox() {
    // With the outbox, the reported capability matches the accepted route.
    let enabled = Fixture::build(true);
    assert_eq!(
        reported_jira_capabilities(&enabled.state).await["write_behind"],
        true
    );
    enabled.queue("p1", "Queued").await;

    // Without it, the same source reports no write-behind and keeps its direct writes;
    // a racing queued request still gets the explicit 409 the client falls back on.
    let disabled = Fixture::build(false);
    let capabilities = reported_jira_capabilities(&disabled.state).await;
    assert_eq!(capabilities["write_behind"], false);
    assert_eq!(capabilities["update"], true);
    let refused = crate::app(disabled.state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/providers/{CONNECTION}/tickets/queued"))
                .header("x-hotsheet-secret", SECRET)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"operations":[{
                        "operation_id":"p2","native_id":"ENG-9","patch":{"title":"Refused"}
                    }]})
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::CONFLICT);
}

#[test]
fn hs2_50wv61_reporting_never_adds_write_behind_to_a_source_without_it() {
    let disabled = Fixture::build(false);
    let enabled = Fixture::build(true);
    let mut git = hotsheet_ticketing::ProviderDescriptor {
        ticket_prefix: None,
        connection_id: "git".into(),
        provider: "git".into(),
        display_name: "Git tickets".into(),
        locator: "/tickets".into(),
        default: true,
        color: None,
        unverified_recovery: false,
        identity_review_required: false,
        identity_mismatch: false,
        store_unavailable: false,
        capabilities: hotsheet_ticketing::ProviderCapabilities::git(),
    };
    for state in [&enabled.state, &disabled.state] {
        crate::routes::providers::report_effective_write_behind(state, &mut git);
        assert!(!git.capabilities.write_behind);
    }
    let mut jira = git.clone();
    jira.capabilities.write_behind = true;
    crate::routes::providers::report_effective_write_behind(&enabled.state, &mut jira);
    assert!(jira.capabilities.write_behind);
    crate::routes::providers::report_effective_write_behind(&disabled.state, &mut jira);
    assert!(!jira.capabilities.write_behind);
}
