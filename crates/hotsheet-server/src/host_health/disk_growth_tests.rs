//! HS2-KK02QB: the largest growing Hot Sheet-managed directory.

use super::*;
use std::fs;

const HOUR: u64 = 60 * 60 * 1000;
const T0: u64 = 1_800_000_000_000;

fn write(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![7_u8; bytes]).unwrap();
}

fn unit(label: &str, path: &Path) -> Unit {
    Unit {
        label: label.into(),
        kind: GrowthKind::Worktree,
        paths: vec![path.to_path_buf()],
    }
}

fn unlimited() -> impl FnMut() -> bool {
    || false
}

/// Out of budget after `checks` budget checks, like a deadline that passes mid-walk.
fn after(checks: usize) -> impl FnMut() -> bool {
    let mut left = checks;
    move || {
        if left == 0 {
            return true;
        }
        left -= 1;
        false
    }
}

#[test]
fn kk02qb_the_walk_sums_files_skips_symlinks_and_stops_when_the_budget_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tree");
    write(&root.join("a.bin"), 64 * 1024);
    write(&root.join("nested/b.bin"), 64 * 1024);
    let outside = dir.path().join("outside");
    write(&outside.join("big.bin"), 1024 * 1024);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

    let total = walk(std::slice::from_ref(&root), &mut unlimited()).unwrap();
    assert!(total >= 128 * 1024, "{total}");
    assert!(
        total < 1024 * 1024,
        "a symlinked directory is not followed: {total}"
    );
    assert_eq!(
        walk(&[dir.path().join("absent")], &mut unlimited()),
        Some(0)
    );
    // The deadline passes mid-walk: no partial sum is passed off as the size.
    assert_eq!(walk(&[root], &mut after(2)), None);
}

#[test]
fn kk02qb_discovery_lists_only_hot_sheet_managed_paths() {
    let dir = tempfile::tempdir().unwrap();
    let checkout = dir.path().join("repo");
    let worktree = dir.path().join("elsewhere/hs2-x");
    fs::create_dir_all(checkout.join(".git/worktrees/hs2-x")).unwrap();
    fs::create_dir_all(&worktree).unwrap();
    fs::write(
        worktree.join(".git"),
        "gitdir: ../repo/.git/worktrees/hs2-x\n",
    )
    .unwrap();
    fs::write(
        checkout.join(".git/worktrees/hs2-x/gitdir"),
        format!("{}\n", worktree.join(".git").display()),
    )
    .unwrap();
    // A pruned worktree whose directory is gone is not listed.
    fs::create_dir_all(checkout.join(".git/worktrees/gone")).unwrap();
    fs::write(
        checkout.join(".git/worktrees/gone/gitdir"),
        dir.path().join("gone/.git").display().to_string(),
    )
    .unwrap();
    let store = dir.path().join("repo.hs2");
    fs::create_dir_all(&store).unwrap();
    let home = dir.path().join("machine-home");
    fs::create_dir_all(&home).unwrap();
    let temp = dir.path().join("tmp");
    fs::create_dir_all(temp.join("hs2-shim-1-a")).unwrap();
    fs::create_dir_all(temp.join("hotsheet-ai-probe-2-b")).unwrap();
    fs::create_dir_all(temp.join("someone-elses-folder")).unwrap();

    let roots = ManagedRoots {
        checkouts: vec![
            CheckoutRoot {
                alias: "repo".into(),
                root: checkout.clone(),
                stores: vec![store.clone()],
            },
            // The worktree is also registered: it is measured whole, once.
            CheckoutRoot {
                alias: "hs2-x".into(),
                root: worktree.clone(),
                stores: Vec::new(),
            },
        ],
        data: vec![home.clone(), store],
        temp: Some(temp.clone()),
    };
    let units = discover(&roots);
    let labels: Vec<(&str, GrowthKind)> = units
        .iter()
        .map(|unit| (unit.label.as_str(), unit.kind))
        .collect();
    assert_eq!(
        labels,
        [
            ("worktrees/hs2-x", GrowthKind::Worktree),
            ("repo/target", GrowthKind::BuildCache),
            ("repo/node_modules", GrowthKind::Packages),
            ("stores/repo.hs2", GrowthKind::Data),
            ("data/machine-home", GrowthKind::Data),
            ("temp/hotsheet", GrowthKind::Temp),
        ]
    );
    let temp_unit = units.last().unwrap();
    assert_eq!(
        temp_unit.paths.len(),
        2,
        "only Hot Sheet's own temp entries"
    );
    assert!(
        units
            .iter()
            .flat_map(|unit| &unit.paths)
            .all(|path| !path.ends_with("someone-elses-folder")),
        "user content is never walked"
    );
}

