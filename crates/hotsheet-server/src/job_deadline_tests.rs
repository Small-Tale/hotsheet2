use super::*;
use hotsheet_jobs::{
    Acquire, ActiveStatus, ExternalRef, FinalStatus, Job, LeaseToken, ManualClock, Outcome,
    SequenceIds, Status, StoreConfig,
};
use hotsheet_process_journal::{ExitReason, LaunchMeta, Purpose};

struct Controlled {
    fx: Fixture,
    clock: Arc<ManualClock>,
    store: JobStore,
    stream: InProcessStream,
}

impl Controlled {
    async fn new() -> Self {
        let fx = Fixture::new();
        let clock = Arc::new(ManualClock::at(1_000));
        let store = JobStore::with(
            fx.home.path(),
            clock.clone(),
            Arc::new(SequenceIds::default()),
            StoreConfig {
                lease_ms: 10,
                lost_after_ms: 20,
                retain_succeeded_ms: 30,
                retain_failed_ms: 40,
                ..StoreConfig::default()
            },
        );
        let stream = InProcessStream::default();
        fx.watch
            .ensure_store(
                fx.home.path(),
                &fx.log,
                &fx.events,
                stream.start_stream(),
                store.clone(),
            )
            .unwrap();
        fx.ready().await;
        Self {
            fx,
            clock,
            store,
            stream,
        }
    }

    fn running(&self, family: ProducerFamily, launch_id: Option<String>) -> (Job, LeaseToken) {
        let external = (family == ProducerFamily::Watch).then(|| ExternalRef {
            system: "synthetic".into(),
            id: "one".into(),
        });
        let job = self
            .store
            .create(NewJob {
                checkout_id: "synthetic".into(),
                title: "Synthetic Job".into(),
                job_key: "synthetic".into(),
                kind: JobKind {
                    family,
                    name: "synthetic".into(),
                },
                capabilities: Capabilities::default(),
                ticket: None,
                external: external.clone(),
                retry_of: None,
                url: None,
            })
            .unwrap();
        self.store
            .acquire(
                "synthetic",
                &job.id,
                Acquire {
                    owner: "synthetic".into(),
                    status: ActiveStatus::Running,
                    launch_id,
                    external,
                },
            )
            .unwrap()
    }

    fn changed(&self) {
        self.stream
            .changed(&self.fx.home.path().join("jobs/synthetic/revision"));
    }

    fn at(&self, now: u64) {
        self.clock.set(now);
        self.fx.watch.wake_deadlines();
    }

    fn get(&self, job: &Job) -> Job {
        self.store.get("synthetic", &job.id).unwrap()
    }
}

async fn changed(events: &mut broadcast::Receiver<ChangeEvent>) -> ChangeEvent {
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(event.kind, CHANGE_KIND);
    assert_eq!(event.store, "synthetic");
    assert!(event.id.is_empty() && event.slug.is_empty() && event.message.is_none());
    event
}

#[tokio::test]
async fn hs2_my5648_scan_crossing_expiry_keeps_the_stalled_deadline() {
    struct AdvancingClock(AtomicU64);
    impl hotsheet_jobs::Clock for AdvancingClock {
        fn now_ms(&self) -> u64 {
            self.0.fetch_add(1, Ordering::SeqCst)
        }
    }
    let fx = Controlled::new().await;
    fx.running(ProducerFamily::Reported, None);
    let store = JobStore::with(
        fx.fx.home.path(),
        Arc::new(AdvancingClock(AtomicU64::new(1_009))),
        Arc::new(SequenceIds::default()),
        StoreConfig::default(),
    );
    let scan = Snapshot::read(&store, fx.fx.home.path(), false).unwrap();
    assert_eq!(scan.seen["synthetic"].jobs[0].2, Liveness::Live);
    assert_eq!(scan.deadline, Some(1_010));
}

#[tokio::test]
async fn hs2_my5648_failed_scan_after_rollback_preserves_error_backoff() {
    let fx = Controlled::new().await;
    let jobs = fx.fx.home.path().join("jobs");
    let saved = fx.fx.home.path().join("saved-jobs");
    std::fs::rename(&jobs, &saved).unwrap();
    std::fs::write(&jobs, b"synthetic read failure").unwrap();
    fx.clock.set(900);
    {
        let current = fx.fx.watch.current.lock_or_recover();
        let snapshot = &current.as_ref().unwrap().snapshot;
        snapshot.reconcile();
        assert_eq!(snapshot.observed_ms.load(Ordering::Acquire), 900);
        assert_eq!(*snapshot.deadline.lock_or_recover(), Some(30_900));
    }
    std::fs::remove_file(&jobs).unwrap();
    std::fs::rename(&saved, &jobs).unwrap();
    fx.fx.watch.stop();
}

