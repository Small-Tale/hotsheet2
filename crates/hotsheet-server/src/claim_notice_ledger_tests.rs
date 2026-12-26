use std::path::PathBuf;

use hotsheet_model::{Timestamp, Ulid};
use hotsheet_ticketing::claim_gate::ClaimConflict;

use super::*;

fn conflict(slug: &str) -> ClaimConflict {
    ClaimConflict {
        ticket: Ulid::new(),
        slug: slug.into(),
        worker: "claude-a".into(),
        holder: "Build agent".into(),
        holder_confirmed: None,
        detected_at: Timestamp::new("2026-12-25T00:00:00Z"),
    }
}

fn root() -> PathBuf {
    PathBuf::from("store.hs2")
}

#[test]
fn hs2_23g0z8_a_busy_session_with_a_tool_boundary_hook_holds_until_its_turn_ends() {
    let mut ledger = ClaimNoticeLedger::default();
    let lost = conflict("HS-1");
    // Without a proven hook a busy turn still gets the transport (the old behavior).
    assert_eq!(
        ledger.plan("t1", Some("s1"), true, &lost),
        Plan::Push,
        "no hook has asked yet"
    );
    ledger.push_failed("t1", Some("s1"), &lost);
    ledger.tool_boundary("t1", Some("s1"));
    assert_eq!(ledger.plan("t1", Some("s1"), true, &lost), Plan::Hold);
    ledger.hold("t1", Some("s1"), "project".into(), root());
    ledger.hold("t1", Some("s1"), "project".into(), root());
    assert_eq!(
        ledger.plan("t1", Some("s1"), true, &lost),
        Plan::Hold,
        "a repeated pass keeps holding"
    );
    let ended = ledger.turn_ended("t1");
    assert_eq!(ended.rerun, vec![("project".into(), root())], "once");
    assert!(ended.acknowledge.is_empty());
    assert_eq!(
        ledger.plan("t1", Some("s1"), false, &lost),
        Plan::Push,
        "an idle session is pushed"
    );
    assert_eq!(ledger.turn_ended("t1"), TurnEnd::default(), "drained");
}

#[test]
fn hs2_23g0z8_a_session_is_pushed_once_and_a_restarted_session_again() {
    let mut ledger = ClaimNoticeLedger::default();
    let lost = conflict("HS-1");
    assert_eq!(ledger.plan("t1", Some("s1"), false, &lost), Plan::Push);
    assert_eq!(
        ledger.pushed("t1", Some("s1"), false, false, root(), &lost),
        Outcome::Pending,
        "an unconfirmed inbox post stays pending (HS2-NMZX5D)"
    );
    for _ in 0..3 {
        assert_eq!(
            ledger.plan("t1", Some("s1"), false, &lost),
            Plan::Skip,
            "no repeat on every pass"
        );
    }
    let other = conflict("HS-2");
    assert_eq!(
        ledger.plan("t1", Some("s1"), false, &other),
        Plan::Push,
        "another loss is its own notice"
    );
    assert_eq!(
        ledger.plan("t1", Some("s2"), false, &lost),
        Plan::Push,
        "a new session in the terminal is told again"
    );
    ledger.forget("t1");
    assert_eq!(ledger.plan("t1", Some("s2"), false, &lost), Plan::Push);
}

#[test]
fn hs2_23g0z8_a_failed_push_is_retried_by_the_next_pass() {
    let mut ledger = ClaimNoticeLedger::default();
    let lost = conflict("HS-1");
    assert_eq!(ledger.plan("t1", None, false, &lost), Plan::Push);
    assert_eq!(
        ledger.plan("t1", None, false, &lost),
        Plan::Skip,
        "reserved while in flight"
    );
    ledger.push_failed("t1", None, &lost);
    assert_eq!(ledger.plan("t1", None, false, &lost), Plan::Push);
}

#[test]
fn hs2_23g0z8_queue_acceptance_into_a_busy_turn_is_acknowledged_when_the_turn_ends() {
    let mut ledger = ClaimNoticeLedger::default();
    let idle = conflict("HS-1");
    let busy = conflict("HS-2");
    assert_eq!(ledger.plan("t1", Some("s1"), false, &idle), Plan::Push);
    assert_eq!(
        ledger.pushed("t1", Some("s1"), false, true, root(), &idle),
        Outcome::Acknowledge,
        "an idle session starts its turn with the prompt"
    );
    assert_eq!(ledger.plan("t1", Some("s1"), true, &busy), Plan::Push);
    assert_eq!(
        ledger.pushed("t1", Some("s1"), true, true, root(), &busy),
        Outcome::AtTurnEnd,
        "accepted is not consumed (HS2-ACPYJW)"
    );
    assert_eq!(
        ledger.turn_ended("other").acknowledge,
        Vec::new(),
        "another terminal's turn releases nothing"
    );
    assert_eq!(ledger.turn_ended("t1").acknowledge, vec![(root(), busy)]);
    assert!(ledger.turn_ended("t1").acknowledge.is_empty(), "once");
}

#[test]
fn hs2_23g0z8_a_new_session_drops_the_old_sessions_waits() {
    let mut ledger = ClaimNoticeLedger::default();
    let lost = conflict("HS-1");
    ledger.tool_boundary("t1", Some("s1"));
    assert_eq!(ledger.plan("t1", Some("s1"), true, &lost), Plan::Hold);
    ledger.hold("t1", Some("s1"), "project".into(), root());
    assert_eq!(
        ledger.plan("t1", Some("s2"), true, &lost),
        Plan::Push,
        "the replacement session has not proven its hook"
    );
    assert!(
        ledger.turn_ended("t1").rerun.is_empty(),
        "the old session's hold went with it"
    );
}
