use super::*;
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, JobKind, NewJob, Outcome, ProducerFamily,
};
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

#[test]
fn hs2_fcbyc8_only_the_move_into_success_failure_or_loss_raises_an_event() {
    use Status::*;
    let open = [None, Some(Queued), Some(Running), Some(Waiting)];
    for previous in open {
        assert_eq!(
            outcome_event(previous, Succeeded),
            Some(EventKind::JobFinished)
        );
        assert_eq!(outcome_event(previous, Failed), Some(EventKind::JobFailed));
        assert_eq!(outcome_event(previous, Lost), Some(EventKind::JobFailed));
        // A person asked for the cancellation; nothing to announce.
        assert_eq!(outcome_event(previous, Cancelled), None);
        for active in [Queued, Running, Waiting] {
            assert_eq!(outcome_event(previous, active), None);
        }
    }
    // A finished Job never announces again, whatever it is re-read as.
    for previous in [Succeeded, Failed, Cancelled, Lost] {
        for current in Status::ALL {
            assert_eq!(outcome_event(Some(previous), current), None);
        }
    }
}

fn job(status: Status, started: Option<u64>, finished: Option<u64>) -> Job {
    let home = tempfile::tempdir().unwrap();
    let mut job = JobStore::at(home.path())
        .create(NewJob {
            checkout_id: "app-0123456789ab".into(),
            title: "  Synthetic build  ".into(),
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
    job.status = status;
    job.created_ms = 1_000;
    job.started_ms = started;
    job.finished_ms = finished;
    job
}

#[test]
fn hs2_fcbyc8_messages_carry_title_outcome_and_duration_only() {
    let mut finished = job(Status::Succeeded, Some(2_000), Some(2_000 + 3_725_000));
    finished.outcome = Some(Outcome {
        summary: Some("synthetic local output that must not leave the machine".into()),
        ..Outcome::default()
    });
    let message = job_message(EventKind::JobFinished, &finished, "demo");
    assert_eq!(message.title, "Synthetic build succeeded");
    assert_eq!(
        message.body,
        "Job **Synthetic build** succeeded in Hot Sheet project **demo** after 1h 2m."
    );
    assert!(!message.body.contains("synthetic local output"));
    assert_eq!(message.severity, Severity::Success);
    assert_eq!(message.project.as_deref(), Some("app-0123456789ab"));
    assert_eq!(message.checkouts, ["app-0123456789ab"]);
    assert_eq!(message.project_name.as_deref(), Some("demo"));
    assert_eq!(
        message.dedupe_key,
        Some(format!("job:{}:succeeded", finished.id))
    );

    // No start: the duration counts from creation.
    let failed = job(Status::Failed, None, Some(1_000 + 252_000));
    let message = job_message(EventKind::JobFailed, &failed, "demo");
    assert_eq!(message.title, "Synthetic build failed");
    assert!(message.body.ends_with("after 4m 12s."), "{}", message.body);
    assert_eq!(message.severity, Severity::Error);

    let mut lost = job(Status::Lost, Some(5_000), Some(50_000));
    lost.title = String::new();
    let message = job_message(EventKind::JobFailed, &lost, "demo");
    assert_eq!(message.title, "A Job stopped reporting");
    assert!(message.body.ends_with("after 45s."), "{}", message.body);

    // A finish recorded before its start reads as no duration rather than a wrapped one.
    let skewed = job(Status::Succeeded, Some(9_000), Some(8_000));
    assert_eq!(duration_text(&skewed), None);
    assert!(
        job_message(EventKind::JobFinished, &skewed, "demo")
            .body
            .ends_with("project **demo**.")
    );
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
    assert_eq!(
        state
            .notification_delivery
            .jobs
            .lock_or_recover()
            .statuses
            .len(),
        3
    );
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
