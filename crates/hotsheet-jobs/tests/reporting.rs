//! HS2-V4Q2MA: atomic partial step reports share the normal lease/state rules.
mod common;

use common::{CHECKOUT, fixture};
use hotsheet_jobs::{
    Change, FeedLine, FeedStream, FlatStep, JobError, JobUpdate, MAX_FEED_BATCH,
    MAX_FEED_LINE_BYTES, MAX_FEED_REPORT_BYTES, ProducerFamily, ProgressReport, StepStatus,
    StoreConfig, report_lines,
};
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

/// Every retained sequence number, reading the feed page by page from the start.
fn feed_seqs(fx: &common::Fixture, id: &str) -> (Vec<u64>, Option<hotsheet_jobs::FeedGap>) {
    let first = fx.store.read_feed(CHECKOUT, id, 0, 1_000).unwrap();
    let gap = first.gap;
    let mut seqs: Vec<u64> = first.entries.iter().map(|entry| entry.seq).collect();
    let mut cursor = first.cursor;
    loop {
        let page = fx.store.read_feed(CHECKOUT, id, cursor, 1_000).unwrap();
        if page.entries.is_empty() {
            break;
        }
        seqs.extend(page.entries.iter().map(|entry| entry.seq));
        cursor = page.cursor;
    }
    (seqs, gap)
}

#[test]
fn hs2_3hv327_a_feed_report_past_the_line_batch_appends_whole_and_in_order() {
    // The shipped 256 KiB feed cap, which holds all 300 lines.
    let fx = common::fixture_with(StoreConfig {
        max_feed_bytes: 256 * 1024,
        ..common::config()
    });
    let job = fx.create(ProducerFamily::Reported);
    let token = fx.start(&job.id, "producer");
    let text: String = (1..=300)
        .map(|line| format!("synthetic {line}\n"))
        .collect();
    let after = fx
        .store
        .append_feed(
            CHECKOUT,
            &job.id,
            &token,
            report_lines(&text, FeedStream::Out),
            Some(1),
        )
        .unwrap();
    assert_eq!(after.feed.next_seq, 301);
    let page = fx.store.read_feed(CHECKOUT, &job.id, 0, 1_000).unwrap();
    assert_eq!(page.gap, None);
    assert_eq!(page.entries.len(), 300);
    assert_eq!(page.entries[0].text, "synthetic 1");
    assert_eq!(page.entries[299].text, "synthetic 300");
    assert!(
        page.entries
            .windows(2)
            .all(|pair| pair[1].seq == pair[0].seq + 1)
    );
    // The producer update keeps its own 256-line batch.
    let refused = fx.store.update(
        CHECKOUT,
        &job.id,
        &token,
        JobUpdate {
            feed: vec![FeedLine::info("x"); MAX_FEED_BATCH + 1],
            ..JobUpdate::default()
        },
    );
    assert!(matches!(refused, Err(JobError::Invalid("feed"))));
    // A report keeps the report_seq fence.
    let stale = fx.store.append_feed(
        CHECKOUT,
        &job.id,
        &token,
        report_lines("late", FeedStream::Info),
        Some(1),
    );
    assert!(matches!(stale, Err(JobError::StaleReport { .. })));
    assert_eq!(fx.get(&job.id).feed.next_seq, 301);
}

#[test]
fn hs2_3hv327_a_feed_report_is_bounded_at_1_mib_and_accepted_whole_or_not_at_all() {
    // The shipped 256 KiB feed cap, so a full report compacts as in production.
    let fx = common::fixture_with(StoreConfig {
        max_feed_bytes: 256 * 1024,
        ..common::config()
    });
    let job = fx.create(ProducerFamily::Reported);
    let token = fx.start(&job.id, "producer");
    fx.store
        .append_feed(
            CHECKOUT,
            &job.id,
            &token,
            report_lines("before", FeedStream::Info),
            None,
        )
        .unwrap();
    // One byte over: refused, nothing appended.
    let over = "y".repeat(MAX_FEED_REPORT_BYTES + 1);
    let refused = fx.store.append_feed(
        CHECKOUT,
        &job.id,
        &token,
        report_lines(&over, FeedStream::Out),
        None,
    );
    assert!(matches!(refused, Err(JobError::Invalid("feed"))));
    assert_eq!(fx.get(&job.id).feed.next_seq, 2);
    // Exactly 1 MiB of 1024-byte lines: accepted whole; each line keeps its number, and the
    // feed retains only the newest entries behind one gap.
    let line = format!("{}\n", "z".repeat(1023));
    let exact = line.repeat(MAX_FEED_REPORT_BYTES / line.len());
    assert_eq!(exact.len(), MAX_FEED_REPORT_BYTES);
    let lines = report_lines(&exact, FeedStream::Out);
    let count = lines.len() as u64;
    assert_eq!(count, 1024);
    let job_after = fx
        .store
        .append_feed(CHECKOUT, &job.id, &token, lines, None)
        .unwrap();
    assert_eq!(job_after.feed.next_seq, 2 + count);
    let (seqs, gap) = feed_seqs(&fx, &job.id);
    let gap = gap.expect("the oldest lines were compacted away");
    assert_eq!(gap.from_seq, 1);
    assert_eq!(seqs.first().copied(), Some(gap.to_seq + 1));
    assert_eq!(seqs.last().copied(), Some(1 + count));
    assert!(seqs.windows(2).all(|pair| pair[1] == pair[0] + 1));
    let bytes = std::fs::metadata(
        fx.store
            .checkout_dir(CHECKOUT)
            .unwrap()
            .join(&job.id)
            .join("feed.jsonl"),
    )
    .unwrap()
    .len();
    assert!(bytes <= 256 * 1024 / 2, "{bytes}");
}

#[test]
fn hs2_3hv327_report_lines_continue_long_lines_at_character_boundaries() {
    let long = format!("{}é{}", "a".repeat(MAX_FEED_LINE_BYTES - 1), "b".repeat(10));
    let lines = report_lines(&format!("first\n\n{long}\nlast"), FeedStream::Err);
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts[0], "first");
    assert_eq!(texts[1], "");
    // The two-byte character does not fit after 4095 bytes, so it starts the next line.
    assert_eq!(texts[2], "a".repeat(MAX_FEED_LINE_BYTES - 1));
    assert_eq!(texts[3], format!("é{}", "b".repeat(10)));
    assert_eq!(texts[4], "last");
    assert_eq!(texts.len(), 5);
    assert!(lines.iter().all(|line| line.stream == FeedStream::Err));
    assert_eq!(texts.concat(), format!("first{long}last"));
}
