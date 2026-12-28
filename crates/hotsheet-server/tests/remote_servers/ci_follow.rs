//! HS2-CC7TCB: a reported GitHub Actions run still in flight is followed to its end. The
//! server hands it to the GitHub Actions watch Job, a real Job monitor process observes
//! a loopback provider answering GitHub's REST shapes, and the run's failure reaches the
//! main CI status and the live state with no further report. A repeated report starts
//! nothing new, a run without a token or on another CI is not followed, and a restarted
//! server follows a run left in flight. Synthetic repository, commits and token only;
//! no request leaves this machine.
use super::job_monitor::Provider;
use super::orchestration::api;
use super::*;
use hotsheet_jobs::{JobStore, MonitorSlot, SlotState};
use hotsheet_orchestration::{DetachedJobMonitor, JobMonitor};
use hotsheet_server::ChangeEvent;
use hotsheet_server::ci_follow::{CiFollow, TokenProbe};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use std::path::Path;

const TOKEN: &str = "synthetic-token-for-tests";
/// The page `ci-gate.mjs` reports for run 9 of the synthetic repository.
const RUN_PAGE: &str = "https://github.com/acme/widgets/actions/runs/9";
/// `created_at` of the provider's run, 2026-11-01T10:09:00Z, and its `updated_at`.
const CREATED_MS: i64 = 1_793_527_740_000;
const UPDATED_MS: i64 = 1_793_527_770_000;

struct Token(bool);
impl TokenProbe for Token {
    fn available(&self, _home: &Path) -> bool {
        self.0
    }
}

/// The monitor a server on this machine starts, pointed at the loopback provider.
fn monitor(url: &str) -> Arc<dyn JobMonitor> {
    Arc::new(
        DetachedJobMonitor::new("hotsheet-server")
            .flags(
                [
                    "--poll-ms",
                    "40",
                    "--max-poll-ms",
                    "500",
                    "--idle-exit-ms",
                    "3000",
                ]
                .map(String::from),
            )
            .env("HOTSHEET_GITHUB_API_URL", url)
            .env("GH_TOKEN", TOKEN)
            // HS2-PGA8Z8: the monitor exits with this test process, even a killed one.
            .env(
                "HOTSHEET_TEST_SERVER_OWNER_PID",
                std::process::id().to_string(),
            ),
    )
}

struct Fixture {
    _root: tempfile::TempDir,
    home: std::path::PathBuf,
    source: std::path::PathBuf,
    checkout: String,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("store");
    // Creates the store, so the checkout can link it.
    drop(state(&source, &home));
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![source.clone()])
        .unwrap()
        .id;
    Fixture {
        _root: root,
        home,
        source,
        checkout,
    }
}

fn in_flight(sha: &str, run_url: &str) -> Value {
    json!({"status": "in_progress", "branch": "main", "sha": sha, "workflow": "CI",
        "run_url": run_url, "started_at_ms": CREATED_MS})
}

