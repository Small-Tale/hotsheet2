//! HS2-BDH12X: result notes routed through real Markdown/Git stores linked to a registered
//! checkout on an isolated home. Synthetic tickets and Jobs only.

use std::sync::Arc;

use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, Job, JobKind, ManualClock, NewJob, Outcome,
    ProducerFamily, SequenceIds, StoreConfig, TicketLink,
};
use hotsheet_model::{Ticket, Timestamp, Ulid};
use hotsheet_ticketing::checkouts::TicketSource;
use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata};

use super::*;

struct Fixture {
    home: tempfile::TempDir,
    checkout: String,
    stores: Vec<FsStore>,
    clock: Arc<ManualClock>,
    jobs: JobStore,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let stores: Vec<_> = (0..2)
            .map(|i| {
                FsStore::init_git(
                    home.path().join(format!("store-{i}")),
                    &StoreMetadata::new("HS"),
                )
                .unwrap()
            })
            .collect();
        let checkout = CheckoutRegistry::new(home.path().join("checkouts.json"))
            .register(
                &project,
                Some("project"),
                None,
                stores.iter().map(|s| s.root().to_owned()).collect(),
            )
            .unwrap()
            .id;
        let clock = Arc::new(ManualClock::at(1_000_000));
        let jobs = JobStore::with(
            home.path(),
            clock.clone(),
            Arc::new(SequenceIds::default()),
            StoreConfig::default(),
        );
        Self {
            home,
            checkout,
            stores,
            clock,
            jobs,
        }
    }

    fn connection(&self, source: usize) -> String {
        TicketSource::git(self.stores[source].root()).connection_id
    }

    /// The same ticket id in every store, so only the connection id tells them apart.
    fn ticket_everywhere(&self) -> Ulid {
        let id = Ulid::new();
        for store in &self.stores {
            ops::create(
                store,
                id,
                "HS",
                Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
                NewTicket {
                    title: "Synthetic spawning ticket".into(),
                    ..NewTicket::default()
                },
            )
            .unwrap();
        }
        id
    }

    fn finish(&self, connection_id: &str, native_id: &str, status: FinalStatus) -> Job {
        let job = self
            .jobs
            .create(NewJob {
                checkout_id: self.checkout.clone(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic-tests".into(),
                },
                job_key: "synthetic:key".into(),
                title: "Synthetic private title".into(),
                capabilities: Capabilities::default(),
                ticket: Some(TicketLink {
                    connection_id: connection_id.into(),
                    native_id: native_id.into(),
                }),
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let (_, token) = self
            .jobs
            .acquire(
                &self.checkout,
                &job.id,
                Acquire {
                    owner: "producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        self.clock.advance(7_000);
        self.jobs
            .finish(&self.checkout, &job.id, &token, status, Outcome::default())
            .unwrap()
    }

    fn deliver(&self) -> ResultDelivery {
        deliver_checkout(self.home.path(), &self.jobs, &self.checkout).unwrap()
    }

    fn read(&self, source: usize, id: Ulid) -> Ticket {
        self.stores[source].read_ticket(&id).unwrap()
    }
}

#[test]
fn hs2_bdh12x_routes_by_exact_connection_and_writes_one_note() {
    let fx = Fixture::new();
    let ticket = fx.ticket_everywhere();
    let job = fx.finish(
        &fx.connection(1),
        &ticket.to_string(),
        FinalStatus::Succeeded,
    );
    let report = fx.deliver();
    assert_eq!(report.delivered, vec![job.id.clone()]);
    assert!(fx.read(0, ticket).notes.is_empty());
    let notes = fx.read(1, ticket).notes;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id.to_string(), job.id);
    assert_eq!(notes[0].kind, hotsheet_model::NoteKind::Regular);
    assert!(notes[0].text.contains("## Job result: succeeded"));
    assert!(notes[0].text.contains("Duration: 7s"));
    assert!(!notes[0].text.contains("private"));
    // Retention, restarts and repeated passes never write a second note.
    fx.jobs.prepare_results(&fx.checkout).unwrap();
    assert_eq!(fx.deliver(), ResultDelivery::default());
    let summary = ResultSummary::of(&fx.jobs.get(&fx.checkout, &job.id).unwrap(), true).unwrap();
    let registry = CheckoutRegistry::new(fx.home.path().join("checkouts.json"));
    assert_eq!(deliver_summary(&registry, &summary), Ok(()));
    assert_eq!(fx.read(1, ticket).notes.len(), 1);
}

#[test]
fn hs2_bdh12x_unlinked_unregistered_and_unreachable_sources_keep_results_pending() {
    let fx = Fixture::new();
    let ticket = fx.ticket_everywhere();
    fx.finish("git-not-linked", &ticket.to_string(), FinalStatus::Failed);
    let report = fx.deliver();
    assert_eq!(report.pending[0].code, ResultFailure::Unlinked);

    let moved = fx.finish(&fx.connection(0), &ticket.to_string(), FinalStatus::Failed);
    let aside = fx.home.path().join("moved-store");
    std::fs::rename(fx.stores[0].root(), &aside).unwrap();
    let report = fx.deliver();
    assert_eq!(report.pending.len(), 2);
    assert!(
        report
            .pending
            .iter()
            .any(|skip| skip.job_id == moved.id && skip.code == ResultFailure::Unavailable)
    );
    // The source comes back: the pending result lands once.
    std::fs::rename(&aside, fx.stores[0].root()).unwrap();
    assert_eq!(fx.deliver().delivered, vec![moved.id]);
    assert_eq!(fx.read(0, ticket).notes.len(), 1);

    std::fs::remove_file(fx.home.path().join("checkouts.json")).unwrap();
    let report = fx.deliver();
    assert_eq!(report.pending[0].code, ResultFailure::Unlinked);
}

#[test]
fn hs2_bdh12x_a_missing_ticket_drops_the_result() {
    let fx = Fixture::new();
    for native in [Ulid::new().to_string(), "not-a-ticket-id".to_owned()] {
        fx.finish(&fx.connection(0), &native, FinalStatus::Succeeded);
    }
    let report = fx.deliver();
    assert_eq!(report.dropped.len(), 2);
    assert!(
        report
            .dropped
            .iter()
            .all(|skip| skip.code == ResultFailure::TicketMissing)
    );
    assert!(fx.jobs.pending_results(&fx.checkout).unwrap().is_empty());
}

#[test]
fn hs2_bdh12x_recover_all_delivers_every_checkout_once() {
    let fx = Fixture::new();
    let ticket = fx.ticket_everywhere();
    let job = fx.finish(
        &fx.connection(0),
        &ticket.to_string(),
        FinalStatus::Succeeded,
    );
    let results = recover_all(fx.home.path(), &fx.jobs);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].1.as_ref().unwrap().delivered, vec![job.id]);
    assert!(
        deliver_all(fx.home.path(), &fx.jobs)
            .iter()
            .all(|(_, result)| result.as_ref().unwrap().delivered.is_empty())
    );
    assert_eq!(fx.read(0, ticket).notes.len(), 1);
}

