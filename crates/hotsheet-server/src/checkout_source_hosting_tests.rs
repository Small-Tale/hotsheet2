//! HS2-7AK1Q7: `PUT /checkouts/{reference}/sources/{connection_id}` hosts a linked Git
//! store as a project store, so the unhost sweep releases it once no open project
//! references it, while an explicitly pinned store stays pinned.

use super::*;
use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use hotsheet_model::Ulid;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::{NewTicket, StoreMetadata, ops};
use serde_json::Value;
use tower::ServiceExt;

const SECRET: &str = "secret";

struct Fixture {
    _root: tempfile::TempDir,
    root: std::path::PathBuf,
    state: AppState,
    router: Router,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
        let primary =
            FsStore::init_git(root.join("primary.hs2"), &StoreMetadata::new("HS")).unwrap();
        let state = AppState::new(primary, SECRET.into())
            .unwrap()
            .with_machine_home(root.join("machine-home"))
            .with_default_codex_home(root.join("no-codex-home"))
            .with_checkout_registry(root.join("checkouts.json"));
        let router = app(state.clone());
        Self {
            _root: dir,
            root,
            state,
            router,
        }
    }

    async fn send(&self, method: &str, uri: &str, body: Option<Value>) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-hotsheet-secret", SECRET);
        if body.is_some() {
            request = request.header(axum::http::header::CONTENT_TYPE, "application/json");
        }
        let body = body.map_or(Body::empty(), |value| Body::from(value.to_string()));
        self.router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    async fn json(&self, method: &str, uri: &str, body: Option<Value>) -> Value {
        let response = self.send(method, uri, body).await;
        assert!(response.status().is_success(), "{method} {uri}");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Open a project at `name` linked to `stores`; a client tab polls it so it is live.
    async fn open_project(&self, name: &str, stores: &[&FsStore]) -> String {
        let checkout = self.root.join(name);
        std::fs::create_dir_all(&checkout).unwrap();
        let roots: Vec<_> = stores.iter().map(|store| store.root()).collect();
        let opened = self
            .json(
                "POST",
                "/projects/open",
                Some(serde_json::json!({"root": checkout, "stores": roots})),
            )
            .await;
        let id = opened["checkout"]["id"].as_str().unwrap().to_owned();
        let poll = self
            .send(
                "GET",
                // HS2-WFNQKA: a scoped tickets channel poll holds the tab's presence lease.
                &format!(
                    "/rt/tickets/poll?protocol=1&topic=store:*&wait_ms=0&scope=checkout&checkout={id}&client=tab"
                ),
                None,
            )
            .await;
        assert_eq!(poll.status(), StatusCode::OK);
        id
    }

    /// A linked Git store holding one ticket.
    fn linked_store(&self, name: &str, prefix: &str) -> FsStore {
        let store = FsStore::init_git(self.root.join(name), &StoreMetadata::new(prefix)).unwrap();
        ops::create(
            &store,
            Ulid::new(),
            prefix,
            now(),
            NewTicket {
                title: format!("{prefix} ticket"),
                ..Default::default()
            },
        )
        .unwrap();
        store
    }

    async fn add_source(&self, checkout: &str, store: &FsStore) -> Response {
        let source = hotsheet_ticketing::checkouts::TicketSource::git(store.root());
        self.send(
            "PUT",
            &format!("/checkouts/{checkout}/sources/{}", source.connection_id),
            Some(serde_json::json!({"provider": "git", "locator": store.root()})),
        )
        .await
    }

    /// Close the project and wait for the sweep scheduled by the close route.
    async fn close_and_wait_for_sweep(&self, checkout: &str) {
        let closed = self
            .send(
                "POST",
                &format!("/checkouts/{checkout}/close?client=tab"),
                None,
            )
            .await;
        assert_eq!(closed.status(), StatusCode::NO_CONTENT);
        // HS2-E8YH7C: running another sweep here can return while the scheduled
        // sweep is still removing a store and its watcher.
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            self.state.unhost_sweep.completed.notified(),
        )
        .await
        .expect("the close route's scheduled unhost sweep did not finish");
    }

    async fn ticket_titles(&self, checkout: &str) -> Vec<String> {
        let listed = self
            .json("GET", &format!("/checkouts/{checkout}/tickets"), None)
            .await;
        let rows = listed
            .get("tickets")
            .unwrap_or(&listed)
            .as_array()
            .unwrap_or_else(|| panic!("ticket list shape: {listed}"));
        let mut titles: Vec<String> = rows
            .iter()
            .map(|row| row["title"].as_str().unwrap().to_owned())
            .collect();
        titles.sort();
        titles
    }

    fn hosted(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .state
            .host
            .locations()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        ids.sort();
        ids
    }

    fn watchers(&self) -> usize {
        self.state.watchers.lock_or_recover().len()
    }

    fn project_hosted(&self, id: &str) -> bool {
        self.state.project_hosted.lock_or_recover().contains(id)
    }
}