/// The next pushed live state whose `ci` satisfies `want`, waiting on the change bus.
async fn next_ci(
    events: &mut tokio::sync::broadcast::Receiver<ChangeEvent>,
    want: impl Fn(&Value) -> bool,
) -> Value {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(error) => panic!("change bus closed: {error}"),
            };
            let Some(live) = event.live.filter(|_| event.kind == "live_state") else {
                continue;
            };
            let ci = serde_json::to_value(live).unwrap()["ci"].clone();
            if want(&ci) {
                return ci;
            }
        }
    })
    .await
    .expect("the followed run's verdict was never pushed")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_cc7tcb_a_reported_run_in_flight_is_followed_to_its_failure() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let provider = Provider::default();
    let url = provider.start();
    let fx = fixture();
    let sha = "1".repeat(40);
    provider.run(9, &sha, None);
    let host = state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(true))));
    let router = app(host.clone());
    let mut events = host.subscribe();
    let route = format!("/checkouts/{}/ci-status", fx.checkout);

    // The reporter sees the run running and reports it once. The server starts the
    // watch and the monitor.
    let (status, started) = api(
        router.clone(),
        "POST",
        &route,
        in_flight(&sha, RUN_PAGE),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["applied"], true, "{started}");
    assert_eq!(started["follow"], "started", "{started}");
    assert_eq!(started["ci"]["status"], "in_progress");
    assert_eq!(started["ci"]["verification"], "unverifiable");
    assert!(matches!(
        MonitorSlot::at(&fx.home).state().unwrap(),
        SlotState::Held(_)
    ));

    let shown = next_ci(&mut events, |ci| ci["verification"] == "verified").await;
    assert_eq!(shown["status"], "in_progress");
    // Reporting it again retains the observation and starts nothing new.
    let (status, again) = api(
        router.clone(),
        "POST",
        &route,
        in_flight(&sha, RUN_PAGE),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["follow"], "following", "{again}");
    assert_eq!(again["ci"]["verification"], "verified", "{again}");
    assert_eq!(host.ci_follow().following(), 1);
    let jobs = JobStore::at(&fx.home).list(&fx.checkout).unwrap().jobs;
    assert_eq!(jobs.len(), 1, "one watch Job for the run");
    assert_eq!(jobs[0].kind.name, "github-actions");

    // GitHub finishes the run red. Nobody reports again; the monitor observes it and
    // the server records the finished run.
    provider.run(9, &sha, Some("failure"));
    let ci = next_ci(&mut events, |ci| ci["status"] == "failure").await;
    assert_eq!(ci["checkout"], fx.checkout.as_str());
    assert_eq!(ci["sha"], sha.as_str());
    assert_eq!(ci["branch"], "main");
    assert_eq!(ci["workflow"], "CI");
    assert_eq!(
        ci["run_url"],
        "https://github.example.test/acme/widgets/actions/runs/9"
    );
    assert_eq!(ci["started_at_ms"], CREATED_MS);
    assert_eq!(ci["finished_at_ms"], UPDATED_MS);
    let stored = hotsheet_server::ci_status::load_runs(
        &hotsheet_server::ci_status::ci_status_path(&fx.home),
    );
    assert_eq!(
        stored[&fx.checkout][0].status,
        hotsheet_server::ci_status::CiStatus::Failure
    );
    assert!(provider.requests() > 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_cc7tcb_no_token_another_ci_or_no_monitor_follows_nothing_and_a_restart_resumes() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let provider = Provider::default();
    let url = provider.start();
    let fx = fixture();
    let sha = "2".repeat(40);
    provider.run(9, &sha, None);
    let route = format!("/checkouts/{}/ci-status", fx.checkout);
    let slot = MonitorSlot::at(&fx.home);
    let no_jobs = || {
        JobStore::at(&fx.home)
            .list(&fx.checkout)
            .unwrap()
            .jobs
            .is_empty()
    };

    // Without a GitHub token the run is stored but not followed: no Job, no monitor.
    let tokenless = app(state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(false)))));
    let (status, answer) = api(tokenless, "POST", &route, in_flight(&sha, RUN_PAGE), true).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["applied"], true);
    assert_eq!(answer["follow"], "no_token", "{answer}");
    assert_eq!(answer["ci"]["verification"], "unverifiable", "{answer}");
    assert!(answer["ci"]["verify_by_ms"].is_null());
    assert!(no_jobs());
    assert_eq!(slot.state().unwrap(), SlotState::Free);

    // Another CI's run page is never followed (a finished run neither: unit tests).
    let following = app(state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(true)))));
    let gitlab = in_flight(&sha, "https://gitlab.com/acme/widgets/-/pipelines/9");
    let (_, answer) = api(following, "POST", &route, gitlab, true).await;
    assert_eq!(answer["applied"], true);
    assert_eq!(answer["follow"], "none", "{answer}");
    assert_eq!(answer["ci"]["verification"], "unverifiable", "{answer}");
    assert!(answer["ci"]["verify_by_ms"].is_null());
    assert!(no_jobs());

    // A server that starts no monitor stores the run without following it...
    let offline =
        app(state(&fx.source, &fx.home).with_ci_follow(CiFollow::new(None, Arc::new(Token(true)))));
    let (_, answer) = api(offline, "POST", &route, in_flight(&sha, RUN_PAGE), true).await;
    assert_eq!(answer["applied"], true);
    assert_eq!(answer["follow"], "off", "{answer}");
    assert_eq!(answer["ci"]["verification"], "unverifiable", "{answer}");
    assert!(answer["ci"]["verify_by_ms"].is_null());
    assert!(no_jobs());
    assert_eq!(slot.state().unwrap(), SlotState::Free);

    // ...and a server that starts later follows the run that was left in flight.
    let restarted = state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(true))));
    let _router = app(restarted.clone());
    let mut events = restarted.subscribe();
    restarted.spawn_ci_follow_recovery();
    provider.run(9, &sha, Some("success"));
    let ci = next_ci(&mut events, |ci| ci["status"] == "success").await;
    assert_eq!(ci["sha"], sha.as_str());
    assert_eq!(ci["finished_at_ms"], UPDATED_MS);
}

