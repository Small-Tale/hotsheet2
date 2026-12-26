use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND;
use hotsheet_notify::remote_change::workflow::Workflow;
use hotsheet_notify::remote_change::{
    AdapterDescriptor, AdapterError, Binding, CONTRACT_VERSION, Connection, ConnectionContext,
    Event, RepoIdentity,
};
use hotsheet_ticketing::claim_backends::Change;
use hotsheet_ticketing::secrets::SecretError;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::realtime::Topics;

const CREDENTIAL: &str = "synthetic-remote-change-fixture-value";
const REPLACEMENT: &str = "synthetic-remote-change-replacement";
const CONNECTION: &str = "fixture";
const SOURCE: &str = "checkout:synthetic-0123456789ab";

#[derive(Default)]
struct Adapter {
    starts: AtomicUsize,
    running: AtomicUsize,
}

impl ChangeAdapter for Adapter {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            id: "scripted",
            display_name: "Scripted",
            contract: CONTRACT_VERSION,
            settings: Vec::new(),
            credential: true,
            credential_help: "Synthetic test credential",
        }
    }

    fn run(
        &self,
        context: &ConnectionContext,
        channels: &[String],
        emit: &mut dyn FnMut(Event),
        stop: &AtomicBool,
    ) -> Result<(), AdapterError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let credential = context.credential.as_ref().unwrap();
        if channels == ["refused"]
            || (channels == ["credential-wake"] && credential.expose() != REPLACEMENT)
        {
            return Err(AdapterError::Auth(CREDENTIAL.to_owned()));
        }
        self.running.fetch_add(1, Ordering::SeqCst);
        emit(Event::Connected { resumed: false });
        while !stop.load(Ordering::Acquire) {
            std::thread::park_timeout(Duration::from_millis(5));
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }

    fn test(&self, _context: &ConnectionContext) -> Result<(), AdapterError> {
        Ok(())
    }
}

#[derive(Default)]
struct Secrets(Mutex<BTreeMap<String, String>>);

impl SecretStore for Secrets {
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock_or_recover().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.0
            .lock_or_recover()
            .insert(account.into(), secret.into());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        Ok(self.0.lock_or_recover().remove(account).is_some())
    }
}

fn bind(registry: &mut Registry, channel: &str) -> Result<(), registry::RegistryError> {
    registry.bind(Binding {
        source: SOURCE.to_owned(),
        connection: CONNECTION.to_owned(),
        channel: channel.to_owned(),
        repository: RepoIdentity {
            id: Some(123),
            full_name: None,
        },
        refs: vec!["refs/heads/*".into()],
    })?;
    Ok(())
}

