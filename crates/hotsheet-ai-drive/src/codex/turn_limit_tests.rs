//! HS2-1V5KRJ: the schema-derived Codex turn-limit fixture replayed through the classifier.

use super::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/codex-0.177.0-turn-limit-schema.json"
    ))
    .unwrap()
}

/// Replay one fixture turn: observe every notification before its `turn/completed`, then
/// classify that completion.
fn replay(name: &str) -> Option<LimitFailure> {
    let fixture = fixture();
    let notes = fixture["turns"][name].as_array().unwrap().clone();
    let (completed, before) = notes.split_last().unwrap();
    assert_eq!(completed["method"], "turn/completed", "{name}");
    let mut tracker = CodexTurnLimit::default();
    for note in before {
        tracker.observe(note, "thread-1", Some("turn-1"));
    }
    tracker.classify_failure(&completed["params"]["turn"])
}

fn limit(kind: ProviderLimitKind, refused: bool) -> ProviderLimit {
    ProviderLimit {
        kind,
        resets_at_ms: None,
        refused_before_execution: refused,
    }
}

#[test]
fn hs2_1v5krj_a_limit_before_any_work_is_a_refusal() {
    assert_eq!(
        replay("refused_usage_limit"),
        Some(LimitFailure {
            error_type: "usage_limit_exceeded",
            limit: limit(ProviderLimitKind::UsageLimit, true),
        })
    );
    assert_eq!(
        replay("refused_rate_limit"),
        Some(LimitFailure {
            error_type: "rate_limit_exceeded",
            limit: limit(ProviderLimitKind::RateLimit, true),
        })
    );
}

#[test]
fn hs2_1v5krj_the_final_non_retrying_error_classifies_a_turn_without_error_info() {
    // A retried rate limit is superseded by the final, non-retrying usage limit.
    assert_eq!(
        replay("refused_after_retries_with_final_error"),
        Some(LimitFailure {
            error_type: "usage_limit_exceeded",
            limit: limit(ProviderLimitKind::UsageLimit, true),
        })
    );
}

#[test]
fn hs2_1v5krj_a_limit_after_any_work_is_never_a_refusal() {
    for (name, kind) in [
        ("limited_after_agent_delta", ProviderLimitKind::UsageLimit),
        ("limited_after_reasoning", ProviderLimitKind::UsageLimit),
        ("limited_after_command", ProviderLimitKind::RateLimit),
        ("limited_with_output_tokens", ProviderLimitKind::UsageLimit),
        (
            "limited_with_work_in_completed_items",
            ProviderLimitKind::UsageLimit,
        ),
    ] {
        let failure = replay(name).unwrap_or_else(|| panic!("{name} is a limit"));
        assert_eq!(failure.limit, limit(kind, false), "{name}");
    }
}

#[test]
fn hs2_1v5krj_other_failures_and_other_threads() {
    assert_eq!(replay("other_failure"), None);
    // Work on another thread does not mark this turn as having worked.
    assert!(
        replay("other_thread_work_is_ignored")
            .unwrap()
            .limit
            .refused_before_execution
    );
}

#[test]
fn hs2_1v5krj_fixture_shapes_match_the_generated_schema() {
    let fixture = fixture();
    let schema = &fixture["schema"];
    let variants: Vec<&str> = schema["codexErrorInfoUnitVariants"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for variant in [
        "usageLimitExceeded",
        "rateLimitExceeded",
        "serverOverloaded",
    ] {
        assert!(variants.contains(&variant), "{variant}");
    }
    // Every schema item type except the prompt and hook prompts counts as work.
    for kind in schema["threadItemTypes"].as_array().unwrap() {
        let kind = kind.as_str().unwrap();
        let work = item_is_work(&serde_json::json!({ "type": kind }));
        assert_eq!(work, !NOT_WORK_ITEMS.contains(&kind), "{kind}");
    }
    for name in NOT_WORK_ITEMS {
        assert!(
            schema["threadItemTypes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|kind| kind == name),
            "{name} is a schema item type"
        );
    }
    // Each fixture notification carries the fields the schema requires.
    let error_required = schema["errorNotificationRequired"].as_array().unwrap();
    for (name, notes) in fixture["turns"].as_object().unwrap() {
        for note in notes.as_array().unwrap() {
            let params = &note["params"];
            match note["method"].as_str().unwrap() {
                "error" => {
                    for field in error_required {
                        assert!(params.get(field.as_str().unwrap()).is_some(), "{name}");
                    }
                }
                "turn/completed" => {
                    assert!(params["turn"]["id"].is_string(), "{name}");
                    assert!(params["turn"]["items"].is_array(), "{name}");
                    assert!(params["turn"]["error"]["message"].is_string(), "{name}");
                }
                _ => {}
            }
        }
    }
}

#[test]
fn hs2_1v5krj_unknown_items_and_variant_objects() {
    // An item with no readable type, or a new type, fails closed as work.
    assert!(item_is_work(&serde_json::json!({})));
    assert!(item_is_work(&serde_json::json!({ "type": "futureItem" })));
    // A data-carrying variant keeps its reset; a malformed info is no limit.
    let tracker = CodexTurnLimit::default();
    let turn = |info: Value| serde_json::json!({ "items": [], "error": { "message": "x", "codexErrorInfo": info } });
    let failure = tracker
        .classify_failure(&turn(
            serde_json::json!({ "usage_limit_exceeded": { "resets_at": 1_800_000_000u64 } }),
        ))
        .unwrap();
    assert_eq!(failure.limit.resets_at_ms, Some(1_800_000_000_000));
    assert_eq!(failure.limit.kind, ProviderLimitKind::UsageLimit);
    assert_eq!(tracker.classify_failure(&turn(serde_json::json!(7))), None);
    assert_eq!(
        tracker.classify_failure(&serde_json::json!({ "items": [] })),
        None
    );
    // A retrying error alone never classifies the failure.
    let mut tracker = CodexTurnLimit::default();
    tracker.observe(
        &serde_json::json!({ "method": "error", "params": { "threadId": "t", "turnId": "u",
            "willRetry": true, "error": { "message": "x", "codexErrorInfo": "usageLimitExceeded" } } }),
        "t",
        Some("u"),
    );
    assert_eq!(
        tracker.classify_failure(&serde_json::json!({ "items": [] })),
        None
    );
    // Without a known turn id, the thread alone routes notifications.
    tracker.observe(
        &serde_json::json!({ "method": "turn/plan/updated", "params": { "threadId": "t", "turnId": "u" } }),
        "t",
        None,
    );
    assert!(tracker.worked);
}