#[tokio::test]
async fn hs2_2458de_read_error_supersedes_a_pending_busy_retry() {
    let fx = Controlled::new().await;
    let mut events = fx.fx.events.subscribe();
    let (job, _) = fx.running(ProducerFamily::Reported, None);
    fx.changed();
    changed(&mut events).await;
    let snapshot = fx
        .fx
        .watch
        .current
        .lock_or_recover()
        .as_ref()
        .unwrap()
        .snapshot
        .clone();
    let lock =
        std::fs::File::open(fx.store.checkout_dir("synthetic").unwrap().join(".lock")).unwrap();
    lock.lock().unwrap();
    fx.changed();
    assert!(snapshot.retry_busy.load(Ordering::Acquire));

    let jobs = fx.fx.home.path().join("jobs");
    let saved = fx.fx.home.path().join("saved-jobs");
    {
        // Keep the worker from making a clean scan between releasing the lock and the read error.
        let _seen = snapshot.seen.lock_or_recover();
        drop(lock);
        std::fs::rename(&jobs, &saved).unwrap();
        std::fs::write(&jobs, b"synthetic read failure").unwrap();
    }
    let retry_at = fx.store.now_ms() + 30_000;
    {
        let (deadline, _) = snapshot
            .wake
            .wait_timeout_while(
                snapshot.deadline.lock_or_recover(),
                Duration::from_secs(5),
                |deadline| *deadline != Some(retry_at),
            )
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(*deadline, Some(retry_at));
        assert!(!snapshot.retry_busy.load(Ordering::Acquire));
    }
    assert!(events.try_recv().is_err());

    std::fs::remove_file(&jobs).unwrap();
    std::fs::rename(&saved, &jobs).unwrap();
    fx.at(retry_at);
    changed(&mut events).await;
    let recovered = fx.get(&job);
    assert_eq!(recovered.status, Status::Lost);
    assert_eq!(recovered.finished_ms, Some(retry_at));
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn hs2_my5648_idle_deadlines_publish_stalled_renewed_lost_retained_and_refilled() {
    let fx = Controlled::new().await;
    let mut events = fx.fx.events.subscribe();
    let (job, token) = fx.running(ProducerFamily::Reported, None);
    fx.changed();
    changed(&mut events).await;
    let revision = fx.store.revision("synthetic").unwrap();
    fx.at(1_010);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).liveness(fx.store.now_ms()), Liveness::Stalled);
    assert_eq!(fx.store.revision("synthetic").unwrap(), revision);
    fx.at(1_005);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).liveness(fx.store.now_ms()), Liveness::Live);
    fx.at(1_010);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).liveness(fx.store.now_ms()), Liveness::Stalled);
    fx.store.renew("synthetic", &job.id, &token).unwrap();
    fx.changed();
    changed(&mut events).await;
    assert_eq!(fx.get(&job).liveness(fx.store.now_ms()), Liveness::Live);
    fx.at(1_020);
    changed(&mut events).await;
    fx.at(1_040);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).status, Status::Lost);
    assert!(fx.store.renew("synthetic", &job.id, &token).is_err());
    fx.at(1_080);
    changed(&mut events).await;
    assert!(fx.store.list("synthetic").unwrap().jobs.is_empty());
    let (next, token) = fx.running(ProducerFamily::Reported, None);
    fx.store
        .finish(
            "synthetic",
            &next.id,
            &token,
            FinalStatus::Succeeded,
            Outcome {
                summary: None,
                refs: Default::default(),
            },
        )
        .unwrap();
    fx.changed();
    changed(&mut events).await;
    fx.at(1_110);
    changed(&mut events).await;
    assert!(fx.store.list("synthetic").unwrap().jobs.is_empty());
    fx.fx.watch.stop();
    fx.at(2_000);
    fx.running(ProducerFamily::Reported, None);
    fx.changed();
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn hs2_my5648_reattached_watch_does_not_keep_its_old_retention_deadline() {
    let fx = Controlled::new().await;
    let mut events = fx.fx.events.subscribe();
    let (job, _) = fx.running(ProducerFamily::Watch, None);
    fx.changed();
    changed(&mut events).await;
    fx.at(1_030);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).status, Status::Lost);
    let (_, token) = fx
        .store
        .acquire(
            "synthetic",
            &job.id,
            Acquire {
                owner: "replacement".into(),
                status: ActiveStatus::Waiting,
                launch_id: None,
                external: job.external.clone(),
            },
        )
        .unwrap();
    fx.changed();
    changed(&mut events).await;
    // Keep the replacement lease live while crossing the old retention window.
    // Jumping directly past its grace deadline races legitimate reconciliation.
    for now in [1_038, 1_046, 1_054, 1_062, 1_069] {
        fx.clock.set(now);
        fx.store.renew("synthetic", &job.id, &token).unwrap();
        fx.changed();
        changed(&mut events).await;
    }
    fx.at(1_070);
    fx.changed();
    assert!(events.try_recv().is_err());
    assert_eq!(fx.get(&job).status, Status::Waiting);
    assert_eq!(fx.get(&job).finished_ms, None);
}

fn launch(journal: &ProcessJournal) -> String {
    journal
        .start(LaunchMeta {
            pid: 1,
            supervisor_pid: 1,
            supervisor: "synthetic".into(),
            purpose: Purpose::CliExternal,
            project_id: None,
            session_id: None,
            binary_revision: None,
        })
        .unwrap()
        .launch_id
}

