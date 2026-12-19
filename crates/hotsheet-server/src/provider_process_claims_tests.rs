//! HS2-JZ7RG9: a lost provider process claim is pushed to the losing session alone, once.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use hotsheet_resource_claims::ticket_claims::{BoundSource, HolderKeying};
use hotsheet_resource_claims::{
    ClaimKey, LocalBackend, ManualClock, OfflinePolicy, StaticKeyProvider,
};

use super::*;

struct Fake {
    sessions: Vec<(String, String)>,
    pushed: RefCell<Vec<(String, String)>>,
    fail: bool,
}

impl SessionReach for Fake {
    fn sessions(&self) -> Vec<(String, String)> {
        self.sessions.clone()
    }
    fn push(&self, terminal: &str, prompt: &str) -> Result<(), String> {
        if self.fail {
            return Err("gone".into());
        }
        self.pushed
            .borrow_mut()
            .push((terminal.into(), prompt.into()));
        Ok(())
    }
}

const LEASE: Duration = Duration::from_secs(60);

/// One machine home and a Local backend on a manual clock; `worker-a` lost `42` to
/// `worker-b` and `7` to `worker-c`.
fn with_losses(dir: &std::path::Path) -> TicketClaims {
    let clock = Arc::new(ManualClock::new(1_000_000_000_000));
    let source = BoundSource {
        configuration: "shared".into(),
        binding_scope: "machine",
        offline: OfflinePolicy::FailClosed,
        keying: HolderKeying::Required,
        backend: Arc::new(LocalBackend::new(
            dir.join("backend"),
            clock.clone(),
            Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([6; 32]))),
        )),
    };
    let claims =
        TicketClaims::with_resolver(dir, Arc::new(move |_: &str| Ok(Some(source.clone()))));
    claims
        .claim("github-demo", "42", "worker-a", Some("Session A"), LEASE)
        .unwrap();
    claims
        .claim("jira-demo", "DEMO-7", "worker-gone", Some("Gone"), LEASE)
        .unwrap();
    clock.advance_ms(61_000);
    claims
        .claim("github-demo", "42", "worker-b", Some("Session B"), LEASE)
        .unwrap();
    claims
        .claim("jira-demo", "DEMO-7", "worker-c", Some("Session C"), LEASE)
        .unwrap();
    assert_eq!(claims.reconcile("github-demo", "42").unwrap().len(), 1);
    assert_eq!(claims.reconcile("jira-demo", "DEMO-7").unwrap().len(), 1);
    claims
}

#[test]
fn hs2_jz7rg9_the_losing_session_alone_is_told_once_and_the_others_stay_pending() {
    let dir = tempfile::tempdir().unwrap();
    let claims = with_losses(dir.path());
    let reach = Fake {
        sessions: vec![
            ("t1".into(), "worker-b".into()),
            ("t2".into(), "worker-a".into()),
        ],
        pushed: RefCell::default(),
        fail: false,
    };
    assert_eq!(deliver(&claims, &reach), 1);
    let pushed = reach.pushed.borrow().clone();
    assert_eq!(pushed.len(), 1);
    assert_eq!(
        pushed[0].0, "t2",
        "only the terminal whose worker lost the claim"
    );
    assert!(
        pushed[0].1.contains("github-demo/42") && pushed[0].1.contains("Session B"),
        "{}",
        pushed[0].1
    );
    assert!(
        !pushed[0].1.contains("worker-a"),
        "the worker id is not echoed"
    );
    // Told once; the unreachable session's loss waits for a later call.
    assert_eq!(deliver(&claims, &reach), 0);
    let pending = claims.pending_losses().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].worker, "worker-gone");
}

#[test]
fn hs2_jz7rg9_a_failed_push_stays_pending() {
    let dir = tempfile::tempdir().unwrap();
    let claims = with_losses(dir.path());
    let reach = Fake {
        sessions: vec![("t2".into(), "worker-a".into())],
        pushed: RefCell::default(),
        fail: true,
    };
    assert_eq!(deliver(&claims, &reach), 0);
    assert_eq!(claims.pending_losses().unwrap().len(), 2);
}

fn provider_ticket() -> ApiTicket {
    let ticket = hotsheet_model::Ticket::new(
        ulid::Ulid::new(),
        "42",
        "Synthetic provider ticket",
        "issue",
        "2026-12-19T00:00:00Z",
        "2026-12-19T00:00:00Z",
    );
    ApiTicket::from_provider(&ticket, "github-demo", None)
}

#[test]
fn hs2_t0enzg_a_process_claim_fills_the_claim_fields_markdown_tickets_use() {
    let live = TicketClaimDisplay {
        holder: Some("Session A".into()),
        expires_at: Some("2026-12-19T01:00:00Z".into()),
        provisional: false,
        lost: None,
    };
    let mut ticket = provider_ticket();
    apply_ticket_view_claim(&mut ticket, &live);
    assert_eq!(ticket.claimed_by.as_deref(), Some("Session A"));
    assert_eq!(ticket.worker_label.as_deref(), Some("Session A"));
    assert_eq!(
        ticket.claim_lease_expires_at.as_deref(),
        Some("2026-12-19T01:00:00Z")
    );
    assert_eq!(ticket.claim_standing, None);

    // Provisional reads as provisional, never as an exclusive claim.
    let mut ticket = provider_ticket();
    apply_ticket_view_claim(
        &mut ticket,
        &TicketClaimDisplay {
            provisional: true,
            ..live.clone()
        },
    );
    assert_eq!(ticket.claim_standing, Some(ClaimStanding::Provisional));

    // A loss wins over the live holder's standing and names both sides.
    let mut ticket = provider_ticket();
    apply_ticket_view_claim(
        &mut ticket,
        &TicketClaimDisplay {
            lost: Some(
                hotsheet_resource_claims::ticket_claims::TicketClaimLossDisplay {
                    worker: "worker-a".into(),
                    holder: "Session B".into(),
                    detected_at: "2026-12-19T00:30:00Z".into(),
                },
            ),
            holder: Some("Session B".into()),
            ..live.clone()
        },
    );
    assert_eq!(
        ticket.claim_standing,
        Some(ClaimStanding::Lost {
            worker: "worker-a".into(),
            holder: "Session B".into(),
            holder_confirmed: None,
            detected_at: "2026-12-19T00:30:00Z".into(),
        })
    );
    assert_eq!(ticket.claimed_by.as_deref(), Some("Session B"));

    // A loss with no live holder leaves the claim fields empty.
    let mut ticket = provider_ticket();
    apply_ticket_view_claim(
        &mut ticket,
        &TicketClaimDisplay {
            holder: None,
            expires_at: None,
            provisional: false,
            lost: Some(
                hotsheet_resource_claims::ticket_claims::TicketClaimLossDisplay {
                    worker: "worker-a".into(),
                    holder: "Session B".into(),
                    detected_at: String::new(),
                },
            ),
        },
    );
    assert!(ticket.claimed_by.is_none() && ticket.claim_lease_expires_at.is_none());
    assert!(matches!(
        ticket.claim_standing,
        Some(ClaimStanding::Lost { .. })
    ));
}
