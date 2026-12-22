//! Deadline and contention boundaries for the hosting observer (HS2-MY5648).
mod common;

use common::{CHECKOUT, acquire, fixture};
use hotsheet_jobs::{
    ActiveStatus, FinalStatus, Job, NoProbe, Outcome, OwnerProbe, OwnerState, ProducerFamily,
    Status,
};

struct Probe(OwnerState);
impl OwnerProbe for Probe {
    fn owner_state(&self, _: &Job) -> OwnerState {
        self.0
    }
}

#[test]
fn hs2_my5648_deadlines_follow_renewal_evidence_and_actual_retention() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Reported);
    assert_eq!(fx.store.maintenance_deadline(&job, &NoProbe), None);
    let (job, token) = fx
        .store
        .acquire(CHECKOUT, &job.id, acquire("owner", ActiveStatus::Running))
        .unwrap();
    let expiry = job.lease.as_ref().unwrap().expires_ms;
    assert_eq!(fx.store.maintenance_deadline(&job, &NoProbe), Some(expiry));
    fx.clock.set(expiry);
    assert_eq!(
        fx.store
            .maintenance_deadline(&job, &Probe(OwnerState::Alive)),
        None
    );
    assert_eq!(
        fx.store
            .maintenance_deadline(&job, &Probe(OwnerState::Gone)),
        Some(expiry)
    );
    assert_eq!(
        fx.store.maintenance_deadline(&job, &NoProbe),
        Some(expiry + fx.store.config().lost_after_ms)
    );
    fx.store.renew(CHECKOUT, &job.id, &token).unwrap();
    let renewed = fx.get(&job.id);
    assert_eq!(
        fx.store.maintenance_deadline(&renewed, &NoProbe),
        Some(expiry + fx.store.config().lease_ms)
    );
    fx.clock.advance(100_000);
    assert!(
        fx.store
            .try_reconcile(CHECKOUT, &Probe(OwnerState::Alive))
            .unwrap()
            .unwrap()
            .lost
            .is_empty()
    );
    assert_eq!(fx.get(&job.id).status, Status::Running);
    fx.store.try_reconcile(CHECKOUT, &NoProbe).unwrap().unwrap();
    let lost = fx.get(&job.id);
    let retain = lost.finished_ms.unwrap() + fx.store.config().retain_failed_ms;
    assert_eq!(fx.store.maintenance_deadline(&lost, &NoProbe), Some(retain));
    fx.clock.set(retain - 1);
    assert!(
        fx.store
            .try_reconcile(CHECKOUT, &NoProbe)
            .unwrap()
            .unwrap()
            .removed
            .is_empty()
    );
    fx.clock.set(retain);
    assert_eq!(
        fx.store
            .try_reconcile(CHECKOUT, &NoProbe)
            .unwrap()
            .unwrap()
            .removed,
        [job.id]
    );
    assert!(fx.store.list(CHECKOUT).unwrap().jobs.is_empty());

    for status in [
        Some(FinalStatus::Succeeded),
        None,
        Some(FinalStatus::Failed),
    ] {
        let job = fx.create(ProducerFamily::Reported);
        let (_, token) = fx
            .store
            .acquire(CHECKOUT, &job.id, acquire("owner", ActiveStatus::Running))
            .unwrap();
        let outcome = Outcome {
            summary: None,
            refs: Default::default(),
        };
        let job = match status {
            Some(status) => fx.store.finish(CHECKOUT, &job.id, &token, status, outcome),
            None => fx.store.confirm_cancel(CHECKOUT, &job.id, &token, outcome),
        }
        .unwrap();
        let window = if job.status == Status::Failed {
            fx.store.config().retain_failed_ms
        } else {
            fx.store.config().retain_succeeded_ms
        };
        assert_eq!(
            fx.store.maintenance_deadline(&job, &NoProbe),
            Some(fx.store.now_ms() + window)
        );
    }
}