/// A stored run reported `hours` ago and never ended, as an older server left it.
fn store_stale_run(home: &Path, checkout: &str, sha: &str, hours: i64) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let reported = now - hours * 60 * 60 * 1000;
    let file = json!({"version": 1, "checkouts": {checkout: {
        "status": "in_progress", "branch": "main", "sha": sha, "run_url": RUN_PAGE,
        "workflow": "CI", "started_at_ms": CREATED_MS, "finished_at_ms": null,
        "reported_at_ms": reported}}});
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(
        hotsheet_server::ci_status::ci_status_path(home),
        serde_json::to_vec(&file).unwrap(),
    )
    .unwrap();
    reported
}

/// HS2-7PSBHQ: a run reported in flight 36 h ago, before any follower, and never ended
/// showed `CI · unknown` for good. A restarted server re-checks it once and records the
/// verdict GitHub has; a later restart settles from the retained watch's verdict without
/// starting another watch.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_7psbhq_a_restart_rechecks_a_run_left_in_flight_past_the_follow_window() {
    // HS2-AK5M5H: one native Windows ARM64 run hung here until nextest's 600 s limit with
    // no panic, so it stopped outside every bounded `next_ci` wait. Each step is marked
    // (HS2-TT8E7S: a timed-out test's output is printed) and the servers are dropped
    // explicitly, so a hang names the synchronous call or teardown step it stopped in.
    let started = std::time::Instant::now();
    let step = |name: &str| {
        eprintln!(
            "HS2-AK5M5H step: {name} +{}ms",
            started.elapsed().as_millis()
        )
    };
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let provider = Provider::default();
    let url = provider.start();
    let fx = fixture();
    step("fixture ready");
    let sha = "3".repeat(40);
    provider.run(9, &sha, Some("success"));
    store_stale_run(&fx.home, &fx.checkout, &sha, 36);

    let restarted = state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(true))));
    let router = app(restarted.clone());
    let mut events = restarted.subscribe();
    step("first server built");
    restarted.spawn_ci_follow_recovery();
    let ci = next_ci(&mut events, |ci| ci["status"] == "success").await;
    step("first verdict pushed");
    assert_eq!(ci["sha"], sha.as_str());
    assert_eq!(ci["finished_at_ms"], UPDATED_MS);
    let jobs = JobStore::at(&fx.home).list(&fx.checkout).unwrap().jobs;
    assert_eq!(jobs.len(), 1, "one re-check watch");
    step("first watch listed");

    // The same stale report again (an older server wrote it back): the retained green
    // watch settles it at once, and no second watch starts.
    store_stale_run(&fx.home, &fx.checkout, &sha, 36);
    let again = state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(true))));
    let again_router = app(again.clone());
    let mut again_events = again.subscribe();
    step("second server built");
    again.spawn_ci_follow_recovery();
    let ci = next_ci(&mut again_events, |ci| ci["status"] == "success").await;
    step("second verdict pushed");
    assert_eq!(ci["sha"], sha.as_str());
    assert_eq!(
        JobStore::at(&fx.home)
            .list(&fx.checkout)
            .unwrap()
            .jobs
            .len(),
        1
    );
    assert_eq!(again.ci_follow().following(), 0);
    step("second watch listed");
    drop((again_events, again_router, again));
    step("second server dropped");
    drop((events, router, restarted));
    step("first server dropped");
    drop(fx);
    step("fixture removed");
}

