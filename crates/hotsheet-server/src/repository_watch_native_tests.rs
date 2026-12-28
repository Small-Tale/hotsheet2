//! HS2-DM0ES8, HS2-YVGXYA: repository invalidation through the real native watcher (Linux
//! inotify, Windows ReadDirectoryChangesW through `notify`), end to end.
//!
//! A checkout registered through `POST /checkouts` gets its repository monitor from the
//! production registration path (`AppState::watch_checkout_repository`). Once that monitor's
//! native stream is live and its first comparison has finished, a working-tree edit, an
//! index-only change, a commit and a branch switch each reach an ordinary `tickets` channel
//! long poll as a checkout-scoped `repository_changed` event with a later change-ring cursor
//! (HS2-WFNQKA). The cursor is what the client resumes from, so the client reconciles from
//! these events and never polls repository status on a timer.
//!
//! Only a native delivery can wake the monitor here: the start-up Git-status bridge stops
//! once the stream is live (asserted through the monitor's probe), the polls carry no
//! checkout scope so they request no catch-up comparison, nothing reads the repository
//! status route, and the checkout ignores nothing, so no exclusion replacement stream starts.
//!
//! macOS is left out: FSEvents delivery is shared with `fseventsd` and its monitor keeps its
//! own tests in `watcher.rs`.

use super::*;
use crate::watcher::RepositoryMonitorProbe;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::StoreMetadata;
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tower::ServiceExt;

const SECRET: &str = "synthetic-dm0es8-secret";
/// Fails only a delivery or comparison that never comes; inotify and
/// ReadDirectoryChangesW report within milliseconds, and the monitor compares about 175 ms after events pause.
const BOUND: Duration = Duration::from_secs(60);

struct Fixture {
    _dir: tempfile::TempDir,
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
            _dir: dir,
            root,
            state,
            router,
        }
    }

    async fn send(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-hotsheet-secret", SECRET);
        if body.is_some() {
            request = request.header(axum::http::header::CONTENT_TYPE, "application/json");
        }
        let body = body.map_or(Body::empty(), |value| Body::from(value.to_string()));
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Register `root` through the route and return its id and the probe of the monitor
    /// production registration started, once that monitor's native stream is live and its
    /// first comparison has finished.
    async fn register(&self, root: &Path) -> (String, Arc<RepositoryMonitorProbe>) {
        let (status, checkout) = self
            .send(
                "POST",
                "/checkouts",
                Some(serde_json::json!({ "root": root })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{checkout}");
        let id = checkout["id"].as_str().unwrap().to_owned();
        let probe = self.state.repository_watchers.with_lock(|watchers| {
            let watch = watchers
                .get(&id)
                .expect("registration started a repository monitor");
            assert!(watch.watches_git, "a Git checkout gets the Git monitor");
            watch.probe()
        });
        wait_for("the native stream and its first comparison", || {
            probe.streams() >= 1 && probe.reads() >= 1
        })
        .await;
        (id, probe)
    }

    /// Long-poll the `tickets` channel until it mirrors a `repository_changed` event for
    /// `checkout` with a change-ring cursor after `since`; returns that event and its cursor.
    /// The polls carry no checkout scope, so they never ask the monitor for a catch-up
    /// comparison (HS2-WFNQKA: the channel replaces the removed `/ws/poll`).
    async fn next_repository_event(&self, checkout: &str, since: u64) -> (Value, u64) {
        let deadline = tokio::time::Instant::now() + BOUND;
        let (status, handshake) = self
            .send("GET", "/rt/tickets/poll?protocol=1&topic=*&wait_ms=0", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{handshake}");
        let epoch = handshake["epoch"].as_str().unwrap().to_owned();
        // The channel still holds every mirrored event, so the first page replays from its start.
        let mut after = 0;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !left.is_zero(),
                "no repository_changed event for {checkout} after cursor {since}"
            );
            let wait = left.as_millis().min(55_000);
            let (status, polled) = self
                .send(
                    "GET",
                    &format!(
                        "/rt/tickets/poll?protocol=1&topic=*&epoch={epoch}&after={after}&wait_ms={wait}"
                    ),
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{polled}");
            assert_eq!(polled["reset"], false, "{polled}");
            let found = polled["events"]
                .as_array()
                .unwrap()
                .iter()
                .map(|event| &event["data"])
                .find(|event| {
                    event["kind"] == "repository_changed"
                        && event["id"] == checkout
                        && event["cursor"]
                            .as_u64()
                            .is_some_and(|cursor| cursor > since)
                })
                .cloned();
            after = polled["seq"].as_u64().unwrap();
            if let Some(event) = found {
                let cursor = event["cursor"].as_u64().unwrap();
                return (event, cursor);
            }
        }
    }

    /// Apply `change` and wait for its announcement; asserts that a native delivery, not the
    /// bridge, woke the monitor and that the event is checkout-scoped with a later cursor.
    async fn expect_announced(
        &self,
        what: &str,
        checkout: &str,
        probe: &RepositoryMonitorProbe,
        since: u64,
        change: impl FnOnce(),
    ) -> u64 {
        let delivered = probe.delivered();
        let bridge = probe.bridge_reads();
        change();
        let (event, cursor) = self.next_repository_event(checkout, since).await;
        assert_eq!(event["store"], checkout, "{what}: {event}");
        assert!(
            event["cursor"].as_u64().unwrap() > since,
            "{what}: the event follows the cursor it was polled from: {event}"
        );
        assert!(
            probe.delivered() > delivered,
            "{what}: announced without a native delivery"
        );
        assert_eq!(
            probe.bridge_reads(),
            bridge,
            "{what}: the Git-status bridge read again after the stream went live"
        );
        cursor
    }
}

/// Wait on in-process state the monitor updates, bounded by [`BOUND`].
async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + BOUND;
    while !done() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Hot Sheet Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} in {}", dir.display());
}

