use hotsheet_ticketing::provider_usage::{AllowanceCredits, UsageAvailability};

use super::*;

fn window(left: f64, observed_at_ms: u64, resets_at_ms: Option<u64>) -> AllowanceWindow {
    AllowanceWindow {
        availability: UsageAvailability::Available,
        percent_remaining: Some(left),
        duration_minutes: None,
        resets_at_ms,
        observed_at_ms,
    }
}

fn update(id: &str, windows: &[(&str, AllowanceWindow)]) -> AllowanceUpdate {
    let mut bucket = AllowanceBucket::default();
    for (key, window) in windows {
        bucket.windows.insert((*key).to_owned(), window.clone());
    }
    AllowanceUpdate::new(id.to_owned(), bucket)
}

/// HS2-HSPDJM: the tool-neutral merge of a sparse single-bucket update, which each tool's
/// allowance adapter (in `hotsheet-ai-drive`) feeds.
#[test]
fn hs2_hspdjm_sparse_bucket_updates_merge_by_observation_time() {
    let mut allowance = SubscriptionAllowance::default();
    let mut first = update("plan", &[("primary", window(85.0, 100, Some(2_000)))]);
    first
        .bucket
        .windows
        .insert("secondary".into(), window(10.0, 100, None));
    first.bucket.credits = Some(AllowanceCredits {
        has_credits: true,
        unlimited: false,
        balance: None,
        observed_at_ms: 100,
    });
    assert!(merge_allowance_update(&mut allowance, first));

    // A newer window without a reset keeps the earlier future reset and the other window.
    assert!(merge_allowance_update(
        &mut allowance,
        update("plan", &[("primary", window(80.0, 500, None))])
    ));
    let plan = &allowance.buckets["plan"];
    assert_eq!(plan.windows["primary"].percent_remaining, Some(80.0));
    assert_eq!(plan.windows["primary"].resets_at_ms, Some(2_000));
    assert_eq!(plan.windows["secondary"].observed_at_ms, 100);

    // Older and identical observations change nothing.
    assert!(!merge_allowance_update(
        &mut allowance,
        update("plan", &[("primary", window(5.0, 499, None))])
    ));
    assert!(!merge_allowance_update(
        &mut allowance,
        update("plan", &[("primary", window(80.0, 500, None))])
    ));
    // A reset that has passed is dropped.
    assert!(merge_allowance_update(
        &mut allowance,
        update("plan", &[("primary", window(80.0, 2_100, None))])
    ));
    assert_eq!(
        allowance.buckets["plan"].windows["primary"].resets_at_ms,
        None
    );

    // A full allowance takes no new bucket, but still updates a known one.
    let mut full = SubscriptionAllowance::default();
    for index in 0..MAX_BUCKETS {
        full.buckets
            .insert(format!("bucket-{index}"), AllowanceBucket::default());
    }
    assert!(!merge_allowance_update(
        &mut full,
        update("extra", &[("primary", window(1.0, 1, None))])
    ));
    assert!(merge_allowance_update(
        &mut full,
        update("bucket-0", &[("primary", window(1.0, 1, None))])
    ));
}

#[test]
fn hs2_hspdjm_allowance_keys_are_bounded_identifiers() {
    assert_eq!(allowance_identifier("model-one_2.5"), Some("model-one_2.5"));
    for unsafe_key in ["", "test@example.invalid", "a b", &"x".repeat(129)] {
        assert_eq!(allowance_identifier(unsafe_key), None);
    }
    assert!(percent(0.0) && percent(100.0));
    assert!(!percent(-0.1) && !percent(100.1));
}

#[test]
fn hs2_81bstr_usage_query_buckets_keep_each_window_for_the_same_bucket() {
    let until = time::OffsetDateTime::from_unix_timestamp(60).unwrap();
    let buckets = [
        crate::usage_resets::QuotaBucket {
            id: "model-one".into(),
            window: Some("daily".into()),
            remaining_fraction: Some(0.1),
            resets_at: until,
        },
        crate::usage_resets::QuotaBucket {
            id: "model-one".into(),
            window: Some("weekly".into()),
            remaining_fraction: Some(-1.0),
            resets_at: until,
        },
        crate::usage_resets::QuotaBucket {
            id: "model-two".into(),
            window: None,
            remaining_fraction: None,
            resets_at: until,
        },
    ];
    let allowance = quota_bucket_allowance(&buckets, 30_000);
    let windows = &allowance.buckets["model-one"].windows;
    assert_eq!(windows.len(), 2);
    assert_eq!(windows["daily"].percent_remaining, Some(10.0));
    assert_eq!(windows["weekly"].percent_remaining, None);
    assert_eq!(windows["weekly"].resets_at_ms, Some(60_000));
    assert_eq!(
        allowance.buckets["model-two"].windows["reported"].observed_at_ms,
        30_000
    );
}
