use hotsheet_ticketing::provider_usage::UsageAvailability;
use serde_json::json;

use super::*;

#[test]
fn hs2_81bstr_codex_read_preserves_reported_buckets_and_units_without_pii() {
    let read = json!({
        "accountId": "private-provider-account",
        "rateLimits": { "limitId": "legacy", "primary": {"usedPercent": 99} },
        "rateLimitsByLimitId": {
            "codex": {
                "limitName": "private label",
                "primary": {"usedPercent": 100, "windowDurationMins": 300, "resetsAt": 2_000},
                "secondary": {"usedPercent": 0, "windowDurationMins": 10_080, "resetsAt": 300_000},
                "credits": {"hasCredits": true, "unlimited": false, "balance": "1.2500"}
            },
            "codex_other": {"primary": {"usedPercent": 55.5, "windowDurationMins": null} },
            "test@example.invalid": {"primary": {"usedPercent": 0}}
        },
        "rateLimitResetCredits": {
            "availableCount": 0,
            "credits": [{"id": "private-reset-id", "title": "another private label"}]
        }
    });
    let actual = codex_allowance_read(&read, 500_000);
    let codex = &actual.buckets["codex"];
    assert_eq!(codex.windows["primary"].percent_remaining, Some(0.0));
    assert_eq!(codex.windows["primary"].duration_minutes, Some(300));
    assert_eq!(codex.windows["primary"].resets_at_ms, Some(2_000_000));
    assert_eq!(codex.windows["secondary"].percent_remaining, Some(100.0));
    assert_eq!(codex.windows["secondary"].duration_minutes, Some(10_080));
    assert_eq!(
        actual.buckets["codex_other"].windows["primary"].percent_remaining,
        Some(44.5)
    );
    assert_eq!(actual.buckets.len(), 2);
    assert_eq!(actual.reset_credits.as_ref().unwrap().available_count, 0);
    assert_eq!(
        codex
            .credits
            .as_ref()
            .unwrap()
            .balance
            .as_ref()
            .unwrap()
            .amount,
        "1.2500"
    );
    let sanitized = serde_json::to_string(&actual).unwrap();
    for secret in ["private-", "private label", "@example", "legacy"] {
        assert!(!sanitized.contains(secret));
    }
}

#[test]
fn hs2_81bstr_missing_fields_and_non_subscription_auth_stay_explicit() {
    for (result, expected) in [
        (
            json!({"account": null}),
            Some(CodexAllowanceAuth::SignedOut),
        ),
        (
            json!({"account": {"type":"chatgpt", "email":"synthetic@example.invalid"}}),
            Some(CodexAllowanceAuth::ChatGpt),
        ),
        (
            json!({"account": {"type":"apiKey"}}),
            Some(CodexAllowanceAuth::Unsupported),
        ),
        (
            json!({"account": {"type":"amazonBedrock"}}),
            Some(CodexAllowanceAuth::Unsupported),
        ),
        (json!({}), None),
    ] {
        assert_eq!(codex_allowance_auth(&result), expected);
    }
    let legacy = codex_allowance_read(
        &json!({"rateLimits": {"primary": {"usedPercent": 40}, "secondary": {"usedPercent": 101},
            "credits":{"hasCredits":false,"unlimited":false,"balance":"invalid-amount"}}}),
        9,
    );
    let bucket = &legacy.buckets["codex"];
    assert_eq!(bucket.windows.len(), 1);
    assert_eq!(bucket.windows["primary"].resets_at_ms, None);
    assert_eq!(bucket.windows["primary"].duration_minutes, None);
    assert_eq!(bucket.credits.as_ref().unwrap().balance, None);
    assert!(codex_allowance_read(&json!({"rateLimits": null}), 10).is_empty());
}

#[test]
fn hs2_81bstr_sparse_updates_keep_unreported_windows_and_reject_old_data() {
    let mut last = codex_allowance_read(
        &json!({"rateLimits": {"limitId":"codex",
            "primary":{"usedPercent":15,"windowDurationMins":300,"resetsAt":2},
            "secondary":{"usedPercent":90,"windowDurationMins":10080,"resetsAt":900},
            "credits":{"hasCredits":true,"unlimited":false,"balance":"18.00"}}}),
        100,
    );
    let notification = json!({"method":"account/rateLimits/updated","params":{"rateLimits":{
        "limitId":"codex","primary":{"usedPercent":20},"secondary": null,
        "credits":{"hasCredits":true,"unlimited":false,"balance":null}
    }}});
    let update = |at| codex_allowance_update(&notification, at).unwrap();
    assert!(merge_codex_allowance_update(&mut last, update(500)));
    let codex = &last.buckets["codex"];
    assert_eq!(codex.windows["primary"].percent_remaining, Some(80.0));
    assert_eq!(codex.windows["primary"].observed_at_ms, 500);
    assert_eq!(codex.windows["primary"].resets_at_ms, Some(2_000));
    assert_eq!(codex.windows["secondary"].observed_at_ms, 100);
    assert_eq!(
        codex
            .credits
            .as_ref()
            .unwrap()
            .balance
            .as_ref()
            .unwrap()
            .observed_at_ms,
        100
    );
    assert_eq!(
        codex.windows["primary"].availability_at(1_999),
        UsageAvailability::Available
    );
    assert_eq!(
        codex.windows["primary"].availability_at(2_000),
        UsageAvailability::Stale
    );
    assert!(!merge_codex_allowance_update(&mut last, update(499)));
    assert!(merge_codex_allowance_update(&mut last, update(2_100)));
    let window = &last.buckets["codex"].windows["primary"];
    assert_eq!(window.resets_at_ms, None);
    assert_eq!(
        window.availability_at(2_100 + 15 * 60 * 1_000),
        UsageAvailability::Stale
    );
}

#[test]
fn hs2_81bstr_antigravity_keeps_each_window_for_the_same_bucket() {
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
    ];
    let allowance = antigravity_allowance(&buckets, 30_000);
    let windows = &allowance.buckets["model-one"].windows;
    assert_eq!(windows.len(), 2);
    assert_eq!(windows["daily"].percent_remaining, Some(10.0));
    assert_eq!(windows["weekly"].percent_remaining, None);
    assert_eq!(windows["weekly"].resets_at_ms, Some(60_000));
}