#[test]
fn kk02qb_growth_is_the_largest_increase_since_each_directorys_previous_walk() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    write(&a.join("f"), 4096);
    write(&b.join("f"), 4096);
    let units = [unit("worktrees/a", &a), unit("worktrees/b", &b)];
    let mut tracker = GrowthTracker::default();

    let first = tracker.sample(&units, T0, &mut unlimited());
    assert_eq!(first.status, GrowthStatus::Baseline);
    assert_eq!(first.directory, None);
    assert_eq!((first.measured, first.directories), (2, 2));

    write(&a.join("g"), 64 * 1024);
    write(&b.join("g"), 512 * 1024);
    let second = tracker.sample(&units, T0 + HOUR, &mut unlimited());
    assert_eq!(second.status, GrowthStatus::Measured);
    assert_eq!(second.directory.as_deref(), Some("worktrees/b"));
    assert_eq!(second.kind, Some(GrowthKind::Worktree));
    assert!(second.grew_bytes.unwrap() >= 512 * 1024);
    assert_eq!(second.since, crate::host_health::rfc3339(T0));
    assert_eq!(second.sampled_at, crate::host_health::rfc3339(T0 + HOUR));

    // Nothing grew (b shrank): measured, with no directory named.
    fs::remove_file(b.join("g")).unwrap();
    let third = tracker.sample(&units, T0 + 2 * HOUR, &mut unlimited());
    assert_eq!(third.status, GrowthStatus::Measured);
    assert_eq!(
        (third.directory, third.grew_bytes, third.since),
        (None, None, None)
    );
}

#[test]
fn kk02qb_an_emptied_cache_that_fills_again_reports_its_refill() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("repo/target");
    write(&target.join("debug/big"), 256 * 1024);
    let units = [Unit {
        label: "repo/target".into(),
        kind: GrowthKind::BuildCache,
        paths: vec![target.clone()],
    }];
    let mut tracker = GrowthTracker::default();
    tracker.sample(&units, T0, &mut unlimited());
    // `cargo clean`: the directory is gone, which is 0 bytes, not growth.
    fs::remove_dir_all(&target).unwrap();
    let emptied = tracker.sample(&units, T0 + HOUR, &mut unlimited());
    assert_eq!(emptied.status, GrowthStatus::Measured);
    assert_eq!(emptied.directory, None);
    write(&target.join("debug/big"), 128 * 1024);
    let refilled = tracker.sample(&units, T0 + 2 * HOUR, &mut unlimited());
    assert_eq!(refilled.directory.as_deref(), Some("repo/target"));
    assert!(refilled.grew_bytes.unwrap() >= 128 * 1024);
    assert_eq!(refilled.since, crate::host_health::rfc3339(T0 + HOUR));

    // A directory that leaves the list and comes back starts from a new baseline.
    let gone = tracker.sample(&[], T0 + 3 * HOUR, &mut unlimited());
    assert_eq!(
        (gone.status, gone.measured, gone.directories),
        (GrowthStatus::Baseline, 0, 0)
    );
    let back = tracker.sample(&units, T0 + 4 * HOUR, &mut unlimited());
    assert_eq!(back.status, GrowthStatus::Baseline);
}

#[test]
fn kk02qb_a_walk_out_of_budget_is_partial_and_the_next_walk_starts_with_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = ["a", "b", "c"]
        .iter()
        .map(|name| dir.path().join(name))
        .collect();
    for path in &paths {
        write(&path.join("f"), 4096);
    }
    let units: Vec<Unit> = paths
        .iter()
        .map(|path| unit(&format!("worktrees/{}", name_of(path)), path))
        .collect();
    let mut tracker = GrowthTracker::default();
    tracker.sample(&units, T0, &mut unlimited());
    for path in &paths {
        write(&path.join("g"), 64 * 1024);
    }
    write(&paths[2].join("h"), 512 * 1024);

    // A unit costs one check to start plus one per entry walked: a, with two files, costs four,
    // so five checks measure a and cut b off at its root.
    let partial = tracker.sample(&units, T0 + HOUR, &mut after(5));
    assert_eq!(partial.status, GrowthStatus::Partial);
    assert_eq!(partial.measured, 1);
    // c grew the most but was not measured: the result names only what it measured.
    assert_eq!(partial.directory.as_deref(), Some("worktrees/a"));

    // Each next walk starts with the units the previous one did not reach (c, then b), so a
    // unit the budget cut off does not block the others.
    let next = tracker.sample(&units, T0 + 2 * HOUR, &mut after(6));
    assert_eq!((next.status, next.measured), (GrowthStatus::Partial, 1));
    assert_eq!(next.directory.as_deref(), Some("worktrees/c"));
    assert!(next.grew_bytes.unwrap() >= 512 * 1024);
    let last = tracker.sample(&units, T0 + 3 * HOUR, &mut after(4));
    assert_eq!(last.directory.as_deref(), Some("worktrees/b"));
    assert_eq!(last.since, crate::host_health::rfc3339(T0));
}

