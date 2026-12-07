use super::*;
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, Job, JobKind, NewJob, Outcome, ProducerFamily,
};
use hotsheet_notify::EventKind;
use hotsheet_ticketing::{FsStore, StoreMetadata};

/// A server state with an isolated store, machine home and checkout registry.
fn state() -> (tempfile::TempDir, AppState) {
    let directory = tempfile::tempdir().unwrap();
    let store =
        FsStore::init_git(directory.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(directory.path().join("home"))
        .with_checkout_registry(directory.path().join("home/checkouts.json"));
    (directory, state)
}

/// The router's per-checkout snapshot: a baseline first, then one event per terminal
/// move, nothing for a re-read, forgetting removed Jobs, and empty-then-refill.
#[test]
fn hs2_fcbyc8_observing_a_checkout_reports_each_outcome_once() {
    let (_primary, state) = state();
    let store = JobStore::at(state.machine_home());
    let checkout = "app-0123456789ab";
    let create = |title: &str| {
        store
            .create(NewJob {
                checkout_id: checkout.into(),
                title: title.into(),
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
            .unwrap()
    };
    let start = |job: &Job| {
        store
            .acquire(
                checkout,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap()
            .1
    };
    let titles = |state: &AppState| {
        messages(state, checkout)
            .into_iter()
            .map(|message| (message.event, message.title))
            .collect::<Vec<_>>()
    };
    // Empty checkout: the first look is a baseline.
    assert!(titles(&state).is_empty());
    let first = create("First");
    let first_lease = start(&first);
    let second = create("Second");
    let second_lease = start(&second);
    assert!(titles(&state).is_empty(), "running Jobs announce nothing");
    store
        .finish(
            checkout,
            &first.id,
            &first_lease,
            FinalStatus::Succeeded,
            Outcome::default(),
        )
        .unwrap();
    assert_eq!(
        titles(&state),
        [(EventKind::JobFinished, "First succeeded".into())]
    );
    // A re-read of the same state, as for another Job's change, says nothing new.
    assert!(titles(&state).is_empty());
    store
        .finish(
            checkout,
            &second.id,
            &second_lease,
            FinalStatus::Failed,
            Outcome::default(),
        )
        .unwrap();
    assert_eq!(
        titles(&state),
        [(EventKind::JobFailed, "Second failed".into())]
    );
    // A Job created and finished between two looks is still announced.
    let quick = create("Quick");
    let quick_lease = start(&quick);
    store
        .finish(
            checkout,
            &quick.id,
            &quick_lease,
            FinalStatus::Succeeded,
            Outcome::default(),
        )
        .unwrap();
    assert_eq!(
        titles(&state),
        [(EventKind::JobFinished, "Quick succeeded".into())]
    );
    assert_eq!(state.notification_delivery.jobs.lock_or_recover().len(), 3);
}

/// A checkout first seen with Jobs already finished records them silently: startup and a
/// newly added rule never replay old outcomes.
#[test]
fn hs2_fcbyc8_a_baseline_never_replays_finished_jobs() {
    let (_primary, state) = state();
    let store = JobStore::at(state.machine_home());
    let checkout = "app-0123456789ab";
    let job = store
        .create(NewJob {
            checkout_id: checkout.into(),
            title: "Old".into(),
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
    let (_, lease) = store
        .acquire(
            checkout,
            &job.id,
            Acquire {
                owner: "synthetic-producer".into(),
                status: ActiveStatus::Running,
                launch_id: None,
                external: None,
            },
        )
        .unwrap();
    store
        .finish(
            checkout,
            &job.id,
            &lease,
            FinalStatus::Failed,
            Outcome::default(),
        )
        .unwrap();
    seed_all(&state);
    assert!(messages(&state, checkout).is_empty());
    // An unknown checkout id reads as empty and its first look is a baseline too.
    assert!(messages(&state, "other-0123456789ab").is_empty());
}