async fn latest_snapshot(
    state: &AppState,
    expected: &str,
    matches: impl Fn(&Value) -> bool,
) -> Value {
    let host = state.realtime().hub(ChannelName::Host);
    let mut changes = host.subscribe_wake();
    let topics = Topics::new([HEALTH_TOPIC.to_owned()]).unwrap();
    tokio::time::timeout(REAL_STREAM_TEST_BOUND, async {
        loop {
            let delta = host.delta(None, &topics, &HashMap::new());
            if let Some(event) = delta.latest.into_iter().next()
                && matches(&event.data)
            {
                return event.data;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the host stream did not publish {expected}"))
}

async fn latest_health(state: &AppState, expected: &str) -> Value {
    latest_snapshot(state, expected, |snapshot| {
        snapshot["connections"][CONNECTION]["state"] == expected
    })
    .await
}

async fn read_health(state: &AppState, authorized: bool) -> (StatusCode, Value) {
    let mut request = Request::builder().uri("/remote-change/health");
    if authorized {
        request = request.header("x-hotsheet-secret", "synthetic-server-secret");
    }
    let response = crate::app(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let code = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (code, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_6269xg_host_watches_registry_and_publishes_safe_health_until_shutdown() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    Registry::update(&home, |registry| {
        let mut connection = Connection::new(CONNECTION, "scripted")?;
        connection.credential = Some(Connection::default_credential(CONNECTION));
        registry.upsert_connection(connection)
    })
    .unwrap();
    let store = FsStore::init(directory.path().join("store"), &StoreMetadata::new("TEST")).unwrap();
    let state = AppState::new(store, "synthetic-server-secret".to_owned())
        .unwrap()
        .with_machine_home(&home);
    let adapter = Arc::new(Adapter::default());
    let listener = Arc::new(Listener::default());
    let secrets = Arc::new(Secrets::default());
    secrets
        .set(&Connection::default_credential(CONNECTION), CREDENTIAL)
        .unwrap();
    state.start_job_watcher().unwrap();
    let task = state.remote_changes.start_with(
        state.clone(),
        home.clone(),
        vec![adapter.clone()],
        secrets,
        listener.clone(),
    );
    let idle = latest_health(&state, "idle").await;
    assert_eq!(
        read_health(&state, true).await,
        (StatusCode::OK, idle.clone())
    );
    assert_eq!(read_health(&state, false).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 0);

    Registry::update(&home, |registry| bind(registry, "ready")).unwrap();
    let connected = latest_health(&state, "connected").await;
    assert!(
        connected["connections"][CONNECTION]["since_ms"]
            .as_u64()
            .is_some()
    );
    tokio::time::timeout(REAL_STREAM_TEST_BOUND, listener.recheck_observed.notified())
        .await
        .unwrap();
    assert_eq!(*listener.rechecks.lock_or_recover(), [SOURCE]);
    assert_eq!(adapter.running.load(Ordering::SeqCst), 1);

    Registry::update(&home, |registry| {
        registry.upsert_connection(Connection::new("unbound", "scripted")?)
    })
    .unwrap();
    let with_unbound = latest_snapshot(&state, "the added idle connection", |snapshot| {
        snapshot["connections"]["unbound"]["state"] == "idle"
    })
    .await;
    assert_eq!(
        with_unbound["connections"][CONNECTION],
        connected["connections"][CONNECTION]
    );
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 1);

    let path = registry::registry_path(&home);
    let valid = std::fs::read(&path).unwrap();
    let replacement = path.with_extension("fixture");
    std::fs::write(&replacement, b"{").unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    tokio::time::timeout(
        REAL_STREAM_TEST_BOUND,
        state.remote_changes.invalid_registry.notified(),
    )
    .await
    .unwrap();
    assert_eq!(
        read_health(&state, true).await,
        (StatusCode::OK, with_unbound)
    );
    assert_eq!(adapter.running.load(Ordering::SeqCst), 1);
    std::fs::write(&replacement, valid).unwrap();
    std::fs::rename(&replacement, &path).unwrap();

    Registry::update(&home, |registry| {
        registry.unbind(SOURCE, CONNECTION, "ready");
        bind(registry, "refused")
    })
    .unwrap();
    let refused = latest_health(&state, "auth_failed").await;
    assert_eq!(
        refused["connections"][CONNECTION],
        json!({"state": "auth_failed"})
    );
    assert_eq!(read_health(&state, true).await, (StatusCode::OK, refused));
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);

    Registry::update(&home, |registry| {
        Ok(registry.unbind(SOURCE, CONNECTION, "refused"))
    })
    .unwrap();
    assert_eq!(
        latest_health(&state, "idle").await["connections"][CONNECTION],
        idle["connections"][CONNECTION]
    );

    Registry::update(&home, |registry| bind(registry, "ready")).unwrap();
    latest_health(&state, "connected").await;
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 3);
    std::fs::remove_file(path).unwrap();
    let empty = latest_snapshot(&state, "the removed registry", |snapshot| {
        snapshot["connections"] == json!({})
    })
    .await;
    assert_eq!(read_health(&state, true).await, (StatusCode::OK, empty));
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);
    Registry::update(&home, |registry| {
        let mut connection = Connection::new(CONNECTION, "scripted")?;
        connection.credential = Some(Connection::default_credential(CONNECTION));
        registry.upsert_connection(connection)?;
        bind(registry, "ready")
    })
    .unwrap();
    latest_health(&state, "connected").await;
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 4);
    state.begin_stopping();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_n16r1m_credential_only_changes_wake_the_existing_host_watcher() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    Registry::update(&home, |registry| {
        for (id, channel) in [(CONNECTION, "credential-wake"), ("healthy", "ready")] {
            let mut connection = Connection::new(id, "scripted")?;
            connection.credential = Some(Connection::default_credential(id));
            registry.upsert_connection(connection)?;
            registry.bind(Binding {
                source: format!("checkout:{id}-synthetic"),
                connection: id.into(),
                channel: channel.into(),
                repository: RepoIdentity {
                    id: Some(123),
                    full_name: None,
                },
                refs: vec!["refs/heads/*".into()],
            })?;
        }
        Ok(())
    })
    .unwrap();
    let registry_path = registry::registry_path(&home);
    let before = std::fs::read(&registry_path).unwrap();
    let marker = registry_path.with_file_name(registry::CREDENTIAL_WAKE_FILE);
    let store = FsStore::init(directory.path().join("store"), &StoreMetadata::new("TEST")).unwrap();
    let state = AppState::new(store, "synthetic-server-secret".to_owned())
        .unwrap()
        .with_machine_home(&home);
    let adapter = Arc::new(Adapter::default());
    let adapters: Vec<Arc<dyn ChangeAdapter>> = vec![adapter.clone()];
    let secrets = Arc::new(Secrets::default());
    secrets
        .set(&Connection::default_credential("healthy"), CREDENTIAL)
        .unwrap();
    let workflow = Workflow {
        home: &home,
        adapters: &adapters,
        secrets: secrets.as_ref(),
    };

    state.start_job_watcher().unwrap();
    // Consume a startup reconciliation before starting the hub, so its credential wake
    // comes after the marker written below. HS2-8DMEHP: the watch is not required to have
    // proven its stream: a stream macOS holds back under load is covered by the watch's own
    // re-read until its probe arrives, and either one wakes the hub.
    tokio::time::timeout(
        REAL_STREAM_TEST_BOUND,
        state.remote_changes.registry_changed.notified(),
    )
    .await
    .unwrap();
    let task = state.remote_changes.start_with(
        state.clone(),
        home.clone(),
        adapters.clone(),
        secrets.clone(),
        Arc::new(Listener::default()),
    );
    let initial = latest_snapshot(
        &state,
        "one missing and one connected credential",
        |snapshot| {
            snapshot["connections"][CONNECTION]["state"] == "misconfigured"
                && snapshot["connections"]["healthy"]["state"] == "connected"
        },
    )
    .await;
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 1);
    assert!(!marker.exists());

    assert_eq!(
        workflow.set_secret(CONNECTION, Some(CREDENTIAL)).unwrap(),
        Change::Created
    );
    let refused = latest_health(&state, "auth_failed").await;
    assert_eq!(
        refused["connections"][CONNECTION],
        json!({"state": "auth_failed"})
    );
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 2);
    assert_eq!(
        workflow.set_secret(CONNECTION, Some(CREDENTIAL)).unwrap(),
        Change::Unchanged
    );
    assert_eq!(
        workflow.set_secret(CONNECTION, Some(REPLACEMENT)).unwrap(),
        Change::Updated
    );
    let repaired = latest_health(&state, "connected").await;
    assert_eq!(
        repaired["connections"]["healthy"],
        initial["connections"]["healthy"]
    );
    assert_eq!(adapter.starts.load(Ordering::SeqCst), 3);
    assert_eq!(adapter.running.load(Ordering::SeqCst), 2);
    assert_eq!(read_health(&state, true).await, (StatusCode::OK, repaired));
    assert!(std::fs::read(marker).unwrap().is_empty());
    assert_eq!(std::fs::read(registry_path).unwrap(), before);

    state.begin_stopping();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(adapter.running.load(Ordering::SeqCst), 0);
}