/// A repository at `root` with one committed tracked file.
fn committed_repository(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(root.join("tracked.txt"), "first\n").unwrap();
    git(root, &["add", "tracked.txt"]);
    git(root, &["commit", "--quiet", "-m", "first"]);
}

#[tokio::test]
async fn hs2_dm0es8_native_watcher_announces_repository_changes_through_the_long_poll() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("app");
    committed_repository(&checkout);
    let (id, probe) = fixture.register(&checkout).await;
    let mut cursor = fixture.state.event_cursor();

    cursor = fixture
        .expect_announced("a tracked edit", &id, &probe, cursor, || {
            std::fs::write(checkout.join("tracked.txt"), "edited\n").unwrap();
        })
        .await;
    // HS2-YVGXYA: staging changes only `.git/index`; the working tree is untouched.
    cursor = fixture
        .expect_announced("an index-only change", &id, &probe, cursor, || {
            git(&checkout, &["add", "tracked.txt"]);
        })
        .await;
    cursor = fixture
        .expect_announced("a commit", &id, &probe, cursor, || {
            git(&checkout, &["commit", "--quiet", "-m", "second"]);
        })
        .await;
    fixture
        .expect_announced("a branch switch", &id, &probe, cursor, || {
            git(&checkout, &["switch", "--quiet", "-c", "feature"]);
        })
        .await;
    assert_eq!(probe.streams(), 1, "no replacement stream started");
}

/// A linked worktree keeps its HEAD and index in a Git directory outside the checkout (its
/// `.git` is a file), so a branch switch reaches the monitor only through the outside watch.
#[tokio::test]
async fn hs2_dm0es8_native_watcher_announces_linked_worktree_changes_through_the_long_poll() {
    let fixture = Fixture::new();
    let main = fixture.root.join("main");
    committed_repository(&main);
    let linked = fixture.root.join("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "linked",
            linked.to_str().unwrap(),
        ],
    );
    assert!(
        linked.join(".git").is_file(),
        "a linked worktree's .git is a file"
    );
    let (id, probe) = fixture.register(&linked).await;
    let mut cursor = fixture.state.event_cursor();

    cursor = fixture
        .expect_announced("a linked tracked edit", &id, &probe, cursor, || {
            std::fs::write(linked.join("tracked.txt"), "edited in the worktree\n").unwrap();
        })
        .await;
    // Restore the file so the switch below changes only HEAD, which lives in
    // `main/.git/worktrees/linked`.
    cursor = fixture
        .expect_announced("a linked restore", &id, &probe, cursor, || {
            git(&linked, &["checkout", "--quiet", "--", "tracked.txt"]);
        })
        .await;
    fixture
        .expect_announced("a linked branch switch", &id, &probe, cursor, || {
            git(&linked, &["switch", "--quiet", "-c", "linked-feature"]);
        })
        .await;
    assert_eq!(probe.streams(), 1, "no replacement stream started");
}

/// HS2-YVGXYA: Windows names one directory in many spellings: `/` or `\` separators, any
/// letter case, a trailing separator and the `\\?\` verbatim prefix. Registering a checkout
/// in another spelling resolves to the same checkout, root and monitor, and the monitor
/// (watching the canonical root) still announces a change made through the spelling the
/// client used.
#[cfg(windows)]
#[tokio::test]
async fn hs2_yvgxya_windows_path_spellings_resolve_to_one_checkout_and_monitor() {
    let fixture = Fixture::new();
    let checkout = fixture.root.join("App");
    committed_repository(&checkout);
    let (id, probe) = fixture.register(&checkout).await;
    let canonical = checkout.to_str().unwrap().to_owned();
    assert!(
        !canonical.starts_with(r"\\?\"),
        "the registered root is the ordinary spelling: {canonical}"
    );
    let spellings = [
        canonical.replace('\\', "/"),
        canonical.to_lowercase(),
        canonical.to_uppercase(),
        format!(r"\\?\{canonical}"),
        format!(r"{canonical}\"),
    ];
    for spelling in &spellings {
        let (status, entry) = fixture
            .send(
                "POST",
                "/checkouts",
                Some(serde_json::json!({ "root": spelling })),
            )
            .await;
        assert!(status.is_success(), "{spelling}: {status} {entry}");
        assert_eq!(entry["id"], id.as_str(), "{spelling}: {entry}");
        assert_eq!(entry["root"], canonical.as_str(), "{spelling}: {entry}");
    }
    let same_monitor = fixture
        .state
        .repository_watchers
        .with_lock(|watchers| Arc::ptr_eq(&watchers[&id].probe(), &probe));
    assert!(same_monitor, "re-registration kept the running monitor");

    let mut cursor = fixture.state.event_cursor();
    let forward = std::path::PathBuf::from(canonical.replace('\\', "/"));
    cursor = fixture
        .expect_announced("an edit through a / spelling", &id, &probe, cursor, || {
            std::fs::write(forward.join("tracked.txt"), "edited\n").unwrap();
        })
        .await;
    let lower = std::path::PathBuf::from(canonical.to_lowercase());
    fixture
        .expect_announced(
            "a commit through a lower-case spelling",
            &id,
            &probe,
            cursor,
            || {
                git(&lower, &["commit", "--quiet", "-am", "second"]);
            },
        )
        .await;
    assert_eq!(probe.streams(), 1, "no replacement stream started");
}
