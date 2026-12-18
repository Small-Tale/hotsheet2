//! Synthetic-transport tests for the Anthropic billing read (HS2-1JGQBW). No real
//! credentials or provider endpoints are used; every value here is invented.

use std::collections::VecDeque;

use serde_json::{Value, json};

use super::*;

/// 2026-03-01T00:00:00Z.
const START: u64 = EARLIEST_START + 59 * DAY;
const END: u64 = START + 3 * DAY;
const NOW: u64 = START + 14 * DAY + 3600;
const WORKSPACE: &str = "wrkspc_synthetic01";

fn query(workspace: Option<&str>) -> BillingQuery {
    BillingQuery::new(
        "billing-east".to_owned(),
        workspace.map(str::to_owned),
        START,
        END,
        NOW,
    )
    .unwrap()
}

fn iso(seconds: u64) -> String {
    rfc3339(seconds).unwrap()
}

fn group(product: &str, workspace: Option<&str>) -> Value {
    json!({
        "product": product,
        "workspace_id": workspace,
        "actor": {"type":"user_actor","email_address":"person@example.invalid","name":"Synthetic Person","user_id":"user_synthetic","deleted":false},
        "api_key_id": "apikey_synthetic",
        "model": "claude-synthetic"
    })
}

fn usage_row(day: u64, product: &str, workspace: Option<&str>) -> Value {
    json!({
        "starting_at": iso(START + day * DAY),
        "ending_at": iso(START + (day + 1) * DAY),
        "group": group(product, workspace),
        "usage": {
            "uncached_input_tokens": 10,
            "cache_creation": {"ephemeral_1h_input_tokens": 1, "ephemeral_5m_input_tokens": 2},
            "cache_read_input_tokens": 3,
            "output_tokens": 4,
            "total_tokens": 20,
            "requests": 5,
            "server_tool_use": {"web_search_requests": 6}
        }
    })
}

fn cost_row(day: u64, product: &str, workspace: Option<&str>, amount: &str) -> Value {
    json!({
        "starting_at": iso(START + day * DAY),
        "ending_at": iso(START + (day + 1) * DAY),
        "group": group(product, workspace),
        "cost": {"amount": amount, "list_amount": "51600.000001", "currency": "USD", "requests": null}
    })
}

fn page(data: Vec<Value>, refreshed: Option<u64>, next_page: Option<&str>) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "data": data,
        "data_refreshed_at": refreshed.map(iso),
        "has_more": next_page.is_some(),
        "next_page": next_page
    }))
    .unwrap()
}

fn spend(data: Vec<Value>, next_page: Option<&str>) -> Vec<u8> {
    serde_json::to_vec(&json!({"data": data, "next_page": next_page})).unwrap()
}

fn cap(scope: Value, amount: Option<&str>, enabled: bool) -> Value {
    json!({
        "type": "spend_limit",
        "id": "spl_synthetic",
        "amount": amount,
        "currency": "USD",
        "period": "monthly",
        "is_enabled": enabled,
        "created_at": "2026-01-02T00:00:00Z",
        "updated_at": "2026-01-02T00:00:00Z",
        "scope": scope
    })
}

/// One recorded read: path, beta header and query parameters.
type Sent = (String, &'static str, Vec<(&'static str, String)>);

/// A scripted transport: each surface answers from its own queue.
struct Script {
    usage: VecDeque<Result<Vec<u8>, BillingReason>>,
    cost: VecDeque<Result<Vec<u8>, BillingReason>>,
    spend: VecDeque<Result<Vec<u8>, BillingReason>>,
    requests: Vec<Sent>,
}

impl Script {
    fn new() -> Self {
        Self {
            usage: VecDeque::new(),
            cost: VecDeque::new(),
            spend: VecDeque::new(),
            requests: Vec::new(),
        }
    }

    fn run(&mut self, query: &BillingQuery) -> BillingSnapshot {
        collect_with(
            query,
            || 1700,
            |request| {
                self.requests
                    .push((request.path.to_owned(), request.beta, request.query.clone()));
                let queue = match request.path {
                    "/v1/organizations/analytics/usage" => &mut self.usage,
                    "/v1/organizations/analytics/cost" => &mut self.cost,
                    "/v1/organizations/spend_limits" => &mut self.spend,
                    other => panic!("unexpected path {other}"),
                };
                queue.pop_front().expect("unscripted request")
            },
        )
    }
}

