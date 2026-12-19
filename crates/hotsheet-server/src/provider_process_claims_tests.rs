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
