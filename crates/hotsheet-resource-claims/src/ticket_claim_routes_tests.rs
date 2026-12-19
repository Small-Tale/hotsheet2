//! HS2-JZ7RG9: the shared provider process-claim route adapter over a Local backend.

use std::sync::Arc;

use serde_json::json;

use crate::clock::ManualClock;
use crate::codec::{ClaimKey, StaticKeyProvider};
use crate::config::OfflinePolicy;
use crate::local::LocalBackend;
use crate::ticket_claims::{BoundSource, HolderKeying};

use super::*;

fn bound(dir: &std::path::Path) -> BoundSource {
    BoundSource {
        configuration: "shared".into(),
        binding_scope: "project",
        offline: OfflinePolicy::FailClosed,
        keying: HolderKeying::Required,
        backend: Arc::new(LocalBackend::new(
            dir.join("backend"),
            Arc::new(ManualClock::new(1_000_000_000_000)),
            Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([5; 32]))),
        )),
    }
}

fn claims(dir: &std::path::Path, source: Option<BoundSource>) -> TicketClaims {
    TicketClaims::with_resolver(dir, Arc::new(move |_: &str| Ok(source.clone())))
}

fn request(worker: &str) -> TicketClaimRequest {
    serde_json::from_value(json!({ "worker": worker, "label": "Session Label" })).unwrap()
}

#[test]
fn hs2_jz7rg9_route_splits_the_checkout_qualified_paths() {
    assert_eq!(
        route("/checkouts/app-1a2b/providers/jira-demo/tickets/DEMO-7/process-claim"),
        Some(TicketClaimRoute {
            checkout: "app-1a2b",
            connection: "jira-demo",
            native_id: "DEMO-7",
            action: None,
        })
    );
    assert_eq!(
        route("/checkouts/c/providers/gh/tickets/42/process-claim/renew").map(|r| r.action),
        Some(Some("renew"))
    );
    for other in [
        "/checkouts/c/providers/gh/tickets/42/advisory-claim",
        "/providers/gh/tickets/42/process-claim",
        "/checkouts//providers/gh/tickets/42/process-claim",
        "/checkouts/c/providers/gh/tickets/42/process-claim/renew/extra",
    ] {
        assert_eq!(route(other), None, "{other}");
    }
    assert_eq!(
        TicketClaimAction::parse("release"),
        Some(TicketClaimAction::Release)
    );
    assert_eq!(TicketClaimAction::parse("acquire"), None);
    assert_eq!(TicketClaimAction::Renew.as_str(), "renew");
}

#[test]
fn hs2_jz7rg9_an_unbound_connection_answers_unsupported_naming_the_bind_command() {
    let dir = tempfile::tempdir().unwrap();
    let claims = claims(dir.path(), None);
    let error = answer(
        &claims,
        "github-demo",
        "42",
        TicketClaimAction::Claim,
        &request("w"),
    )
    .unwrap_err();
    assert_eq!(http_status(&error), 501);
    assert_eq!(error.code(), "unsupported");
    assert!(
        error.to_string().contains("resource source bind"),
        "{error}"
    );
    assert_eq!(
        http_status(&status(&claims, "github-demo", "42", None).unwrap_err()),
        501
    );
}

#[test]
fn hs2_jz7rg9_claim_renew_and_release_answer_the_ticket_status() {
    let dir = tempfile::tempdir().unwrap();
    let claims = claims(dir.path(), Some(bound(dir.path())));
    let claimed = answer(
        &claims,
        "jira-demo",
        "DEMO-7",
        TicketClaimAction::Claim,
        &request("worker-a"),
    )
    .unwrap();
    assert_eq!(claimed["holder"]["holder"], "Session Label");
    assert_eq!(claimed["holder"]["mine"], true);
    assert_eq!(claimed["automatic_handoff_safe"], true);
    let text = claimed.to_string();
    assert!(
        !text.contains("worker-a") && !text.contains("renewal_token"),
        "{text}"
    );

    let held = answer(
        &claims,
        "jira-demo",
        "DEMO-7",
        TicketClaimAction::Claim,
        &request("worker-b"),
    )
    .unwrap_err();
    assert_eq!((http_status(&held), held.code()), (409, "held_by"));
    let not_held = answer(
        &claims,
        "jira-demo",
        "DEMO-7",
        TicketClaimAction::Renew,
        &request("worker-b"),
    )
    .unwrap_err();
    assert_eq!((http_status(&not_held), not_held.code()), (409, "not_held"));

    let renewed = answer(
        &claims,
        "jira-demo",
        "DEMO-7",
        TicketClaimAction::Renew,
        &request("worker-a"),
    )
    .unwrap();
    assert_eq!(renewed["holder"]["mine"], true);
    let seen = status(&claims, "jira-demo", "DEMO-7", Some("worker-b")).unwrap();
    assert_eq!(seen["holder"]["mine"], false);

    let released = answer(
        &claims,
        "jira-demo",
        "DEMO-7",
        TicketClaimAction::Release,
        &request("worker-a"),
    )
    .unwrap();
    assert_eq!(released["released"], true);
    let again = answer(
        &claims,
        "jira-demo",
        "DEMO-7",
        TicketClaimAction::Release,
        &request("worker-a"),
    )
    .unwrap();
    assert_eq!(again["released"], false);
    assert!(status(&claims, "jira-demo", "DEMO-7", None).unwrap()["holder"].is_null());
}

#[test]
fn hs2_jz7rg9_a_request_needs_a_worker_and_a_bounded_lease() {
    let dir = tempfile::tempdir().unwrap();
    let claims = claims(dir.path(), Some(bound(dir.path())));
    let blank = answer(&claims, "gh", "1", TicketClaimAction::Claim, &request("  ")).unwrap_err();
    assert_eq!(http_status(&blank), 400);
    for minutes in [0, MAX_LEASE_MINUTES + 1] {
        let error = answer(
            &claims,
            "gh",
            "1",
            TicketClaimAction::Claim,
            &TicketClaimRequest {
                worker: "w".into(),
                label: None,
                lease_minutes: Some(minutes),
            },
        )
        .unwrap_err();
        assert_eq!(http_status(&error), 400, "{minutes}");
    }
}
