use serde_json::{Value, json};

use super::*;

fn query(binding: &str, project: Option<&str>) -> BillingQuery {
    BillingQuery::new(binding.to_owned(), project.map(str::to_owned), 100, 400).unwrap()
}

fn bucket(start_time: u64, end_time: u64, results: Vec<Value>) -> Value {
    json!({"object":"bucket", "start_time":start_time, "end_time":end_time, "results":results})
}

fn page(data: Vec<Value>, next_page: Option<&str>) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "object":"page", "data":data, "has_more":next_page.is_some(), "next_page":next_page
    }))
    .unwrap()
}

fn usage(project_id: Option<&str>) -> Value {
    json!({
        "object":"organization.usage.completions.result",
        "project_id":project_id,
        "input_tokens":0,
        "output_tokens":9,
        "num_model_requests":1,
        "user_id":"synthetic-person",
        "api_key_id":"synthetic-provider-key-id"
    })
}

#[test]
fn hs2_gbrc9j_project_scope_is_applied_at_both_request_and_response_boundaries() {
    let query = query("billing-west", Some("proj_synthetic"));
    let snapshot = collect_with(
        &query,
        || 1700,
        |request| {
            if request.path.ends_with("/spend_limit") {
                assert_eq!(
                    request.path,
                    "/v1/organization/projects/proj_synthetic/spend_limit"
                );
                assert!(request.query.is_empty());
                return Ok(br#"{"object":"project.spend_limit","threshold_amount":0,"currency":"USD","interval":"month","enforcement":{"status":"inactive"},"notification_channel":{"recipients":["billing@example.invalid"]}}"#.to_vec());
            }
            let url = request_url(&request).unwrap();
            assert_eq!(url.origin().ascii_serialization(), ORIGIN);
            assert_eq!(url.path(), request.path);
            assert_eq!(
                url.query(),
                Some(
                    "start_time=100&end_time=400&bucket_width=1d&limit=31&project_ids%5B%5D=proj_synthetic&group_by%5B%5D=project_id"
                )
            );
            if request.path == "/v1/organization/usage/completions" {
                return Ok(page(
                    vec![bucket(100, 300, vec![usage(Some("proj_synthetic"))])],
                    None,
                ));
            }
            assert_eq!(request.path, "/v1/organization/costs");
            Ok(br#"{"object":"page","data":[{"object":"bucket","start_time":100,"end_time":300,"results":[{"object":"organization.costs.result","project_id":"proj_other","amount":{"value":900,"currency":"usd"}}]}],"has_more":false}"#.to_vec())
        },
    );

    assert_eq!(snapshot.binding, "billing-west");
    assert_eq!(snapshot.scope, BillingScope::Project);
    assert_eq!(snapshot.observed_at_ms, 1700);
    assert_eq!(snapshot.costs, Err(BillingReason::InvalidResponse).into());
    assert_eq!(
        snapshot.completions_usage,
        Ok(vec![BillingBucket {
            start_time: 100,
            end_time: 300,
            results: vec![CompletionUsage {
                input_tokens: 0,
                output_tokens: 9,
                input_cached_tokens: None,
                requests: 1,
            }],
        }])
        .into()
    );
    assert_eq!(
        snapshot.spend_limit,
        Ok(SpendLimit {
            amount_cents: 0,
            currency: "USD".into(),
            enforcement: Enforcement::Inactive,
            interval: "month".to_owned(),
        })
        .into()
    );
    let json = serde_json::to_string(&snapshot).unwrap();
    for removed in [
        "proj_synthetic",
        "proj_other",
        "synthetic-person",
        "synthetic-provider-key-id",
        "@example",
        "notification_channel",
    ] {
        assert!(!json.contains(removed));
    }
}

#[test]
fn hs2_gbrc9j_keeps_cost_precision_missing_amounts_and_independent_errors() {
    let query = query("billing-east", None);
    let snapshot = collect_with(
        &query,
        || 1800,
        |request| {
            match request.path.as_str() {
        "/v1/organization/usage/completions" => Err(BillingReason::AccessDenied),
        "/v1/organization/costs" => Ok(br#"{"object":"page","data":[{"object":"bucket","start_time":100,"end_time":400,"results":[{"object":"organization.costs.result","amount":{"value":-1.2345678901234567890,"currency":"usd"}},{"object":"organization.costs.result","amount":{"value":0,"currency":"eur"}},{"object":"organization.costs.result","amount":{"value":4}},{"object":"organization.costs.result"}]}],"has_more":false,"next_page":null}"#.to_vec()),
        "/v1/organization/spend_limit" => Err(BillingReason::NotFound),
        _ => unreachable!(),
    }
        },
    );

    assert_eq!(
        snapshot.completions_usage,
        Err(BillingReason::AccessDenied).into()
    );
    assert_eq!(snapshot.spend_limit, Err(BillingReason::NotFound).into());
    assert_eq!(
        snapshot.costs,
        Ok(vec![BillingBucket {
            start_time: 100,
            end_time: 400,
            results: vec![
                Some(CostAmount {
                    amount: "-1.2345678901234567890".into(),
                    currency: "usd".into()
                }),
                Some(CostAmount {
                    amount: "0".into(),
                    currency: "eur".into()
                }),
                None,
                None,
            ],
        }])
        .into()
    );
    assert_eq!(
        snapshot.throughput,
        BillingReading::Unavailable {
            reason: BillingReason::ThroughputUnobserved,
        }
    );
    assert_eq!(
        snapshot.prepaid_balance,
        BillingReading::Unsupported {
            reason: BillingReason::PrepaidBalanceUnsupported,
        }
    );
}

#[test]
fn hs2_gbrc9j_pages_are_bounded_and_missing_or_replayed_cursors_are_rejected() {
    let query = query("billing", None);
    let mut seen = Vec::new();
    let rows = read_report(
        &query,
        "/usage",
        &mut |request| {
            let cursor = request
                .query
                .iter()
                .find(|(name, _)| *name == "page")
                .map(|(_, value)| value.clone());
            seen.push(cursor.clone());
            match cursor.as_deref() {
                None => Ok(page(
                    vec![bucket(100, 200, vec![usage(None)])],
                    Some("page_A+="),
                )),
                Some("page_A+=") => {
                    let url = request_url(&request).unwrap();
                    assert!(url.query().unwrap().ends_with("&page=page_A%2B%3D"));
                    Ok(page(vec![bucket(200, 300, Vec::new())], None))
                }
                _ => unreachable!(),
            }
        },
        wire::usage,
    )
    .unwrap();
    assert_eq!(seen, [None, Some("page_A+=".into())]);
    assert_eq!(rows[1].start_time, 200);
    assert!(rows[1].results.is_empty());

    let missing = br#"{"object":"page","data":[],"has_more":true}"#;
    assert!(matches!(
        wire::usage(missing, &query),
        Err(BillingReason::InvalidResponse)
    ));
    let duplicate = read_report(
        &query,
        "/usage",
        &mut |_| Ok(page(Vec::new(), Some("page_same"))),
        wire::usage,
    );
    assert_eq!(duplicate, Err(BillingReason::InvalidResponse));
    let mut requests = 0;
    let capped = read_report(
        &query,
        "/usage",
        &mut |_| {
            requests += 1;
            Ok(page(Vec::new(), Some(&format!("page_{requests}"))))
        },
        wire::usage,
    );
    assert_eq!(capped, Err(BillingReason::PageLimit));
    assert_eq!(requests, MAX_PAGES);
}

#[test]
fn hs2_gbrc9j_rejects_invalid_input_and_cross_scope_response_shapes() {
    assert!(matches!(
        BillingQuery::new("person@example.invalid".into(), None, 100, 200),
        Err(QueryError::Binding)
    ));
    assert!(matches!(
        BillingQuery::new("binding".into(), Some("proj_example/../".into()), 100, 200),
        Err(QueryError::Project)
    ));
    assert!(matches!(
        BillingQuery::new("binding".into(), None, 200, 100),
        Err(QueryError::Range)
    ));
    assert!(matches!(
        BillingQuery::new("binding".into(), None, 100, 101 + MAX_RANGE_SECONDS),
        Err(QueryError::Range)
    ));

    let project = query("account-a-project", Some("proj_exact"));
    let unscoped = page(vec![bucket(100, 200, vec![usage(None)])], None);
    assert!(matches!(
        wire::usage(&unscoped, &project),
        Err(BillingReason::InvalidResponse)
    ));
    let outside = page(vec![bucket(99, 200, vec![usage(None)])], None);
    assert!(matches!(
        wire::usage(&outside, &query("account-b-org", None)),
        Err(BillingReason::InvalidResponse)
    ));
    let wrong_limit = br#"{"object":"organization.spend_limit","threshold_amount":100,"currency":"USD","interval":"month","enforcement":{"status":"enforcing"}}"#;
    assert_eq!(
        wire::spend_limit(wrong_limit, &project),
        Err(BillingReason::InvalidResponse)
    );
    let wrong_project = br#"{"object":"project.spend_limit","project_id":"proj_other","threshold_amount":100,"currency":"USD","interval":"month","enforcement":{"status":"enforcing"}}"#;
    assert_eq!(
        wire::spend_limit(wrong_project, &project),
        Err(BillingReason::InvalidResponse)
    );
}

#[test]
fn hs2_gbrc9j_credentials_are_forwarded_only_as_valid_redacted_bearer_headers() {
    assert!(authorization(&SecretString::from("")).is_none());
    assert!(authorization(&SecretString::from("test\r\nInjected: value")).is_none());
    let header = authorization(&SecretString::from("synthetic-admin-value")).unwrap();
    assert!(header.is_sensitive());
    assert_eq!(header.to_str().unwrap(), "Bearer synthetic-admin-value");
    assert!(!format!("{header:?}").contains("synthetic-admin-value"));
    assert_eq!(http_reason(302), BillingReason::RequestRejected);
    assert_eq!(http_reason(401), BillingReason::InvalidCredential);
    assert_eq!(http_reason(403), BillingReason::AccessDenied);
    assert_eq!(http_reason(429), BillingReason::RateLimited);
    assert_eq!(http_reason(503), BillingReason::ProviderUnavailable);
}
