use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use axum::body::Body;
use axum::http::Request;
use hotsheet_ticketing::provider_usage::ProviderUsageSnapshot;
use hotsheet_ticketing::provider_usage::billing::{
    BillingReading, BillingReason, anthropic, openai,
};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;

const SECRET: &str = "synthetic-secret";

fn fixture() -> (tempfile::TempDir, AppState) {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init(directory.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(directory.path().join("machine"))
        .with_machine_remote_auth()
        .unwrap();
    (directory, state)
}

fn share(provider: &str, binding: &str, key_ref: &str, scope_id: Option<&str>) -> BillingShare {
    BillingShare {
        provider: provider.into(),
        key_ref: key_ref.into(),
        binding: binding.into(),
        scope_id: scope_id.map(Into::into),
    }
}

fn unread<T>() -> BillingReading<T> {
    BillingReading::Unavailable {
        reason: BillingReason::ThroughputUnobserved,
    }
}

/// A synthetic report in the provider's real shape; `amount` marks which read produced it.
fn report(share: &BillingShare, amount: &str) -> ApiBillingReport {
    // One fixed observation time, so identical reads compare equal.
    static OBSERVED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let observed_at_ms = *OBSERVED.get_or_init(|| now_seconds() * 1000);
    if share.provider == "openai" {
        ApiBillingReport::OpenAi(openai::BillingSnapshot {
            provider: "openai".into(),
            mode: "api_key".into(),
            binding: share.binding.clone(),
            scope: if share.scope_id.is_some() {
                openai::BillingScope::Project
            } else {
                openai::BillingScope::Organization
            },
            observed_at_ms,
            start_time: 0,
            end_time: 86_400,
            completions_usage: unread(),
            costs: BillingReading::Available {
                value: vec![openai::BillingBucket {
                    start_time: 0,
                    end_time: 86_400,
                    results: vec![Some(openai::CostAmount {
                        amount: amount.into(),
                        currency: "usd".into(),
                    })],
                }],
            },
            spend_limit: unread(),
            throughput: unread(),
            prepaid_balance: BillingReading::Unsupported {
                reason: BillingReason::PrepaidBalanceUnsupported,
            },
        })
    } else {
        ApiBillingReport::Anthropic(anthropic::BillingSnapshot {
            provider: "anthropic".into(),
            mode: "api_key".into(),
            binding: share.binding.clone(),
            scope: anthropic::BillingScope::Organization,
            observed_at_ms,
            start_time: 0,
            end_time: 86_400,
            usage: unread(),
            costs: BillingReading::Available {
                value: anthropic::Report {
                    data_refreshed_at: 86_400,
                    rows: vec![anthropic::DailyRow {
                        start_time: 0,
                        end_time: 86_400,
                        product: "messages_api".into(),
                        refreshed: true,
                        value: anthropic::ApiCost {
                            amount_minor: amount.into(),
                            list_amount_minor: amount.into(),
                            currency: "USD".into(),
                            requests: None,
                        },
                    }],
                },
            },
            spend_limits: unread(),
            throughput: unread(),
            prepaid_balance: BillingReading::Unsupported {
                reason: BillingReason::PrepaidBalanceUnsupported,
            },
        })
    }
}

/// Credentials exist for every reference except `missing`; each read is counted.
fn sources(reads: Arc<AtomicUsize>, amount: &'static str) -> BillingSources {
    BillingSources {
        probes_enabled: Arc::new(|| true),
        resolve: Arc::new(|_, provider, reference| {
            (reference != "missing")
                .then(|| SecretString::from(format!("synthetic-{}-{reference}", provider.as_str())))
        }),
        read: Arc::new(move |share, key, _| {
            // The purpose-bound key for this share's own provider and reference.
            assert_eq!(
                key.expose(),
                format!("synthetic-{}-{}", share.provider, share.key_ref)
            );
            reads.fetch_add(1, Ordering::SeqCst);
            Some(report(share, amount))
        }),
    }
}

fn cost(usage: &ApiBillingAccountUsage) -> String {
    match usage.report.as_ref().unwrap() {
        ApiBillingReport::OpenAi(report) => match &report.costs {
            BillingReading::Available { value } => {
                value[0].results[0].as_ref().unwrap().amount.clone()
            }
            _ => panic!("no cost"),
        },
        ApiBillingReport::Anthropic(report) => match &report.costs {
            BillingReading::Available { value } => value.rows[0].value.amount_minor.clone(),
            _ => panic!("no cost"),
        },
    }
}

async fn read_snapshot(state: &AppState) -> ProviderUsageSnapshot {
    let response = crate::app(state.clone())
        .oneshot(
            Request::builder()
                .uri("/host-health/provider-usage")
                .header("x-hotsheet-secret", SECRET)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
async fn hs2_cajy7q_a_refresh_publishes_each_share_beside_unchanged_throughput() {
    let (_directory, state) = fixture();
    let home = state.machine_home().to_path_buf();
    for config in [
        share("openai", "east", "east.ref", Some("proj_synthetic")),
        share("anthropic", "east", "east.ref", None),
        share("openai", "west", "missing", None),
    ] {
        billing_share::upsert_share(&home, config).unwrap();
    }
    let reads = Arc::new(AtomicUsize::new(0));
    state
        .provider_usage
        .billing
        .set_sources(sources(reads.clone(), "0.0000012345678901234567"));
    let mut events = state.events.subscribe();

    assert_eq!(request_refresh(&state), RefreshStatus::Started);
    assert_eq!(state.provider_usage.billing.wait_idle(), 1);
    assert_eq!(
        reads.load(Ordering::SeqCst),
        2,
        "no read without a credential"
    );
    let mut nudged = Vec::new();
    while let Ok(event) = events.try_recv() {
        assert_eq!(event.kind, "provider_usage");
        assert!(event.message.is_none());
        nudged.push(event.id);
    }
    nudged.sort();
    assert_eq!(nudged, ["anthropic_api", "openai_api", "openai_api"]);

    let snapshot = read_snapshot(&state).await;
    assert!(
        snapshot.api_accounts.is_empty(),
        "billing is not throughput"
    );
    let billing = &snapshot.api_billing_accounts;
    let keys: Vec<_> = billing
        .iter()
        .map(|usage| (usage.provider.as_str(), usage.account.as_str()))
        .collect();
    assert_eq!(
        keys,
        [
            ("anthropic_api", "east"),
            ("openai_api", "east"),
            ("openai_api", "west")
        ]
    );
    for usage in &billing[..2] {
        assert_eq!(usage.availability, UsageAvailability::Available);
        assert_eq!(usage.reason, None);
        assert_eq!(cost(usage), "0.0000012345678901234567", "exact decimal");
    }
    assert!(matches!(
        billing[1].report,
        Some(ApiBillingReport::OpenAi(openai::BillingSnapshot {
            scope: openai::BillingScope::Project,
            ..
        }))
    ));
    assert_eq!(billing[2].availability, UsageAvailability::Unavailable);
    assert_eq!(
        billing[2].reason,
        Some(BillingUnavailable::CredentialUnresolved)
    );
    assert!(billing[2].report.is_none());
    let encoded = serde_json::to_string(&snapshot).unwrap();
    for private in ["proj_synthetic", "east.ref", "synthetic-openai", "missing"] {
        assert!(!encoded.contains(private), "{private} leaked");
    }
    assert_eq!(reads.load(Ordering::SeqCst), 2, "a snapshot read is idle");
    assert!(events.try_recv().is_err());

    // An unchanged second pass reads again but publishes nothing new.
    assert_eq!(request_refresh(&state), RefreshStatus::Started);
    assert_eq!(state.provider_usage.billing.wait_idle(), 2);
    assert_eq!(reads.load(Ordering::SeqCst), 4);
    assert!(events.try_recv().is_err(), "identical billing is quiet");
}

#[tokio::test]
async fn hs2_cajy7q_probes_off_never_resolves_a_credential() {
    let (_directory, state) = fixture();
    billing_share::upsert_share(
        state.machine_home(),
        share("openai", "east", "east.ref", None),
    )
    .unwrap();
    state.provider_usage.billing.set_sources(BillingSources {
        probes_enabled: Arc::new(|| false),
        resolve: Arc::new(|_, _, _| panic!("credential resolved with probes off")),
        read: Arc::new(|_, _, _| panic!("provider read with probes off")),
    });
    state.spawn_provider_billing();
    assert_eq!(request_refresh(&state), RefreshStatus::ProbesOff);
    assert_eq!(state.provider_usage.billing.wait_idle(), 0);
    assert!(read_snapshot(&state).await.api_billing_accounts.is_empty());
}

#[tokio::test]
async fn hs2_cajy7q_overlapping_requests_coalesce_into_one_more_pass() {
    let (_directory, state) = fixture();
    billing_share::upsert_share(
        state.machine_home(),
        share("anthropic", "east", "east.ref", None),
    )
    .unwrap();
    let (entered_tx, entered) = mpsc::channel::<()>();
    let (release, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    state.provider_usage.billing.set_sources(BillingSources {
        probes_enabled: Arc::new(|| true),
        resolve: Arc::new(|_, _, _| Some(SecretString::from("synthetic"))),
        read: Arc::new(move |share, _, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            entered_tx.send(()).unwrap();
            release_rx.lock_or_recover().recv().unwrap();
            Some(report(share, "1"))
        }),
    });
    assert_eq!(request_refresh(&state), RefreshStatus::Started);
    entered.recv().unwrap();
    for _ in 0..3 {
        assert_eq!(request_refresh(&state), RefreshStatus::Coalesced);
    }
    release.send(()).unwrap();
    entered.recv().unwrap();
    release.send(()).unwrap();
    assert_eq!(state.provider_usage.billing.wait_idle(), 2);
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn hs2_cajy7q_a_share_replaced_during_a_read_never_gets_the_old_result() {
    let (_directory, state) = fixture();
    let home = state.machine_home().to_path_buf();
    let config = share("openai", "east", "east.ref", None);
    billing_share::upsert_share(&home, config.clone()).unwrap();
    let replacing = Arc::new(AtomicUsize::new(1));
    let reads = Arc::new(AtomicUsize::new(0));
    let (counted, readd, home_for_read) = (reads.clone(), replacing.clone(), home.clone());
    state.provider_usage.billing.set_sources(BillingSources {
        probes_enabled: Arc::new(|| true),
        resolve: Arc::new(|_, _, _| Some(SecretString::from("synthetic"))),
        read: Arc::new(move |share, _, _| {
            let read = counted.fetch_add(1, Ordering::SeqCst);
            if readd.load(Ordering::SeqCst) == 1 {
                // Remove and re-add the identical configuration while this read is out.
                billing_share::remove_share(&home_for_read, ApiProvider::OpenAi, "east").unwrap();
                billing_share::upsert_share(&home_for_read, share.clone()).unwrap();
                readd.store(0, Ordering::SeqCst);
            }
            Some(report(share, if read == 0 { "old" } else { "new" }))
        }),
    });
    request_refresh(&state);
    state.provider_usage.billing.wait_idle();
    assert!(read_snapshot(&state).await.api_billing_accounts.is_empty());
    request_refresh(&state);
    state.provider_usage.billing.wait_idle();
    let snapshot = read_snapshot(&state).await;
    assert_eq!(snapshot.api_billing_accounts.len(), 1);
    assert_eq!(cost(&snapshot.api_billing_accounts[0]), "new");
}

#[tokio::test]
async fn hs2_cajy7q_unreadable_registry_keeps_results_and_removal_keeps_throughput() {
    let (_directory, state) = fixture();
    let home = state.machine_home().to_path_buf();
    billing_share::upsert_share(&home, share("openai", "east", "east.ref", None)).unwrap();
    billing_share::upsert_share(&home, share("anthropic", "east", "east.ref", None)).unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    state
        .provider_usage
        .billing
        .set_sources(sources(reads.clone(), "5"));
    let router = crate::app(state.clone());
    let throughput = Request::post("/host-health/provider-usage/api-throughput")
        .header("content-type", "application/json")
        .header("x-hotsheet-secret", SECRET)
        .body(Body::from(
            serde_json::json!({
                "provider": "openai",
                "binding": "east",
                "headers": [["x-ratelimit-remaining-requests", "9"]]
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(
        router.oneshot(throughput).await.unwrap().status(),
        StatusCode::OK
    );
    request_refresh(&state);
    state.provider_usage.billing.wait_idle();
    assert_eq!(read_snapshot(&state).await.api_billing_accounts.len(), 2);

    let registry = home.join("provider-billing-shares.json");
    let valid = std::fs::read(&registry).unwrap();
    std::fs::write(&registry, b"{not json").unwrap();
    request_refresh(&state);
    state.provider_usage.billing.wait_idle();
    assert_eq!(
        reads.load(Ordering::SeqCst),
        2,
        "no read from a corrupt registry"
    );
    assert_eq!(read_snapshot(&state).await.api_billing_accounts.len(), 2);

    std::fs::write(&registry, valid).unwrap();
    assert!(billing_share::remove_share(&home, ApiProvider::OpenAi, "east").unwrap());
    let mut events = state.events.subscribe();
    request_refresh(&state);
    state.provider_usage.billing.wait_idle();
    let snapshot = read_snapshot(&state).await;
    assert_eq!(snapshot.api_billing_accounts.len(), 1);
    assert_eq!(snapshot.api_billing_accounts[0].provider, "anthropic_api");
    assert_eq!(snapshot.api_accounts.len(), 1, "throughput survives");
    assert_eq!(snapshot.api_accounts[0].provider, "openai_api");
    assert_eq!(events.try_recv().unwrap().id, "openai_api");
}

#[tokio::test]
async fn hs2_cajy7q_only_the_local_host_bearer_can_request_a_refresh() {
    let (_directory, state) = fixture();
    let reads = Arc::new(AtomicUsize::new(0));
    state
        .provider_usage
        .billing
        .set_sources(sources(reads.clone(), "1"));
    let post = |secret: Option<&str>| {
        let mut request = Request::post("/host-health/provider-usage/refresh");
        if let Some(secret) = secret {
            request = request.header("x-hotsheet-secret", secret);
        }
        request.body(Body::empty()).unwrap()
    };
    let router = crate::app(state.clone());
    let refused = router.clone().oneshot(post(None)).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    for caller in [
        Caller::BrowserSession { local: true },
        Caller::BrowserSession { local: false },
        Caller::Certificate,
    ] {
        assert!(
            refresh(State(state.clone()), Extension(caller))
                .await
                .is_err()
        );
    }
    let accepted = router.oneshot(post(Some(SECRET))).await.unwrap();
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);
    let body: serde_json::Value =
        serde_json::from_slice(&accepted.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body, serde_json::json!({ "status": "started" }));
    assert_eq!(state.provider_usage.billing.wait_idle(), 1);
    assert_eq!(reads.load(Ordering::SeqCst), 0, "no share is configured");
}
