use super::*;
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, JobKind, LeaseToken, NewJob,
    Outcome as JobOutcome, ProducerFamily,
};
use serde_json::json;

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
    finished.outcome = Some(JobOutcome {
        summary: Some("synthetic local output that must not leave the machine".into()),
        ..JobOutcome::default()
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

fn new_job(store: &JobStore, checkout: &str, title: &str) -> (Job, LeaseToken) {
    let job = store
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
        .unwrap();
    let (job, lease) = store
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
    (job, lease)
}

fn finish(store: &JobStore, job: &Job, lease: &LeaseToken, status: FinalStatus) -> Job {
    store
        .finish(
            &job.checkout_id,
            &job.id,
            lease,
            status,
            JobOutcome::default(),
        )
        .unwrap()
}

/// HS2-N60FGT: the first observer to claim an outcome announces it; a second, in this or
/// another process, does not. Claims of Jobs that left the store are dropped.
#[test]
fn hs2_n60fgt_an_outcome_is_claimed_once_and_forgotten_with_its_job() {
    let home = tempfile::tempdir().unwrap();
    let store = JobStore::at(home.path());
    let checkout = "app-0123456789ab";
    let (job, lease) = new_job(&store, checkout, "Build");
    let finished = finish(&store, &job, &lease, FinalStatus::Failed);
    assert!(claim_outcome(home.path(), &finished).unwrap());
    assert!(!claim_outcome(home.path(), &finished).unwrap());
    // Another status of the same Job is another outcome.
    let mut lost = finished.clone();
    lost.status = Status::Lost;
    assert!(claim_outcome(home.path(), &lost).unwrap());

    let (other, other_lease) = new_job(&store, checkout, "Other");
    let other = finish(&store, &other, &other_lease, FinalStatus::Succeeded);
    assert!(claim_outcome(home.path(), &other).unwrap());
    let claims = || {
        let mut names: Vec<String> = std::fs::read_dir(home.path().join(CLAIMS).join(checkout))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    assert_eq!(claims().len(), 3);
    forget_claims(home.path(), checkout, &HashSet::from([other.id.as_str()]));
    assert_eq!(claims(), [format!("{}.succeeded", other.id)]);
    // A checkout with no claims, and an empty present set, are both fine.
    forget_claims(home.path(), "none-0123456789ab", &HashSet::new());
    forget_claims(home.path(), checkout, &HashSet::new());
    assert!(claims().is_empty());
    // Once forgotten, a Job with the same id could be announced again.
    assert!(claim_outcome(home.path(), &other).unwrap());
}

#[test]
fn hs2_v9jf3z_long_checkout_claims_are_independent_and_cleanup_keeps_binding() {
    let home = tempfile::tempdir().unwrap();
    let store = JobStore::at(home.path());
    let first = format!("{}-0123456789ab", "x".repeat(116));
    let second = format!("{}-9876543210ab", "x".repeat(116));
    let root = home.path().join(CLAIMS);
    let (a, lease) = new_job(&store, &first, "First");
    let a = finish(&store, &a, &lease, FinalStatus::Failed);
    let (b, lease) = new_job(&store, &second, "Second");
    let b = finish(&store, &b, &lease, FinalStatus::Failed);
    let dir = hotsheet_jobs::checkout_storage_dir(&root, &first).unwrap();
    assert!(claim_outcome(home.path(), &a).unwrap());
    assert!(claim_outcome(home.path(), &b).unwrap());
    assert!(!claim_outcome(home.path(), &a).unwrap());
    forget_claims(home.path(), &first, &HashSet::new());
    let marker = dir.with_extension("checkout-id");
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), first);
    assert!(claim_outcome(home.path(), &a).unwrap());
    assert!(!claim_outcome(home.path(), &b).unwrap());

    // A conflicting marker must neither release another checkout's claims nor announce again.
    std::fs::write(&marker, &second).unwrap();
    forget_claims(home.path(), &first, &HashSet::new());
    assert!(!claim_outcome(home.path(), &a).unwrap());
    assert!(dir.join(format!("{}.failed", a.id)).exists());
    assert!(!claim_outcome(home.path(), &b).unwrap());
}

fn write_config(home: &Path, events: &[&str], enabled: bool) {
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(
        NotificationConfig::path(home),
        json!({
            "version": 1,
            "channels": [{
                "id": "fixture",
                "notifier": "ntfy",
                "settings": {"server": "http://127.0.0.1:1", "topic": "fixture"}
            }],
            "rules": [{"id": "jobs", "channels": ["fixture"], "events": events, "enabled": enabled}]
        })
        .to_string(),
    )
    .unwrap();
}

/// HS2-N60FGT: a one-shot command observes only when a rule wants Job events and no live
/// server registered on the machine home; the server's router announces otherwise.
#[test]
fn hs2_n60fgt_one_shot_observation_needs_a_job_rule_and_no_live_server() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().join("machine-home");
    assert!(JobOutcomes::before(&home).is_none(), "no configuration");
    write_config(&home, &["ticket.status_changed"], true);
    assert!(JobOutcomes::before(&home).is_none(), "no Job rule");
    write_config(&home, &["job.failed"], false);
    assert!(JobOutcomes::before(&home).is_none(), "a disabled Job rule");
    write_config(&home, &["job.finished"], true);
    assert!(JobOutcomes::before(&home).is_some());
    assert!(!server_running(&home));

    let instances = home.join("instances");
    std::fs::create_dir_all(&instances).unwrap();
    std::fs::write(instances.join("garbage.json"), "not json").unwrap();
    std::fs::write(
        instances.join("dead.json"),
        json!({"pid": u64::MAX}).to_string(),
    )
    .unwrap();
    assert!(!server_running(&home), "unreadable and dead records");
    assert!(JobOutcomes::before(&home).is_some());
    std::fs::write(
        instances.join("live.json"),
        json!({"pid": std::process::id()}).to_string(),
    )
    .unwrap();
    assert!(server_running(&home));
    assert!(JobOutcomes::before(&home).is_none(), "a live server");
}

