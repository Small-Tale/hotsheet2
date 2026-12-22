//! Worker ticket preferences and requests across the schema-nine upgrade (HS2-6WFCZR).

use std::collections::BTreeSet;

use hotsheet_model::{Priority, Timestamp, Ulid};
use hotsheet_ticketing::NewTicket;

use super::preferences::{PREFERENCES_SCHEMA, priority_rank};
use super::tests::{NOW, SHA, fixture, register};
use super::worker_view::WorkerView;
use super::*;

fn filters(raw: &[&str]) -> Vec<TicketFilter> {
    raw.iter().map(|f| f.parse().unwrap()).collect()
}

fn stated(
    prefer: &[&str],
    only: &[&str],
    avoid: &[&str],
    request: Option<&str>,
) -> WorkerPreferences {
    WorkerPreferences::stated(
        filters(prefer),
        filters(only),
        filters(avoid),
        request.map(str::to_owned),
    )
    .unwrap()
}

fn register_worker(
    c: &Coordinator,
    id: &str,
    generation: &str,
    now: i64,
    preferences: PreferenceRequest,
) -> Result<(), CoordinationError> {
    c.register_full(
        Role::Worker,
        id,
        generation,
        now,
        120,
        ReturnRoute::HumanRelay,
        StrategyRequest::default(),
        preferences,
    )
}

fn state_json(c: &Coordinator) -> serde_json::Value {
    serde_json::from_slice(&fs::read(c.directory.join("state.json")).unwrap()).unwrap()
}

fn assert_preference_error(error: &CoordinationError, code: &str, status: u16, message: &str) {
    assert_eq!(error.code(), code);
    assert_eq!(error.status(), status);
    assert_eq!(error.to_string(), message);
}

struct Tickets {
    store: FsStore,
    source: String,
}

impl Tickets {
    fn new(c: &Coordinator) -> Self {
        let store = FsStore::open(&c.source).unwrap();
        let source = git_connection_id(&store);
        Self { store, source }
    }

    fn create(
        &self,
        title: &str,
        category: &str,
        priority: Priority,
        tags: &[&str],
    ) -> hotsheet_model::Ticket {
        ops::create(
            &self.store,
            Ulid::new(),
            "HS",
            Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(NOW).unwrap()),
            NewTicket {
                title: title.into(),
                category: category.into(),
                priority,
                tags: tags.iter().map(|t| (*t).to_owned()).collect(),
                up_next: true,
                ..NewTicket::default()
            },
        )
        .unwrap()
    }

    fn edit(
        &self,
        ticket: &hotsheet_model::Ticket,
        change: impl FnOnce(&mut hotsheet_model::Ticket),
    ) {
        let mut current = self.store.read_ticket(&ticket.id).unwrap();
        change(&mut current);
        self.store.write_ticket(&current).unwrap();
    }

    fn assignment(&self, id: &str, worker: &str, ticket: &hotsheet_model::Ticket) -> Assignment {
        let mut a = super::tests::assignment(id, worker, &ticket.id.to_string());
        a.ticket.connection_id = self.source.clone();
        a.slug = ticket.slug.clone();
        a
    }
}

fn slugs(m: &WorkerMatch) -> Vec<String> {
    m.candidates.iter().map(|c| c.slug.clone()).collect()
}

#[test]
fn hs2_6wfczr_filters_parse_display_serialize_and_match_case_insensitively() {
    for (raw, shown) in [
        ("tag:glance", "tag:glance"),
        (" Category:Bug ", "category:bug"),
        ("priority:HIGH", "priority:high"),
        ("tier:t2", "tier:T2"),
    ] {
        let filter: TicketFilter = raw.parse().unwrap();
        assert_eq!(filter.to_string(), shown);
        let encoded = serde_json::to_value(&filter).unwrap();
        assert_eq!(encoded, shown);
        assert_eq!(
            serde_json::from_value::<TicketFilter>(encoded).unwrap(),
            filter
        );
    }
    for bad in [
        "glance",
        "tag:",
        "label:x",
        "priority:urgent",
        "tier:2",
        "tier:TX",
        "tag:a\nb",
    ] {
        assert!(bad.parse::<TicketFilter>().is_err(), "{bad}");
    }
    let ticket = hotsheet_model::Ticket {
        category: "bug".into(),
        priority: Priority::High,
        tags: vec!["Glance".into(), "tier:T2".into()],
        ..hotsheet_model::Ticket::default()
    };
    for (raw, matches) in [
        ("tag:glance", true),
        ("tag:tier", false),
        ("category:BUG", true),
        ("category:feature", false),
        ("priority:high", true),
        ("priority:default", false),
        ("tier:T2", true),
        ("tier:T1", false),
    ] {
        assert_eq!(
            raw.parse::<TicketFilter>().unwrap().matches(&ticket),
            matches,
            "{raw}"
        );
    }
    assert!(priority_rank(Priority::Highest) < priority_rank(Priority::Lowest));
}

