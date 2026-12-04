//! HS2-V4Q2MA: atomic partial step reports share the normal lease/state rules.
mod common;

use common::{CHECKOUT, fixture};
use hotsheet_jobs::{Change, FlatStep, JobError, ProducerFamily, ProgressReport, StepStatus};
use std::sync::{Arc, Barrier};

fn step(id: &str, parent: Option<&str>) -> FlatStep {
    FlatStep {
        id: id.into(),
        parent: parent.map(str::to_owned),
        label: "Synthetic step".into(),
        status: StepStatus::Active,
        done: Some(0),
        total: Some(10),
        unit: Some("items".into()),
        weight: 1,
    }
}

#[test]
fn hs2_v4q2ma_concurrent_step_reports_preserve_every_sibling() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Reported);
    let token = fx.start(&job.id, "producer");
    fx.store
        .report_step(CHECKOUT, &job.id, &token, step("root", None), None)
        .unwrap();
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|index| {
            let (store, id, token, barrier) = (
                fx.store.clone(),
                job.id.clone(),
                token.clone(),
                barrier.clone(),
            );
            std::thread::spawn(move || {
                barrier.wait();
                let child = format!("child-{index}");
                store
                    .report_step(CHECKOUT, &id, &token, step(&child, Some("root")), None)
                    .unwrap();
                store
                    .report_progress(
                        CHECKOUT,
                        &id,
                        &token,
                        ProgressReport {
                            step_id: child,
                            done: index,
                            total: Change::Keep,
                            unit: Change::Keep,
                            report_seq: None,
                        },
                    )
                    .unwrap();
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    let root = &fx.get(&job.id).steps[0];
    assert_eq!(root.children.len(), 8);
    for index in 0..8 {
        let child = root
            .children
            .iter()
            .find(|step| step.id == format!("child-{index}"))
            .unwrap();
        assert_eq!(child.done, Some(index));
        assert_eq!(child.total, Some(10));
    }
}

#[test]
fn hs2_v4q2ma_replacements_keep_children_and_invalid_reports_do_not_mutate() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Reported);
    let token = fx.start(&job.id, "producer");
    fx.store
        .report_step(CHECKOUT, &job.id, &token, step("root", None), Some(1))
        .unwrap();
    fx.store
        .report_step(
            CHECKOUT,
            &job.id,
            &token,
            step("child", Some("root")),
            Some(2),
        )
        .unwrap();
    let mut renamed = step("root", None);
    renamed.label = "Renamed synthetic step".into();
    fx.store
        .report_step(CHECKOUT, &job.id, &token, renamed, Some(3))
        .unwrap();
    let before = fx.get(&job.id);
    assert_eq!(before.steps[0].children.len(), 1);
    for bad in [step("root", Some("child")), step("new", Some("missing"))] {
        assert!(
            fx.store
                .report_step(CHECKOUT, &job.id, &token, bad, Some(4))
                .is_err()
        );
        assert_eq!(fx.get(&job.id), before);
    }
    assert!(matches!(
        fx.store
            .report_step(CHECKOUT, &job.id, &token, step("new", None), Some(2)),
        Err(JobError::StaleReport { .. })
    ));
    let mut wrong = token.clone();
    wrong.owner = "other".into();
    assert!(matches!(
        fx.store
            .report_step(CHECKOUT, &job.id, &wrong, step("new", None), None),
        Err(JobError::StaleLease { .. })
    ));
    assert_eq!(fx.get(&job.id), before);
    let changed = fx
        .store
        .report_progress(
            CHECKOUT,
            &job.id,
            &token,
            ProgressReport {
                step_id: "child".into(),
                done: 4,
                total: Change::Clear,
                unit: Change::Clear,
                report_seq: Some(4),
            },
        )
        .unwrap();
    assert_eq!(changed.steps[0].children[0].total, None);
    assert_eq!(changed.steps[0].children[0].unit, None);
    fx.lose();
    assert!(matches!(
        fx.store
            .report_step(CHECKOUT, &job.id, &token, step("new", None), None),
        Err(JobError::NotActive(_))
    ));
}

#[test]
fn hs2_v4q2ma_launch_attachment_is_owned_fenced_and_immutable() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Owned);
    let token = fx.start(&job.id, "owner");
    let attached = fx
        .store
        .attach_launch(CHECKOUT, &job.id, &token, "exact-launch")
        .unwrap();
    assert_eq!(
        attached.lease.as_ref().unwrap().launch_id.as_deref(),
        Some("exact-launch")
    );
    assert_eq!(
        fx.store
            .attach_launch(CHECKOUT, &job.id, &token, "exact-launch")
            .unwrap(),
        attached
    );
    assert!(
        fx.store
            .attach_launch(CHECKOUT, &job.id, &token, "replacement")
            .is_err()
    );
    let mut stale = token.clone();
    stale.generation += 1;
    assert!(matches!(
        fx.store
            .attach_launch(CHECKOUT, &job.id, &stale, "exact-launch"),
        Err(JobError::StaleLease { .. })
    ));
    let reported = fx.create(ProducerFamily::Reported);
    let reported_token = fx.start(&reported.id, "reporter");
    assert!(matches!(
        fx.store
            .attach_launch(CHECKOUT, &reported.id, &reported_token, "exact-launch"),
        Err(JobError::Unsupported(_))
    ));
    fx.lose();
    assert!(matches!(
        fx.store
            .attach_launch(CHECKOUT, &job.id, &token, "exact-launch"),
        Err(JobError::NotActive(_))
    ));
}