#[tokio::test]
async fn hs2_my5648_journal_writes_use_fresh_exact_launch_evidence() {
    let fx = Controlled::new().await;
    let journal = ProcessJournal::at(fx.fx.home.path());
    let actual = launch(&journal);
    let unrelated = launch(&journal);
    let mut events = fx.fx.events.subscribe();
    let (job, _) = fx.running(ProducerFamily::Owned, Some(actual.clone()));
    fx.changed();
    changed(&mut events).await;
    fx.at(1_010);
    changed(&mut events).await;
    journal.finish(&unrelated, ExitReason::Completed).unwrap();
    fx.stream.changed(
        &fx.fx
            .home
            .path()
            .join(format!("processes/{unrelated}.json")),
    );
    assert!(events.try_recv().is_err());
    assert_eq!(fx.get(&job).status, Status::Running);
    journal.finish(&actual, ExitReason::Completed).unwrap();
    fx.stream
        .changed(&fx.fx.home.path().join(format!("processes/{actual}.json")));
    changed(&mut events).await;
    assert_eq!(fx.get(&job).status, Status::Lost);
}

#[tokio::test]
async fn hs2_my5648_bad_journal_keeps_grace_and_unknown_job_versions_survive() {
    let fx = Controlled::new().await;
    let journal = ProcessJournal::at(fx.fx.home.path());
    let id = launch(&journal);
    journal.finish(&id, ExitReason::Completed).unwrap();
    std::fs::write(fx.fx.home.path().join("processes/damaged.json"), b"{").unwrap();
    let mut events = fx.fx.events.subscribe();
    let (job, _) = fx.running(ProducerFamily::Owned, Some(id));
    fx.changed();
    changed(&mut events).await;
    fx.at(1_010);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).status, Status::Running);
    let (future, _) = fx.running(ProducerFamily::Reported, None);
    let path = fx
        .store
        .checkout_dir("synthetic")
        .unwrap()
        .join(&future.id)
        .join("job.json");
    let mut value = serde_json::to_value(&future).unwrap();
    value["version"] = serde_json::json!(99);
    let bytes = serde_json::to_vec(&value).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    fx.changed();
    changed(&mut events).await;
    fx.at(1_030);
    changed(&mut events).await;
    assert_eq!(fx.get(&job).status, Status::Lost);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[tokio::test]
async fn hs2_my5648_busy_checkout_cannot_hold_shutdown() {
    let fx = Controlled::new().await;
    let (job, _) = fx.running(ProducerFamily::Reported, None);
    fx.changed();
    let file =
        std::fs::File::open(fx.store.checkout_dir("synthetic").unwrap().join(".lock")).unwrap();
    file.lock().unwrap();
    fx.clock.set(1_030);
    fx.changed();
    fx.fx.watch.stop();
    assert_eq!(fx.get(&job).status, Status::Running);
    drop(file);
}

#[tokio::test]
async fn hs2_amf5b5_a_scan_never_fingerprints_a_checkout_a_producer_is_writing() {
    let fx = Controlled::new().await;
    fx.running(ProducerFamily::Reported, None);
    let settled = Snapshot::read(&fx.store, fx.fx.home.path(), true).unwrap();
    assert!(settled.busy.is_empty());
    let revision = settled.seen["synthetic"].revision;
    // A create saves the Job before it bumps the revision, both under the checkout
    // lock. A scan during that write keeps the checkout out of its view and retries.
    let lock =
        std::fs::File::open(fx.store.checkout_dir("synthetic").unwrap().join(".lock")).unwrap();
    lock.lock().unwrap();
    let busy = Snapshot::read(&fx.store, fx.fx.home.path(), true).unwrap();
    assert!(busy.busy.contains("synthetic"));
    assert!(!busy.seen.contains_key("synthetic"));
    // The re-read is a real-time retry in the deadline loop, not a store-clock deadline.
    assert_eq!(busy.deadline, None);
    drop(lock);
    let after = Snapshot::read(&fx.store, fx.fx.home.path(), true).unwrap();
    assert!(after.busy.is_empty());
    assert_eq!(after.seen["synthetic"].revision, revision);
}

#[tokio::test]
async fn hs2_amf5b5_a_busy_scan_is_read_again_while_the_store_clock_stands_still() {
    let fx = Controlled::new().await;
    let mut events = fx.fx.events.subscribe();
    // The Job is written, but the watcher hears of it only while the producer still
    // holds the checkout lock.
    fx.running(ProducerFamily::Reported, None);
    let lock =
        std::fs::File::open(fx.store.checkout_dir("synthetic").unwrap().join(".lock")).unwrap();
    lock.lock().unwrap();
    fx.changed();
    assert!(
        tokio::time::timeout(Duration::from_millis(300), events.recv())
            .await
            .is_err(),
        "a busy checkout is not fingerprinted"
    );
    drop(lock);
    // The manual clock never moves, yet the retry reads it once the lock is free.
    changed(&mut events).await;
    assert_eq!(fx.store.now_ms(), 1_000);
}
