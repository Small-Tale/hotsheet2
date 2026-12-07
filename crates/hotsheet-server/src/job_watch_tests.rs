use super::*;
use hotsheet_jobs::watch::InProcessStream;
use hotsheet_jobs::{Capabilities, JobKind, NewJob, ProducerFamily};
use std::time::Duration;

#[path = "job_deadline_tests.rs"]
mod deadlines;

struct Fixture {
    home: tempfile::TempDir,
    watch: JobWatch,
    log: Arc<Mutex<EventLog>>,
    events: broadcast::Sender<ChangeEvent>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

impl Fixture {
    fn new() -> Self {
        let (events, _) = broadcast::channel(256);
        Self {
            home: tempfile::tempdir().unwrap(),
            watch: JobWatch::default(),
            log: Arc::default(),
            events,
        }
    }
    fn start(&self, stream: StartStream) {
        self.watch
            .ensure_with(self.home.path(), &self.log, &self.events, stream)
            .unwrap();
    }
    async fn ready(&self) {
        let live = self
            .watch
            .current
            .lock_or_recover()
            .as_ref()
            .unwrap()
            .live
            .clone();
        tokio::time::timeout(Duration::from_secs(30), live.notified())
            .await
            .unwrap();
    }
    fn create(&self, checkout: &str) {
        JobStore::at(self.home.path())
            .create(NewJob {
                checkout_id: checkout.into(),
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
    }
}

#[tokio::test]
async fn hs2_wpfws8_native_job_changes_reach_the_replay_ring() {
    let fx = Fixture::new();
    let mut events = fx.events.subscribe();
    fx.start(Box::new(PathWatcher::start));
    fx.ready().await;
    fx.create("synthetic-checkout");
    // HS2-BCKGBW: a saturated `fseventsd` can hold or drop the single create event, so
    // rewrite the same revision file each half second until the watcher reports (the
    // HS2-G64AHV pattern). The rewrite changes no job state, so a delivered change still
    // carries cursor 1; a watcher that never reports still fails at the loaded-Mac bound.
    let revision = fx.home.path().join("jobs/synthetic-checkout/revision");
    let contents = std::fs::read(&revision).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    let event = loop {
        match tokio::time::timeout(Duration::from_millis(500), events.recv()).await {
            Ok(event) => break event.unwrap(),
            Err(_) => {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "no native change in 120 s"
                );
                std::fs::write(&revision, &contents).unwrap();
            }
        }
    };
    assert_eq!(event.kind, CHANGE_KIND);
    assert_eq!(event.store, "synthetic-checkout");
    assert_eq!(event.cursor, Some(1));
    assert!(event.message.is_none());
    assert_eq!(fx.log.lock_or_recover().since(0).0.len(), 1);
    fx.watch.stop();
}

#[tokio::test]
async fn hs2_wpfws8_duplicates_idle_replay_and_shutdown_keep_one_change() {
    let fx = Fixture::new();
    let stream = InProcessStream::default();
    fx.start(stream.start_stream());
    fx.ready().await;
    let mut events = fx.events.subscribe();
    assert!(events.try_recv().is_err(), "idle watcher emits nothing");
    fx.create("synthetic-checkout");
    let path = fx.home.path().join("jobs/synthetic-checkout/revision");
    stream.changed(&path);
    stream.changed(&path);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap()
            .cursor,
        Some(1)
    );
    assert!(events.try_recv().is_err());
    // A disconnected client later replays the change from the same ring.
    let (page, overflow) = fx.log.lock_or_recover().since(0);
    assert!(!overflow);
    assert_eq!(page.len(), 1);
    fx.watch.stop();
    fx.create("second-checkout");
    stream.changed(&fx.home.path().join("jobs/second-checkout/revision"));
    assert!(events.try_recv().is_err(), "stopped watcher cannot publish");
}

#[tokio::test]
async fn hs2_wpfws8_startup_rescan_covers_a_write_before_native_readiness() {
    let fx = Fixture::new();
    let stream = InProcessStream::default();
    let store = JobStore::at(fx.home.path());
    let mut events = fx.events.subscribe();
    fx.start(Box::new(move |paths, handler| {
        // This arrives after the baseline but before any native stream exists.
        store
            .create(NewJob {
                checkout_id: "startup-checkout".into(),
                title: "Synthetic startup".into(),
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
        stream.start(paths, handler)
    }));
    fx.ready().await;
    assert_eq!(events.recv().await.unwrap().store, "startup-checkout");
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn hs2_wpfws8_refused_start_retries_and_reconciles_without_a_network_poll() {
    let fx = Fixture::new();
    let stream = InProcessStream::default();
    let mut attempts = 0;
    let store = JobStore::at(fx.home.path());
    let mut events = fx.events.subscribe();
    fx.start(Box::new(move |paths, handler| {
        attempts += 1;
        if attempts == 1 {
            store
                .create(NewJob {
                    checkout_id: "retry-checkout".into(),
                    title: "Synthetic retry".into(),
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
            return Err(hotsheet_jobs::watch::Error::generic("synthetic refusal"));
        }
        stream.start(paths, handler)
    }));
    fx.ready().await;
    assert_eq!(events.recv().await.unwrap().store, "retry-checkout");
    assert!(events.try_recv().is_err());
}