/// HS2-7PSBHQ: `DELETE /checkouts/{reference}/ci-status` forgets the stored run the caller
/// saw, pushes the linked store's live state without it, keeps a newer report, and is
/// idempotent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_7psbhq_clearing_forgets_only_the_run_the_caller_saw() {
    let fx = fixture();
    let sha = "4".repeat(40);
    // The clear endpoint can address a stored run independently of glance visibility.
    let reported = store_stale_run(&fx.home, &fx.checkout, &sha, 1);
    let host =
        state(&fx.source, &fx.home).with_ci_follow(CiFollow::new(None, Arc::new(Token(false))));
    let router = app(host.clone());
    let route = format!("/checkouts/{}/ci-status", fx.checkout);

    // Unauthenticated callers cannot clear.
    let (status, _) = api(router.clone(), "DELETE", &route, Value::Null, false).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A run reported at another time than the one named is kept.
    let (status, kept) = api(
        router.clone(),
        "DELETE",
        &format!("{route}?reported_at_ms={}", reported - 1),
        Value::Null,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(kept["cleared"], false);
    assert_eq!(kept["ci"]["status"], "in_progress");
    assert_eq!(kept["ci"]["verification"], "unverifiable");
    assert_eq!(kept["ci"]["reported_at_ms"], reported);

    let (status, cleared) = api(
        router.clone(),
        "DELETE",
        &format!("{route}?reported_at_ms={reported}"),
        Value::Null,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["checkout"], fx.checkout.as_str());
    assert_eq!(cleared["cleared"], true);
    assert_eq!(cleared["ci"]["status"], "unavailable");
    assert_eq!(cleared["stores"].as_array().unwrap().len(), 1);
    let live = serde_json::to_value(hotsheet_server::live_state::snapshot_all(&host)).unwrap();
    assert_eq!(live["stores"][0]["ci"]["status"], "unavailable");
    assert!(
        hotsheet_server::ci_status::load_runs(&hotsheet_server::ci_status::ci_status_path(
            &fx.home
        ))
        .is_empty()
    );

    // Idempotent, and a later report stores a run again.
    let (_, again) = api(router.clone(), "DELETE", &route, Value::Null, true).await;
    assert_eq!(again["cleared"], false);
    assert_eq!(again["ci"]["status"], "unavailable");
    let (_, reported_again) = api(
        router.clone(),
        "POST",
        &route,
        json!({"status": "success", "sha": sha}),
        true,
    )
    .await;
    assert_eq!(reported_again["applied"], true);
    // A query that is not a time is refused; an unknown checkout is not found.
    let (status, _) = api(
        router.clone(),
        "DELETE",
        &format!("{route}?reported_at_ms=soon"),
        Value::Null,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = api(
        router,
        "DELETE",
        "/checkouts/no-such-checkout/ci-status",
        Value::Null,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The next pushed live state whose `ci_runs` satisfies `want` (HS2-D3JJ49).
async fn next_runs(
    events: &mut tokio::sync::broadcast::Receiver<ChangeEvent>,
    want: impl Fn(&[Value]) -> bool,
) -> Vec<Value> {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(error) => panic!("change bus closed: {error}"),
            };
            let Some(live) = event.live.filter(|_| event.kind == "live_state") else {
                continue;
            };
            let runs = serde_json::to_value(live).unwrap()["ci_runs"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if want(&runs) {
                return runs;
            }
        }
    })
    .await
    .expect("the expected CI runs were never pushed")
}

