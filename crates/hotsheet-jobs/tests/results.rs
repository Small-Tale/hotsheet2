//! HS2-BDH12X: durable, content-free Job result summaries for the spawning ticket.
//! Synthetic Jobs on an isolated home; the delivery callback stands in for a source.

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;

use common::{CHECKOUT, Fixture, fixture, fixture_with, new_job};
use hotsheet_jobs::{
    FeedLine, FinalStatus, Job, JobUpdate, MAX_PENDING_RESULTS, NoProbe, Outcome, ProducerFamily,
    ResultFailure, ResultSummary, Status, Step, StepStatus, StoreConfig, TicketLink,
};

fn ticket() -> TicketLink {
    TicketLink {
        connection_id: "git-synthetic".into(),
        native_id: "01J00000000000000000000000".into(),
    }
}

fn linked(fx: &Fixture, family: ProducerFamily) -> Job {
    let mut new = new_job(family);
    new.ticket = Some(ticket());
    fx.store.create(new).unwrap()
}

/// A linked reported Job with two steps and a feed line, finished as `status`.
fn finished(fx: &Fixture, status: FinalStatus) -> Job {
    let job = linked(fx, ProducerFamily::Reported);
    let token = fx.start(&job.id, "producer-a");
    let mut done = Step::new("build", "Synthetic private step label");
    done.status = StepStatus::Succeeded;
    let mut child = Step::new("test", "Synthetic child");
    child.status = StepStatus::Failed;
    done.children.push(child);
    fx.store
        .update(
            CHECKOUT,
            &job.id,
            &token,
            JobUpdate {
                steps: Some(vec![done, Step::new("later", "Synthetic pending")]),
                feed: vec![FeedLine::info("synthetic private feed line")],
                ..JobUpdate::default()
            },
        )
        .unwrap();
    fx.clock.advance(65_000);
    fx.store
        .finish(
            CHECKOUT,
            &job.id,
            &token,
            status,
            Outcome {
                summary: Some("synthetic private outcome text".into()),
                refs: BTreeMap::from([("run_id".into(), "4242".into())]),
            },
        )
        .unwrap();
    fx.get(&job.id)
}

/// Deliver once, recording every summary the source was asked to write.
fn deliver(fx: &Fixture, answer: Result<(), ResultFailure>) -> (Vec<ResultSummary>, Vec<String>) {
    let seen = RefCell::new(Vec::new());
    let report = fx
        .store
        .deliver_results(CHECKOUT, |summary| {
            seen.borrow_mut().push(summary.clone());
            answer
        })
        .unwrap();
    (seen.into_inner(), report.delivered)
}

fn result_file(fx: &Fixture, id: &str) -> std::path::PathBuf {
    fx.home
        .path()
        .join("job-results")
        .join(CHECKOUT)
        .join(format!("{id}.json"))
}

#[test]
fn hs2_bdh12x_finishing_a_linked_job_queues_one_content_free_summary() {
    let fx = fixture();
    let job = finished(&fx, FinalStatus::Failed);
    assert_eq!(
        fx.store.pending_results(CHECKOUT).unwrap(),
        vec![job.id.clone()]
    );
    let raw = std::fs::read_to_string(result_file(&fx, &job.id)).unwrap();
    for private in [
        "Synthetic job",
        "private step",
        "private feed",
        "private outcome",
    ] {
        assert!(!raw.contains(private), "{private} leaked into the record");
    }
    let (seen, delivered) = deliver(&fx, Ok(()));
    assert_eq!(delivered, vec![job.id.clone()]);
    let summary = &seen[0];
    assert_eq!(summary.ticket, ticket());
    assert_eq!(summary.status, Status::Failed);
    assert_eq!(summary.duration_ms, Some(65_000));
    assert_eq!(
        (
            summary.steps.total,
            summary.steps.succeeded,
            summary.steps.failed
        ),
        (3, 1, 1)
    );
    // HS2-SHB5Q0: the store closes the never-started step as the Job ends, so it counts as skipped.
    assert_eq!((summary.steps.skipped, summary.steps.unfinished), (1, 0));
    // A reported Job's refs are producer text, so only a watch contributes a run id.
    assert_eq!(summary.ci_run_id, None);
    let note = summary.note();
    assert!(note.contains(&format!("`{}`", job.id)));
    assert!(note.contains("1m 5s"));
    assert!(note.contains("3 total, 1 succeeded, 1 failed, 1 skipped"));
    assert!(!note.contains("private"));
    assert_eq!(summary.headline(), "Job failed after 1m 5s");
    assert!(fx.store.pending_results(CHECKOUT).unwrap().is_empty());
}