fn values<'a>(parameters: &'a [(&'static str, String)], name: &str) -> Vec<&'a str> {
    parameters
        .iter()
        .filter(|(key, _)| *key == name)
        .map(|(_, value)| value.as_str())
        .collect()
}

#[test]
fn hs2_1jgqbw_requests_are_fixed_host_gets_scoped_to_api_products_and_the_workspace() {
    let query = query(Some(WORKSPACE));
    let mut script = Script::new();
    script.usage.push_back(Ok(page(
        vec![usage_row(0, "messages_api", Some(WORKSPACE))],
        Some(END),
        None,
    )));
    script.cost.push_back(Ok(page(vec![], Some(END), None)));
    script.spend.push_back(Ok(spend(vec![], None)));
    script.run(&query);

    let [usage, cost, spend_limits] = script.requests.as_slice() else {
        panic!("expected three reads, got {:?}", script.requests);
    };
    for (request, path) in [
        (usage, "/v1/organizations/analytics/usage"),
        (cost, "/v1/organizations/analytics/cost"),
    ] {
        assert_eq!(request.0, path);
        assert_eq!(request.1, "analytics-usage-cost-2026-08-24");
        let parameters = &request.2;
        assert_eq!(values(parameters, "starting_at"), ["2026-03-01T00:00:00Z"]);
        assert_eq!(values(parameters, "ending_at"), ["2026-03-04T00:00:00Z"]);
        assert_eq!(values(parameters, "time_bucket_width"), ["1d"]);
        assert_eq!(
            values(parameters, "products[]"),
            ["messages_api", "message_batches_api", "managed_agents_api"]
        );
        assert_eq!(
            values(parameters, "group_by[]"),
            ["product", "workspace_id"]
        );
        assert_eq!(values(parameters, "workspace_ids[]"), [WORKSPACE]);
        assert_eq!(values(parameters, "order_by"), ["time"]);
        assert_eq!(values(parameters, "order"), ["asc"]);
        assert!(values(parameters, "page").is_empty());
    }
    assert_eq!(spend_limits.0, "/v1/organizations/spend_limits");
    assert_eq!(spend_limits.1, "spend-limit-reads-2026-09-26");
    assert_eq!(values(&spend_limits.2, "workspace_id"), [WORKSPACE]);

    let url = request_url(&ReadRequest {
        path: "/v1/organizations/analytics/usage",
        beta: ANALYTICS_BETA,
        query: usage.2.clone(),
    })
    .unwrap();
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.host_str(), Some("api.anthropic.com"));
    assert!(url.as_str().contains("products%5B%5D=messages_api"));
    assert!(
        url.as_str()
            .contains("starting_at=2026-03-01T00%3A00%3A00Z")
    );

    // An organization read neither groups nor filters by workspace.
    let mut script = Script::new();
    script.usage.push_back(Ok(page(vec![], Some(END), None)));
    script.cost.push_back(Ok(page(vec![], Some(END), None)));
    script.spend.push_back(Ok(spend(vec![], None)));
    script.run(&self::query(None));
    for (_, _, parameters) in &script.requests {
        assert!(values(parameters, "workspace_ids[]").is_empty());
        assert!(values(parameters, "workspace_id").is_empty());
        assert!(!values(parameters, "group_by[]").contains(&"workspace_id"));
    }
}

#[test]
fn hs2_1jgqbw_rows_from_other_products_workspaces_or_days_invalidate_only_their_report() {
    let cases = [
        usage_row(0, "claude_code", Some(WORKSPACE)),
        usage_row(0, "messages_api", Some("wrkspc_other")),
        usage_row(0, "messages_api", None),
        usage_row(3, "messages_api", Some(WORKSPACE)),
        json!({
            "starting_at": iso(START + 3600), "ending_at": iso(START + DAY + 3600),
            "group": group("messages_api", Some(WORKSPACE)),
            "usage": usage_row(0, "messages_api", None)["usage"].clone()
        }),
    ];
    for row in cases {
        let mut script = Script::new();
        script.usage.push_back(Ok(page(vec![row], Some(END), None)));
        script.cost.push_back(Ok(page(
            vec![cost_row(0, "message_batches_api", Some(WORKSPACE), "1.5")],
            Some(END),
            None,
        )));
        script.spend.push_back(Ok(spend(vec![], None)));
        let snapshot = script.run(&query(Some(WORKSPACE)));
        assert_eq!(
            snapshot.usage,
            BillingReading::Unavailable {
                reason: BillingReason::InvalidResponse
            }
        );
        assert!(matches!(snapshot.costs, BillingReading::Available { .. }));
        assert!(matches!(
            snapshot.spend_limits,
            BillingReading::Available { .. }
        ));
    }

    // A null product cannot prove API attribution.
    let mut row = usage_row(0, "messages_api", None);
    row["group"]["product"] = Value::Null;
    let mut script = Script::new();
    script.usage.push_back(Ok(page(vec![row], Some(END), None)));
    script.cost.push_back(Ok(page(vec![], Some(END), None)));
    script.spend.push_back(Ok(spend(vec![], None)));
    assert_eq!(
        script.run(&query(None)).usage,
        BillingReading::Unavailable {
            reason: BillingReason::InvalidResponse
        }
    );
}

#[test]
fn hs2_1jgqbw_freshness_marks_days_past_the_watermark_and_never_reads_missing_data_as_zero() {
    let mut script = Script::new();
    script.usage.push_back(Ok(page(
        vec![
            usage_row(0, "messages_api", None),
            usage_row(0, "managed_agents_api", None),
            usage_row(2, "messages_api", None),
        ],
        Some(START + 2 * DAY + 4 * 3600),
        None,
    )));
    script.cost.push_back(Ok(page(vec![], None, None)));
    script.spend.push_back(Ok(spend(vec![], None)));
    let snapshot = script.run(&query(None));
    let BillingReading::Available { value: report } = snapshot.usage else {
        panic!("usage unavailable: {:?}", snapshot.usage);
    };
    assert_eq!(report.data_refreshed_at, START + 2 * DAY + 4 * 3600);
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| (row.start_time, row.product.as_str(), row.refreshed))
            .collect::<Vec<_>>(),
        [
            (START, "messages_api", true),
            (START, "managed_agents_api", true),
            (START + 2 * DAY, "messages_api", false),
        ]
    );
    assert_eq!(
        report.rows[0].value,
        ApiUsage {
            uncached_input_tokens: 10,
            cache_creation_1h_input_tokens: 1,
            cache_creation_5m_input_tokens: 2,
            cache_read_input_tokens: 3,
            output_tokens: 4,
            total_tokens: 20,
            requests: Some(5),
            web_search_requests: Some(6),
        }
    );
    // No export yet: not zero, not refreshed.
    assert_eq!(
        snapshot.costs,
        BillingReading::Unavailable {
            reason: BillingReason::NotRefreshed
        }
    );

    // Rows without a watermark, or pages from different exports, are inconsistent.
    for pages in [
        vec![page(vec![usage_row(0, "messages_api", None)], None, None)],
        vec![
            page(
                vec![usage_row(0, "messages_api", None)],
                Some(END),
                Some("c1"),
            ),
            page(
                vec![usage_row(1, "messages_api", None)],
                Some(END - 60),
                None,
            ),
        ],
    ] {
        let mut script = Script::new();
        script.usage.extend(pages.into_iter().map(Ok));
        script.cost.push_back(Ok(page(vec![], Some(END), None)));
        script.spend.push_back(Ok(spend(vec![], None)));
        assert_eq!(
            script.run(&query(None)).usage,
            BillingReading::Unavailable {
                reason: BillingReason::InvalidResponse
            }
        );
    }
}