/// HS2-N60FGT: the monitor's observer keeps a baseline while no rule wants Job events or a
/// server runs, so neither a newly added rule nor a server that stops replays old outcomes.
#[test]
fn hs2_n60fgt_monitor_steps_keep_a_silent_baseline() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine-home");
    let store = JobStore::at(&home);
    let checkout = "app-0123456789ab";
    let mut outcomes = JobOutcomes::new(&home);
    let (job, lease) = new_job(&store, checkout, "Build");
    write_config(&home, &["ticket.status_changed"], true);
    outcomes.step();
    assert!(
        outcomes.snapshots.is_empty(),
        "no Job rule: nothing tracked"
    );
    finish(&store, &job, &lease, FinalStatus::Failed);

    // The rule arrives after the failure: the first step is a baseline and claims nothing.
    write_config(&home, &["job.failed"], true);
    outcomes.step();
    assert_eq!(outcomes.snapshots.len(), 1);
    assert!(!home.join(CLAIMS).join(checkout).exists());

    // A live server owns announcements; the monitor only follows along.
    let instances = home.join("instances");
    std::fs::create_dir_all(&instances).unwrap();
    std::fs::write(
        instances.join("live.json"),
        json!({"pid": std::process::id()}).to_string(),
    )
    .unwrap();
    let (second, second_lease) = new_job(&store, checkout, "Second");
    outcomes.step();
    let second = finish(&store, &second, &second_lease, FinalStatus::Failed);
    outcomes.step();
    assert_eq!(outcomes.snapshots.len(), 2);
    assert!(
        claim_outcome(&home, &second).unwrap(),
        "the monitor left the outcome to the server"
    );
}

/// HS2-N60FGT: once every checkout was enumerated, a checkout that gets its first Job later
/// is compared from nothing; before that, a first look is still only a baseline.
#[test]
fn hs2_n60fgt_a_new_checkout_after_a_complete_baseline_still_announces() {
    let home = tempfile::tempdir().unwrap();
    let store = JobStore::at(home.path());
    let (job, lease) = new_job(&store, "new-0123456789ab", "First ever");
    let failed = finish(&store, &job, &lease, FinalStatus::Failed);

    let mut partial = JobSnapshots::default();
    assert!(
        partial
            .observe("new-0123456789ab", vec![failed.clone()])
            .is_empty()
    );

    let mut complete = JobSnapshots::default();
    complete.mark_complete();
    let outcomes = complete.observe("new-0123456789ab", vec![failed.clone()]);
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0].0, EventKind::JobFailed);
    assert!(
        complete
            .observe("new-0123456789ab", vec![failed])
            .is_empty()
    );

    // The one-shot path: the checkout had no Jobs before the command.
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine-home");
    write_config(&home, &["job.failed"], true);
    let before = JobOutcomes::before(&home).unwrap();
    let store = JobStore::at(&home);
    let (job, lease) = new_job(&store, "fresh-0123456789ab", "Fresh");
    let failed = finish(&store, &job, &lease, FinalStatus::Failed);
    // The fixture channel cannot be reached; the claim shows the outcome was announced.
    before.after();
    assert!(!claim_outcome(&home, &failed).unwrap());
}

#[test]
fn hs2_yt619z_program_jobs_notify_failure_only_without_affecting_other_kinds() {
    let mut snapshots = JobSnapshots::default();
    snapshots.mark_complete();
    let checkout = "app-0123456789ab";
    for (family, name, status, expected) in [
        (
            ProducerFamily::Owned,
            PROJECT_COMMAND_KIND,
            Status::Succeeded,
            None,
        ),
        (
            ProducerFamily::Owned,
            PROJECT_COMMAND_KIND,
            Status::Cancelled,
            None,
        ),
        (
            ProducerFamily::Owned,
            PROJECT_COMMAND_KIND,
            Status::Failed,
            Some(EventKind::JobFailed),
        ),
        (
            ProducerFamily::Owned,
            PROJECT_COMMAND_KIND,
            Status::Lost,
            Some(EventKind::JobFailed),
        ),
        (
            ProducerFamily::Owned,
            "command",
            Status::Succeeded,
            Some(EventKind::JobFinished),
        ),
        (
            ProducerFamily::Reported,
            PROJECT_COMMAND_KIND,
            Status::Succeeded,
            Some(EventKind::JobFinished),
        ),
    ] {
        let mut current = job(Status::Running, Some(2_000), None);
        current.kind = JobKind {
            family,
            name: name.into(),
        };
        assert!(
            snapshots
                .observe(checkout, vec![current.clone()])
                .is_empty()
        );
        current.status = status;
        current.finished_ms = Some(3_000);
        let actual: Vec<_> = snapshots
            .observe(checkout, vec![current.clone()])
            .into_iter()
            .map(|(kind, _)| kind)
            .collect();
        assert_eq!(actual, expected.into_iter().collect::<Vec<_>>());
        assert!(snapshots.observe(checkout, vec![current]).is_empty());
    }
}