#[test]
fn hs2_bdh12x_unlinked_and_unfinished_jobs_queue_nothing() {
    let fx = fixture();
    fx.job_in(ProducerFamily::Reported, Status::Succeeded);
    let running = linked(&fx, ProducerFamily::Reported);
    fx.start(&running.id, "producer-a");
    assert!(fx.store.pending_results(CHECKOUT).unwrap().is_empty());
    assert!(fx.store.result_checkouts().unwrap().is_empty());
    let report = fx.store.deliver_results(CHECKOUT, |_| Ok(())).unwrap();
    assert_eq!(report, Default::default());
}

#[test]
fn hs2_bdh12x_repeated_delivery_restart_and_retention_never_duplicate() {
    let fx = fixture();
    let job = finished(&fx, FinalStatus::Succeeded);
    assert_eq!(deliver(&fx, Ok(())).0.len(), 1);
    // A second pass, a restart's preparation and the retention sweep all see it delivered.
    assert!(deliver(&fx, Ok(())).0.is_empty());
    fx.store.prepare_results(CHECKOUT).unwrap();
    fx.clock.advance(10 * 60_000);
    let swept = fx.store.reconcile(CHECKOUT, &NoProbe).unwrap();
    assert_eq!(swept.removed, vec![job.id.clone()]);
    assert!(fx.store.pending_results(CHECKOUT).unwrap().is_empty());
    assert!(deliver(&fx, Ok(())).0.is_empty());
}

#[test]
fn hs2_bdh12x_failed_delivery_stays_pending_and_survives_dismissal_and_expiry() {
    let fx = fixture();
    let dismissed = finished(&fx, FinalStatus::Succeeded);
    let expired = finished(&fx, FinalStatus::Failed);
    for code in [
        ResultFailure::Unavailable,
        ResultFailure::Unlinked,
        ResultFailure::Disabled,
        ResultFailure::Unsupported,
    ] {
        let report = fx.store.deliver_results(CHECKOUT, |_| Err(code)).unwrap();
        assert_eq!(report.pending.len(), 2, "{code:?}");
        assert!(report.delivered.is_empty() && report.dropped.is_empty());
    }
    fx.store.dismiss(CHECKOUT, &dismissed.id).unwrap();
    fx.clock.advance(24 * 60 * 60_000);
    fx.store.reconcile(CHECKOUT, &NoProbe).unwrap();
    assert!(fx.store.list(CHECKOUT).unwrap().jobs.is_empty());
    let (seen, delivered) = deliver(&fx, Ok(()));
    assert_eq!(
        seen.iter().map(|s| s.job_id.clone()).collect::<Vec<_>>(),
        vec![dismissed.id.clone(), expired.id.clone()]
    );
    assert_eq!(delivered.len(), 2);
    assert!(fx.store.pending_results(CHECKOUT).unwrap().is_empty());
}

#[test]
fn hs2_bdh12x_permanent_failures_and_damaged_records_are_dropped() {
    let fx = fixture();
    let missing = finished(&fx, FinalStatus::Succeeded);
    let damaged = finished(&fx, FinalStatus::Succeeded);
    std::fs::write(result_file(&fx, &damaged.id), b"{not json").unwrap();
    let report = fx
        .store
        .deliver_results(CHECKOUT, |_| Err(ResultFailure::TicketMissing))
        .unwrap();
    let codes: Vec<_> = report
        .dropped
        .iter()
        .map(|s| (s.job_id.clone(), s.code))
        .collect();
    assert_eq!(
        codes,
        vec![
            (missing.id.clone(), ResultFailure::TicketMissing),
            (damaged.id.clone(), ResultFailure::Corrupt),
        ]
    );
    assert!(fx.store.pending_results(CHECKOUT).unwrap().is_empty());
    // A dropped result is settled: a restart's preparation does not queue it again.
    fx.store.prepare_results(CHECKOUT).unwrap();
    assert!(fx.store.pending_results(CHECKOUT).unwrap().is_empty());
}