#[test]
fn hs2_1jgqbw_costs_keep_exact_fractional_minor_unit_strings() {
    let mut script = Script::new();
    script.usage.push_back(Ok(page(vec![], Some(END), None)));
    script.cost.push_back(Ok(page(
        vec![
            cost_row(0, "messages_api", None, "41280.000000"),
            cost_row(1, "messages_api", None, "0.000001"),
            cost_row(
                2,
                "messages_api",
                None,
                "123456789012345678901234567890.123456",
            ),
        ],
        Some(END),
        None,
    )));
    script.spend.push_back(Ok(spend(vec![], None)));
    let snapshot = script.run(&query(None));
    let BillingReading::Available { value: report } = snapshot.costs else {
        panic!("costs unavailable: {:?}", snapshot.costs);
    };
    assert_eq!(
        report
            .rows
            .iter()
            .map(|row| row.value.amount_minor.as_str())
            .collect::<Vec<_>>(),
        [
            "41280.000000",
            "0.000001",
            "123456789012345678901234567890.123456"
        ]
    );
    assert_eq!(report.rows[0].value.list_amount_minor, "51600.000001");
    assert_eq!(report.rows[0].value.currency, "USD");
    assert_eq!(report.rows[0].value.requests, None);

    for amount in ["", "1e3", "-1.0", "1.", ".5", "NaN", "1,000.00"] {
        let mut script = Script::new();
        script.usage.push_back(Ok(page(vec![], Some(END), None)));
        script.cost.push_back(Ok(page(
            vec![cost_row(0, "messages_api", None, amount)],
            Some(END),
            None,
        )));
        script.spend.push_back(Ok(spend(vec![], None)));
        assert_eq!(
            script.run(&query(None)).costs,
            BillingReading::Unavailable {
                reason: BillingReason::InvalidResponse
            },
            "{amount:?}"
        );
    }
}

