//! HS2-NHEJ10 transition tests: claim-next scoped by human assignment (docs/10 §10.4).

use super::*;
use crate::store::StoreMetadata;

const ME_EMAIL: &str = "dana@example.com";
const OTHER: &str = "sam@example.com";

fn store(prefix: &str) -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new(prefix)).unwrap();
    (dir, store)
}

fn ts(s: &str) -> Timestamp {
    Timestamp::new(s)
}

/// A ticket created at a fixed time with `assignees`; a lower `id` sorts first.
fn add(store: &FsStore, id: u128, title: &str, up_next: bool, assignees: &[&str]) -> Ticket {
    let ticket = create(
        store,
        Ulid(id),
        &store.metadata().unwrap().ticket_prefix,
        ts("2026-11-01T00:00:00Z"),
        NewTicket {
            title: title.into(),
            up_next,
            ..Default::default()
        },
    )
    .unwrap();
    if assignees.is_empty() {
        return ticket;
    }
    reassign(store, &ticket.id, assignees)
}

fn reassign(store: &FsStore, id: &Ulid, assignees: &[&str]) -> Ticket {
    assign(
        store,
        id,
        ts("2026-11-01T00:00:01Z"),
        Some(assignees.iter().map(|a| (*a).to_string()).collect()),
        Vec::new(),
    )
    .unwrap()
}

fn person(email: &str) -> ClaimNextAssignee {
    ClaimNextAssignee::Person(email.into())
}

fn next(store: &FsStore, worker: &str, scope: &ClaimNextAssignee) -> Option<String> {
    let now = ts("2026-11-01T01:00:00Z");
    claim_next_for(
        store,
        &now,
        now.plus_minutes(30),
        worker,
        None,
        None,
        scope,
        None,
    )
    .unwrap()
    .map(|ticket| ticket.title)
}

fn next_across(stores: &[&FsStore], worker: &str, scope: &ClaimNextAssignee) -> Option<String> {
    let now = ts("2026-11-01T01:00:00Z");
    claim_next_across_for(
        stores,
        &now,
        now.plus_minutes(30),
        worker,
        None,
        None,
        scope,
        None,
    )
    .unwrap()
    .map(|(_, ticket)| ticket.title)
}

#[test]
fn hs2_p3jfzw_focus_composes_with_assignment_and_exact_claim_rechecks() {
    use crate::milestones::MilestoneRegistry;
    use crate::settings::{FOCUSED_MILESTONES_SETTING, Scope, Settings};
    use serde_json::json;

    let project = tempfile::tempdir().unwrap();
    let registry = MilestoneRegistry::for_checkout(project.path());
    let beta = registry.create("Beta", None, None).unwrap();
    let future = registry.create("Future", None, None).unwrap();
    let settings = Settings::for_project(project.path());
    settings
        .set(FOCUSED_MILESTONES_SETTING, json!([beta.id]), Scope::Shared)
        .unwrap();
    let focus = settings.milestone_focus().unwrap();
    let (_a, a) = store("AA");
    let (_b, b) = store("BB");
    let make = |store: &FsStore, id, title: &str, milestone: Option<&str>, email: &str| {
        let mut ticket = add(store, id, title, true, &[email]);
        ticket.milestone = milestone.map(str::to_owned);
        store.write_ticket(&ticket).unwrap();
        ticket
    };
    make(&a, 1, "future", Some(&future.id), ME_EMAIL);
    make(&a, 2, "unassigned milestone", None, ME_EMAIL);
    make(&a, 3, "other beta", Some(&beta.id), OTHER);
    let moving = make(&b, 4, "moving beta", Some(&beta.id), ME_EMAIL);
    make(&b, 5, "my beta", Some(&beta.id), ME_EMAIL);
    let scope = person(ME_EMAIL).with_focus(focus.clone());
    let now = ts("2026-11-01T01:00:00Z");
    assert_eq!(
        peek_claim_next_for(&b, &now, &scope).unwrap().unwrap().id,
        moving.id
    );
    let mut moved = moving;
    moved.milestone = Some(future.id.clone());
    b.write_ticket(&moved).unwrap();
    assert!(
        claim_next_candidate(
            &b,
            NextCandidate {
                id: &moved.id,
                assignee: &scope
            },
            &now,
            now.plus_minutes(30),
            "w",
            None,
            None,
            None
        )
        .unwrap()
        .is_none()
    );
    assert!(matches!(
        claim_with_options_in_focus(
            &b,
            &moved.id,
            &now,
            now.plus_minutes(30),
            "w",
            None,
            None,
            ClaimStart::Start,
            None,
            &focus
        ),
        Err(OpError::ClaimUnavailable { .. })
    ));
    // A preparation lease does not authorize starting work outside the focus.
    claim_with_options_in_focus(
        &b,
        &moved.id,
        &now,
        now.plus_minutes(30),
        "w",
        None,
        None,
        ClaimStart::Keep,
        None,
        &focus,
    )
    .unwrap();
    assert!(matches!(
        claim_with_options_in_focus(
            &b,
            &moved.id,
            &now,
            now.plus_minutes(30),
            "w",
            None,
            None,
            ClaimStart::Start,
            None,
            &focus
        ),
        Err(OpError::ClaimUnavailable { .. })
    ));
    assert_eq!(
        next_across(&[&a, &b], "w2", &scope).as_deref(),
        Some("my beta")
    );
    assert_eq!(next_across(&[&a, &b], "w2", &scope), None);
    assert_eq!(
        next_across(&[&a, &b], "w2", &ClaimNextAssignee::Any.with_focus(focus)).as_deref(),
        Some("other beta")
    );
    settings
        .set(FOCUSED_MILESTONES_SETTING, json!([]), Scope::Shared)
        .unwrap();
    assert_eq!(
        next_across(
            &[&a, &b],
            "w2",
            &person(ME_EMAIL).with_focus(settings.milestone_focus().unwrap())
        )
        .as_deref(),
        Some("future")
    );
}