async fn wait_for_store_index(
    changes: &mut tokio::sync::broadcast::Receiver<ChangeEvent>,
    store_id: &str,
    mut indexed: impl FnMut() -> bool,
) {
    loop {
        if changes.recv().await.unwrap().store == store_id {
            break;
        }
    }
    // A watcher can publish before index repair, and repair may be silent (HS2-QRV3BG).
    while !indexed() {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

fn store_change(store: &str) -> ChangeEvent {
    ChangeEvent {
        store: store.into(),
        kind: "changed".into(),
        ..ChangeEvent::withheld(1)
    }
}

#[tokio::test]
async fn hs2_qrv3bg_observes_index_repair_after_one_matching_notification() {
    use std::cell::Cell;
    use std::time::Duration;

    let (events, mut changes) = tokio::sync::broadcast::channel(4);
    let (first_probe, probed) = tokio::sync::oneshot::channel();
    let mut first_probe = Some(first_probe);
    let repaired = Cell::new(false);
    events.send(store_change("restored")).unwrap();

    let verify = wait_for_store_index(&mut changes, "restored", || {
        let indexed = repaired.get();
        if let Some(first_probe) = first_probe.take() {
            first_probe.send(()).unwrap();
        }
        indexed
    });
    let repair = async {
        probed.await.unwrap();
        repaired.set(true);
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(verify, repair);
    })
    .await
    .expect("index repair required a second notification");
}

#[tokio::test]
async fn hs2_qrv3bg_waits_for_a_notification_from_the_restored_store() {
    use std::cell::Cell;
    use std::time::Duration;

    use futures_util::FutureExt as _;

    let (events, mut changes) = tokio::sync::broadcast::channel(4);
    let checked = Cell::new(false);
    events.send(store_change("other")).unwrap();
    events.send(ChangeEvent::withheld(1)).unwrap();

    let verify = wait_for_store_index(&mut changes, "restored", || {
        checked.set(true);
        true
    });
    tokio::pin!(verify);
    assert!(verify.as_mut().now_or_never().is_none());
    assert!(
        !checked.get(),
        "an unrelated notification opened the index check"
    );

    events.send(store_change("restored")).unwrap();
    tokio::time::timeout(Duration::from_secs(2), verify)
        .await
        .expect("the matching notification was ignored");
    assert!(checked.get());
}

#[tokio::test]
async fn hs2_7cs248_rehosting_a_returned_store_retries_its_missing_watcher() {
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let linked = fixture.linked_store("linked.hs2", "LNK");
    let instance_id = linked.ensure_instance_id().unwrap();
    let id = multistore::store_url_id(&linked);
    let away = fixture.root.join("away.hs2");

    // Hosting publishes the entry before looking up permission rules. Hold that lock
    // to move the actual store after publication and before watcher startup.
    //
    // HS2-EPHH39: publication also starts the corrupt-ticket prewarm thread, which walks
    // the store's ticket tree under the entry's corrupt-cache lock. Windows refuses to
    // rename a directory while a handle inside it is open (os error 5), so hold that lock
    // as well until every rename below is done. The prewarm then either finished before
    // the moves or scans the returned store after them, never mid-rename.
    let corrupt_cache = std::sync::OnceLock::new();
    let prewarm_held = std::thread::scope(|scope| {
        let held = fixture.state.permission_rule_paths.lock_or_recover();
        let hosting = scope.spawn(|| fixture.state.host_store(linked.clone()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !fixture.state.host.contains(&id) {
            assert!(Instant::now() < deadline, "the store was not registered");
            std::thread::sleep(Duration::from_millis(5));
        }
        let prewarm_held = corrupt_cache
            .get_or_init(|| Arc::clone(&fixture.state.host.get(&id).unwrap().corrupt))
            .lock_or_recover();
        std::fs::rename(linked.root(), &away).unwrap();
        drop(held);
        assert!(hosting.join().unwrap().unwrap());
        prewarm_held
    });
    assert!(!linked.root().exists());
    assert_eq!(fixture.watchers(), 0);

    // The path alone cannot validate a different store's index or watcher.
    let replacement = fixture.linked_store("linked.hs2", "OTHER");
    assert_ne!(replacement.ensure_instance_id().unwrap(), instance_id);
    assert!(!fixture.state.host_store(replacement).unwrap());
    assert_eq!(fixture.watchers(), 0);
    std::fs::rename(linked.root(), fixture.root.join("replacement.hs2")).unwrap();
    std::fs::rename(&away, linked.root()).unwrap();
    drop(prewarm_held);
    let restored = FsStore::open(linked.root()).unwrap();
    let original = fixture.state.host.get(&id).unwrap();

    let ready = Barrier::new(2);
    std::thread::scope(|scope| {
        let reopen = || {
            ready.wait();
            fixture.state.host_store(restored.clone()).unwrap()
        };
        let first = scope.spawn(reopen);
        assert!(!reopen());
        assert!(!first.join().unwrap());
    });
    assert_eq!(fixture.watchers(), 1, "the returned store has no watcher");
    assert!(!fixture.state.host_store(restored.clone()).unwrap());
    assert!(
        !fixture
            .state
            .host_store(fixture.state.store.clone())
            .unwrap()
    );
    assert_eq!(fixture.watchers(), 1, "rehosting spawned another watcher");
    let retained = fixture.state.host.get(&id).unwrap();
    assert!(Arc::ptr_eq(&retained.index, &original.index));
    assert!(Arc::ptr_eq(&retained.freshness, &original.freshness));

    let mut changes = fixture.state.subscribe();
    let external = ops::create(
        &restored,
        Ulid::new(),
        "LNK",
        now(),
        NewTicket {
            title: "Created outside the server after rehosting".into(),
            ..Default::default()
        },
    )
    .unwrap();
    tokio::time::timeout(
        Duration::from_secs(10),
        wait_for_store_index(&mut changes, &id, || {
            retained
                .read_index(|index| index.slug_candidates(&external.slug))
                .unwrap()
                == vec![external.id]
        }),
    )
    .await
    .expect("the restarted watcher did not index the external write");
}

/// A source added to an open project is hosted and usable at once, and closing the project
/// returns the hosted set and watcher count to their baseline.
#[tokio::test]
async fn an_added_source_is_usable_and_released_when_the_project_closes() {
    let fixture = Fixture::new();
    let checkout = fixture.open_project("app", &[]).await;
    let linked = fixture.linked_store("linked.hs2", "LNK");
    let id = multistore::store_url_id(&linked);
    let (hosted_before, watchers_before) = (fixture.hosted(), fixture.watchers());

    assert_eq!(
        fixture.add_source(&checkout, &linked).await.status(),
        StatusCode::OK
    );
    assert!(fixture.state.host.contains(&id));
    assert!(
        fixture.project_hosted(&id),
        "hosted outside the unhost sweep"
    );
    assert_eq!(fixture.watchers(), watchers_before + 1);
    assert_eq!(fixture.ticket_titles(&checkout).await, ["LNK ticket"]);

    // While the project stays open, a sweep keeps the store hosted.
    crate::routes::store_scoped::sweep_unhosted(&fixture.state).await;
    assert!(fixture.state.host.contains(&id));

    fixture.close_and_wait_for_sweep(&checkout).await;
    assert_eq!(fixture.hosted(), hosted_before);
    assert_eq!(fixture.watchers(), watchers_before);
    assert!(!fixture.project_hosted(&id));

    // A later request through the checkout hosts it again on demand.
    assert_eq!(fixture.ticket_titles(&checkout).await, ["LNK ticket"]);
    assert!(fixture.project_hosted(&id));
}

/// Repeated adds host the store once, and one close releases it.
#[tokio::test]
async fn repeated_adds_host_once_and_release_together() {
    let fixture = Fixture::new();
    let checkout = fixture.open_project("app", &[]).await;
    let first = fixture.linked_store("first.hs2", "ONE");
    let second = fixture.linked_store("second.hs2", "TWO");
    let (hosted_before, watchers_before) = (fixture.hosted(), fixture.watchers());

    for _ in 0..3 {
        assert_eq!(
            fixture.add_source(&checkout, &first).await.status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        fixture.add_source(&checkout, &second).await.status(),
        StatusCode::OK
    );
    assert_eq!(fixture.hosted().len(), hosted_before.len() + 2);
    assert_eq!(fixture.watchers(), watchers_before + 2);
    assert_eq!(
        fixture.ticket_titles(&checkout).await,
        ["ONE ticket", "TWO ticket"]
    );

    fixture.close_and_wait_for_sweep(&checkout).await;
    assert_eq!(fixture.hosted(), hosted_before);
    assert_eq!(fixture.watchers(), watchers_before);
}

/// A store pinned through `POST /stores` stays pinned when a project links it: closing the
/// project never unhosts it.
#[tokio::test]
async fn adding_a_pinned_store_keeps_it_pinned() {
    let fixture = Fixture::new();
    let checkout = fixture.open_project("app", &[]).await;
    let linked = fixture.linked_store("linked.hs2", "PIN");
    let id = multistore::store_url_id(&linked);
    let pinned = fixture
        .send(
            "POST",
            "/stores",
            Some(serde_json::json!({"path": linked.root()})),
        )
        .await;
    assert_eq!(pinned.status(), StatusCode::CREATED);
    let (hosted_before, watchers_before) = (fixture.hosted(), fixture.watchers());

    assert_eq!(
        fixture.add_source(&checkout, &linked).await.status(),
        StatusCode::OK
    );
    assert_eq!(fixture.hosted(), hosted_before);
    assert_eq!(fixture.watchers(), watchers_before);
    assert!(!fixture.project_hosted(&id));
    assert_eq!(fixture.ticket_titles(&checkout).await, ["PIN ticket"]);

    fixture.close_and_wait_for_sweep(&checkout).await;
    assert!(
        fixture.state.host.contains(&id),
        "a pinned store was unhosted"
    );
    assert_eq!(fixture.watchers(), watchers_before);
}

/// A store another open project already hosts is shared, not hosted twice, and is released
/// only once neither project is open.
#[tokio::test]
async fn adding_a_store_another_project_hosts_releases_it_after_both_close() {
    let fixture = Fixture::new();
    let shared = fixture.linked_store("shared.hs2", "SHR");
    let id = multistore::store_url_id(&shared);
    let (hosted_before, watchers_before) = (fixture.hosted(), fixture.watchers());
    let owner = fixture.open_project("owner", &[&shared]).await;
    assert!(fixture.project_hosted(&id));
    let other = fixture.open_project("other", &[]).await;

    assert_eq!(
        fixture.add_source(&other, &shared).await.status(),
        StatusCode::OK
    );
    assert_eq!(fixture.watchers(), watchers_before + 1);
    assert_eq!(fixture.ticket_titles(&other).await, ["SHR ticket"]);

    fixture.close_and_wait_for_sweep(&other).await;
    assert!(fixture.state.host.contains(&id), "the owner is still open");
    fixture.close_and_wait_for_sweep(&owner).await;
    assert_eq!(fixture.hosted(), hosted_before);
    assert_eq!(fixture.watchers(), watchers_before);
}

/// A refused add releases the store it hosted at once, without waiting for a sweep.
#[tokio::test]
async fn a_refused_add_releases_the_store_it_hosted() {
    let fixture = Fixture::new();
    let checkout = fixture.open_project("app", &[]).await;
    let linked = fixture.linked_store("linked.hs2", "BAD");
    let (hosted_before, watchers_before) = (fixture.hosted(), fixture.watchers());

    let mismatched = fixture
        .send(
            "PUT",
            &format!("/checkouts/{checkout}/sources/not-the-id"),
            Some(serde_json::json!({"provider": "git", "locator": linked.root()})),
        )
        .await;
    assert_eq!(mismatched.status(), StatusCode::BAD_REQUEST);
    assert_eq!(fixture.hosted(), hosted_before);
    assert_eq!(fixture.watchers(), watchers_before);

    let unknown = fixture.add_source("no-such-project", &linked).await;
    assert!(unknown.status().is_client_error(), "{}", unknown.status());
    assert_eq!(fixture.hosted(), hosted_before);
    assert_eq!(fixture.watchers(), watchers_before);
}

/// HS2-CT4RBG: drive the sweeper directly, with automatic spawning disabled.
fn manual_sweeper(fixture: &Fixture) -> tokio::task::JoinHandle<()> {
    fixture
        .state
        .unhost_sweep
        .started
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let state = fixture.state.clone();
    tokio::spawn(async move { crate::routes::store_scoped::run_unhost_sweeper(state).await })
}

fn set_due(fixture: &Fixture, delay: std::time::Duration) {
    fixture
        .state
        .unhost_sweep
        .due
        .with_lock(|due| *due = Some(tokio::time::Instant::now() + delay));
}

async fn finishes(handle: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(std::time::Duration::from_secs(10), handle)
        .await
        .expect("the unhost sweeper did not stop")
        .unwrap();
}

#[tokio::test]
async fn hs2_ct4rbg_the_sweeper_stops_while_idle_or_waiting_for_a_due_sweep() {
    let idle = Fixture::new();
    let handle = manual_sweeper(&idle);
    tokio::task::yield_now().await;
    idle.state.begin_stopping();
    finishes(handle).await;

    let scheduled = Fixture::new();
    set_due(&scheduled, std::time::Duration::from_secs(3600));
    let handle = manual_sweeper(&scheduled);
    tokio::task::yield_now().await;
    scheduled.state.begin_stopping();
    finishes(handle).await;
    // The due sweep never ran.
    assert!(
        scheduled
            .state
            .unhost_sweep
            .due
            .with_lock(|due| due.is_some())
    );
}

#[tokio::test]
async fn hs2_ct4rbg_closed_admission_keeps_the_due_sweep_until_it_reopens() {
    let fixture = Fixture::new();
    fixture
        .state
        .lifecycle
        .quiescing
        .store(true, std::sync::atomic::Ordering::Release);
    set_due(&fixture, std::time::Duration::ZERO);
    let handle = manual_sweeper(&fixture);
    let completed = fixture.state.unhost_sweep.completed.notified();
    tokio::pin!(completed);
    completed.as_mut().enable();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), completed.as_mut())
            .await
            .is_err(),
        "a pass ran while admission was closed"
    );
    assert!(
        fixture
            .state
            .unhost_sweep
            .due
            .with_lock(|due| due.is_some())
    );
    fixture.state.lifecycle.reopen_admission();
    tokio::time::timeout(std::time::Duration::from_secs(10), completed)
        .await
        .expect("the kept sweep did not run after admission reopened");
    assert!(
        fixture
            .state
            .unhost_sweep
            .due
            .with_lock(|due| due.is_none())
    );
    // A closed admission that ends in stopping ends the wait as well.
    fixture
        .state
        .lifecycle
        .quiescing
        .store(true, std::sync::atomic::Ordering::Release);
    set_due(&fixture, std::time::Duration::ZERO);
    fixture.state.unhost_sweep.wake.notify_one();
    fixture.state.begin_stopping();
    finishes(handle).await;
}

#[tokio::test]
async fn hs2_ct4rbg_a_restart_is_refused_while_a_sweep_is_in_flight() {
    let fixture = Fixture::new();
    let hold = std::sync::Arc::new(tokio::sync::Notify::new());
    fixture
        .state
        .unhost_sweep
        .hold
        .with_lock(|slot| *slot = Some(hold.clone()));
    let entered = fixture.state.unhost_sweep.entered.notified();
    tokio::pin!(entered);
    entered.as_mut().enable();
    set_due(&fixture, std::time::Duration::ZERO);
    let handle = manual_sweeper(&fixture);
    tokio::time::timeout(std::time::Duration::from_secs(10), entered)
        .await
        .expect("the due sweep did not start");

    let refused = fixture.send("POST", "/lifecycle/restart", None).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(refused.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    let blockers = body["quiescence"]["blockers"].as_array().unwrap();
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker["kind"] == "background_tasks"),
        "{body}"
    );
    // The refusal reopened admission, so the pass can finish and its guard ends.
    assert!(
        !fixture
            .state
            .lifecycle
            .quiescing
            .load(std::sync::atomic::Ordering::Acquire)
    );
    let completed = fixture.state.unhost_sweep.completed.notified();
    tokio::pin!(completed);
    completed.as_mut().enable();
    hold.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(10), completed)
        .await
        .expect("the held sweep did not finish");
    let report = fixture.json("GET", "/lifecycle/quiescence", None).await;
    assert!(
        !report["report"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|blocker| blocker["kind"] == "background_tasks"),
        "{report}"
    );
    fixture.state.begin_stopping();
    finishes(handle).await;
}