#[test]
fn hs2_my5648_busy_checkout_does_not_block_and_reconciles_after_release() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Owned);
    fx.store
        .acquire(CHECKOUT, &job.id, acquire("owner", ActiveStatus::Running))
        .unwrap();
    fx.clock.advance(100_000);
    let file = std::fs::File::open(fx.store.checkout_dir(CHECKOUT).unwrap().join(".lock")).unwrap();
    file.lock().unwrap();
    assert_eq!(fx.store.try_reconcile(CHECKOUT, &NoProbe).unwrap(), None);
    assert_eq!(fx.get(&job.id).status, Status::Running);
    drop(file);
    assert_eq!(
        fx.store
            .try_reconcile(CHECKOUT, &NoProbe)
            .unwrap()
            .unwrap()
            .lost,
        [job.id]
    );
    assert_eq!(
        fx.store.try_reconcile("absent", &NoProbe).unwrap(),
        Some(Default::default())
    );
    assert!(!fx.store.checkout_dir("absent").unwrap().exists());
}

#[test]
fn hs2_amf5b5_observe_reads_revision_and_jobs_only_outside_a_producer_write() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Reported);
    let (revision, listing) = fx.store.try_observe(CHECKOUT, &NoProbe).unwrap().unwrap();
    assert_eq!(revision, fx.store.revision(CHECKOUT).unwrap());
    assert_eq!(
        listing
            .jobs
            .iter()
            .map(|job| job.id.clone())
            .collect::<Vec<_>>(),
        [job.id]
    );
    // A producer mid-write holds the checkout lock: the observer neither waits nor reads.
    let file = std::fs::File::open(fx.store.checkout_dir(CHECKOUT).unwrap().join(".lock")).unwrap();
    file.lock().unwrap();
    assert!(fx.store.try_observe(CHECKOUT, &NoProbe).unwrap().is_none());
    drop(file);
    assert!(fx.store.try_observe(CHECKOUT, &NoProbe).unwrap().is_some());
    let (revision, listing) = fx.store.try_observe("absent", &NoProbe).unwrap().unwrap();
    assert_eq!((revision, listing.jobs.len()), (0, 0));
    assert!(!fx.store.checkout_dir("absent").unwrap().exists());
}

#[test]
fn hs2_yt619z_stopping_attachment_interrupts_only_a_contended_checkout() {
    use hotsheet_jobs::JobError;
    use std::sync::{atomic::AtomicBool, mpsc};
    use std::time::Duration;

    let fx = fixture();
    let job = fx.create(ProducerFamily::Owned);
    let (_, token) = fx
        .store
        .acquire(CHECKOUT, &job.id, acquire("owner", ActiveStatus::Running))
        .unwrap();
    let stopping = AtomicBool::new(true);
    let file = std::fs::File::open(fx.store.checkout_dir(CHECKOUT).unwrap().join(".lock")).unwrap();
    file.lock().unwrap();
    let (sent, received) = mpsc::channel();
    let result = std::thread::scope(|scope| {
        let producer = scope.spawn(|| {
            sent.send(fx.store.attach_launch_with_stop(
                CHECKOUT,
                &job.id,
                &token,
                "synthetic-launch",
                Some(&stopping),
            ))
            .unwrap()
        });
        let result = received.recv_timeout(Duration::from_secs(2));
        drop(file); // A regression must fail without stranding the producer.
        producer.join().unwrap();
        result
    });
    assert!(
        matches!(result.unwrap(), Err(JobError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted)
    );
    assert!(fx.get(&job.id).lease.unwrap().launch_id.is_none());
    let attached = fx
        .store
        .attach_launch_with_stop(
            CHECKOUT,
            &job.id,
            &token,
            "synthetic-launch",
            Some(&stopping),
        )
        .unwrap();
    assert_eq!(
        attached.lease.unwrap().launch_id.as_deref(),
        Some("synthetic-launch")
    );
}