/// HS2-D3JJ49: a provider that is unreachable for now keeps a followed run shown with its
/// last known status (transient), a successful read verifies it again, and a 404 (the run
/// or repository can no longer be read) makes it unverifiable, so it is no longer shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_d3jj49_an_outage_keeps_the_run_shown_and_a_404_hides_it() {
    assert!(hotsheet_aitools::test_permission_vault_available());
    hotsheet_aitools::enable_test_permission_vault();
    let provider = Provider::default();
    let url = provider.start();
    let fx = fixture();
    let sha = "5".repeat(40);
    provider.run(9, &sha, None);
    provider.fail_with(Some(503));
    let host = state(&fx.source, &fx.home)
        .with_ci_follow(CiFollow::new(Some(monitor(&url)), Arc::new(Token(true))));
    let router = app(host.clone());
    let mut events = host.subscribe();
    let route = format!("/checkouts/{}/ci-status", fx.checkout);

    let (status, started) = api(
        router.clone(),
        "POST",
        &route,
        in_flight(&sha, RUN_PAGE),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["follow"], "started", "{started}");
    assert_eq!(started["ci"]["verification"], "unverifiable", "{started}");
    assert_eq!(started["ci"]["verify_by_ms"], Value::Null, "{started}");
    let first_read = provider.clone();
    assert!(
        tokio::task::spawn_blocking(move || first_read.requested_beyond(0))
            .await
            .unwrap()
    );
    let live = serde_json::to_value(hotsheet_server::live_state::snapshot_all(&host)).unwrap();
    assert_eq!(live["stores"][0]["ci_runs"], json!([]), "{live}");
    provider.fail_with(None);
    let ci = next_ci(&mut events, |ci| ci["verification"] == "verified").await;
    assert_eq!(ci["status"], "in_progress");

    // The known run stays shown, in progress, when the provider fails again.
    provider.fail_with(Some(503));
    let ci = next_ci(&mut events, |ci| ci["verification"] == "transient").await;
    assert_eq!(ci["status"], "in_progress");
    assert_eq!(ci["sha"], sha.as_str());
    // Transient → verified: the next successful read confirms it again.
    provider.fail_with(None);
    let ci = next_ci(&mut events, |ci| ci["verification"] == "verified").await;
    assert_eq!(ci["status"], "in_progress");

    // Transient → unverifiable: the provider fails again, then answers 404.
    provider.fail_with(Some(503));
    next_ci(&mut events, |ci| ci["verification"] == "transient").await;
    provider.fail_with(Some(404));
    let ci = next_ci(&mut events, |ci| ci["status"] == "unavailable").await;
    assert_eq!(ci["checkout"], Value::Null);
    let stored = hotsheet_server::ci_status::load_runs(
        &hotsheet_server::ci_status::ci_status_path(&fx.home),
    );
    assert_eq!(
        stored[&fx.checkout][0].verification,
        hotsheet_server::ci_status::Verification::Unverifiable,
        "the record stays, hidden"
    );
}