#[test]
fn hs2_6269xg_health_conversion_omits_every_adapter_error_message() {
    for (health, expected) in [
        (
            Health::AuthFailed {
                error: CREDENTIAL.into(),
            },
            json!({"state": "auth_failed"}),
        ),
        (
            Health::Misconfigured {
                error: CREDENTIAL.into(),
            },
            json!({"state": "misconfigured"}),
        ),
        (
            Health::Reconnecting {
                error: CREDENTIAL.into(),
                retry_in_ms: 500,
            },
            json!({"state": "reconnecting", "retry_in_ms": 500}),
        ),
    ] {
        assert_eq!(json!(ConnectionHealth::from(health)), expected);
    }
}

// ---- HS2-HY8ZPG: a hint wakes the bound Git ticket store's authoritative sync --------

use std::sync::mpsc::Receiver;

use hotsheet_notify::remote_change::ChangeHint;

use crate::sync_loop::{SyncKick, spawn_sync_loop};

fn git(cwd: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::command()
        .args(args)
        .current_dir(cwd)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn git_stdout(cwd: &Path, args: &[&str]) -> String {
    let output = hotsheet_ticketing::git::command()
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn identify(repo: &Path) {
    git(repo, &["config", "user.name", "Wake Test"]);
    git(repo, &["config", "user.email", "wake@test.invalid"]);
}

fn canonical(path: &Path) -> PathBuf {
    hotsheet_sync::paths::canonicalize(path).unwrap()
}

fn instance(root: &Path) -> String {
    FsStore::open(root)
        .unwrap()
        .metadata()
        .unwrap()
        .instance_id
        .unwrap()
}

/// A host whose checkout registry links three Git ticket stores: one published to a bare
/// remote, one with no remote, and a designated root inside a code repository that has a
/// remote of its own. All content is synthetic.
struct Stores {
    dir: tempfile::TempDir,
    home: PathBuf,
    registry: PathBuf,
    published: PathBuf,
    remote: PathBuf,
    local_only: PathBuf,
    designated: PathBuf,
    state: AppState,
}

impl Stores {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let home = root.join("home");
        let bootstrap = FsStore::init(root.join("bootstrap"), &StoreMetadata::new("HB")).unwrap();

        let remote = root.join("tickets.git");
        git(
            &root,
            &["init", "--quiet", "--bare", remote.to_str().unwrap()],
        );
        let published = root.join("published.hs2");
        FsStore::init_git(&published, &StoreMetadata::new("HS")).unwrap();
        identify(&published);
        git(&published, &["add", "-A"]);
        git(&published, &["commit", "--quiet", "-m", "init"]);
        git(
            &published,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&published, &["push", "--quiet", "-u", "origin", "HEAD"]);

        let local_only = root.join("local.hs2");
        FsStore::init_git(&local_only, &StoreMetadata::new("HL")).unwrap();
        identify(&local_only);
        git(&local_only, &["add", "-A"]);
        git(&local_only, &["commit", "--quiet", "-m", "init"]);

        // A code repository that tracks its own ticket root (HS2-V6JEBR).
        let code_remote = root.join("code.git");
        git(
            &root,
            &["init", "--quiet", "--bare", code_remote.to_str().unwrap()],
        );
        let code = root.join("code");
        std::fs::create_dir_all(&code).unwrap();
        git(&code, &["init", "--quiet"]);
        identify(&code);
        let designated = code.join("tickets");
        FsStore::init(&designated, &StoreMetadata::new("HD")).unwrap();
        git(&code, &["add", "-A"]);
        git(&code, &["commit", "--quiet", "-m", "code with tickets"]);
        git(
            &code,
            &["remote", "add", "origin", code_remote.to_str().unwrap()],
        );
        git(&code, &["push", "--quiet", "-u", "origin", "HEAD"]);

        let registry = home.join("checkouts.json");
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
            .register(
                &code,
                None,
                None,
                vec![published.clone(), local_only.clone(), designated.clone()],
            )
            .unwrap();
        let state = AppState::new(bootstrap, "synthetic-server-secret".to_owned())
            .unwrap()
            .with_machine_home(&home)
            .with_checkout_registry(&registry)
            .with_default_codex_home(root.join("no-codex-home"));
        Self {
            dir,
            home,
            registry,
            published,
            remote,
            local_only,
            designated,
            state,
        }
    }

    /// Clone the published store's remote to `name` beside the fixture.
    fn clone_remote(&self, name: &str) -> PathBuf {
        let clone = self.dir.path().join(name);
        git(
            self.dir.path(),
            &[
                "clone",
                "--quiet",
                self.remote.to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        identify(&clone);
        clone
    }

    /// Another machine pushes one synthetic file; returns the pushed commit and the file's
    /// store-relative name.
    fn push_from(&self, other: &Path) -> Pushed {
        let file = format!("synthetic-{}.md", ulid::Ulid::new());
        std::fs::write(other.join(&file), "synthetic\n").unwrap();
        git(other, &["add", &file]);
        git(other, &["commit", "--quiet", "-m", "other machine"]);
        git(other, &["push", "--quiet"]);
        Pushed {
            commit: git_stdout(other, &["rev-parse", "HEAD"]),
            file,
        }
    }
}

/// One synthetic commit another machine pushed.
struct Pushed {
    commit: String,
    file: String,
}

/// Whether `pushed` has reached the branch of the clone at `root`: the branch contains its
/// commit, and so its file is in the working tree.
///
/// HS2-MSQRMA: the file alone is no proof. The sync moves the branch with
/// `git reset --keep`, which writes the working tree before it updates the branch ref, so
/// under load a test that saw the file read `HEAD` before the pull had finished.
fn landed(root: &Path, pushed: &Pushed) -> bool {
    let contains = hotsheet_ticketing::git::command()
        .args(["merge-base", "--is-ancestor", &pushed.commit, "HEAD"])
        .current_dir(root)
        .output()
        .unwrap()
        .status
        .success();
    if contains {
        assert!(root.join(&pushed.file).exists(), "the pulled file");
    }
    contains
}

/// Wait up to `within` for `pushed` to land in the clone at `root` ([`landed`]), without
/// blocking the runtime the sync loop and the hub share.
async fn arrives(root: &Path, pushed: &Pushed, within: Duration) -> bool {
    let deadline = std::time::Instant::now() + within;
    loop {
        if landed(root, pushed) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn next_kick(kicks: &Receiver<SyncKick>, within: Duration) -> Option<SyncKick> {
    kicks.recv_timeout(within).ok()
}

#[test]
fn hs2_hy8zpg_waking_a_store_kicks_each_publishing_clone_and_skips_the_rest() {
    let stores = Stores::new();
    let published = instance(&stores.published);
    // Without a sync loop the request is reported, never silently lost.
    assert_eq!(
        wake_store(&stores.state, &published),
        [(canonical(&stores.published), StoreWake::NotRunning)]
    );

    let (tx, kicks) = std::sync::mpsc::channel();
    stores.state.set_sync_kicker(tx);
    assert_eq!(
        wake_store(&stores.state, &published),
        [(canonical(&stores.published), StoreWake::Requested)]
    );
    assert_eq!(
        kicks.try_recv(),
        Ok(SyncKick::Store(canonical(&stores.published))),
        "a prompt pass over that store only"
    );
    // No remote, or a designated root whose enclosing code repository owns its Git:
    // ticket-store sync never runs Git there.
    for store in [&stores.local_only, &stores.designated] {
        assert_eq!(
            wake_store(&stores.state, &instance(store)),
            [(canonical(store), StoreWake::NotPublishing)]
        );
    }
    assert!(wake_store(&stores.state, "01JSYNTHETICUNKNOWNSTORE00").is_empty());
    assert!(kicks.try_recv().is_err(), "nothing else was kicked");

    // A second local clone of the same store answers to the same instance id.
    let second = stores.clone_remote("second.hs2");
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(&stores.registry)
        .register(
            &stores.dir.path().join("code"),
            None,
            None,
            vec![
                stores.published.clone(),
                stores.local_only.clone(),
                stores.designated.clone(),
                second.clone(),
            ],
        )
        .unwrap();
    let mut woken = wake_store(&stores.state, &published);
    woken.sort();
    let mut expected = vec![
        (canonical(&stores.published), StoreWake::Requested),
        (canonical(&second), StoreWake::Requested),
    ];
    expected.sort();
    assert_eq!(woken, expected);
    let mut kicked = vec![kicks.try_recv().unwrap(), kicks.try_recv().unwrap()];
    kicked.sort_by_key(|kick| format!("{kick:?}"));
    let mut want = vec![
        SyncKick::Store(canonical(&stores.published)),
        SyncKick::Store(canonical(&second)),
    ];
    want.sort_by_key(|kick| format!("{kick:?}"));
    assert_eq!(kicked, want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_hy8zpg_the_listener_wakes_store_sources_on_hints_and_rechecks_only() {
    let stores = Stores::new();
    let (tx, kicks) = std::sync::mpsc::channel();
    stores.state.set_sync_kicker(tx);
    let listener = Listener::waking(stores.state.clone());
    let source = format!("store:{}", instance(&stores.published));
    let kick = SyncKick::Store(canonical(&stores.published));

    listener.changed(&RemoteChange {
        source: source.clone(),
        ref_name: "refs/heads/main".into(),
        advertised_tip: Some("a".repeat(40)),
        event_id: Some("synthetic-event-1".into()),
    });
    assert_eq!(
        next_kick(&kicks, REAL_STREAM_TEST_BOUND),
        Some(kick.clone())
    );
    listener.recheck(&source, RecheckReason::Connected);
    assert_eq!(next_kick(&kicks, REAL_STREAM_TEST_BOUND), Some(kick));

    // A code checkout source is code freshness (HS2-1XZ36Z) and kicks no store sync; this
    // one is not registered, so it checks nothing either. A listener without host state
    // wakes nothing.
    listener.changed(&RemoteChange {
        source: "checkout:synthetic-0123456789ab".into(),
        ref_name: "refs/heads/main".into(),
        advertised_tip: None,
        event_id: None,
    });
    listener.recheck("checkout:synthetic-0123456789ab", RecheckReason::Connected);
    Listener::default().recheck(&source, RecheckReason::Connected);
    assert_eq!(next_kick(&kicks, Duration::from_millis(300)), None);
}

/// Emits `Connected`, then each queued hint on its first channel, until stopped. `drop`
/// ends the stream with a transient failure, as a network drop would; the hub reconnects
/// after its backoff, and the next `Connected` vouches for the gap when `resume` is set
/// (HS2-1XZ36Z).
#[derive(Default)]
struct Hinting {
    queued: Mutex<Vec<ChangeHint>>,
    drop: AtomicBool,
    resume: AtomicBool,
    runs: AtomicUsize,
}

impl ChangeAdapter for Hinting {
    fn descriptor(&self) -> AdapterDescriptor {
        AdapterDescriptor {
            id: "hinting",
            display_name: "Hinting",
            contract: CONTRACT_VERSION,
            settings: Vec::new(),
            credential: true,
            credential_help: "Synthetic test credential",
        }
    }

    fn run(
        &self,
        _context: &ConnectionContext,
        channels: &[String],
        emit: &mut dyn FnMut(Event),
        stop: &AtomicBool,
    ) -> Result<(), AdapterError> {
        let resumed =
            self.runs.fetch_add(1, Ordering::SeqCst) > 0 && self.resume.load(Ordering::SeqCst);
        emit(Event::Connected { resumed });
        while !stop.load(Ordering::Acquire) {
            if self.drop.swap(false, Ordering::SeqCst) {
                return Err(AdapterError::Transient("synthetic stream drop".to_owned()));
            }
            for hint in std::mem::take(&mut *self.queued.lock_or_recover()) {
                emit(Event::Hint {
                    channel: channels[0].clone(),
                    hint,
                });
            }
            std::thread::park_timeout(Duration::from_millis(5));
        }
        Ok(())
    }

    fn test(&self, _context: &ConnectionContext) -> Result<(), AdapterError> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_hy8zpg_a_hint_through_the_hub_pulls_another_machines_push_into_the_bound_store() {
    let stores = Stores::new();
    let other = stores.clone_remote("other");
    let published = stores.published.clone();
    // The regular pass is an hour away: after its first pass only a wake syncs the store.
    spawn_sync_loop(stores.state.clone(), Duration::from_secs(3600));
    let deadline = std::time::Instant::now() + REAL_STREAM_TEST_BOUND;
    while hotsheet_ticketing::sync_health::read_record(&stores.published)
        .and_then(|record| record.last_attempt_at)
        .is_none()
    {
        assert!(std::time::Instant::now() < deadline, "the first pass ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Pushed while no connection is up: the connect-time recheck must pull it.
    let first = stores.push_from(&other);

    let source = format!("store:{}", instance(&stores.published));
    Registry::update(&stores.home, |registry| {
        let mut connection = Connection::new(CONNECTION, "hinting")?;
        connection.credential = Some(Connection::default_credential(CONNECTION));
        registry.upsert_connection(connection)?;
        registry.bind(Binding {
            source: source.clone(),
            connection: CONNECTION.to_owned(),
            channel: "tickets".to_owned(),
            repository: RepoIdentity {
                id: Some(123),
                full_name: None,
            },
            refs: vec!["refs/heads/*".into()],
        })?;
        Ok(())
    })
    .unwrap();
    let adapter = Arc::new(Hinting::default());
    let secrets = Arc::new(Secrets::default());
    secrets
        .set(&Connection::default_credential(CONNECTION), CREDENTIAL)
        .unwrap();
    stores.state.start_job_watcher().unwrap();
    let task = stores.state.remote_changes.start_with(
        stores.state.clone(),
        stores.home.clone(),
        vec![adapter.clone()],
        secrets,
        Arc::new(Listener::waking(stores.state.clone())),
    );
    latest_health(&stores.state, "connected").await;
    assert!(
        arrives(&published, &first, REAL_STREAM_TEST_BOUND).await,
        "the recheck pulled the gap"
    );

    let branch = git_stdout(&stores.published, &["symbolic-ref", "HEAD"]);
    let hint = |round: u32| ChangeHint {
        repository: RepoIdentity {
            id: Some(123),
            full_name: None,
        },
        ref_name: branch.clone(),
        advertised_tip: Some(git_stdout(&other, &["rev-parse", "HEAD"])),
        event_id: Some(format!("synthetic-delivery-{round}")),
        at_ms: crate::routes::permissions::now_ms(),
    };
    // The recheck's pass has fetched, so only this hint can pull the next push.
    let second = stores.push_from(&other);
    adapter.queued.lock_or_recover().push(hint(2));
    assert!(
        arrives(&published, &second, REAL_STREAM_TEST_BOUND).await,
        "the hinted push"
    );
    // The settings page sees when the store last heard a hint (HS2-9DHKTF).
    let deadline = std::time::Instant::now() + REAL_STREAM_TEST_BOUND;
    while serde_json::to_value(stores.state.remote_changes.snapshot()).unwrap()["sources"][&source]
        ["last_event_ms"]
        .as_u64()
        .is_none()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the hint's time was published"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Control: a push nobody hints at stays remote, then its hint pulls it.
    let third = stores.push_from(&other);
    assert!(
        !arrives(&published, &third, Duration::from_secs(3)).await,
        "nothing but a hint syncs the store"
    );
    adapter.queued.lock_or_recover().push(hint(3));
    assert!(
        arrives(&published, &third, REAL_STREAM_TEST_BOUND).await,
        "the late hint"
    );
    assert_eq!(
        git_stdout(&stores.published, &["rev-parse", "HEAD"]),
        git_stdout(&other, &["rev-parse", "HEAD"])
    );

    stores.state.begin_stopping();
    tokio::time::timeout(REAL_STREAM_TEST_BOUND, task)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn hs2_9dhktf_a_hint_records_only_when_its_source_last_heard_one() {
    let listener = Listener::default();
    let before = crate::routes::permissions::now_ms();
    listener.recheck(SOURCE, RecheckReason::Connected);
    assert!(
        listener.activity.lock_or_recover().is_empty(),
        "a recheck is not an event"
    );
    listener.changed(&RemoteChange {
        source: SOURCE.to_owned(),
        ref_name: "refs/heads/main".to_owned(),
        advertised_tip: Some("synthetic-advertised-tip".to_owned()),
        event_id: Some("synthetic-event-id".to_owned()),
    });
    let activity = listener.activity.lock_or_recover().clone();
    assert!(activity[SOURCE].last_event_ms >= before);
    let published = serde_json::to_string(&activity).unwrap();
    assert!(!published.contains("synthetic-advertised-tip"));
    assert!(!published.contains("synthetic-event-id"));
    assert_eq!(activity.len(), 1);
}

/// HS2-8DMEHP: a machine watch whose stream macOS accepted but has not proven to deliver
/// (`fseventsd` backlogged for minutes under load) still follows the remote-change registry
/// and the Jobs: until its probe arrives it re-reads both on its own each second. No stream
/// event is delivered here at all; the in-process stream never reports the probe. Once a
/// probe is reported the watch trusts its stream.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_8dmehp_an_unproven_machine_watch_rereads_the_registry_and_jobs() {
    use hotsheet_jobs::watch::{InProcessStream, StreamProbe};
    use hotsheet_jobs::{Capabilities, JobKind, JobStore, NewJob, ProducerFamily};
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    let store = FsStore::init(directory.path().join("store"), &StoreMetadata::new("TEST")).unwrap();
    let state = AppState::new(store, "synthetic-server-secret".to_owned())
        .unwrap()
        .with_machine_home(&home);
    let stream = InProcessStream::default();
    let watch = crate::job_watch::JobWatch::default();
    let mut events = state.events.subscribe();
    watch
        .ensure_proving(
            &home,
            &state.event_log,
            &state.events,
            stream.start_stream(),
            Box::new(|dir: &std::path::Path| StreamProbe::new(dir)),
            &state.remote_changes,
        )
        .unwrap();
    // Two registry reloads in a row with no delivery: the re-read repeats while unproven.
    for _ in 0..2 {
        tokio::time::timeout(
            Duration::from_secs(10),
            state.remote_changes.registry_changed.notified(),
        )
        .await
        .expect("an unproven watch re-reads the registry");
    }
    assert!(!watch.proven());
    JobStore::at(&home)
        .create(NewJob {
            checkout_id: "synthetic-checkout".into(),
            title: "Synthetic work".into(),
            job_key: "synthetic".into(),
            kind: JobKind {
                family: ProducerFamily::Reported,
                name: "synthetic".into(),
            },
            capabilities: Capabilities::default(),
            ticket: None,
            external: None,
            retry_of: None,
            url: None,
        })
        .unwrap();
    let changed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.kind == crate::job_watch::CHANGE_KIND {
                return event;
            }
        }
    })
    .await
    .expect("an unproven watch re-reads the Jobs");
    assert_eq!(changed.store, "synthetic-checkout");
    watch.stop();

    // A watch whose probe arrives trusts its stream.
    let proving = crate::job_watch::JobWatch::default();
    let reported = stream.clone();
    proving
        .ensure_proving(
            &home,
            &state.event_log,
            &state.events,
            stream.start_stream(),
            Box::new(move |dir: &std::path::Path| StreamProbe::new(dir).reported_by(&reported)),
            &state.remote_changes,
        )
        .unwrap();
    proving.wait_until_live().await;
    assert!(proving.proven());
    proving.stop();
}

/// HS2-1XZ36Z: a code checkout tracking `main` on a bare remote, a second clone that pushes
/// (the two-machine sequence), and a host whose checkout registry has the checkout. It
/// shares the synthetic [`Hinting`] hub fixture with the ticket-store wake (HS2-HY8ZPG).
struct Code {
    _dir: tempfile::TempDir,
    home: PathBuf,
    checkout: PathBuf,
    other: PathBuf,
    id: String,
    state: AppState,
}

impl Code {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let home = root.join("home");
        let remote = root.join("code.git");
        git(
            root,
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=main",
                remote.to_str().unwrap(),
            ],
        );
        let checkout = root.join("checkout");
        std::fs::create_dir_all(&checkout).unwrap();
        git(&checkout, &["init", "--quiet", "--initial-branch=main"]);
        identify(&checkout);
        git(
            &checkout,
            &["commit", "--quiet", "--allow-empty", "-m", "first"],
        );
        git(
            &checkout,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&checkout, &["push", "--quiet", "-u", "origin", "main"]);
        let other = root.join("other");
        git(
            root,
            &[
                "clone",
                "--quiet",
                remote.to_str().unwrap(),
                other.to_str().unwrap(),
            ],
        );
        identify(&other);
        let store = root.join("tickets.hs2");
        FsStore::init_git(&store, &StoreMetadata::new("HC")).unwrap();
        let registry = home.join("checkouts.json");
        let id = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
            .register(&checkout, None, None, vec![store])
            .unwrap()
            .id;
        let bootstrap = FsStore::init(root.join("bootstrap"), &StoreMetadata::new("HB")).unwrap();
        let state = AppState::new(bootstrap, "synthetic-server-secret".to_owned())
            .unwrap()
            .with_machine_home(&home)
            .with_checkout_registry(&registry)
            .with_default_codex_home(root.join("no-codex-home"));
        Self {
            _dir: dir,
            home,
            checkout,
            other,
            id,
            state,
        }
    }

    /// The other machine pushes one empty commit to `main`; returns it.
    fn push(&self, message: &str) -> String {
        git(
            &self.other,
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
        git(&self.other, &["push", "--quiet", "origin", "main"]);
        git_stdout(&self.other, &["rev-parse", "HEAD"])
    }

    fn observed_tip(&self) -> Option<String> {
        self.state
            .repository_freshness
            .observation(&self.id)
            .and_then(|observation| observation.remote_tip)
    }

    fn checks(&self) -> u64 {
        self.state.repository_freshness.remote_checks()
    }

    fn freshness(&self) -> hotsheet_ticketing::remote_freshness::FreshnessState {
        let observation = self.state.repository_freshness.observation(&self.id);
        crate::repository_freshness::read(&self.checkout, observation.as_ref())
            .unwrap()
            .state
    }
}

/// The `repository_changed` announcements for `id` received since the last call.
fn announced(
    events: &mut tokio::sync::broadcast::Receiver<crate::events::ChangeEvent>,
    id: &str,
) -> usize {
    let mut count = 0;
    loop {
        match events.try_recv() {
            Ok(event) if event.kind == "repository_changed" && event.id == id => count += 1,
            Ok(_) | Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return count,
        }
    }
}

/// Wait for host state, without blocking the runtime the hub's wakes run on.
async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + REAL_STREAM_TEST_BOUND;
    while !ready() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Longer than the router's 1 s coalescing window, so a held hint would have gone out.
const QUIET: Duration = Duration::from_secs(3);

fn code_hint(repository: u64, ref_name: &str, tip: &str, event: &str) -> ChangeHint {
    ChangeHint {
        repository: RepoIdentity {
            id: Some(repository),
            full_name: None,
        },
        ref_name: ref_name.to_owned(),
        advertised_tip: Some(tip.to_owned()),
        event_id: Some(event.to_owned()),
        at_ms: crate::routes::permissions::now_ms(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_1xz36z_hints_and_reconnects_check_the_code_checkout_remote_through_the_hub() {
    let code = Code::new();
    let source = format!("checkout:{}", code.id);
    let refs_before = git_stdout(&code.checkout, &["for-each-ref"]);
    // Pushed while no connection is up: the connect-time recheck must see it.
    let gap = code.push("before the connection");
    Registry::update(&code.home, |registry| {
        let mut connection = Connection::new(CONNECTION, "hinting")?;
        connection.credential = Some(Connection::default_credential(CONNECTION));
        registry.upsert_connection(connection)?;
        registry.bind(Binding {
            source: source.clone(),
            connection: CONNECTION.to_owned(),
            channel: "code".to_owned(),
            repository: RepoIdentity {
                id: Some(123),
                full_name: None,
            },
            refs: vec!["refs/heads/*".into()],
        })?;
        Ok(())
    })
    .unwrap();
    let adapter = Arc::new(Hinting::default());
    let secrets = Arc::new(Secrets::default());
    secrets
        .set(&Connection::default_credential(CONNECTION), CREDENTIAL)
        .unwrap();
    let mut events = code.state.events.subscribe();
    let task = code.state.remote_changes.start_with(
        code.state.clone(),
        code.home.clone(),
        vec![adapter.clone()],
        secrets,
        Arc::new(Listener::waking(code.state.clone())),
    );
    let mut total = 0;

    // Start: one check, which sees the gap push and announces it once.
    latest_health(&code.state, "connected").await;
    until("the connect recheck saw the gap push", || {
        code.observed_tip().as_deref() == Some(gap.as_str())
    })
    .await;
    until("the recheck was announced", || {
        total += announced(&mut events, &code.id);
        total == 1
    })
    .await;
    assert_eq!(code.checks(), 1);
    assert_eq!(
        code.freshness(),
        hotsheet_ticketing::remote_freshness::FreshnessState::Changed
    );

    // Idle: a connected hub with nothing to say contacts the remote zero times.
    tokio::time::sleep(QUIET).await;
    assert_eq!(code.checks(), 1, "no request while idle");
    assert_eq!(announced(&mut events, &code.id), 0);

    // A hint for another repository, a tag the binding does not follow and another branch
    // contact nothing; only the hint for the followed branch checks, and sees the push.
    let hinted = code.push("hinted");
    adapter.queued.lock_or_recover().extend([
        code_hint(
            999,
            "refs/heads/main",
            &hinted,
            "synthetic-wrong-repository",
        ),
        code_hint(123, "refs/tags/v1", &hinted, "synthetic-tag"),
        code_hint(123, "refs/heads/feature", &hinted, "synthetic-other-branch"),
        code_hint(123, "refs/heads/main", &hinted, "synthetic-2"),
    ]);
    until("the hint saw the next push", || {
        code.observed_tip().as_deref() == Some(hinted.as_str())
    })
    .await;
    until("the hinted change was announced", || {
        total += announced(&mut events, &code.id);
        total == 2
    })
    .await;
    assert_eq!(code.checks(), 2);

    // A repeated delivery and the same tip under a new id collapse in the router; a late,
    // older hint is one more idempotent check that changes and announces nothing.
    adapter.queued.lock_or_recover().extend([
        code_hint(123, "refs/heads/main", &hinted, "synthetic-2"),
        code_hint(123, "refs/heads/main", &hinted, "synthetic-2-redelivered"),
        code_hint(123, "refs/heads/main", &gap, "synthetic-older"),
    ]);
    until("the older hint was checked", || code.checks() == 3).await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(code.checks(), 3, "duplicates cost no check");
    assert_eq!(code.observed_tip().as_deref(), Some(hinted.as_str()));
    assert_eq!(announced(&mut events, &code.id), 0);

    // The stream drops and the hint for a push in the gap is lost. The hub reconnects after
    // its bounded backoff, cannot vouch for the gap, and rechecks.
    let lost = code.push("hint lost in the gap");
    adapter.drop.store(true, Ordering::SeqCst);
    until("the unresumed reconnect rechecked", || {
        code.observed_tip().as_deref() == Some(lost.as_str())
    })
    .await;
    assert_eq!(adapter.runs.load(Ordering::SeqCst), 2);
    assert_eq!(code.checks(), 4);

    // A reconnect that resumed over its gap rechecks nothing; the resumed stream's hint does.
    adapter.resume.store(true, Ordering::SeqCst);
    let resumed = code.push("delivered after the resume");
    adapter.drop.store(true, Ordering::SeqCst);
    until("the stream reconnected", || {
        adapter.runs.load(Ordering::SeqCst) == 3
    })
    .await;
    latest_health(&code.state, "connected").await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(code.checks(), 4, "a resumed reconnect does not recheck");
    adapter.queued.lock_or_recover().push(code_hint(
        123,
        "refs/heads/main",
        &resumed,
        "synthetic-4",
    ));
    until("the resumed stream's hint was checked", || {
        code.observed_tip().as_deref() == Some(resumed.as_str())
    })
    .await;
    assert_eq!(code.checks(), 5);
    until("every change was announced once", || {
        total += announced(&mut events, &code.id);
        total == 4
    })
    .await;

    // Nothing was fetched or written: the checkout's refs are as they were, until the user
    // fetches, which turns the changed tip into current without another check.
    assert_eq!(git_stdout(&code.checkout, &["for-each-ref"]), refs_before);
    assert_eq!(
        code.freshness(),
        hotsheet_ticketing::remote_freshness::FreshnessState::Changed
    );
    git(&code.checkout, &["fetch", "--quiet", "origin"]);
    assert_eq!(
        code.freshness(),
        hotsheet_ticketing::remote_freshness::FreshnessState::Current
    );
    assert_eq!(code.checks(), 5);

    code.state.begin_stopping();
    tokio::time::timeout(REAL_STREAM_TEST_BOUND, task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_1xz36z_a_checkout_wake_checks_only_its_followed_branch_and_coalesces() {
    let code = Code::new();
    let mut events = code.state.events.subscribe();
    assert_eq!(
        wake_checkout(&code.state, "synthetic-0123456789ab", None).await,
        CheckoutWake::NotRegistered
    );
    assert_eq!(
        wake_checkout(&code.state, &code.id, Some("refs/heads/feature")).await,
        CheckoutWake::OtherRef
    );
    assert_eq!(code.checks(), 0, "another branch's hint contacts nothing");

    assert_eq!(
        wake_checkout(&code.state, &code.id, Some("refs/heads/main")).await,
        CheckoutWake::Checked { announced: true }
    );
    // The wake covered the project-open check: a first status read now starts none.
    assert!(
        !code
            .state
            .repository_freshness
            .claim_first_check(&code.id, &current_upstream(&code.checkout))
    );
    assert_eq!(
        wake_checkout(&code.state, &code.id, None).await,
        CheckoutWake::Checked { announced: false }
    );
    assert_eq!(announced(&mut events, &code.id), 1);
    assert_eq!(code.checks(), 2);

    // Five requests at once: the first checks, and the four that arrived while it ran may
    // be about a push it read too early, so one more check answers all of them.
    let pushed = code.push("concurrent");
    let freshness = &code.state.repository_freshness;
    let check = || freshness.check(&code.id, code.checkout.clone());
    let answers = tokio::join!(check(), check(), check(), check(), check());
    let answers = [answers.0, answers.1, answers.2, answers.3, answers.4];
    assert_eq!(code.checks(), 4, "trailing-edge coalescing");
    for answer in answers {
        assert_eq!(
            answer.unwrap().freshness.remote_tip.as_deref(),
            Some(pushed.as_str())
        );
    }

    // Without a followed remote branch, neither a hint nor a recheck contacts anything.
    git(&code.checkout, &["switch", "--quiet", "-c", "local-only"]);
    assert_eq!(
        wake_checkout(&code.state, &code.id, Some("refs/heads/main")).await,
        CheckoutWake::NoUpstream
    );
    assert_eq!(
        wake_checkout(&code.state, &code.id, None).await,
        CheckoutWake::NoUpstream
    );
    assert_eq!(code.checks(), 4);
}
