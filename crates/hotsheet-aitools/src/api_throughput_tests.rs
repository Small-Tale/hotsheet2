use super::*;

const AT: u64 = 1_796_000_000_000;

fn bucket(throughput: &ApiThroughput, name: &str) -> ThroughputBucket {
    throughput.buckets[name].clone()
}

#[test]
fn hs2_cajy7q_anthropic_headers_keep_each_bucket_and_provider_reset_times() {
    let headers = [
        ("anthropic-ratelimit-requests-limit", "50"),
        ("anthropic-ratelimit-requests-remaining", "49"),
        ("anthropic-ratelimit-requests-reset", "2026-12-11T00:00:01Z"),
        ("Anthropic-RateLimit-Tokens-Limit", "90000"),
        ("anthropic-ratelimit-tokens-remaining", "89000"),
        ("anthropic-ratelimit-input-tokens-limit", "40000"),
        ("anthropic-ratelimit-input-tokens-remaining", "39000"),
        (
            "anthropic-ratelimit-input-tokens-reset",
            "2026-12-11T00:00:30Z",
        ),
        ("anthropic-ratelimit-output-tokens-limit", "8000"),
        ("anthropic-ratelimit-output-tokens-remaining", "7000"),
        ("anthropic-priority-input-tokens-limit", "1000"),
        ("anthropic-priority-output-tokens-remaining", "10"),
        // Identity and unrelated headers never become fields.
        ("anthropic-organization-id", "org-synthetic"),
        ("request-id", "req-synthetic"),
        ("set-cookie", "session=synthetic"),
    ];
    let observed = observe(ApiProvider::Anthropic, headers, AT).unwrap();
    assert_eq!(observed.availability, UsageAvailability::Available);
    assert_eq!(observed.observed_at_ms, AT);
    assert_eq!(
        observed
            .buckets
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "input_tokens",
            "output_tokens",
            "priority_input_tokens",
            "priority_output_tokens",
            "requests",
            "tokens"
        ]
    );
    let requests = bucket(&observed, "requests");
    assert_eq!((requests.limit, requests.remaining), (Some(50), Some(49)));
    assert_eq!(requests.resets_at_ms, Some(1_796_947_201_000));
    assert_eq!(requests.reset_basis, Some(ResetBasis::ProviderTimestamp));
    assert_eq!(
        bucket(&observed, "input_tokens").resets_at_ms,
        Some(1_796_947_230_000)
    );
    let tokens = bucket(&observed, "tokens");
    assert_eq!(
        (tokens.limit, tokens.resets_at_ms, tokens.reset_basis),
        (Some(90_000), None, None),
        "a missing reset stays missing"
    );
    assert_eq!(
        bucket(&observed, "priority_output_tokens").remaining,
        Some(10)
    );
    let text = serde_json::to_string(&observed).unwrap();
    for private in ["org-synthetic", "req-synthetic", "session="] {
        assert!(!text.contains(private), "{private} leaked");
    }
}

#[test]
fn hs2_cajy7q_openai_headers_turn_reset_durations_into_observed_times() {
    let headers = [
        ("x-ratelimit-limit-requests", "60"),
        ("x-ratelimit-remaining-requests", "59"),
        ("x-ratelimit-reset-requests", "1s"),
        ("x-ratelimit-limit-tokens", "150000"),
        ("x-ratelimit-remaining-tokens", "149984"),
        ("x-ratelimit-reset-tokens", "6m0s"),
        ("x-ratelimit-limit-project-tokens", "5000"),
        ("openai-organization", "org-synthetic"),
        ("openai-project", "proj_synthetic"),
    ];
    let observed = observe(ApiProvider::OpenAi, headers, AT).unwrap();
    let requests = bucket(&observed, "requests");
    assert_eq!(requests.resets_at_ms, Some(AT + 1_000));
    assert_eq!(requests.reset_basis, Some(ResetBasis::ObservedDuration));
    let tokens = bucket(&observed, "tokens");
    assert_eq!(
        (tokens.limit, tokens.remaining, tokens.resets_at_ms),
        (Some(150_000), Some(149_984), Some(AT + 360_000))
    );
    assert_eq!(bucket(&observed, "project_tokens").limit, Some(5_000));
    let text = serde_json::to_string(&observed).unwrap();
    assert!(!text.contains("org-synthetic") && !text.contains("proj_synthetic"));
    assert!(
        observe(
            ApiProvider::OpenAi,
            [("anthropic-ratelimit-requests-limit", "5")],
            AT
        )
        .is_none(),
        "the other provider's family is not read"
    );
}