#[test]
fn hs2_bdh12x_deliverer_backs_off_only_while_results_stay_pending() {
    let fx = Fixture::new();
    let ticket = fx.ticket_everywhere();
    let mut deliverer = ResultDeliverer::new(fx.home.path(), fx.jobs.clone());
    deliverer.start(0);
    assert_eq!(deliverer.next_retry_ms(), None);

    let stuck = fx.finish("git-not-linked", &ticket.to_string(), FinalStatus::Failed);
    let first = deliverer.changed(&fx.checkout, 0).unwrap();
    assert_eq!(first.pending[0].job_id, stuck.id);
    assert_eq!(deliverer.next_retry_ms(), Some(FIRST_RETRY_MS));
    // An unrelated change before the retry is due attempts nothing.
    assert_eq!(deliverer.changed(&fx.checkout, 1_000), None);
    deliverer.retry_due(FIRST_RETRY_MS);
    assert_eq!(deliverer.next_retry_ms(), Some(3 * FIRST_RETRY_MS));

    // A new result changes the pending set and is delivered at once.
    let fresh = fx.finish(
        &fx.connection(0),
        &ticket.to_string(),
        FinalStatus::Succeeded,
    );
    let report = deliverer.changed(&fx.checkout, FIRST_RETRY_MS + 1).unwrap();
    assert_eq!(report.delivered, vec![fresh.id]);
    // The same result is still stuck, so its backoff keeps doubling (60s to 120s).
    assert_eq!(
        deliverer.next_retry_ms(),
        Some(FIRST_RETRY_MS + 1 + 4 * FIRST_RETRY_MS)
    );

    // The doubling is capped.
    let mut now = FIRST_RETRY_MS;
    for _ in 0..20 {
        now = deliverer.next_retry_ms().unwrap();
        deliverer.retry_due(now);
    }
    assert_eq!(deliverer.next_retry_ms(), Some(now + MAX_RETRY_MS));

    // Once nothing is pending there is no retry at all.
    fx.jobs.dismiss(&fx.checkout, &stuck.id).unwrap();
    std::fs::remove_file(
        fx.home
            .path()
            .join("job-results")
            .join(&fx.checkout)
            .join(format!("{}.json", stuck.id)),
    )
    .unwrap();
    deliverer.step(now);
    assert_eq!(deliverer.next_retry_ms(), None);
}