#[test]
fn hs2_6wfczr_stated_preferences_normalize_and_reject_contradictions() {
    let prefs = stated(&["tag:b", "tag:a", "tag:a"], &[], &[], Some(" HS-1 "));
    assert_eq!(prefs.prefer, filters(&["tag:a", "tag:b"]));
    assert_eq!(prefs.request.as_deref(), Some("HS-1"));
    assert!(!prefs.is_strict() && !prefs.is_empty());
    let error =
        WorkerPreferences::stated(filters(&[]), filters(&["tag:x"]), filters(&["tag:x"]), None)
            .unwrap_err();
    assert_preference_error(
        &error,
        "invalid",
        400,
        "a filter cannot be both --only and --avoid",
    );
    for request in ["", "two words", "a\tb"] {
        let error =
            WorkerPreferences::stated(Vec::new(), Vec::new(), Vec::new(), Some(request.into()))
                .unwrap_err();
        assert_preference_error(&error, "invalid", 400, "request must be one ticket slug");
    }
    let many: Vec<TicketFilter> = (0..33)
        .map(|i| TicketFilter::Tag(format!("t{i}")))
        .collect();
    let error = WorkerPreferences::stated(many, Vec::new(), Vec::new(), None).unwrap_err();
    assert_preference_error(&error, "invalid", 400, "at most 32 preference filters");
    assert!(
        WorkerPreferences::stated(Vec::new(), Vec::new(), Vec::new(), None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn hs2_6wfczr_pools_without_preferences_keep_their_schema_and_bytes() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register(&c, Role::Worker, "worker", "generation-1", NOW);
    // An explicit empty statement and a clear are both "no preferences".
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 1,
        PreferenceRequest::replace(WorkerPreferences::default(), false),
    )
    .unwrap();
    assert_eq!(c.state().unwrap().version, 3);
    let raw = state_json(&c);
    assert!(
        raw["workers"]["worker"].get("preferences").is_none(),
        "{raw}"
    );
    let snapshot = c.snapshot(NOW + 1).unwrap();
    assert!(snapshot.worker_matches.is_empty() && snapshot.unmatched_tickets.is_empty());
}

#[test]
fn hs2_6wfczr_first_preferences_require_an_explicit_upgrade_and_persist_schema_nine() {
    let (_root, c) = fixture();
    register(&c, Role::Worker, "worker", "generation-1", NOW);
    let before = fs::read(c.directory.join("state.json")).unwrap();
    let refused = register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 1,
        PreferenceRequest::replace(stated(&["tag:glance"], &[], &[], None), false),
    )
    .unwrap_err();
    assert_preference_error(
        &refused,
        "conflict",
        409,
        "stop old participants and switch every participant to a schema-nine artifact, then pass --all-participants-upgraded to record worker preferences",
    );
    // A refused upgrade changes nothing: same bytes, same schema, same lease.
    assert_eq!(fs::read(c.directory.join("state.json")).unwrap(), before);
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 1,
        PreferenceRequest::replace(stated(&["tag:glance"], &[], &[], None), true),
    )
    .unwrap();
    assert_eq!(c.state().unwrap().version, PREFERENCES_SCHEMA);
    assert_eq!(
        state_json(&c)["workers"]["worker"]["preferences"]["prefer"][0],
        "tag:glance"
    );
    // Once on schema nine, another worker needs no upgrade flag.
    register_worker(
        &c,
        "second",
        "generation-1",
        NOW + 1,
        PreferenceRequest::replace(stated(&[], &["category:bug"], &[], None), false),
    )
    .unwrap();
    // Other roles never state preferences.
    let other = c
        .register_full(
            Role::Integrator,
            "integrator",
            "generation-1",
            NOW,
            120,
            ReturnRoute::HumanRelay,
            StrategyRequest::default(),
            PreferenceRequest::replace(stated(&["tag:x"], &[], &[], None), true),
        )
        .unwrap_err();
    assert_preference_error(
        &other,
        "conflict",
        409,
        "only a worker states ticket preferences or requests",
    );
}

#[test]
fn hs2_6wfczr_schema_eight_pool_upgrades_and_fence_refuses_smuggled_preferences() {
    let (_root, c) = fixture();
    // An older schema-eight pool (a non-serial strategy) with an integrator and a plain worker.
    c.register_with_strategy(
        Role::Integrator,
        "integrator",
        "generation-1",
        NOW,
        120,
        ReturnRoute::HumanRelay,
        StrategyRequest {
            requested: Some(IntegrationStrategy::Batch),
            default: IntegrationStrategy::Serial,
            all_participants_upgraded: true,
        },
    )
    .unwrap();
    register(&c, Role::Worker, "plain", "generation-1", NOW);
    assert_eq!(c.state().unwrap().version, 8);
    // Preferences written by hand below schema nine are refused, not silently dropped.
    let path = c.directory.join("state.json");
    let original = fs::read(&path).unwrap();
    let mut raw = state_json(&c);
    raw["workers"]["plain"]["preferences"] = serde_json::json!({"only": ["tag:glance"]});
    fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
    let refused = c.state().unwrap_err().to_string();
    assert!(refused.contains("schema nine"), "{refused}");
    fs::write(&path, &original).unwrap();
    register_worker(
        &c,
        "picky",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&[], &["tag:glance"], &[], None), true),
    )
    .unwrap();
    let state = c.state().unwrap();
    assert_eq!(state.version, 9);
    // Mixed participants: the batch integrator and the plain worker keep their records.
    assert_eq!(
        Coordinator::active_strategy(&state),
        IntegrationStrategy::Batch
    );
    assert!(state.workers["plain"].preferences.is_empty());
    register(&c, Role::Worker, "plain", "generation-1", NOW + 5);
    assert_eq!(c.state().unwrap().version, 9);
    assert!(
        CAPABILITIES.schemas_read.contains(&9)
            && CAPABILITIES.schema_written_with_worker_preferences == 9
    );
}

#[test]
fn hs2_6wfczr_preferences_replay_across_renewals_and_reset_per_generation() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    let glance = stated(&["tag:glance"], &[], &["tier:T2"], None);
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW,
        PreferenceRequest::replace(glance.clone(), true),
    )
    .unwrap();
    // The plain renewal path (lease renewal inside every wait) keeps the set.
    for step in 1..=3 {
        register(&c, Role::Worker, "worker", "generation-1", NOW + step);
        register_worker(
            &c,
            "worker",
            "generation-1",
            NOW + step,
            PreferenceRequest::keep(),
        )
        .unwrap();
        assert_eq!(c.state().unwrap().workers["worker"].preferences, glance);
    }
    // A new statement replaces the whole set.
    let bugs = stated(&["category:bug"], &[], &[], None);
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 4,
        PreferenceRequest::replace(bugs.clone(), false),
    )
    .unwrap();
    assert_eq!(c.state().unwrap().workers["worker"].preferences, bugs);
    // An explicit clear empties it; the schema is never lowered.
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 5,
        PreferenceRequest::replace(WorkerPreferences::default(), false),
    )
    .unwrap();
    let state = c.state().unwrap();
    assert!(state.workers["worker"].preferences.is_empty());
    assert_eq!(state.version, 9);
    // A replacement generation starts without the old generation's preferences.
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 6,
        PreferenceRequest::replace(bugs.clone(), false),
    )
    .unwrap();
    register(&c, Role::Worker, "worker", "generation-2", NOW + 500);
    assert!(c.state().unwrap().workers["worker"].preferences.is_empty());
}