#[test]
fn hs2_1jgqbw_cursors_are_bounded_replays_rejected_and_an_expired_series_restarts_once() {
    let empty = || page(vec![], Some(END), None);
    let mut script = Script::new();
    script.usage.extend([
        Ok(page(
            vec![usage_row(0, "messages_api", None)],
            Some(END),
            Some("c1"),
        )),
        Ok(page(
            vec![usage_row(1, "messages_api", None)],
            Some(END),
            None,
        )),
    ]);
    script.cost.push_back(Ok(empty()));
    script.spend.push_back(Ok(spend(vec![], None)));
    let snapshot = script.run(&query(None));
    let BillingReading::Available { value: report } = snapshot.usage else {
        panic!("usage unavailable");
    };
    assert_eq!(report.rows.len(), 2);
    assert_eq!(values(&script.requests[1].2, "page"), ["c1"]);

    // Replayed cursor, too many pages, has_more without a cursor.
    let replay = vec![
        page(vec![], Some(END), Some("c1")),
        page(vec![], Some(END), Some("c1")),
    ];
    let endless = (0..MAX_PAGES)
        .map(|n| page(vec![], Some(END), Some(&format!("c{n}"))))
        .collect::<Vec<_>>();
    let inconsistent = vec![
        serde_json::to_vec(
            &json!({"data":[],"data_refreshed_at":iso(END),"has_more":true,"next_page":null}),
        )
        .unwrap(),
    ];
    for (pages, reason) in [
        (replay, BillingReason::InvalidResponse),
        (endless, BillingReason::PageLimit),
        (inconsistent, BillingReason::InvalidResponse),
    ] {
        let mut script = Script::new();
        script.usage.extend(pages.into_iter().map(Ok));
        script.cost.push_back(Ok(empty()));
        script.spend.push_back(Ok(spend(vec![], None)));
        assert_eq!(
            script.run(&query(None)).usage,
            BillingReading::Unavailable { reason }
        );
    }

    // An expired cursor discards the partial series and restarts from page one once.
    let mut script = Script::new();
    script.usage.extend([
        Ok(page(
            vec![usage_row(0, "messages_api", None)],
            Some(END),
            Some("c1"),
        )),
        Err(BillingReason::CursorExpired),
        Ok(page(
            vec![usage_row(0, "messages_api", None)],
            Some(END),
            None,
        )),
    ]);
    script.cost.extend([
        Ok(page(vec![], Some(END), Some("k1"))),
        Err(BillingReason::CursorExpired),
        Ok(page(vec![], Some(END), Some("k2"))),
        Err(BillingReason::CursorExpired),
    ]);
    script.spend.push_back(Ok(spend(vec![], None)));
    let snapshot = script.run(&query(None));
    let BillingReading::Available { value: report } = snapshot.usage else {
        panic!("usage unavailable");
    };
    assert_eq!(report.rows.len(), 1);
    assert!(values(&script.requests[2].2, "page").is_empty());
    assert_eq!(
        snapshot.costs,
        BillingReading::Unavailable {
            reason: BillingReason::CursorExpired
        }
    );
    assert_eq!(status_reason(410), BillingReason::CursorExpired);
    assert_eq!(status_reason(403), BillingReason::AccessDenied);
}

