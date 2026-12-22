use std::time::{Duration, Instant};

use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, Job, JobKind, NewJob, Outcome,
    ProducerFamily, TicketLink,
};
use hotsheet_model::{Timestamp, Ulid};
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};

use super::*;
use crate::events::ChangeEvent;

struct Fixture {
    _directory: tempfile::TempDir,
    state: AppState,
    source: FsStore,
    checkout: String,
    ticket: Ulid,
}

impl Fixture {
    fn new() -> Self {
        Self::with_name("project")
    }

    fn with_name(name: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let primary =
            FsStore::init_git(directory.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let home = directory.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let state = AppState::new(primary, "synthetic-secret".into())
            .unwrap()
            .with_machine_home(home.clone())
            .with_checkout_registry(home.join("checkouts.json"));
        let source =
            FsStore::init_git(directory.path().join("source"), &StoreMetadata::new("HS")).unwrap();
        let project = directory.path().join(name);
        std::fs::create_dir(&project).unwrap();
        let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&project, Some("project"), None, vec![source.root().into()])
            .unwrap()
            .id;
        let ticket = ops::create(
            &source,
            Ulid::new(),
            "HS",
            Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            NewTicket {
                title: "Synthetic spawning ticket".into(),
                ..NewTicket::default()
            },
        )
        .unwrap()
        .id;
        Self {
            _directory: directory,
            state,
            source,
            checkout,
            ticket,
        }
    }

    fn finish(&self) -> Job {
        let store = JobStore::at(self.state.machine_home());
        let job = store
            .create(NewJob {
                checkout_id: self.checkout.clone(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic".into(),
                },
                job_key: "synthetic".into(),
                title: "Synthetic private title".into(),
                capabilities: Capabilities::default(),
                ticket: Some(TicketLink {
                    connection_id: TicketSource::git(self.source.root()).connection_id,
                    native_id: self.ticket.to_string(),
                }),
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let (_, token) = store
            .acquire(
                &self.checkout,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        let outcome = Outcome::default();
        // A repeated identical finish is a no-op and must not add a second note.
        for _ in 0..2 {
            store
                .finish(
                    &self.checkout,
                    &job.id,
                    &token,
                    FinalStatus::Succeeded,
                    outcome.clone(),
                )
                .unwrap();
        }
        job
    }

    fn note_ids(&self) -> Vec<String> {
        self.source
            .read_ticket(&self.ticket)
            .unwrap()
            .notes
            .iter()
            .map(|note| note.id.to_string())
            .collect()
    }

    /// Wait for the worker to write `count` notes; it reacts to events, not a timer.
    async fn notes(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let ids = self.note_ids();
            if ids.len() >= count || Instant::now() > deadline {
                return ids;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_bdh12x_server_catches_up_at_startup_and_delivers_on_job_changes() {
    verify_qualified_delivery(Fixture::new()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_v9jf3z_long_registered_checkout_routes_qualified_results() {
    let fx = Fixture::with_name(&"x".repeat(116));
    assert_eq!(fx.checkout.len(), 129);
    verify_qualified_delivery(fx).await;
}

async fn verify_qualified_delivery(fx: Fixture) {
    // A result left pending before this server started.
    let before = fx.finish();
    let _worker = spawn_job_results(fx.state.clone());
    assert_eq!(fx.notes(1).await, vec![before.id.clone()]);

    let after = fx.finish();
    let event = ChangeEvent {
        cursor: None,
        store: fx.checkout.clone(),
        kind: crate::job_watch::CHANGE_KIND.into(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    };
    // A repeated event delivers nothing twice.
    for _ in 0..3 {
        let _ = fx.state.events.send(event.clone());
    }
    let mut ids = fx.notes(2).await;
    ids.sort();
    let mut expected = vec![before.id.clone(), after.id.clone()];
    expected.sort();
    assert_eq!(ids, expected);
    // The note lands before the queue record is removed; wait for the removal too.
    let store = JobStore::at(fx.state.machine_home());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !store.pending_results(&fx.checkout).unwrap().is_empty() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(store.pending_results(&fx.checkout).unwrap().is_empty());
    assert_eq!(fx.note_ids().len(), 2);
}