#[test]
fn hs2_6wfczr_strict_filters_bind_assignment_and_prefer_ranks_within_priority() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let glance = t.create("Glance item", "task", Priority::Default, &["glance"]);
    let bug = t.create("Default bug", "bug", Priority::Default, &[]);
    let urgent = t.create("Urgent risky", "feature", Priority::Highest, &["tier:T2"]);
    let low_bug = t.create("Low bug", "bug", Priority::Low, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register_worker(
        &c,
        "soft",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&["category:bug"], &[], &["tier:T2"], None), true),
    )
    .unwrap();
    register_worker(
        &c,
        "strict",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&[], &["tag:glance"], &[], None), false),
    )
    .unwrap();
    let snapshot = c.snapshot(NOW).unwrap();
    // Priority first; the preferred bug outranks the same-priority glance ticket; T2 avoided.
    assert_eq!(
        slugs(&snapshot.worker_matches["soft"]),
        [bug.slug.clone(), glance.slug.clone(), low_bug.slug.clone()]
    );
    assert!(snapshot.worker_matches["soft"].candidates[0].preferred);
    assert_eq!(
        slugs(&snapshot.worker_matches["strict"]),
        std::slice::from_ref(&glance.slug)
    );
    assert!(snapshot.worker_matches["strict"].idle_reason.is_none());
    // The highest-priority ticket is admitted by no idle worker: the starvation signal.
    assert_eq!(
        snapshot.unmatched_tickets,
        std::slice::from_ref(&urgent.slug)
    );
    // Strict filters are enforced at the reservation boundary, whoever assigns.
    let state_path = c.directory.join("state.json");
    let before = fs::read(&state_path).unwrap();
    let refused = c
        .assign(
            "integrator",
            "generation-1",
            NOW,
            t.assignment("op-urgent", "soft", &urgent),
        )
        .unwrap_err();
    assert_eq!((refused.code(), refused.status()), ("conflict", 409));
    let refused = refused.to_string();
    assert!(
        refused.contains("strict preferences") && refused.contains("avoiding tier:T2"),
        "{refused}"
    );
    let refused = c
        .assign(
            "integrator",
            "generation-1",
            NOW,
            t.assignment("op-bug", "strict", &bug),
        )
        .unwrap_err();
    assert_eq!((refused.code(), refused.status()), ("conflict", 409));
    let refused = refused.to_string();
    assert!(refused.contains("only tag:glance"), "{refused}");
    assert_eq!(fs::read(state_path).unwrap(), before);
    c.assign(
        "integrator",
        "generation-1",
        NOW,
        t.assignment("op-glance", "strict", &glance),
    )
    .unwrap();
    // Soft preference never refuses: an unpreferred eligible ticket is still assignable.
    c.assign(
        "integrator",
        "generation-1",
        NOW,
        t.assignment("op-low", "soft", &low_bug),
    )
    .unwrap();
}

#[test]
fn hs2_6wfczr_strict_worker_with_no_match_idles_with_an_explicit_reason() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let blocked = t.create("Blocked glance", "task", Priority::Default, &["glance"]);
    t.edit(&blocked, |ticket| {
        ticket.blocked_reason = Some("Waiting on HS-9".into())
    });
    t.create("Other", "task", Priority::Default, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register_worker(
        &c,
        "strict",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&[], &["tag:glance"], &[], None), true),
    )
    .unwrap();
    let snapshot = c.snapshot(NOW).unwrap();
    let matching = &snapshot.worker_matches["strict"];
    assert!(matching.candidates.is_empty());
    let reason = matching.idle_reason.as_deref().unwrap();
    assert!(
        reason.contains("only tag:glance")
            && reason.contains(&blocked.slug)
            && reason.contains("1 matching not ready"),
        "{reason}"
    );
    // No silent fallback: the other ticket is not offered to it, and is reported unmatched.
    assert_eq!(snapshot.unmatched_tickets.len(), 1);
    // Unblocking the matching ticket clears the reason and offers it.
    t.edit(&blocked, |ticket| ticket.blocked_reason = None);
    let snapshot = c.snapshot(NOW).unwrap();
    assert_eq!(
        slugs(&snapshot.worker_matches["strict"]),
        std::slice::from_ref(&blocked.slug)
    );
    assert!(snapshot.worker_matches["strict"].idle_reason.is_none());
    // With nothing matching at all, the reason still names the filter.
    t.edit(&blocked, |ticket| ticket.up_next = false);
    let reason = c.snapshot(NOW).unwrap().worker_matches["strict"]
        .idle_reason
        .clone()
        .unwrap();
    assert_eq!(reason, "no ready tickets match only tag:glance");
}

#[test]
fn hs2_6wfczr_request_checks_name_each_refusal_reason() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let ready = t.create("Ready", "task", Priority::Default, &[]);
    let blocked = t.create("Blocked", "task", Priority::Default, &[]);
    t.edit(&blocked, |ticket| {
        ticket.blocked_reason = Some("waiting".into())
    });
    let claimed = t.create("Claimed", "task", Priority::Default, &[]);
    t.edit(&claimed, |ticket| {
        ticket.claimed_by = Some("someone-else".into());
        ticket.claim_lease_expires_at = Some(Timestamp::from_datetime(
            time::OffsetDateTime::from_unix_timestamp(NOW + 600).unwrap(),
        ));
    });
    let parked = t.create("Not up next", "task", Priority::Default, &[]);
    t.edit(&parked, |ticket| ticket.up_next = false);
    // HS2-K6Q8TW: Backlog is parked work even with a (legacy) Up Next flag.
    let shelved = t.create("Backlog", "task", Priority::Default, &[]);
    t.edit(&shelved, |ticket| {
        ticket.status = hotsheet_model::Status::Backlog;
    });
    let taken = t.create("Taken", "task", Priority::Default, &[]);
    let risky = t.create("Risky", "task", Priority::Default, &["tier:T2"]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register(&c, Role::Worker, "other", "generation-1", NOW);
    c.assign(
        "integrator",
        "generation-1",
        NOW,
        t.assignment("op-taken", "other", &taken),
    )
    .unwrap();
    for (slug, expected) in [
        (ready.slug.as_str(), vec![]),
        (blocked.slug.as_str(), vec![RefusalReason::Blocked]),
        (claimed.slug.as_str(), vec![RefusalReason::Claimed]),
        (parked.slug.as_str(), vec![RefusalReason::NotReady]),
        (shelved.slug.as_str(), vec![RefusalReason::NotReady]),
        ("HS-NOPE", vec![RefusalReason::NotReady]),
        (taken.slug.as_str(), vec![RefusalReason::Assigned]),
        (risky.slug.as_str(), vec![RefusalReason::Filtered]),
    ] {
        register_worker(
            &c,
            "asker",
            "generation-1",
            NOW,
            PreferenceRequest::replace(stated(&[], &[], &["tier:T2"], Some(slug)), true),
        )
        .unwrap();
        let check = c.snapshot(NOW).unwrap().worker_matches["asker"]
            .request
            .clone()
            .unwrap();
        assert_eq!(check.reasons, expected, "{slug}");
        assert_eq!(check.slug, slug);
    }
}

#[test]
fn hs2_6wfczr_honored_request_is_consumed_and_a_second_requester_sees_assigned() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let wanted = t.create("Wanted", "task", Priority::Default, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    for worker in ["first", "second"] {
        register_worker(
            &c,
            worker,
            "generation-1",
            NOW,
            PreferenceRequest::replace(stated(&["tag:x"], &[], &[], Some(&wanted.slug)), true),
        )
        .unwrap();
    }
    c.assign(
        "integrator",
        "generation-1",
        NOW,
        t.assignment("op-1", "first", &wanted),
    )
    .unwrap();
    let state = c.state().unwrap();
    // The honored request is consumed; the rest of the set remains.
    assert_eq!(state.workers["first"].preferences.request, None);
    assert_eq!(
        state.workers["first"].preferences.prefer,
        filters(&["tag:x"])
    );
    let check = c.snapshot(NOW).unwrap().worker_matches["second"]
        .request
        .clone()
        .unwrap();
    assert_eq!(check.reasons, [RefusalReason::Assigned]);
    // Re-registering while assigned restates preferences without touching the assignment.
    register_worker(
        &c,
        "first",
        "generation-1",
        NOW + 1,
        PreferenceRequest::replace(stated(&[], &["category:bug"], &[], None), false),
    )
    .unwrap();
    let state = c.state().unwrap();
    assert_eq!(state.assignments["op-1"].phase, Phase::Offered);
    assert_eq!(state.active_assignment("first").unwrap().id, "op-1");
}