/// HS2-D3JJ49: several independently observed runs remain visible. An unsupported report
/// is stored while the per-run clear and the glance response only show known flights.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_d3jj49_several_runs_are_each_shown_and_cleared_per_run() {
    let fx = fixture();
    let sha = "6".repeat(40);
    let settings = [("CI", "main"), ("Platforms", "main"), ("CI", "docs")];
    let observed: Vec<_> = settings
        .into_iter()
        .enumerate()
        .map(|(index, (workflow, branch))| {
            json!({"status": "in_progress", "branch": branch, "sha": sha,
            "workflow": workflow, "started_at_ms": CREATED_MS + index as i64,
            "reported_at_ms": CREATED_MS + 10 + index as i64, "verification": "verified"})
        })
        .collect();
    let file = json!({"version": 2, "checkouts": {fx.checkout.as_str(): observed}});
    std::fs::write(
        hotsheet_server::ci_status::ci_status_path(&fx.home),
        serde_json::to_vec(&file).unwrap(),
    )
    .unwrap();
    let host =
        state(&fx.source, &fx.home).with_ci_follow(CiFollow::new(None, Arc::new(Token(false))));
    let router = app(host.clone());
    let mut events = host.subscribe();
    let route = format!("/checkouts/{}/ci-status", fx.checkout);
    let (_, unsupported) = api(
        router.clone(),
        "POST",
        &route,
        json!({"status": "queued", "branch": "main", "sha": sha, "workflow": "Unsupported",
            "started_at_ms": CREATED_MS + 3}),
        true,
    )
    .await;
    assert_eq!(unsupported["ci"]["verification"], "unverifiable");
    let snapshot = serde_json::to_value(hotsheet_server::live_state::snapshot_all(&host)).unwrap();
    let runs = snapshot["stores"][0]["ci_runs"].as_array().unwrap();
    let shown: Vec<(&str, &str)> = runs
        .iter()
        .map(|ci| {
            (
                ci["workflow"].as_str().unwrap(),
                ci["branch"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        vec![("CI", "docs"), ("Platforms", "main"), ("CI", "main")],
        "newest first"
    );

    // Platforms finishes: its pair is replaced, the other two stay in flight.
    let (_, done) = api(
        router.clone(),
        "POST",
        &route,
        json!({"status": "success", "branch": "main", "sha": sha, "workflow": "Platforms",
            "started_at_ms": CREATED_MS + 1, "finished_at_ms": CREATED_MS + 5}),
        true,
    )
    .await;
    assert_eq!(done["applied"], true);
    next_runs(&mut events, |runs| {
        runs.len() == 3 && runs.iter().any(|ci| ci["status"] == "success")
    })
    .await;

    // Clear one run: the workflow and branch name it among the runs.
    let reported = runs[2]["reported_at_ms"].as_i64().unwrap();
    let (status, cleared) = api(
        router.clone(),
        "DELETE",
        &format!("{route}?reported_at_ms={reported}&workflow=CI&branch=main"),
        Value::Null,
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["cleared"], true);
    assert_eq!(cleared["runs"].as_array().unwrap().len(), 3, "{cleared}");
    let runs = next_runs(&mut events, |runs| runs.len() == 2).await;
    assert!(
        runs.iter()
            .all(|ci| !(ci["workflow"] == "CI" && ci["branch"] == "main"))
    );
    // Without filters every run of the checkout goes.
    let (_, all) = api(router, "DELETE", &route, Value::Null, true).await;
    assert_eq!(all["cleared"], true);
    assert_eq!(all["runs"], json!([]));
    assert_eq!(all["ci"]["status"], "unavailable");
}

/// HS2-D3JJ49: a v1 active run is hidden, and a restart that cannot re-check it keeps it
/// hidden. Its file is rewritten on the next report that changes the stored runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hs2_d3jj49_an_unverifiable_old_run_stays_hidden_after_migration() {
    let fx = fixture();
    let sha = "7".repeat(40);
    store_stale_run(&fx.home, &fx.checkout, &sha, 36);
    let host =
        state(&fx.source, &fx.home).with_ci_follow(CiFollow::new(None, Arc::new(Token(false))));
    let _router = app(host.clone());
    let resumed = host.clone();
    tokio::task::spawn_blocking(move || hotsheet_server::ci_follow::resume(&resumed))
        .await
        .unwrap();
    let stored = hotsheet_server::ci_status::load_runs(
        &hotsheet_server::ci_status::ci_status_path(&fx.home),
    );
    let old = &stored[&fx.checkout][0];
    assert_eq!(old.status, hotsheet_server::ci_status::CiStatus::InProgress);
    assert!(!old.visible());
    let live = serde_json::to_value(hotsheet_server::live_state::snapshot_all(&host)).unwrap();
    let store = &live["stores"][0];
    assert_eq!(store["ci"]["status"], "unavailable", "{live}");
    assert_eq!(store["ci_runs"], json!([]), "{live}");
}