#[test]
fn hs2_1jgqbw_spend_caps_keep_scopes_distinct_and_fail_independently() {
    let organization_caps = spend(
        vec![
            cap(json!({"type":"organization"}), Some("50000"), false),
            cap(json!({"type":"usage_tier"}), Some("10000000"), true),
            cap(
                json!({"type":"workspace","workspace_id":WORKSPACE}),
                None,
                true,
            ),
            cap(
                json!({"type":"user","user_id":"user_synthetic"}),
                Some("100"),
                true,
            ),
        ],
        None,
    );
    let mut script = Script::new();
    script.usage.push_back(Ok(page(vec![], Some(END), None)));
    script.cost.push_back(Ok(page(vec![], Some(END), None)));
    script.spend.push_back(Ok(organization_caps));
    assert_eq!(
        script.run(&query(None)).spend_limits,
        BillingReading::Available {
            value: vec![
                SpendCap {
                    scope: CapScope::Organization,
                    amount_minor: Some("50000".to_owned()),
                    currency: "USD".to_owned(),
                    period: "monthly".to_owned(),
                    enabled: false,
                },
                SpendCap {
                    scope: CapScope::UsageTier,
                    amount_minor: Some("10000000".to_owned()),
                    currency: "USD".to_owned(),
                    period: "monthly".to_owned(),
                    enabled: true,
                },
            ]
        }
    );

    // A workspace read keeps only its own cap; a null amount means no numeric cap.
    let mut script = Script::new();
    script.usage.push_back(Ok(page(vec![], Some(END), None)));
    script.cost.push_back(Ok(page(vec![], Some(END), None)));
    script.spend.extend([
        Ok(spend(
            vec![cap(json!({"type":"usage_tier"}), Some("1"), true)],
            Some("s1"),
        )),
        Ok(spend(
            vec![cap(
                json!({"type":"workspace","workspace_id":WORKSPACE}),
                None,
                true,
            )],
            None,
        )),
    ]);
    assert_eq!(
        script.run(&query(Some(WORKSPACE))).spend_limits,
        BillingReading::Available {
            value: vec![SpendCap {
                scope: CapScope::Workspace,
                amount_minor: None,
                currency: "USD".to_owned(),
                period: "monthly".to_owned(),
                enabled: true,
            }]
        }
    );

    // Another workspace's cap, an unknown scope or a fractional cap is invalid.
    for item in [
        cap(
            json!({"type":"workspace","workspace_id":"wrkspc_other"}),
            Some("1"),
            true,
        ),
        cap(json!({"type":"future_scope"}), Some("1"), true),
        cap(
            json!({"type":"workspace","workspace_id":WORKSPACE}),
            Some("1.5"),
            true,
        ),
    ] {
        let mut script = Script::new();
        script.usage.push_back(Ok(page(vec![], Some(END), None)));
        script.cost.push_back(Ok(page(vec![], Some(END), None)));
        script.spend.push_back(Ok(spend(vec![item], None)));
        assert_eq!(
            script.run(&query(Some(WORKSPACE))).spend_limits,
            BillingReading::Unavailable {
                reason: BillingReason::InvalidResponse
            }
        );
    }

    // Without preview access the spend-limit read fails alone.
    let mut script = Script::new();
    script.usage.push_back(Ok(page(
        vec![usage_row(0, "messages_api", None)],
        Some(END),
        None,
    )));
    script.cost.push_back(Ok(page(vec![], Some(END), None)));
    script.spend.push_back(Err(BillingReason::AccessDenied));
    let snapshot = script.run(&query(None));
    assert!(matches!(snapshot.usage, BillingReading::Available { .. }));
    assert!(matches!(snapshot.costs, BillingReading::Available { .. }));
    assert_eq!(
        snapshot.spend_limits,
        BillingReading::Unavailable {
            reason: BillingReason::AccessDenied
        }
    );
    assert_eq!(
        snapshot.prepaid_balance,
        BillingReading::Unsupported {
            reason: BillingReason::PrepaidBalanceUnsupported
        }
    );
    assert_eq!(
        snapshot.throughput,
        BillingReading::Unavailable {
            reason: BillingReason::ThroughputUnobserved
        }
    );
}