#[test]
fn hs2_nhej10_each_scope_selects_only_its_assignment_in_queue_order() {
    // Every scope against every assignment shape: mine, someone else's, shared, none.
    let cases: [(ClaimNextAssignee, &[&str]); 3] = [
        (
            person(ME_EMAIL),
            &["mine up-next", "shared backlog", "mine backlog"],
        ),
        (
            ClaimNextAssignee::Unassigned,
            &["nobody up-next", "nobody backlog"],
        ),
        (
            ClaimNextAssignee::Any,
            &[
                "mine up-next",
                "other up-next",
                "nobody up-next",
                "shared backlog",
                "mine backlog",
                "other backlog",
                "nobody backlog",
            ],
        ),
    ];
    for (scope, expected) in cases {
        let (_dir, s) = store("AS");
        add(&s, 1, "mine up-next", true, &[ME_EMAIL]);
        add(&s, 2, "other up-next", true, &[OTHER]);
        add(&s, 3, "nobody up-next", true, &[]);
        add(&s, 4, "shared backlog", false, &[OTHER, ME_EMAIL]);
        add(&s, 5, "mine backlog", false, &[ME_EMAIL]);
        add(&s, 6, "other backlog", false, &[OTHER]);
        add(&s, 7, "nobody backlog", false, &[]);
        let mut claimed = Vec::new();
        while let Some(title) = next(&s, "w", &scope) {
            claimed.push(title);
        }
        assert_eq!(claimed, expected, "scope {scope:?}");
        // A drained scope is empty, not an error, while other work remains for Any.
        assert_eq!(next(&s, "w", &scope), None);
    }
}

#[test]
fn hs2_nhej10_empty_scope_refills_when_a_ticket_is_assigned_then_empties_on_reassignment() {
    let (_dir, s) = store("AS");
    let ticket = add(&s, 1, "work", false, &[]);
    assert_eq!(next(&s, "w", &person(ME_EMAIL)), None);

    reassign(&s, &ticket.id, &[ME_EMAIL]);
    assert_eq!(
        peek_claim_next_for(&s, &ts("2026-11-01T01:00:00Z"), &person(ME_EMAIL))
            .unwrap()
            .map(|t| t.title),
        Some("work".into())
    );
    // Reassigned away before the claim: the scoped queue is empty again.
    reassign(&s, &ticket.id, &[OTHER]);
    assert_eq!(next(&s, "w", &person(ME_EMAIL)), None);
    assert_eq!(next(&s, "w", &ClaimNextAssignee::Unassigned), None);
    // Assignment never blocks the unscoped queue (a human assignment is not a lease).
    assert_eq!(next(&s, "w", &ClaimNextAssignee::Any), Some("work".into()));
}