#[test]
fn hs2_6wfczr_refusals_are_authority_checked_idempotent_and_tied_to_the_request() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let wanted = t.create("Wanted", "task", Priority::Default, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    let request = || PreferenceRequest::replace(stated(&[], &[], &[], Some(&wanted.slug)), true);
    register_worker(&c, "worker", "generation-1", NOW, request()).unwrap();
    let refuse = |authority: &str, slug: &str, reason| {
        c.refuse_request(
            authority,
            "generation-1",
            NOW,
            "worker",
            "generation-1",
            slug,
            reason,
            Some("scope crates/a overlaps HS-2".into()),
        )
    };
    let before = c.state().unwrap();
    let error = refuse("intruder", &wanted.slug, RefusalReason::Overlap).unwrap_err();
    assert_preference_error(
        &error,
        "conflict",
        409,
        "register or renew the exact integrator session first",
    );
    let error = refuse("integrator", "HS-OTHER", RefusalReason::Overlap).unwrap_err();
    assert_preference_error(
        &error,
        "conflict",
        409,
        "worker worker does not currently request HS-OTHER",
    );
    let error = c
        .refuse_request(
            "integrator",
            "generation-1",
            NOW,
            "worker",
            "superseded-generation",
            &wanted.slug,
            RefusalReason::Overlap,
            None,
        )
        .unwrap_err();
    assert_preference_error(&error, "conflict", 409, "worker session is not registered");
    assert_eq!(c.state().unwrap(), before);
    let first = refuse("integrator", &wanted.slug, RefusalReason::Overlap).unwrap();
    assert_eq!(first.by.role, Role::Integrator);
    let revision = c.state().unwrap().revision;
    assert_eq!(
        refuse(
            "integrator",
            &wanted.slug.to_lowercase(),
            RefusalReason::Overlap
        )
        .unwrap(),
        first
    );
    assert_eq!(
        c.state().unwrap().revision,
        revision,
        "an identical refusal is a no-op"
    );
    let check = c.snapshot(NOW).unwrap().worker_matches["worker"]
        .request
        .clone()
        .unwrap();
    assert_eq!(
        check.refusal.as_ref().unwrap().reason,
        RefusalReason::Overlap
    );
    // Restating the same request keeps the refusal; a renewal keeps it too.
    register_worker(&c, "worker", "generation-1", NOW + 1, request()).unwrap();
    register(&c, Role::Worker, "worker", "generation-1", NOW + 2);
    assert!(
        c.state().unwrap().workers["worker"]
            .preferences
            .refusal
            .is_some()
    );
    // A different request clears it.
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW + 3,
        PreferenceRequest::replace(stated(&[], &[], &[], Some("HS-OTHER")), false),
    )
    .unwrap();
    assert!(
        c.state().unwrap().workers["worker"]
            .preferences
            .refusal
            .is_none()
    );
    // Too long a detail is refused before any write.
    let before = c.state().unwrap();
    let error = c
        .refuse_request(
            "integrator",
            "generation-1",
            NOW,
            "worker",
            "generation-1",
            "HS-OTHER",
            RefusalReason::Overlap,
            Some("x".repeat(501)),
        )
        .unwrap_err();
    assert_preference_error(
        &error,
        "invalid",
        400,
        "refusal detail must be one line of at most 500 characters",
    );
    assert_eq!(c.state().unwrap(), before);
}

#[test]
fn hs2_6wfczr_a_new_refusal_wakes_the_waiting_worker_once() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let wanted = t.create("Wanted", "task", Priority::Default, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&[], &[], &[], Some(&wanted.slug)), true),
    )
    .unwrap();
    let request = WaitRequest {
        role: Role::Worker,
        id: "worker".into(),
        generation: "generation-1".into(),
        lease_seconds: 120,
        return_route: ReturnRoute::HumanRelay,
        after: None,
        strategy: StrategyRequest::default(),
        preferences: PreferenceRequest::keep(),
    };
    let before = c.snapshot(NOW).unwrap();
    assert!(!wait::ready(&request, &before, None));
    c.refuse_request(
        "integrator",
        "generation-1",
        NOW,
        "worker",
        "generation-1",
        &wanted.slug,
        RefusalReason::Claimed,
        None,
    )
    .unwrap();
    let after = c.snapshot(NOW).unwrap();
    assert!(
        wait::ready(&request, &after, None),
        "a new refusal wakes the worker"
    );
    let seen = after.state.workers["worker"].preferences.refusal.clone();
    assert!(
        !wait::ready(&request, &after, seen.as_ref()),
        "a seen refusal does not loop"
    );
}

#[test]
fn hs2_6wfczr_worker_view_reports_preferences_matching_and_unmatched_tickets() {
    let (_root, c) = fixture();
    let t = Tickets::new(&c);
    let glance = t.create("Glance", "task", Priority::Default, &["glance"]);
    let other = t.create("Other", "task", Priority::Default, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&[], &["tag:glance"], &[], Some(&glance.slug)), true),
    )
    .unwrap();
    register(&c, Role::Worker, "plain", "generation-1", NOW);
    let snapshot = c.snapshot(NOW).unwrap();
    let view = WorkerView::from_snapshot(&snapshot, NOW, &Default::default(), false);
    let row = view.workers.iter().find(|row| row.id == "worker").unwrap();
    assert_eq!(
        row.preferences.as_ref().unwrap().only,
        filters(&["tag:glance"])
    );
    let matching = row.matching.as_ref().unwrap();
    assert_eq!(slugs(matching), std::slice::from_ref(&glance.slug));
    assert!(matching.request.as_ref().unwrap().reasons.is_empty());
    let plain = view.workers.iter().find(|row| row.id == "plain").unwrap();
    assert!(plain.preferences.is_none() && plain.matching.is_none());
    // A plain idle worker admits everything, so nothing is unmatched.
    assert!(view.unmatched_tickets.is_empty());
    let encoded = serde_json::to_value(&view).unwrap();
    assert_eq!(encoded["workers"].as_array().unwrap().len(), 3);
    let _ = (other, SHA);
}

fn starvation_authority(role: Role, id: &str, generation: &str) -> WaitRequest {
    WaitRequest {
        role,
        id: id.into(),
        generation: generation.into(),
        lease_seconds: 3600,
        return_route: ReturnRoute::HumanRelay,
        after: None,
        strategy: StrategyRequest::default(),
        preferences: PreferenceRequest::keep(),
    }
}

