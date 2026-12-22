//! HS2-V9JF3Z: native path components are smaller than readable checkout identities.
mod common;

use std::fs;
use std::sync::Barrier;
use std::time::Duration;

use common::{acquire, fixture, new_job};
use hotsheet_jobs::{
    ActiveStatus, FeedLine, FinalStatus, JobError, JobStore, JobUpdate, KeptWaiter, NoProbe,
    Outcome, ProducerFamily, ResultFailure, Status, TicketLink, bound_checkout_storage_dir,
    checkout_storage_dir, prepare_checkout_storage_dir,
};

fn checkout(length: usize) -> String {
    format!("{}-0123456789ab", "x".repeat(length - 13))
}

#[test]
fn hs2_v9jf3z_bindings_survive_interruption_and_keep_short_paths() {
    let fx = fixture();
    let root = fx.home.path().join("jobs");
    let short = checkout(128);
    let long = checkout(129);
    assert_eq!(fx.store.checkout_dir(&short).unwrap(), root.join(&short));
    let dir = fx.store.checkout_dir(&long).unwrap();
    assert_ne!(dir, root.join(&long));
    assert!(!root.exists(), "a path lookup does not write");
    assert_eq!(bound_checkout_storage_dir(&root, &long).unwrap(), None);

    // An interruption before the atomic marker publication cannot grant an identity.
    fs::create_dir(&root).unwrap();
    fs::write(root.join(".tmp-abandoned"), &long[..80]).unwrap();
    assert!(fx.store.checkouts().unwrap().is_empty());
    assert_eq!(bound_checkout_storage_dir(&root, &long).unwrap(), None);

    // Two first writers racing publish the same complete binding, without a data directory.
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            barrier.wait();
            prepare_checkout_storage_dir(&root, &long).unwrap()
        });
        barrier.wait();
        assert_eq!(prepare_checkout_storage_dir(&root, &long).unwrap(), dir);
        assert_eq!(first.join().unwrap(), dir);
    });
    assert!(!dir.exists());
    assert_eq!(
        fs::read_to_string(dir.with_extension("checkout-id")).unwrap(),
        long
    );
    assert!(fx.store.checkouts().unwrap().is_empty());

    // A restart after publishing the marker, before creating data, resumes the binding.
    let resumed = JobStore::at(fx.home.path());
    let mut new = new_job(ProducerFamily::Reported);
    new.checkout_id = long.clone();
    let job = resumed.create(new.clone()).unwrap();
    assert_eq!(resumed.get(&long, &job.id).unwrap().checkout_id, long);
    new.checkout_id = short.clone();
    resumed.create(new).unwrap();
    assert!(root.join(&short).is_dir());
    assert!(!root.join(&short).with_extension("checkout-id").exists());
    assert_eq!(resumed.checkouts().unwrap(), [short, long]);
}

#[test]
fn hs2_v9jf3z_orphan_or_mismatched_hash_never_aliases_an_identity() {
    let fx = fixture();
    let root = fx.home.path().join("jobs");
    let long = checkout(129);
    let other = checkout(130);
    let dir = fx.store.checkout_dir(&long).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let marker = dir.with_extension("checkout-id");
    let mut new = new_job(ProducerFamily::Reported);
    new.checkout_id = long.clone();
    for value in [None, Some(other.as_str()), Some(&long[..80])] {
        if let Some(value) = value {
            fs::write(&marker, value).unwrap();
        }
        assert!(matches!(
            fx.store.checkout_dir(&long),
            Err(JobError::Corrupt)
        ));
        assert!(matches!(
            fx.store.create(new.clone()),
            Err(JobError::Corrupt)
        ));
        assert!(matches!(fx.store.list(&long), Err(JobError::Corrupt)));
        assert!(fx.store.checkouts().unwrap().is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }
    assert_ne!(checkout_storage_dir(&root, &other).unwrap(), dir);
    assert!(checkout_storage_dir(&root, dir.file_name().unwrap().to_str().unwrap()).is_err());
}

#[test]
fn hs2_v9jf3z_full_identity_survives_job_lifecycle_result_delivery_and_retention() {
    let fx = fixture();
    let long = checkout(268);
    let ticket = TicketLink {
        connection_id: "synthetic-source".into(),
        native_id: "synthetic-ticket".into(),
    };
    let kept = KeptWaiter::default();
    assert_eq!(
        fx.store
            .wait_for_change_keeping(&kept, &long, 0, Duration::ZERO)
            .unwrap(),
        0
    );
    let mut ids = Vec::new();
    for family in ProducerFamily::ALL {
        let mut new = new_job(family);
        new.checkout_id = long.clone();
        new.ticket = Some(ticket.clone());
        let job = fx.store.create(new).unwrap();
        let (_, lease) = fx
            .store
            .acquire(&long, &job.id, acquire("producer", ActiveStatus::Running))
            .unwrap();
        fx.store
            .update(
                &long,
                &job.id,
                &lease,
                JobUpdate {
                    feed: vec![FeedLine::out("synthetic output")],
                    ..JobUpdate::default()
                },
            )
            .unwrap();
        assert_eq!(
            fx.store.read_feed(&long, &job.id, 0, 10).unwrap().entries[0].text,
            "synthetic output"
        );
        fx.clock.advance(200);
        let finished = fx
            .store
            .finish(
                &long,
                &job.id,
                &lease,
                FinalStatus::Succeeded,
                Outcome::default(),
            )
            .unwrap();
        assert_eq!(finished.checkout_id, long);
        ids.push((job.id, family));
    }
    assert_eq!(fx.store.history_estimate(&long, "fixture:key"), Some(200));
    assert!(
        fx.store
            .wait_for_change_keeping(&kept, &long, 0, Duration::ZERO)
            .unwrap()
            > 0
    );
    let resumed = JobStore::at(fx.home.path());
    assert_eq!(resumed.list(&long).unwrap().jobs.len(), 3);
    assert_eq!(resumed.checkouts().unwrap(), std::slice::from_ref(&long));
    assert_eq!(
        resumed.result_checkouts().unwrap(),
        std::slice::from_ref(&long)
    );
    assert_eq!(resumed.pending_results(&long).unwrap().len(), 3);
    resumed
        .deliver_results(&long, |_| Err(ResultFailure::Unavailable))
        .unwrap();
    assert_eq!(resumed.pending_results(&long).unwrap().len(), 3);

    let mut cancelled = new_job(ProducerFamily::Reported);
    cancelled.checkout_id = long.clone();
    let cancelled = fx.store.create(cancelled).unwrap();
    assert_eq!(
        fx.store
            .request_cancel(&long, &cancelled.id)
            .unwrap()
            .status,
        Status::Cancelled
    );
    fx.clock.advance(61_000);
    fx.store.reconcile(&long, &NoProbe).unwrap();
    assert!(fx.store.list(&long).unwrap().jobs.is_empty());
    // Queue identity remains discoverable even after the Job records are pruned.
    assert_eq!(
        resumed.result_checkouts().unwrap(),
        std::slice::from_ref(&long)
    );
    let delivered = resumed
        .deliver_results(&long, |summary| {
            assert_eq!(summary.checkout_id, long);
            assert_eq!(summary.ticket, ticket);
            assert!(ids.contains(&(summary.job_id.clone(), summary.family)));
            Ok(())
        })
        .unwrap();
    assert_eq!(delivered.delivered.len(), 3);
    resumed.prepare_results(&long).unwrap();
    assert!(resumed.pending_results(&long).unwrap().is_empty());
}