#[test]
fn hs2_nhej10_in_transaction_recheck_refuses_a_candidate_reassigned_after_selection() {
    let (_dir, s) = store("AS");
    let now = ts("2026-11-01T01:00:00Z");
    let ticket = add(&s, 1, "work", false, &[ME_EMAIL]);
    let scope = person(ME_EMAIL);
    let selected = peek_claim_next_for(&s, &now, &scope).unwrap().unwrap();
    assert_eq!(selected.id, ticket.id);

    // Another writer reassigns between selection and the claim transaction.
    reassign(&s, &ticket.id, &[OTHER]);
    let claimed = claim_next_candidate(
        &s,
        NextCandidate {
            id: &selected.id,
            assignee: &scope,
        },
        &now,
        now.plus_minutes(30),
        "w",
        None,
        None,
        None,
    )
    .unwrap();
    assert!(claimed.is_none(), "an out-of-scope ticket is never claimed");
    assert!(s.read_ticket(&ticket.id).unwrap().claimed_by.is_none());
}

#[test]
fn hs2_nhej10_live_claims_and_released_claims_follow_the_scope() {
    let (_dir, s) = store("AS");
    add(&s, 1, "mine", false, &[ME_EMAIL]);
    let scope = person(ME_EMAIL);
    assert_eq!(next(&s, "w1", &scope), Some("mine".into()));
    // Held by w1: a second worker in the same scope finds nothing.
    assert_eq!(next(&s, "w2", &scope), None);
    let held = s
        .list_tickets()
        .unwrap()
        .into_iter()
        .find(|t| t.title == "mine")
        .unwrap();
    release(&s, &held.id, ts("2026-11-01T01:05:00Z"), "w1", false).unwrap();
    assert_eq!(next(&s, "w2", &scope), Some("mine".into()));
}

#[test]
fn hs2_nhej10_across_sources_applies_the_scope_to_every_store() {
    let (_a, default) = store("DEF");
    let (_b, sibling) = store("SIB");
    add(&default, 1, "default other", true, &[OTHER]);
    add(&default, 2, "default mine", false, &[ME_EMAIL]);
    add(&sibling, 3, "sibling mine", true, &[ME_EMAIL]);
    add(&sibling, 4, "sibling nobody", true, &[]);
    let stores = [&default, &sibling];
    let scope = person(ME_EMAIL);
    let mut mine = Vec::new();
    while let Some(title) = next_across(&stores, "w", &scope) {
        mine.push(title);
    }
    assert_eq!(mine, ["sibling mine", "default mine"]);
    assert_eq!(
        next_across(&stores, "w", &ClaimNextAssignee::Unassigned),
        Some("sibling nobody".into())
    );
    assert_eq!(
        next_across(&stores, "w", &ClaimNextAssignee::Any),
        Some("default other".into())
    );
    assert_eq!(next_across(&stores, "w", &ClaimNextAssignee::Any), None);
}

#[test]
fn hs2_nhej10_from_request_validates_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(
        ClaimNextAssignee::from_request(None, false, root).unwrap(),
        ClaimNextAssignee::Any
    );
    assert_eq!(
        ClaimNextAssignee::from_request(None, true, root).unwrap(),
        ClaimNextAssignee::Unassigned
    );
    assert_eq!(
        ClaimNextAssignee::from_request(Some(" dana@example.com "), false, root).unwrap(),
        person(ME_EMAIL)
    );
    for (assignee, unassigned) in [(Some("dana@example.com"), true), (Some("  "), false)] {
        assert!(matches!(
            ClaimNextAssignee::from_request(assignee, unassigned, root),
            Err(OpError::InvalidAssigneeFilter(_))
        ));
    }
}

#[test]
fn hs2_nhej10_me_resolves_to_the_configured_email() {
    let dir = tempfile::tempdir().unwrap();
    for args in [&["init", "-q"][..], &["config", "user.email", ME_EMAIL]] {
        let status = crate::git::command_in(dir.path())
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    }
    assert_eq!(
        ClaimNextAssignee::from_request(Some("ME"), false, dir.path()).unwrap(),
        person(ME_EMAIL)
    );
}