#[test]
fn kk02qb_hourly_walks_and_an_open_card_walks_only_when_the_last_walk_is_stale() {
    let mut tracker = GrowthTracker::default();
    assert!(
        should_walk(&tracker, T0, false),
        "the first walk is due at once"
    );
    tracker.record(&[], &[], T0);
    assert_eq!(tracker.due_in(T0), HOUR);
    assert!(!should_walk(&tracker, T0 + 1, true), "fresh: opening waits");
    assert!(!should_walk(&tracker, T0 + ON_DEMAND_STALE_MS - 1, true));
    assert!(should_walk(&tracker, T0 + ON_DEMAND_STALE_MS, true));
    assert!(
        !should_walk(&tracker, T0 + ON_DEMAND_STALE_MS, false),
        "a closed card does not walk early"
    );
    assert!(should_walk(&tracker, T0 + HOUR, false));
    // An on-demand walk resets the hour.
    tracker.record(&[], &[], T0 + 20 * 60 * 1000);
    assert_eq!(tracker.due_in(T0 + 20 * 60 * 1000), HOUR);
}

mod server {
    use super::*;
    use crate::realtime::ChannelName;
    use hotsheet_ticketing::{FsStore, StoreMetadata};

    fn state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let state = AppState::new(store, "disk-growth-secret".into())
            .unwrap()
            .with_machine_home(dir.path().join("machine-home"));
        (dir, state)
    }

    async fn get(router: &axum::Router, uri: &str) -> serde_json::Value {
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let request = axum::http::Request::builder()
            .uri(uri)
            .header("x-hotsheet-secret", "disk-growth-secret")
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert!(response.status().is_success(), "{uri}");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// The production roots with the temporary directory moved under the test's own home.
    fn test_roots(state: &AppState) -> ManagedRoots {
        ManagedRoots {
            temp: Some(state.machine_home().join("tmp")),
            ..managed_roots(state)
        }
    }

    #[tokio::test]
    async fn kk02qb_the_name_reaches_the_snapshot_but_never_a_change_event() {
        let (dir, state) = state();
        let project = dir.path().join("secret-project-name");
        fs::create_dir_all(&project).unwrap();
        let checkout = state
            .checkout_registry
            .register(&project, None, None, Vec::new())
            .unwrap();
        let mut events = state.events.subscribe();
        let tracker = std::sync::Arc::new(std::sync::Mutex::new(GrowthTracker::default()));
        walk_once(&state, tracker.clone(), WALK_BUDGET, test_roots).await;
        write(&project.join("target/debug/out"), 256 * 1024);
        walk_once(&state, tracker, WALK_BUDGET, test_roots).await;

        let snapshot = state
            .host_health
            .monitor
            .with_lock(|monitor| serde_json::to_value(monitor.snapshot()).unwrap());
        let growth = &snapshot["signals"]["disk"]["growth"];
        assert_eq!(growth["status"], "measured", "{growth}");
        assert_eq!(growth["directory"], "secret-project-name/target");
        assert_eq!(growth["kind"], "build_cache");

        // GET /host-health and its host-channel form carry the same document.
        let router = crate::app(state.clone());
        let rest = get(&router, "/host-health").await;
        assert_eq!(rest, snapshot);
        let poll = get(
            &router,
            &format!(
                "/rt/host/poll?protocol=1&wait_ms=0&checkout={}&topic=host_health_snapshot",
                checkout.id
            ),
        )
        .await;
        assert_eq!(poll["latest"][0]["data"], snapshot);

        let mut seen = Vec::new();
        while let Ok(event) = events.try_recv() {
            seen.push(serde_json::to_string(&event).unwrap());
        }
        assert_eq!(seen.len(), 2, "one event per changed result: {seen:?}");
        for event in &seen {
            assert!(event.contains(r#""kind":"host_health""#), "{event}");
            assert!(event.contains(r#""id":"disk_growth""#), "{event}");
            assert!(!event.contains("secret-project-name"), "{event}");
            assert!(!event.contains("target"), "{event}");
        }
    }

    #[tokio::test]
    async fn kk02qb_an_open_card_starts_a_walk_through_host_channel_demand() {
        let (_dir, state) = state();
        let mut events = state.events.subscribe();
        let job = tokio::spawn(run_with(state.clone(), test_roots));
        // The first walk is due at once.
        let first = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (first.id.as_str(), first.slug.as_str()),
            ("disk_growth", "baseline")
        );
        // A card opening while the walk is fresh does not walk again.
        let hub = state.realtime().hub(ChannelName::Host);
        let topic = crate::host_health::PRIVATE_SNAPSHOT_TOPIC.to_owned();
        hub.demand().hold([&topic]);
        assert!(card_open(&state));
        let quiet = tokio::time::timeout(Duration::from_millis(300), events.recv()).await;
        assert!(quiet.is_err(), "no walk while the last one is fresh");
        hub.demand().release([&topic]);
        job.abort();
    }
}