fn long_worker(c: &Coordinator, at: i64, preferences: WorkerPreferences) {
    c.register_full(
        Role::Worker,
        "strict",
        "generation-1",
        at,
        3600,
        ReturnRoute::HumanRelay,
        StrategyRequest::default(),
        PreferenceRequest::replace(preferences, true),
    )
    .unwrap();
}

#[test]
fn hs2_jxqjkr_durable_episodes_project_purely_at_deadline_and_rearm_on_match() {
    let (_root, c) = fixture();
    let tickets = Tickets::new(&c);
    let first = tickets.create("Unmatched highest", "task", Priority::Highest, &[]);
    let second = tickets.create("Unmatched high", "task", Priority::High, &[]);
    let matching = tickets.create("Matching", "task", Priority::Default, &["glance"]);
    let request = starvation_authority(Role::Integrator, "integrator", "generation-1");
    c.register(
        Role::Integrator,
        &request.id,
        &request.generation,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    let strict = stated(&[], &["tag:glance"], &[], None);
    long_worker(&c, NOW, strict.clone());
    let path = c.directory.join(starvation::LEDGER_FILE);
    let initial = c.snapshot(NOW).unwrap();
    assert_eq!(
        initial.unmatched_tickets,
        [first.slug.clone(), second.slug.clone()]
    );
    assert_eq!(
        initial.worker_matches["strict"].candidates[0].slug,
        matching.slug
    );
    assert_eq!(initial.starvation_delay_seconds, 1800);
    assert!(initial.starving_tickets.is_empty() && !path.exists());
    assert!(
        !serde_json::to_value(&initial)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("starving_tickets")
    );
    let observed = c
        .observe_starvation(&request, &initial, NOW, &|| NOW, Some(&BTreeSet::new()))
        .unwrap();
    assert!(observed.changed && observed.notice.is_none());
    let ledger_before = fs::read(&path).unwrap();
    let start = c.snapshot(NOW).unwrap();
    assert_ne!(start.cursor, initial.cursor);
    assert_eq!(
        wait::starvation_deadline(Role::Integrator, &start, NOW),
        Some(NOW + 1800)
    );
    assert_eq!(wait::starvation_deadline(Role::Worker, &start, NOW), None);
    assert_eq!(
        wait::starvation_deadline(Role::Dispatcher, &start, NOW),
        None
    );
    let just_before = c.snapshot(NOW + 1799).unwrap();
    assert_eq!(just_before.cursor, start.cursor);
    assert!(just_before.starving_tickets.is_empty());
    let at = c.snapshot(NOW + 1800).unwrap();
    assert_ne!(at.cursor, start.cursor);
    assert_eq!(
        at.starving_tickets
            .iter()
            .map(|t| t.slug.as_str())
            .collect::<Vec<_>>(),
        [first.slug.as_str(), second.slug.as_str()]
    );
    assert_eq!(at.starving_tickets[0].age_seconds, 1800);
    assert_eq!(at.starving_tickets[0].unmatched_since, NOW);
    assert_eq!(
        at.starving_tickets[0].strict_filters["strict"],
        "only tag:glance"
    );
    assert!(at.dispatch_blockers.contains(&"starving_ticket".to_owned()));
    assert_eq!(
        wait::starvation_deadline(Role::Integrator, &at, NOW + 1800),
        None
    );
    let after = c.snapshot(NOW + 1801).unwrap();
    assert_eq!(after.cursor, at.cursor);
    assert_eq!(after.starving_tickets[0].age_seconds, 1801);
    assert_eq!(
        fs::read(&path).unwrap(),
        ledger_before,
        "read-only snapshots do not write"
    );
    let view = WorkerView::from_snapshot(&after, NOW + 1801, &Default::default(), false);
    assert_eq!(view.starving_tickets, after.starving_tickets);
    assert_eq!(
        WorkerView::worker_state_cursor(&at),
        WorkerView::worker_state_cursor(&after)
    );

    let reopened =
        Coordinator::open_with_registry_home(&c.project, &c.source, c.registry_home.clone())
            .unwrap();
    let mut attempted = BTreeSet::new();
    let mut emit = |expected: &starvation::StarvingTicket| {
        let notice = reopened
            .observe_starvation(
                &request,
                &after,
                NOW + 1801,
                &|| NOW + 1801,
                Some(&attempted),
            )
            .unwrap()
            .notice
            .unwrap();
        assert_eq!(&notice.starving, expected);
        assert!(
            reopened
                .claim_starvation_notice(&request, &notice, &after, NOW + 1801, &|| NOW + 1801)
                .unwrap()
        );
        attempted.insert(notice.sequence);
        reopened
            .finish_starvation_notice(
                &request,
                &notice,
                starvation::NoticeOutcome::Routed,
                &|| NOW + 1801,
            )
            .unwrap();
        notice.sequence
    };
    let first_sequence = emit(&after.starving_tickets[0]);
    emit(&after.starving_tickets[1]);
    let routed = reopened.snapshot(NOW + 1801).unwrap();
    assert!(
        routed
            .starving_tickets
            .iter()
            .all(|ticket| ticket.notification_state == starvation::NotificationState::Routed)
    );
    let announced = fs::read(&path).unwrap();
    assert_ne!(announced, ledger_before);
    let repeat = reopened
        .observe_starvation(
            &request,
            &after,
            NOW + 1801,
            &|| NOW + 1801,
            Some(&BTreeSet::new()),
        )
        .unwrap();
    assert!(!repeat.changed && repeat.notice.is_none());
    assert_eq!(fs::read(&path).unwrap(), announced);

    // Re-registration immediately resolves the projected starvation; only the authority
    // removes the episodes. A second episode gets a fresh start and emission identity.
    long_worker(&c, NOW + 1802, WorkerPreferences::default());
    let resolved = c.snapshot(NOW + 1802).unwrap();
    assert!(resolved.starving_tickets.is_empty() && resolved.unmatched_tickets.is_empty());
    assert!(
        !resolved
            .dispatch_blockers
            .contains(&"starving_ticket".to_owned())
    );
    assert_eq!(fs::read(&path).unwrap(), announced);
    assert!(
        c.observe_starvation(
            &request,
            &resolved,
            NOW + 1802,
            &|| NOW + 1802,
            Some(&BTreeSet::new())
        )
        .unwrap()
        .changed
    );
    long_worker(&c, NOW + 1803, strict);
    c.register(
        Role::Integrator,
        &request.id,
        &request.generation,
        NOW + 1803,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    let again = c.snapshot(NOW + 1803).unwrap();
    assert!(
        c.observe_starvation(
            &request,
            &again,
            NOW + 1803,
            &|| NOW + 1803,
            Some(&BTreeSet::new())
        )
        .unwrap()
        .changed
    );
    let mature = c.snapshot(NOW + 3603).unwrap();
    let again = c
        .observe_starvation(
            &request,
            &mature,
            NOW + 3603,
            &|| NOW + 3603,
            Some(&BTreeSet::new()),
        )
        .unwrap();
    assert_eq!(mature.starving_tickets.len(), 2);
    let notice = again.notice.unwrap();
    assert_eq!(notice.starving.unmatched_since, NOW + 1803);
    assert!(notice.sequence > first_sequence);
}

#[test]
fn hs2_jxqjkr_only_live_authority_tracks_current_unmatched_and_no_strict_pool_stays_identical() {
    let (_root, c) = fixture();
    let tickets = Tickets::new(&c);
    let ticket = tickets.create("Ready", "task", Priority::Highest, &[]);
    let request = starvation_authority(Role::Integrator, "integrator", "generation-1");
    c.register(
        Role::Integrator,
        &request.id,
        &request.generation,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    let state_path = c.directory.join("state.json");
    let ledger_path = c.directory.join(starvation::LEDGER_FILE);
    let no_workers = c.snapshot(NOW).unwrap();
    let before = fs::read(&state_path).unwrap();
    assert!(
        !c.observe_starvation(&request, &no_workers, NOW, &|| NOW, Some(&BTreeSet::new()))
            .unwrap()
            .changed
    );
    assert_eq!(fs::read(&state_path).unwrap(), before);
    assert!(!ledger_path.exists());
    long_worker(&c, NOW, stated(&["tag:glance"], &[], &[], None));
    let soft = c.snapshot(NOW).unwrap();
    assert!(
        !c.observe_starvation(&request, &soft, NOW, &|| NOW, Some(&BTreeSet::new()))
            .unwrap()
            .changed
    );
    assert!(!ledger_path.exists());
    long_worker(&c, NOW, stated(&[], &["tag:glance"], &[], None));
    let unmatched = c.snapshot(NOW).unwrap();
    assert_eq!(unmatched.unmatched_tickets, [ticket.slug]);
    let worker = starvation_authority(Role::Worker, "strict", "generation-1");
    let stale = starvation_authority(Role::Integrator, "integrator", "old-generation");
    let other = starvation_authority(Role::Dispatcher, "dispatcher", "generation-1");
    for wrong in [&worker, &stale, &other] {
        assert!(
            !c.observe_starvation(wrong, &unmatched, NOW, &|| NOW, Some(&BTreeSet::new()))
                .unwrap()
                .changed
        );
    }
    assert!(
        !c.observe_starvation(
            &request,
            &unmatched,
            NOW,
            &|| NOW + 3600,
            Some(&BTreeSet::new())
        )
        .unwrap()
        .changed
    );
    c.set_authority(
        &request.id,
        &request.generation,
        NOW,
        Authority::Dispatcher,
        true,
    )
    .unwrap();
    c.register(
        Role::Dispatcher,
        &other.id,
        &other.generation,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    assert!(
        !c.observe_starvation(&request, &unmatched, NOW, &|| NOW, Some(&BTreeSet::new()))
            .unwrap()
            .changed
    );
    assert!(!ledger_path.exists());
    let fresh = c.snapshot(NOW).unwrap();
    assert!(
        c.observe_starvation(&other, &fresh, NOW, &|| NOW, Some(&BTreeSet::new()))
            .unwrap()
            .changed
    );
    let tracked = c.snapshot(NOW).unwrap();
    assert_eq!(
        wait::starvation_deadline(Role::Integrator, &tracked, NOW),
        None
    );
    assert_eq!(
        wait::starvation_deadline(Role::Dispatcher, &tracked, NOW),
        Some(NOW + 1800)
    );
    let expired = c.snapshot(NOW + 3600).unwrap();
    assert!(expired.unmatched_tickets.is_empty() && expired.starving_tickets.is_empty());
    let bytes = fs::read(&ledger_path).unwrap();
    assert!(
        !c.observe_starvation(
            &other,
            &expired,
            NOW + 3600,
            &|| NOW + 3600,
            Some(&BTreeSet::new())
        )
        .unwrap()
        .changed
    );
    assert_eq!(fs::read(&ledger_path).unwrap(), bytes);
}

#[test]
fn hs2_jxqjkr_delay_edit_and_corrupt_ledger_do_not_mutate_reads() {
    let (_root, c) = fixture();
    let tickets = Tickets::new(&c);
    tickets.create("Ready", "task", Priority::Highest, &[]);
    let request = starvation_authority(Role::Integrator, "integrator", "generation-1");
    c.register(
        Role::Integrator,
        &request.id,
        &request.generation,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    long_worker(&c, NOW, stated(&[], &[], &["priority:highest"], None));
    let unmatched = c.snapshot(NOW).unwrap();
    c.observe_starvation(&request, &unmatched, NOW, &|| NOW, Some(&BTreeSet::new()))
        .unwrap();
    let path = c.directory.join(starvation::LEDGER_FILE);
    let bytes = fs::read(&path).unwrap();
    let settings = hotsheet_ticketing::Settings::for_project_with_global_home(
        c.project.clone(),
        c.registry_home.clone(),
    );
    let key = hotsheet_ticketing::settings::STARVATION_DELAY_SETTING;
    use hotsheet_ticketing::Scope;
    for invalid in [
        serde_json::json!(0),
        serde_json::json!(-1),
        serde_json::json!(1.5),
        serde_json::json!("2"),
    ] {
        assert!(settings.set(key, invalid, Scope::Shared).is_err());
    }
    assert!(
        settings
            .set(key, serde_json::json!(2), Scope::Local)
            .is_err()
    );
    assert!(
        settings
            .set(key, serde_json::json!(2), Scope::Global)
            .is_err()
    );
    settings
        .set(key, serde_json::json!(2), Scope::Shared)
        .unwrap();
    let pending = c.snapshot(NOW + 1).unwrap();
    assert_eq!(pending.starvation_deadline, Some(NOW + 2));
    let mature = c.snapshot(NOW + 2).unwrap();
    assert_eq!(mature.starving_tickets.len(), 1);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    settings
        .set(key, serde_json::json!(5), Scope::Shared)
        .unwrap();
    let held = c.snapshot(NOW + 2).unwrap();
    assert!(held.starving_tickets.is_empty());
    assert_eq!(held.starvation_deadline, Some(NOW + 5));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let too_new = br#"{"version":2,"sequence":0,"active":{}}"#;
    fs::write(&path, too_new).unwrap();
    assert_eq!(c.snapshot(NOW).unwrap_err().code(), "unsupported_version");
    assert_eq!(fs::read(&path).unwrap(), too_new);
    fs::write(&path, b"invalid").unwrap();
    assert_eq!(c.snapshot(NOW).unwrap_err().code(), "corrupt");
    assert_eq!(fs::read(&path).unwrap(), b"invalid");
}

#[test]
fn hs2_jxqjkr_notification_outcome_retry_and_uncertainty_are_durable() {
    use starvation::{NoticeOutcome, NotificationState};
    let (_root, c) = fixture();
    let tickets = Tickets::new(&c);
    let first = tickets.create("Safe retry", "task", Priority::Highest, &[]);
    let second = tickets.create("Uncertain delivery", "task", Priority::High, &[]);
    let third = tickets.create("Never attempted", "task", Priority::Default, &[]);
    let request = starvation_authority(Role::Integrator, "integrator", "generation-1");
    c.register(
        Role::Integrator,
        &request.id,
        &request.generation,
        NOW,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    long_worker(&c, NOW, stated(&[], &["tag:glance"], &[], None));
    let start = c.snapshot(NOW).unwrap();
    let mut attempted = BTreeSet::new();
    c.observe_starvation(&request, &start, NOW, &|| NOW, Some(&attempted))
        .unwrap();
    let at = NOW + 1800;
    let mature = c.snapshot(at).unwrap();
    let retry = c
        .observe_starvation(&request, &mature, at, &|| at, Some(&attempted))
        .unwrap()
        .notice
        .unwrap();
    assert_eq!(retry.starving.slug, first.slug);
    assert!(
        c.claim_starvation_notice(&request, &retry, &mature, at, &|| at)
            .unwrap()
    );
    attempted.insert(retry.sequence);
    c.finish_starvation_notice(
        &request,
        &retry,
        NoticeOutcome::RetryableBeforeDispatch,
        &|| at,
    )
    .unwrap();
    let after_retry = c.snapshot(at).unwrap();
    let uncertain = c
        .observe_starvation(&request, &after_retry, at, &|| at, Some(&attempted))
        .unwrap()
        .notice
        .unwrap();
    assert_eq!(uncertain.starving.slug, second.slug);
    assert!(
        c.claim_starvation_notice(&request, &uncertain, &after_retry, at, &|| at)
            .unwrap()
    );
    attempted.insert(uncertain.sequence);
    let before = c.snapshot(at).unwrap();
    assert_eq!(
        before.starving_tickets[0].notification_state,
        NotificationState::Retryable
    );
    assert_eq!(
        before.starving_tickets[1].notification_state,
        NotificationState::Attempting
    );
    assert_eq!(
        before.starving_tickets[2].notification_state,
        NotificationState::Pending
    );
    // A watcher wake from this wait's own durable write is not another attempt of
    // either notice. A third discovered but never claimed episode is still pending.
    let same_wait = c
        .observe_starvation(&request, &before, at, &|| at, Some(&attempted))
        .unwrap();
    assert!(!same_wait.changed);
    assert_eq!(same_wait.notice.unwrap().starving.slug, third.slug);
    let restarted =
        Coordinator::open_with_registry_home(&c.project, &c.source, c.registry_home.clone())
            .unwrap();
    let mut later_attempt = BTreeSet::new();
    let next_at = at + 1;
    let next = restarted
        .observe_starvation(
            &request,
            &before,
            next_at,
            &|| next_at,
            Some(&later_attempt),
        )
        .unwrap()
        .notice
        .unwrap();
    assert_eq!(
        next.sequence, retry.sequence,
        "safe retry retains the episode identity"
    );
    assert_eq!(next.ticket, retry.ticket);
    let in_flight = restarted.snapshot(next_at).unwrap();
    assert_eq!(
        in_flight.starving_tickets[1].notification_state,
        NotificationState::Uncertain
    );
    assert!(
        restarted
            .claim_starvation_notice(&request, &next, &in_flight, next_at, &|| next_at)
            .unwrap()
    );
    later_attempt.insert(next.sequence);
    restarted
        .finish_starvation_notice(&request, &next, NoticeOutcome::DeliveryFailed, &|| next_at)
        .unwrap();
    let after_failure = restarted.snapshot(next_at).unwrap();
    let untouched = restarted
        .observe_starvation(
            &request,
            &after_failure,
            next_at,
            &|| next_at,
            Some(&later_attempt),
        )
        .unwrap()
        .notice
        .unwrap();
    assert_eq!(untouched.starving.slug, third.slug);
    assert!(
        restarted
            .claim_starvation_notice(&request, &untouched, &after_failure, next_at, &|| next_at)
            .unwrap()
    );
    restarted
        .finish_starvation_notice(&request, &untouched, NoticeOutcome::NoRoute, &|| next_at)
        .unwrap();
    // A late prior result cannot rewrite the explicit uncertainty.
    restarted
        .finish_starvation_notice(&request, &uncertain, NoticeOutcome::Routed, &|| next_at)
        .unwrap();
    let finished = restarted.snapshot(next_at).unwrap();
    assert_eq!(
        finished.starving_tickets[0].notification_state,
        NotificationState::DeliveryFailed
    );
    assert_eq!(
        finished.starving_tickets[1].notification_state,
        NotificationState::Uncertain
    );
    assert_eq!(
        finished.starving_tickets[2].notification_state,
        NotificationState::NoRoute
    );
    let repeat = restarted
        .observe_starvation(
            &request,
            &finished,
            next_at,
            &|| next_at,
            Some(&BTreeSet::new()),
        )
        .unwrap();
    assert!(!repeat.changed && repeat.notice.is_none());
}

#[test]
fn hs2_jxqjkr_reobserves_between_notices_after_worker_reregistration() {
    let (_root, c) = fixture();
    let tickets = Tickets::new(&c);
    let first = tickets.create("First warning", "task", Priority::Highest, &[]);
    let second = tickets.create(
        "Second becomes admitted",
        "task",
        Priority::High,
        &["admit-second"],
    );
    let at = time::OffsetDateTime::now_utc().unix_timestamp() - 10;
    let settings = hotsheet_ticketing::Settings::for_project_with_global_home(
        c.project.clone(),
        c.registry_home.clone(),
    );
    settings
        .set(
            hotsheet_ticketing::settings::STARVATION_DELAY_SETTING,
            serde_json::json!(1),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let request = starvation_authority(Role::Integrator, "integrator", "generation-1");
    c.register(
        Role::Integrator,
        &request.id,
        &request.generation,
        at,
        3600,
        ReturnRoute::HumanRelay,
    )
    .unwrap();
    long_worker(&c, at, stated(&[], &["tag:initial"], &[], None));
    let start = c.snapshot(at).unwrap();
    c.observe_starvation(&request, &start, at, &|| at, None)
        .unwrap();
    let mut sent = Vec::new();
    let after = c
        .next_with_starvation_notices(&request, &mut |notice| {
            sent.push(notice.starving.slug.clone());
            // A notifier is allowed to trigger a real durable state write. This change
            // happens after the first claim, before the next episode may be claimed.
            long_worker(
                &c,
                time::OffsetDateTime::now_utc().unix_timestamp(),
                stated(&[], &["tag:admit-second"], &[], None),
            );
            starvation::NoticeOutcome::Routed
        })
        .unwrap();
    assert_eq!(sent.as_slice(), std::slice::from_ref(&first.slug));
    assert_eq!(after.unmatched_tickets, [first.slug]);
    assert_eq!(after.starving_tickets.len(), 1);
    assert_eq!(
        after.starving_tickets[0].notification_state,
        starvation::NotificationState::Routed
    );
    assert_eq!(
        after.worker_matches["strict"].candidates[0].slug,
        second.slug
    );
}

#[test]
fn hs2_t5e0xx_focus_narrows_queue_preferences_and_atomic_reservation() {
    let (_root, c) = fixture();
    let registry = hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(&c.project);
    let beta = registry.create("Beta", None, None).unwrap();
    let later = registry.create("Later", None, None).unwrap();
    let settings = hotsheet_ticketing::Settings::for_project(&c.project);
    let select = |ids: &[&str]| {
        settings
            .set(
                hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING,
                serde_json::json!(ids),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
    };
    let tickets = Tickets::new(&c);
    let inside = tickets.create("Beta task", "bug", Priority::Default, &["glance"]);
    let outside = tickets.create("Future task", "bug", Priority::Highest, &["glance"]);
    let unknown = tickets.create("Unassigned", "bug", Priority::High, &["glance"]);
    tickets.edit(&inside, |ticket| ticket.milestone = Some(beta.id.clone()));
    tickets.edit(&outside, |ticket| ticket.milestone = Some(later.id.clone()));
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    register_worker(
        &c,
        "worker",
        "generation-1",
        NOW,
        PreferenceRequest::replace(stated(&[], &["tag:glance"], &[], None), true),
    )
    .unwrap();
    let unrestricted = c.snapshot(NOW).unwrap();
    assert_eq!(unrestricted.local_queue.as_ref().unwrap().len(), 3);
    select(&[&beta.id, &later.id]);
    let multiple = c.snapshot(NOW).unwrap();
    assert_eq!(multiple.excluded_queue_count, 1);
    assert_eq!(multiple.local_queue.as_ref().unwrap().len(), 2);
    assert_ne!(multiple.cursor, unrestricted.cursor);
    select(&[&beta.id]);
    let focused = c.snapshot(NOW).unwrap();
    assert_eq!(focused.focused_milestones, vec![beta.id.clone()]);
    assert_eq!(focused.excluded_queue_count, 2);
    assert_eq!(
        slugs(&focused.worker_matches["worker"]),
        vec![inside.slug.clone()]
    );
    assert_eq!(focused.local_queue.as_ref().unwrap()[0].slug, inside.slug);
    assert!(focused.unmatched_tickets.is_empty());
    assert_ne!(focused.cursor, multiple.cursor);
    for ticket in [&outside, &unknown] {
        let error = c
            .assign(
                "integrator",
                "generation-1",
                NOW,
                tickets.assignment("excluded", "worker", ticket),
            )
            .unwrap_err();
        assert!(error.to_string().contains("outside focused milestones"));
    }
    let mut unsupported = tickets.assignment("unsupported", "worker", &inside);
    unsupported.ticket.connection_id = "unsupported-source".into();
    assert!(
        c.assign("integrator", "generation-1", NOW, unsupported)
            .unwrap_err()
            .to_string()
            .contains("membership is unsupported")
    );
    let offer = tickets.assignment("offer", "worker", &inside);
    c.assign("integrator", "generation-1", NOW, offer.clone())
        .unwrap();
    select(&[&later.id]);
    // Replaying a durable reservation is safe, but accepting it is a new work start.
    c.assign("integrator", "generation-1", NOW, offer).unwrap();
    assert!(
        c.worker_transition("worker", "generation-1", "offer", Phase::Accepted, None)
            .unwrap_err()
            .to_string()
            .contains("outside focused milestones")
    );
    assert_eq!(
        c.state().unwrap().assignments["offer"].phase,
        Phase::Offered
    );
    select(&[&beta.id]);
    let at = Timestamp::from_datetime(time::OffsetDateTime::now_utc());
    ops::claim(
        &tickets.store,
        &inside.id,
        &at,
        at.plus_minutes(30),
        "worker",
        None,
    )
    .unwrap();
    select(&[&later.id]);
    assert!(
        c.snapshot(time::OffsetDateTime::now_utc().unix_timestamp())
            .unwrap()
            .live_claims
            .iter()
            .any(|claim| claim.worker == "worker")
    );
    // The worker skill claims first, then acknowledges the offer. The admission
    // already made under beta focus remains valid after the setting changes.
    c.worker_transition("worker", "generation-1", "offer", Phase::Accepted, None)
        .unwrap();
    c.worker_transition("worker", "generation-1", "offer", Phase::Accepted, None)
        .unwrap();
    c.worker_transition(
        "worker",
        "generation-1",
        "offer",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    assert_eq!(
        c.state().unwrap().assignments["offer"].phase,
        Phase::Handoff
    );
    select(&[]);
    assert_eq!(c.snapshot(NOW).unwrap().local_queue.unwrap().len(), 3);
}

#[test]
fn hs2_t5e0xx_empty_focused_queue_is_not_a_drained_project() {
    let (_root, c) = fixture();
    let settings = hotsheet_ticketing::Settings::for_project(&c.project);
    let selected = hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(&c.project)
        .create("Beta", None, None)
        .unwrap();
    let tickets = Tickets::new(&c);
    let excluded = tickets.create("Excluded", "bug", Priority::Highest, &[]);
    register(&c, Role::Integrator, "integrator", "generation-1", NOW);
    settings
        .set(
            hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING,
            serde_json::json!([selected.id]),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let snapshot = c.snapshot(NOW).unwrap();
    assert!(snapshot.local_queue.unwrap().is_empty());
    assert_eq!(snapshot.excluded_queue_count, 1);
    assert!(
        c.finish("integrator", "generation-1", NOW, "drained")
            .unwrap_err()
            .to_string()
            .contains("outside focused milestones")
    );
    tickets.edit(&excluded, |ticket| {
        ticket.status = hotsheet_model::Status::Started;
        ticket.started_phase = Some(hotsheet_model::StartedPhase::FinalTesting);
    });
    let snapshot = c.snapshot(NOW).unwrap();
    assert_eq!(snapshot.excluded_queue_count, 1);
    assert_eq!(
        snapshot.local_queue.unwrap()[0].phase,
        Some(hotsheet_model::StartedPhase::FinalTesting)
    );
    assert!(
        c.finish("integrator", "generation-1", NOW, "blocked")
            .unwrap_err()
            .to_string()
            .contains("CI remains in flight")
    );
}