#[test]
fn hs2_bdh12x_a_newer_record_version_is_left_untouched() {
    let fx = fixture();
    let job = finished(&fx, FinalStatus::Succeeded);
    let path = result_file(&fx, &job.id);
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    value["version"] = 2.into();
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let (seen, _) = deliver(&fx, Ok(()));
    assert!(seen.is_empty());
    assert!(path.is_file());
}

#[test]
fn hs2_bdh12x_crash_after_the_source_write_redelivers_with_the_same_note_id() {
    let fx = fixture();
    let job = finished(&fx, FinalStatus::Succeeded);
    let path = result_file(&fx, &job.id);
    let record = std::fs::read(&path).unwrap();
    assert_eq!(deliver(&fx, Ok(())).1, vec![job.id.clone()]);
    // Crash after the acknowledgement but before the record was removed: no new write.
    std::fs::write(&path, &record).unwrap();
    let (seen, delivered) = deliver(&fx, Ok(()));
    assert!(seen.is_empty());
    assert_eq!(delivered, vec![job.id.clone()]);
    // Crash before the acknowledgement of a dismissed Job: the source is asked again
    // with the same Job id, which its note-id check turns into a no-op.
    fx.store.dismiss(CHECKOUT, &job.id).unwrap();
    std::fs::write(&path, &record).unwrap();
    let (seen, _) = deliver(&fx, Ok(()));
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].job_id, job.id);
}

#[test]
fn hs2_bdh12x_preparation_recovers_a_capture_lost_in_a_crash() {
    let fx = fixture();
    let job = finished(&fx, FinalStatus::Succeeded);
    std::fs::remove_file(result_file(&fx, &job.id)).unwrap();
    fx.store.prepare_results(CHECKOUT).unwrap();
    fx.store.prepare_results(CHECKOUT).unwrap();
    assert_eq!(fx.store.pending_results(CHECKOUT).unwrap(), vec![job.id]);
}

#[test]
fn hs2_bdh12x_a_second_deliverer_reports_busy() {
    let fx = fixture();
    finished(&fx, FinalStatus::Succeeded);
    let mut inner = None;
    let outer = fx
        .store
        .deliver_results(CHECKOUT, |_| {
            inner = Some(fx.store.deliver_results(CHECKOUT, |_| Ok(())).unwrap());
            Ok(())
        })
        .unwrap();
    assert_eq!(outer.delivered.len(), 1);
    let inner = inner.unwrap();
    assert!(inner.busy && inner.delivered.is_empty());
}

#[test]
fn hs2_bdh12x_a_lost_watch_waits_until_it_is_discarded() {
    let fx = fixture();
    let watch = linked(&fx, ProducerFamily::Watch);
    fx.start(&watch.id, "monitor-a");
    let reported = linked(&fx, ProducerFamily::Reported);
    fx.start(&reported.id, "producer-b");
    fx.lose();
    assert_eq!(fx.get(&watch.id).status, Status::Lost);
    // The reported loss is final; the watch may still be reattached.
    assert_eq!(
        fx.store.pending_results(CHECKOUT).unwrap(),
        vec![reported.id.clone()]
    );
    fx.store.prepare_results(CHECKOUT).unwrap();
    assert_eq!(fx.store.pending_results(CHECKOUT).unwrap().len(), 1);
    fx.store.dismiss(CHECKOUT, &watch.id).unwrap();
    let (seen, _) = deliver(&fx, Ok(()));
    let watch_summary = seen.iter().find(|s| s.job_id == watch.id).unwrap();
    assert_eq!(watch_summary.status, Status::Lost);
    assert_eq!(watch_summary.family, ProducerFamily::Watch);
}

#[test]
fn hs2_bdh12x_a_reattached_watch_reports_its_actual_outcome_with_its_run_id() {
    let fx = fixture();
    let watch = linked(&fx, ProducerFamily::Watch);
    fx.start(&watch.id, "monitor-a");
    fx.lose();
    let token = fx.start(&watch.id, "monitor-b");
    fx.store
        .finish(
            CHECKOUT,
            &watch.id,
            &token,
            FinalStatus::Succeeded,
            Outcome {
                summary: None,
                refs: BTreeMap::from([("run_id".into(), "987654".into())]),
            },
        )
        .unwrap();
    let (seen, _) = deliver(&fx, Ok(()));
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].status, Status::Succeeded);
    assert_eq!(seen[0].ci_run_id, Some(987_654));
    assert!(seen[0].note().contains("- CI run: 987654"));
}