#[test]
fn hs2_cajy7q_durations_parse_exactly_and_reject_malformed_text() {
    for (text, expected) in [
        ("1s", Some(1_000)),
        ("20ms", Some(20)),
        ("6m0s", Some(360_000)),
        ("1h2m3.5s", Some(3_723_500)),
        ("0.0015s", Some(1)),
        ("", None),
        ("5", None),
        ("1.s", None),
        ("s", None),
        ("1d", None),
        ("-1s", None),
    ] {
        assert_eq!(duration_ms(text), expected, "{text:?}");
    }
}

#[test]
fn hs2_cajy7q_malformed_values_drop_only_their_own_field() {
    let observed = observe(
        ApiProvider::Anthropic,
        [
            ("anthropic-ratelimit-requests-limit", "fifty"),
            ("anthropic-ratelimit-requests-remaining", "49"),
            ("anthropic-ratelimit-requests-reset", "tomorrow"),
            ("anthropic-ratelimit-tokens-limit", "-1"),
            ("anthropic-ratelimit-Bad Bucket-limit", "1"),
            ("anthropic-ratelimit-tokens-colour", "1"),
        ],
        AT,
    )
    .unwrap();
    assert_eq!(observed.buckets.len(), 1, "{observed:?}");
    let requests = bucket(&observed, "requests");
    assert_eq!(
        (requests.limit, requests.remaining, requests.resets_at_ms),
        (None, Some(49), None)
    );
    assert!(
        observe(
            ApiProvider::Anthropic,
            [("anthropic-ratelimit-requests-limit", "x")],
            AT
        )
        .is_none(),
        "no usable value means no observation"
    );
    assert!(observe(ApiProvider::Anthropic, [("content-type", "json")], AT).is_none());
}

#[test]
fn hs2_cajy7q_retry_after_is_kept_alone_and_buckets_are_bounded() {
    let retry = observe(ApiProvider::Anthropic, [("retry-after", "30")], AT).unwrap();
    assert!(retry.buckets.is_empty());
    assert_eq!(retry.retry_at_ms, Some(AT + 30_000));
    assert!(
        observe(
            ApiProvider::OpenAi,
            [("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT")],
            AT
        )
        .is_none(),
        "only delay seconds are read"
    );

    let names: Vec<String> = (0..40)
        .map(|index| format!("x-ratelimit-limit-bucket{index}"))
        .collect();
    let many = observe(
        ApiProvider::OpenAi,
        names.iter().map(|name| (name.as_str(), "1")),
        AT,
    );
    assert!(
        many.is_none(),
        "names resembling a header family are not buckets"
    );
    let long_value = "9".repeat(MAX_VALUE + 1);
    assert!(
        observe(
            ApiProvider::OpenAi,
            [("x-ratelimit-limit-requests", long_value.as_str())],
            AT
        )
        .is_none()
    );
}

#[test]
fn hs2_cajy7q_cached_observation_stales_after_its_relevant_reset() {
    let observed = observe(
        ApiProvider::OpenAi,
        [
            ("x-ratelimit-reset-requests", "1s"),
            ("x-ratelimit-remaining-requests", "1"),
        ],
        AT,
    )
    .unwrap();
    assert_eq!(
        observed.availability_at(AT + 999),
        UsageAvailability::Available
    );
    assert_eq!(
        observed.availability_at(AT + 1_000),
        UsageAvailability::Stale
    );
}