#[test]
fn hs2_1jgqbw_output_carries_no_provider_identifiers_or_actor_details() {
    let mut script = Script::new();
    script.usage.push_back(Ok(page(
        vec![usage_row(0, "messages_api", Some(WORKSPACE))],
        Some(END),
        None,
    )));
    script.cost.push_back(Ok(page(
        vec![cost_row(0, "messages_api", Some(WORKSPACE), "1.000000")],
        Some(END),
        None,
    )));
    script.spend.push_back(Ok(spend(
        vec![cap(
            json!({"type":"workspace","workspace_id":WORKSPACE}),
            Some("5"),
            true,
        )],
        None,
    )));
    let output = serde_json::to_string(&script.run(&query(Some(WORKSPACE)))).unwrap();
    for private in [
        WORKSPACE,
        "person@example.invalid",
        "Synthetic Person",
        "user_synthetic",
        "apikey_synthetic",
        "spl_synthetic",
        "claude-synthetic",
    ] {
        assert!(!output.contains(private), "{private} leaked into {output}");
    }
    assert!(output.contains("\"provider\":\"anthropic\""));
    assert!(output.contains("\"scope\":\"workspace\""));
}

#[test]
fn hs2_1jgqbw_rejects_unaligned_long_early_stale_or_future_ranges_and_invalid_labels() {
    let new = |workspace: Option<&str>, start: u64, end: u64| {
        BillingQuery::new(
            "billing-east".to_owned(),
            workspace.map(str::to_owned),
            start,
            end,
            NOW,
        )
    };
    assert!(
        BillingQuery::new(
            "b".to_owned(),
            None,
            START,
            START + 31 * DAY,
            START + 40 * DAY
        )
        .is_ok()
    );
    // The current UTC day may be read through its end.
    assert!(new(None, START, (NOW / DAY + 1) * DAY).is_ok());
    for (start, end) in [
        (START + 1, END),
        (START, END - 1),
        (START, START),
        (END, START),
        (START, START + 32 * DAY),
        (EARLIEST_START - DAY, EARLIEST_START + DAY),
        (START, (NOW / DAY + 2) * DAY),
    ] {
        assert!(
            matches!(new(None, start, end), Err(QueryError::Range)),
            "{start}..{end}"
        );
    }
    let late_now = START + 366 * DAY;
    assert!(matches!(
        BillingQuery::new("b".to_owned(), None, START, END, late_now),
        Err(QueryError::Range)
    ));
    for workspace in ["wrkspc_", "proj_synthetic", "wrkspc_a/b", "wrkspc_a b"] {
        assert!(matches!(
            new(Some(workspace), START, END),
            Err(QueryError::Workspace)
        ));
    }
    assert!(matches!(
        BillingQuery::new("bad label".to_owned(), None, START, END, NOW),
        Err(QueryError::Binding)
    ));
}

#[test]
fn hs2_1jgqbw_credentials_are_sent_only_as_valid_sensitive_api_key_headers() {
    let header = api_key(&SecretString::from("sk-ant-admin-synthetic".to_owned())).unwrap();
    assert!(header.is_sensitive());
    assert_eq!(header.to_str().unwrap(), "sk-ant-admin-synthetic");
    for invalid in ["", "has space", "line\nbreak", "\u{e9}"] {
        assert!(api_key(&SecretString::from(invalid.to_owned())).is_none());
    }
    // An unusable key never reaches the transport: every read reports it.
    let snapshot = collect(&query(None), &SecretString::from("bad key".to_owned()));
    let invalid =
        |reading: &str| reading == r#"{"status":"unavailable","reason":"invalid_credential"}"#;
    assert!(invalid(&serde_json::to_string(&snapshot.usage).unwrap()));
    assert!(invalid(&serde_json::to_string(&snapshot.costs).unwrap()));
    assert!(invalid(
        &serde_json::to_string(&snapshot.spend_limits).unwrap()
    ));
}