#[test]
fn hs2_bdh12x_a_retry_gets_its_own_result() {
    let fx = fixture();
    let first = finished(&fx, FinalStatus::Failed);
    let retry = fx.store.retry(CHECKOUT, &first.id).unwrap();
    assert_eq!(retry.ticket, Some(ticket()));
    let token = fx.start(&retry.id, "producer-c");
    fx.store
        .finish(
            CHECKOUT,
            &retry.id,
            &token,
            FinalStatus::Succeeded,
            Outcome::default(),
        )
        .unwrap();
    let (seen, _) = deliver(&fx, Ok(()));
    assert_eq!(seen.len(), 2);
    assert_ne!(seen[0].job_id, seen[1].job_id);
    let retried = seen.iter().find(|s| s.job_id == retry.id).unwrap();
    assert_eq!(retried.retry_of.as_deref(), Some(first.id.as_str()));
    assert!(
        retried
            .note()
            .contains(&format!("Retry of Job `{}`", first.id))
    );
}

#[test]
fn hs2_bdh12x_a_queued_cancel_has_no_duration() {
    let fx = fixture();
    let job = linked(&fx, ProducerFamily::Reported);
    fx.store.request_cancel(CHECKOUT, &job.id).unwrap();
    let (seen, _) = deliver(&fx, Ok(()));
    assert_eq!(seen[0].status, Status::Cancelled);
    assert_eq!(seen[0].duration_ms, None);
    assert!(seen[0].note().contains("Duration: not started"));
    assert_eq!(seen[0].headline(), "Job cancelled");
}

#[test]
fn hs2_bdh12x_cap_eviction_keeps_the_evicted_result() {
    let fx = fixture_with(StoreConfig {
        max_jobs: 2,
        ..common::config()
    });
    let first = finished(&fx, FinalStatus::Succeeded);
    std::fs::remove_file(result_file(&fx, &first.id)).unwrap();
    finished(&fx, FinalStatus::Succeeded);
    // The third create evicts the first Job; its result is captured on the way out.
    linked(&fx, ProducerFamily::Reported);
    assert!(fx.store.get(CHECKOUT, &first.id).is_err());
    assert!(
        fx.store
            .pending_results(CHECKOUT)
            .unwrap()
            .contains(&first.id)
    );
}

#[test]
fn hs2_bdh12x_a_full_queue_never_blocks_finishing_or_retention() {
    let fx = fixture();
    let dir = fx.home.path().join("job-results").join(CHECKOUT);
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..MAX_PENDING_RESULTS {
        std::fs::write(dir.join(format!("01J{n:023}.json")), b"{}").unwrap();
    }
    let job = finished(&fx, FinalStatus::Succeeded);
    assert_eq!(fx.get(&job.id).status, Status::Succeeded);
    assert!(!result_file(&fx, &job.id).exists());
    fx.clock.advance(10 * 60_000);
    let swept = fx.store.reconcile(CHECKOUT, &NoProbe).unwrap();
    assert_eq!(swept.removed, vec![job.id]);
}

#[test]
fn hs2_bdh12x_result_checkouts_outlive_their_job_directory() {
    let fx = fixture();
    let job = finished(&fx, FinalStatus::Succeeded);
    fx.store.dismiss(CHECKOUT, &job.id).unwrap();
    std::fs::remove_dir_all(fx.home.path().join("jobs").join(CHECKOUT)).unwrap();
    assert_eq!(
        fx.store.result_checkouts().unwrap(),
        vec![CHECKOUT.to_owned()]
    );
    assert_eq!(deliver(&fx, Ok(())).1, vec![job.id]);
}

#[test]
fn hs2_bdh12x_duration_text_is_compact() {
    assert_eq!(hotsheet_jobs::duration_text(999), "0s");
    assert_eq!(hotsheet_jobs::duration_text(65_000), "1m 5s");
    assert_eq!(hotsheet_jobs::duration_text(3_723_000), "1h 2m 3s");
}
