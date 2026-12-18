use super::*;

fn openai(observed_at_ms: u64) -> ApiBillingReport {
    ApiBillingReport::OpenAi(openai::BillingSnapshot {
        provider: "openai".into(),
        mode: "api_key".into(),
        binding: "east".into(),
        scope: openai::BillingScope::Project,
        observed_at_ms,
        start_time: 86_400,
        end_time: 8 * 86_400,
        completions_usage: BillingReading::Available {
            value: vec![openai::BillingBucket {
                start_time: 86_400,
                end_time: 2 * 86_400,
                results: vec![openai::CompletionUsage {
                    input_tokens: 7,
                    output_tokens: 3,
                    input_cached_tokens: None,
                    requests: 1,
                }],
            }],
        },
        costs: BillingReading::Available {
            value: vec![openai::BillingBucket {
                start_time: 86_400,
                end_time: 2 * 86_400,
                results: vec![Some(openai::CostAmount {
                    amount: "0.000012345678901234567890".into(),
                    currency: "usd".into(),
                })],
            }],
        },
        spend_limit: BillingReading::Unavailable {
            reason: BillingReason::AccessDenied,
        },
        throughput: BillingReading::Unavailable {
            reason: BillingReason::ThroughputUnobserved,
        },
        prepaid_balance: BillingReading::Unsupported {
            reason: BillingReason::PrepaidBalanceUnsupported,
        },
    })
}

fn anthropic(observed_at_ms: u64) -> ApiBillingReport {
    ApiBillingReport::Anthropic(anthropic::BillingSnapshot {
        provider: "anthropic".into(),
        mode: "api_key".into(),
        binding: "east".into(),
        scope: anthropic::BillingScope::Organization,
        observed_at_ms,
        start_time: 86_400,
        end_time: 8 * 86_400,
        usage: BillingReading::Unavailable {
            reason: BillingReason::NotRefreshed,
        },
        costs: BillingReading::Available {
            value: anthropic::Report {
                data_refreshed_at: 2 * 86_400,
                rows: vec![anthropic::DailyRow {
                    start_time: 86_400,
                    end_time: 2 * 86_400,
                    product: "messages_api".into(),
                    refreshed: true,
                    value: anthropic::ApiCost {
                        amount_minor: "1234.5678".into(),
                        list_amount_minor: "2000".into(),
                        currency: "USD".into(),
                        requests: Some(2),
                    },
                }],
            },
        },
        spend_limits: BillingReading::Available {
            value: vec![anthropic::SpendCap {
                scope: anthropic::CapScope::UsageTier,
                amount_minor: None,
                currency: "USD".into(),
                period: "month".into(),
                enabled: true,
            }],
        },
        throughput: BillingReading::Unavailable {
            reason: BillingReason::ThroughputUnobserved,
        },
        prepaid_balance: BillingReading::Unsupported {
            reason: BillingReason::PrepaidBalanceUnsupported,
        },
    })
}

#[test]
fn hs2_cajy7q_both_provider_reports_round_trip_to_their_own_shape() {
    for report in [openai(5), anthropic(5)] {
        let encoded = serde_json::to_string(&report).unwrap();
        let decoded: ApiBillingReport = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, report);
    }
    let encoded = serde_json::to_value(openai(5)).unwrap();
    assert_eq!(
        encoded["costs"]["value"][0]["results"][0]["amount"], "0.000012345678901234567890",
        "exact decimal text"
    );
    assert_eq!(encoded["spend_limit"]["status"], "unavailable");
}

#[test]
fn hs2_cajy7q_billing_ages_after_a_day_and_missing_reports_stay_unavailable() {
    let day = BILLING_MAX_AGE_MS;
    let account = |report| ApiBillingAccountUsage {
        provider: "openai_api".into(),
        account: "east".into(),
        availability: UsageAvailability::Available,
        reason: None,
        report,
    };
    let fresh = account(Some(openai(1_000)));
    assert_eq!(fresh.availability_at(1_000), UsageAvailability::Available);
    assert_eq!(
        fresh.availability_at(1_000 + day - 1),
        UsageAvailability::Available
    );
    assert_eq!(fresh.availability_at(1_000 + day), UsageAvailability::Stale);
    assert_eq!(
        account(None).availability_at(0),
        UsageAvailability::Unavailable
    );
}

#[test]
fn hs2_cajy7q_snapshots_without_billing_still_decode_and_omit_the_section() {
    let old = r#"{"host_id":null,"as_of_ms":1,"accounts":[]}"#;
    let snapshot: super::super::ProviderUsageSnapshot = serde_json::from_str(old).unwrap();
    assert!(snapshot.api_billing_accounts.is_empty());
    let encoded = serde_json::to_string(&snapshot).unwrap();
    assert!(!encoded.contains("api_billing_accounts"));
}
