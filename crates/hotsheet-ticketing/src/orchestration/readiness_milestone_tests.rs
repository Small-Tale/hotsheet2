//! HS2-2CR7H3 (docs/38 §38.8): the `milestone` prerequisite kind. Both rules, every
//! reason code, the transitions a milestone goes through (empty then refilled, a member
//! finishing, a gate turning red, a reopen, an unlink), cycles through members, order
//! independence, validation and the machine-local reads. Synthetic ids only.

use super::*;

struct Clock(std::cell::Cell<u64>);
impl crate::Clock for Clock {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}
struct Rng(u128);
impl crate::Rng for Rng {
    fn next_u128(&mut self) -> u128 {
        self.0 += 1;
        self.0
    }
}

const OWNER: &str = "owner-0123456789ab";
const MILESTONE: &str = "7K3M9P2QXA";
const PROJECT: u128 = 7;

fn id(value: u128) -> String {
    ulid::Ulid::from(value).to_string()
}
fn sha(digit: char) -> String {
    std::iter::repeat_n(digit, 40).collect()
}
fn ticket(project: u128, native: &str) -> RunTarget {
    RunTarget {
        target_id: id(project),
        connection_id: "tickets".into(),
        native_id: native.into(),
    }
}
fn orchestration_ticket() -> RunTicket {
    RunTicket {
        connection_id: "plan".into(),
        native_id: id(900),
    }
}
fn milestone(rule: MilestoneRule, gates: Option<GateRequirement>) -> Prerequisite {
    Prerequisite::Milestone {
        target_id: id(PROJECT),
        milestone_id: MILESTONE.into(),
        rule,
        gates,
    }
}
fn finished_rule(gates: GateRequirement) -> Prerequisite {
    milestone(MilestoneRule::MembersFinished, Some(gates))
}
fn closed_rule() -> Prerequisite {
    milestone(MilestoneRule::Closed, None)
}
fn requires(target: &RunTarget) -> Prerequisite {
    Prerequisite::Ticket {
        target_id: target.target_id.clone(),
        connection_id: target.connection_id.clone(),
        native_id: target.native_id.clone(),
        gates: GateRequirement::None,
        commit: None,
    }
}
fn step(number: u128, target: &RunTarget, prerequisites: Vec<Prerequisite>) -> PlanStep {
    PlanStep {
        requirements: Default::default(),
        model: None,
        step_id: id(number),
        owner_checkout_id: OWNER.into(),
        ticket: orchestration_ticket(),
        target: target.clone(),
        prerequisites,
        resources: Vec::new(),
        tool: None,
        revision: 1,
        created_at_ms: 1,
        updated_at_ms: 1,
        updated_by: None,
    }
}
fn member(native: &str, status: &str) -> MilestoneMemberSeen {
    MilestoneMemberSeen {
        connection_id: "tickets".into(),
        native_id: native.into(),
        status: status.into(),
        slug: Some(format!("API-{native}")),
    }
}
fn read(state: &str, reason: Option<&str>, members: Vec<MilestoneMemberSeen>) -> MilestoneSeen {
    MilestoneSeen {
        at_ms: 10,
        state: state.into(),
        closed_reason: reason.map(Into::into),
        title: Some("Toolchain 2.0".into()),
        due_on: Some("2026-12-04".into()),
        member_count: u32::try_from(members.len()).unwrap(),
        members,
        unavailable: Vec::new(),
    }
}
fn gate(ci: GateState) -> GateFacts {
    GateFacts {
        ci,
        ci_reason: None,
        deployment: None,
        review: None,
        commits: vec![sha('a')],
        gate_ids: Vec::new(),
    }
}

/// The facts a runtime gathers: the milestone's read, and each member's own read from
/// it (as `plan_facts` does), plus any gates.
#[derive(Default, Clone)]
struct World(PlanFacts);
impl World {
    fn milestone(mut self, seen: MilestoneSeen) -> Self {
        for member in &seen.members {
            self.0.tickets.insert(
                (
                    id(PROJECT),
                    member.connection_id.clone(),
                    member.native_id.clone(),
                ),
                TicketFacts {
                    observed: Some(TicketSeen {
                        work_focus_admitted: None,
                        work_focus_settings_unavailable: false,
                        at_ms: seen.at_ms,
                        exists: true,
                        status: member.status.clone(),
                        priority: None,
                        up_next: None,
                        created_at_ms: None,
                        opted_out: None,
                        slug: member.slug.clone(),
                        due: None,
                    }),
                    unreachable: None,
                },
            );
        }
        self.0.milestones.insert(
            (id(PROJECT), MILESTONE.into()),
            MilestoneFacts {
                observed: Some(seen),
                unreachable: None,
            },
        );
        self
    }
    fn unreachable(mut self) -> Self {
        self.0
            .milestones
            .entry((id(PROJECT), MILESTONE.into()))
            .or_default()
            .unreachable = Some(RunUnreachable {
            since_ms: 20,
            reason: "target_unavailable".into(),
        });
        self
    }
    fn gates(mut self, native: &str, facts: GateFacts) -> Self {
        self.0
            .gates
            .insert(ticket_key(&ticket(PROJECT, native)), facts);
        self
    }
    fn status(mut self, target: &RunTarget, status: &str) -> Self {
        self.0.tickets.insert(
            ticket_key(target),
            TicketFacts {
                observed: Some(TicketSeen {
                    work_focus_admitted: None,
                    work_focus_settings_unavailable: false,
                    at_ms: 10,
                    exists: true,
                    status: status.into(),
                    priority: None,
                    up_next: None,
                    created_at_ms: None,
                    opted_out: None,
                    slug: None,
                    due: None,
                }),
                unreachable: None,
            },
        );
        self
    }
}

/// The one step under test works ticket `w` of another project and requires `needs`.
fn judge(needs: Prerequisite, world: &World) -> StepReadiness {
    let work = ticket(1, "w");
    let world = world.clone().status(&work, "not_started");
    evaluate_plan(&[step(1, &work, vec![needs])], &world.0)
        .pop()
        .unwrap()
}
fn outcome(answer: &StepReadiness) -> (ReadinessLevel, Vec<&str>) {
    (
        answer.level,
        answer
            .reasons
            .iter()
            .map(|reason| reason.code.as_str())
            .collect(),
    )
}

#[test]
fn hs2_2cr7h3_members_finished_rule_covers_every_reason() {
    use GateRequirement as R;
    use ReadinessLevel as L;
    let rule = finished_rule;
    let done = |native: &str| member(native, "completed");
    let open = |native: &str| member(native, "started");
    type Row = (&'static str, Prerequisite, World, L, Vec<&'static str>);
    let rows: Vec<Row> = vec![
        (
            "never read",
            rule(R::Ci),
            World::default(),
            L::Stale,
            vec!["not_observed"],
        ),
        (
            "unreachable after a read",
            rule(R::None),
            World::default()
                .milestone(read("open", None, vec![done("1")]))
                .unreachable(),
            L::Stale,
            vec!["target_unreachable"],
        ),
        (
            "empty never holds",
            rule(R::None),
            World::default().milestone(read("open", None, Vec::new())),
            L::Blocked,
            vec!["milestone_empty"],
        ),
        (
            "empty while closed still never holds",
            rule(R::None),
            World::default().milestone(read("closed", Some("completed"), Vec::new())),
            L::Blocked,
            vec!["milestone_empty"],
        ),
        (
            "every member finished, no gates asked",
            rule(R::None),
            World::default().milestone(read("open", None, vec![done("1"), done("2")])),
            L::Confirmed,
            vec![],
        ),
        (
            "a member open",
            rule(R::None),
            World::default().milestone(read("open", None, vec![done("1"), open("2")])),
            L::Blocked,
            vec!["milestone_member_open"],
        ),
        (
            "finished with CI green",
            rule(R::Ci),
            World::default()
                .milestone(read("open", None, vec![done("1")]))
                .gates("1", gate(GateState::Passed)),
            L::Confirmed,
            vec![],
        ),
        (
            "finished without a gate",
            rule(R::Ci),
            World::default().milestone(read("open", None, vec![done("1")])),
            L::Blocked,
            vec!["milestone_member_open"],
        ),
        (
            "a member's CI turned red",
            rule(R::Ci),
            World::default()
                .milestone(read("open", None, vec![done("1"), open("2")]))
                .gates("1", gate(GateState::Failed))
                .gates("2", gate(GateState::Passed)),
            L::Blocked,
            vec!["milestone_member_red_gate"],
        ),
        (
            "a member integrated with its CI pending",
            rule(R::Ci),
            World::default()
                .milestone(read("open", None, vec![open("1")]))
                .gates("1", gate(GateState::Pending)),
            L::Provisional,
            vec!["milestone_member_provisional"],
        ),
        (
            "a member's CI unknown",
            rule(R::Ci),
            World::default()
                .milestone(read("open", None, vec![done("1")]))
                .gates("1", gate(GateState::Unknown)),
            L::Stale,
            vec!["milestone_member_unverified"],
        ),
        (
            "a source could not be read",
            rule(R::None),
            World::default().milestone(MilestoneSeen {
                unavailable: vec!["other".into()],
                ..read("open", None, vec![done("1")])
            }),
            L::Stale,
            vec!["milestone_source_unavailable"],
        ),
        (
            "an empty milestone with an unreadable source is not known to be empty",
            rule(R::None),
            World::default().milestone(MilestoneSeen {
                unavailable: vec!["other".into()],
                ..read("open", None, Vec::new())
            }),
            L::Stale,
            vec!["milestone_source_unavailable"],
        ),
        (
            "an open member beats an unreadable source",
            rule(R::None),
            World::default().milestone(MilestoneSeen {
                unavailable: vec!["other".into()],
                ..read("open", None, vec![open("1")])
            }),
            L::Blocked,
            vec!["milestone_member_open"],
        ),
        (
            "more members than are read",
            rule(R::None),
            World::default().milestone(MilestoneSeen {
                member_count: 257,
                ..read(
                    "open",
                    None,
                    (0..MAX_MILESTONE_MEMBERS)
                        .map(|n| done(&n.to_string()))
                        .collect(),
                )
            }),
            L::Blocked,
            vec!["milestone_too_large"],
        ),
        (
            "an id the registry does not name",
            rule(R::None),
            World::default().milestone(read("unknown", None, vec![done("1")])),
            L::Stale,
            vec!["milestone_unavailable"],
        ),
        (
            "a conflicted registry file",
            rule(R::None),
            World::default().milestone(read("conflicted", None, vec![done("1")])),
            L::Stale,
            vec!["milestone_registry_conflict"],
        ),
    ];
    for (name, needs, world, level, codes) in rows {
        let answer = judge(needs, &world);
        assert_eq!(outcome(&answer), (level, codes), "{name}");
    }
}

#[test]
fn hs2_2cr7h3_incomplete_or_duplicate_members_never_satisfy_readiness() {
    let done = member("1", "completed");
    let another_source = MilestoneMemberSeen {
        connection_id: "other".into(),
        ..done.clone()
    };
    let needs = finished_rule(GateRequirement::None);
    for (count, members) in [
        (1, vec![]),
        (2, vec![done.clone()]),
        (
            2,
            vec![
                done.clone(),
                MilestoneMemberSeen {
                    slug: Some("Other label".into()),
                    ..done.clone()
                },
            ],
        ),
        (1, vec![done.clone(), another_source.clone()]),
        (257, vec![done.clone()]),
    ] {
        let incomplete = MilestoneSeen {
            member_count: count,
            ..read("open", None, members)
        };
        let world = World::default().milestone(incomplete.clone());
        assert_eq!(
            outcome(&judge(needs.clone(), &world)),
            (ReadinessLevel::Stale, vec!["not_observed"])
        );
        assert!(needs.waited_tickets(&world.0).is_empty());

        let mut fixture = Fixture::new();
        let work = ticket(1, "w");
        let valid = read("open", None, vec![done.clone()]);
        fixture
            .define(
                &work,
                vec![needs.clone()],
                vec![(key(), update(valid.clone()))],
            )
            .unwrap();
        assert!(
            fixture
                .registry
                .observe_milestone(OWNER, &key(), update(incomplete))
                .is_err()
        );
        assert_eq!(
            fixture.registry.milestones(OWNER).unwrap()[0]
                .facts
                .observed,
            Some(valid)
        );
    }

    let qualified = World::default().milestone(read("open", None, vec![done, another_source]));
    assert_eq!(
        outcome(&judge(needs, &qualified)),
        (ReadinessLevel::Confirmed, vec![])
    );
}

#[test]
fn hs2_2cr7h3_closed_rule_reads_only_the_registry_state() {
    use ReadinessLevel as L;
    let open_member = vec![member("1", "started")];
    let rows: Vec<(&str, World, L, Vec<&str>)> = vec![
        (
            "never read",
            World::default(),
            L::Stale,
            vec!["not_observed"],
        ),
        (
            "open",
            World::default().milestone(read("open", None, Vec::new())),
            L::Blocked,
            vec!["milestone_open"],
        ),
        (
            "closed as completed with open members still holds",
            World::default().milestone(read("closed", Some("completed"), open_member.clone())),
            L::Confirmed,
            vec![],
        ),
        (
            "closed as completed with no members holds",
            World::default().milestone(read("closed", Some("completed"), Vec::new())),
            L::Confirmed,
            vec![],
        ),
        (
            "closed as not planned",
            World::default().milestone(read("closed", Some("not_planned"), Vec::new())),
            L::Blocked,
            vec!["milestone_not_planned"],
        ),
        (
            "unknown id",
            World::default().milestone(read("unknown", None, Vec::new())),
            L::Stale,
            vec!["milestone_unavailable"],
        ),
        (
            "conflicted file",
            World::default().milestone(read("conflicted", None, Vec::new())),
            L::Stale,
            vec!["milestone_registry_conflict"],
        ),
        (
            "unreachable",
            World::default()
                .milestone(read("closed", Some("completed"), Vec::new()))
                .unreachable(),
            L::Stale,
            vec!["target_unreachable"],
        ),
    ];
    for (name, world, level, codes) in rows {
        assert_eq!(
            outcome(&judge(closed_rule(), &world)),
            (level, codes),
            "{name}"
        );
    }
}

/// The reasons carry what the inspector words them with: the title, the due date, how
/// many members there are and which do not hold, each with its ticket code.
#[test]
fn hs2_2cr7h3_reason_names_the_members_that_do_not_hold() {
    let world = World::default()
        .milestone(read(
            "open",
            None,
            vec![
                member("3", "completed"),
                member("1", "started"),
                member("2", "not_started"),
            ],
        ))
        .gates("1", gate(GateState::Passed))
        .gates("3", gate(GateState::Failed));
    let answer = judge(finished_rule(GateRequirement::Ci), &world);
    let detail = answer.reasons[0].milestone.clone().unwrap();
    assert_eq!(detail.title.as_deref(), Some("Toolchain 2.0"));
    assert_eq!(detail.due_on.as_deref(), Some("2026-12-04"));
    assert_eq!(detail.state.as_deref(), Some("open"));
    assert_eq!(detail.member_count, 3);
    let named: Vec<(&str, &str)> = detail
        .members
        .iter()
        .map(|member| (member.native_id.as_str(), member.code.as_str()))
        .collect();
    assert_eq!(
        named,
        [
            ("1", "prerequisite_not_finished"),
            ("2", "prerequisite_not_finished"),
            ("3", "gate_failed"),
        ]
    );
    assert_eq!(detail.members[0].slug.as_deref(), Some("API-1"));
    assert_eq!(answer.reasons[0].code, "milestone_member_red_gate");
    // A closed-rule reason has the detail without members.
    let closed = judge(
        closed_rule(),
        &World::default().milestone(read("open", None, vec![member("1", "started")])),
    );
    let detail = closed.reasons[0].milestone.clone().unwrap();
    assert!(detail.members.is_empty());
    assert_eq!(detail.member_count, 1);
    // A ticket prerequisite carries none.
    let other = judge(requires(&ticket(2, "x")), &World::default());
    assert!(other.reasons[0].milestone.is_none());
}

/// Each read of the milestone replaces the last; the level follows: empty, refilled,
/// a member finishing, its gate turning red then green again, reopened, unlinked, and
/// the milestone emptied again.
#[test]
fn hs2_2cr7h3_members_finished_follows_every_transition() {
    use ReadinessLevel as L;
    let rule = finished_rule(GateRequirement::Ci);
    let green = gate(GateState::Passed);
    let steps: Vec<(&str, World, L, Vec<&str>)> = vec![
        (
            "empty",
            World::default().milestone(read("open", None, Vec::new())),
            L::Blocked,
            vec!["milestone_empty"],
        ),
        (
            "a member linked",
            World::default().milestone(read("open", None, vec![member("1", "not_started")])),
            L::Blocked,
            vec!["milestone_member_open"],
        ),
        (
            "it finishes with CI green",
            World::default()
                .milestone(read("open", None, vec![member("1", "completed")]))
                .gates("1", green.clone()),
            L::Confirmed,
            vec![],
        ),
        (
            "its gate turns red",
            World::default()
                .milestone(read("open", None, vec![member("1", "completed")]))
                .gates("1", gate(GateState::Failed)),
            L::Blocked,
            vec!["milestone_member_red_gate"],
        ),
        (
            "fixed, green again",
            World::default()
                .milestone(read("open", None, vec![member("1", "completed")]))
                .gates("1", green.clone()),
            L::Confirmed,
            vec![],
        ),
        (
            "a member added after confirmation",
            World::default()
                .milestone(read(
                    "open",
                    None,
                    vec![member("1", "completed"), member("2", "not_started")],
                ))
                .gates("1", green.clone()),
            L::Blocked,
            vec!["milestone_member_open"],
        ),
        (
            "the new member unlinked again",
            World::default()
                .milestone(read("open", None, vec![member("1", "completed")]))
                .gates("1", green.clone()),
            L::Confirmed,
            vec![],
        ),
        (
            "the member reopened",
            World::default()
                .milestone(read("open", None, vec![member("1", "started")]))
                .gates("1", green.clone()),
            L::Provisional,
            vec!["milestone_member_provisional"],
        ),
        (
            "the member unlinked: empty again",
            World::default().milestone(read("open", None, Vec::new())),
            L::Blocked,
            vec!["milestone_empty"],
        ),
        (
            "refilled with a finished member",
            World::default()
                .milestone(read(
                    "closed",
                    Some("completed"),
                    vec![member("9", "verified")],
                ))
                .gates("9", green),
            L::Confirmed,
            vec![],
        ),
    ];
    for (name, world, level, codes) in steps {
        assert_eq!(
            outcome(&judge(rule.clone(), &world)),
            (level, codes),
            "{name}"
        );
    }
}

#[test]
fn hs2_2cr7h3_closed_rule_follows_close_and_reopen() {
    use ReadinessLevel as L;
    let sequence = [
        (read("open", None, Vec::new()), L::Blocked),
        (read("closed", Some("completed"), Vec::new()), L::Confirmed),
        // Reopened after confirmation: not holding again.
        (read("open", None, Vec::new()), L::Blocked),
        (read("closed", Some("not_planned"), Vec::new()), L::Blocked),
        (read("closed", Some("completed"), Vec::new()), L::Confirmed),
    ];
    for (index, (seen, level)) in sequence.into_iter().enumerate() {
        let answer = judge(closed_rule(), &World::default().milestone(seen));
        assert_eq!(answer.level, level, "read {index}");
    }
}

/// A member another step works is an edge of the plan graph: it orders and unblocks,
/// and a cycle through a milestone is found. The closed rule draws no edge.
#[test]
fn hs2_2cr7h3_members_worked_by_steps_are_plan_edges() {
    let (a, b, c) = (ticket(PROJECT, "1"), ticket(PROJECT, "2"), ticket(1, "c"));
    let world = World::default()
        .milestone(read(
            "open",
            None,
            vec![member("1", "started"), member("2", "started")],
        ))
        .status(&c, "not_started");
    // Step 3 works c and waits for the milestone whose members steps 1 and 2 work.
    let plan = vec![
        step(1, &a, Vec::new()),
        step(2, &b, Vec::new()),
        step(3, &c, vec![finished_rule(GateRequirement::None)]),
    ];
    let answers = evaluate_plan(&plan, &world.0);
    assert_eq!(answers[0].unblocks, vec![id(3)]);
    assert_eq!(answers[1].unblocks, vec![id(3)]);
    assert_eq!(answers[2].level, ReadinessLevel::Blocked);

    // A member that requires the step waiting on its milestone closes a cycle.
    let cyclic = vec![
        step(1, &a, vec![requires(&c)]),
        step(2, &b, Vec::new()),
        step(3, &c, vec![finished_rule(GateRequirement::None)]),
    ];
    let answers = evaluate_plan(&cyclic, &world.0);
    for number in [0, 2] {
        assert_eq!(answers[number].level, ReadinessLevel::Cyclic);
        assert_eq!(answers[number].cycle, vec![id(1), id(3)]);
    }
    assert_eq!(answers[1].level, ReadinessLevel::Confirmed);
    // A step outside the cycle waiting on the milestone is blocked in the cycle.
    let d = ticket(2, "d");
    let mut outside = cyclic.clone();
    outside.push(step(4, &d, vec![finished_rule(GateRequirement::None)]));
    let world = world.status(&d, "not_started");
    let answers = evaluate_plan(&outside, &world.0);
    assert_eq!(
        outcome(&answers[3]),
        (ReadinessLevel::Blocked, vec!["prerequisite_in_cycle"])
    );
    // A step whose own ticket is a member of the milestone it waits on waits on itself.
    let own = vec![step(1, &a, vec![finished_rule(GateRequirement::None)])];
    assert_eq!(
        evaluate_plan(&own, &world.0)[0].level,
        ReadinessLevel::Cyclic
    );
    // Under the closed rule the members draw no edge.
    let closed = vec![
        step(1, &a, vec![requires(&c)]),
        step(3, &c, vec![closed_rule()]),
    ];
    let answers = evaluate_plan(&closed, &world.0);
    assert!(answers.iter().all(|answer| answer.cycle.is_empty()));
    assert!(answers[0].unblocks.is_empty());
}

#[test]
fn hs2_2cr7h3_evaluation_is_order_independent() {
    let (a, c, d) = (ticket(PROJECT, "1"), ticket(1, "c"), ticket(2, "d"));
    let world = World::default()
        .milestone(read(
            "open",
            None,
            vec![member("1", "completed"), member("2", "started")],
        ))
        .status(&c, "not_started")
        .status(&d, "not_started");
    let plan = vec![
        step(1, &a, Vec::new()),
        step(3, &c, vec![finished_rule(GateRequirement::None)]),
        step(4, &d, vec![closed_rule(), requires(&c)]),
    ];
    let forward = evaluate_plan(&plan, &world.0);
    let mut reversed = plan.clone();
    reversed.reverse();
    assert_eq!(evaluate_plan(&reversed, &world.0), forward);
    let mut rotated = plan;
    rotated.rotate_left(1);
    assert_eq!(evaluate_plan(&rotated, &world.0), forward);
}

#[test]
fn hs2_2cr7h3_prerequisite_round_trips_in_its_one_stored_form() {
    let stored = serde_json::to_value(finished_rule(GateRequirement::Ci)).unwrap();
    assert_eq!(
        stored,
        serde_json::json!({"kind": "milestone", "target_id": id(PROJECT),
            "milestone_id": MILESTONE, "rule": "members_finished", "gates": "ci"})
    );
    assert_eq!(
        serde_json::to_value(closed_rule()).unwrap(),
        serde_json::json!({"kind": "milestone", "target_id": id(PROJECT),
            "milestone_id": MILESTONE, "rule": "closed"})
    );
    let back: Prerequisite = serde_json::from_value(stored).unwrap();
    assert_eq!(back, finished_rule(GateRequirement::Ci));
    assert_eq!(MilestoneRule::default(), MilestoneRule::MembersFinished);
    assert_eq!(MilestoneRule::Closed.code(), "closed");
    assert!(
        serde_json::from_value::<Prerequisite>(serde_json::json!({"kind": "milestone",
            "target_id": "t", "milestone_id": MILESTONE, "extra": 1}))
        .is_err()
    );
}

struct Fixture {
    home: tempfile::TempDir,
    registry: PlanRegistry,
    clock: Clock,
    rng: Rng,
}
impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let checkouts = home.path().join("checkouts");
        Self {
            registry: PlanRegistry::new(home.path(), move |owner| {
                let root = checkouts.join(owner);
                std::fs::create_dir_all(&root).map_err(OrchestrationError::Storage)?;
                Ok(root)
            }),
            home,
            clock: Clock(std::cell::Cell::new(1_000)),
            rng: Rng(1_000),
        }
    }
    fn define(
        &mut self,
        target: &RunTarget,
        prerequisites: Vec<Prerequisite>,
        milestones: Vec<(MilestoneKey, MilestoneUpdate)>,
    ) -> Result<(PlanStep, bool), OrchestrationError> {
        self.clock.0.set(self.clock.0.get() + 1);
        self.registry.define_observed_with(
            OWNER,
            NewPlanStep {
                requirements: Default::default(),
                model: None,
                ticket: orchestration_ticket(),
                target: target.clone(),
                prerequisites,
                resources: Vec::new(),
                tool: None,
            },
            None,
            (Vec::new(), milestones),
            Some("worker-1".into()),
            &mut Transaction {
                clock: &self.clock,
                rng: &mut self.rng,
            },
        )
    }
    fn file(&self) -> serde_json::Value {
        serde_json::from_slice(
            &std::fs::read(self.home.path().join("orchestration-plan.json")).unwrap(),
        )
        .unwrap()
    }
}
fn key() -> MilestoneKey {
    (id(PROJECT), MILESTONE.into())
}
fn update(seen: MilestoneSeen) -> MilestoneUpdate {
    MilestoneUpdate {
        observed: Some(seen),
        unreachable: Some(None),
    }
}

#[test]
fn hs2_2cr7h3_define_validates_milestone_prerequisites() {
    let mut fixture = Fixture::new();
    let work = ticket(1, "w");
    let refused: Vec<Vec<Prerequisite>> = vec![
        // Gates belong to the members_finished rule only, which must name them.
        vec![milestone(MilestoneRule::Closed, Some(GateRequirement::Ci))],
        vec![milestone(MilestoneRule::MembersFinished, None)],
        // The same milestone twice, whatever the rule.
        vec![finished_rule(GateRequirement::Ci), closed_rule()],
        // Not a milestone id.
        vec![Prerequisite::Milestone {
            target_id: id(PROJECT),
            milestone_id: "Toolchain 2.0".into(),
            rule: MilestoneRule::Closed,
            gates: None,
        }],
    ];
    for prerequisites in refused {
        assert!(
            matches!(
                fixture.define(&work, prerequisites.clone(), Vec::new()),
                Err(OrchestrationError::Invalid(_))
            ),
            "{prerequisites:?}"
        );
    }
    // A milestone, a ticket of its project and a validation step together are fine.
    let (step, created) = fixture
        .define(
            &work,
            vec![
                finished_rule(GateRequirement::Ci),
                requires(&ticket(PROJECT, "1")),
            ],
            Vec::new(),
        )
        .unwrap();
    assert!(created);
    assert_eq!(step.prerequisites.len(), 2);
    // Changing only the rule is a new revision.
    let (step, changed) = fixture
        .define(&work, vec![closed_rule()], Vec::new())
        .unwrap();
    assert!(changed);
    assert_eq!(step.revision, 2);
}

/// The read is stored with the step, an older read never replaces a newer one, an
/// outage keeps the last read, and the read is forgotten with the last step requiring
/// it. A plan that requires no milestone keeps its earlier file shape.
#[test]
fn hs2_2cr7h3_milestone_reads_are_kept_and_pruned_with_their_steps() {
    let mut fixture = Fixture::new();
    let (work, other) = (ticket(1, "w"), ticket(2, "x"));
    fixture.define(&other, Vec::new(), Vec::new()).unwrap();

    let first = read("open", None, vec![member("1", "started")]);
    let (step, _) = fixture
        .define(
            &work,
            vec![finished_rule(GateRequirement::Ci)],
            vec![(key(), update(first.clone()))],
        )
        .unwrap();
    let records = fixture.registry.milestones(OWNER).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].facts.observed.as_ref(), Some(&first));
    assert_eq!(
        fixture.file()["milestones"].as_array().map(Vec::len),
        Some(1)
    );

    // A newer read replaces it; an older one is ignored; the same one changes nothing.
    let newer = MilestoneSeen {
        at_ms: 20,
        ..read("open", None, vec![member("1", "completed")])
    };
    assert!(
        fixture
            .registry
            .observe_milestone(OWNER, &key(), update(newer.clone()))
            .unwrap()
    );
    assert!(
        !fixture
            .registry
            .observe_milestone(OWNER, &key(), update(first))
            .unwrap()
    );
    assert!(
        !fixture
            .registry
            .observe_milestone(OWNER, &key(), update(newer.clone()))
            .unwrap()
    );
    // An outage keeps the read and is recorded once.
    let outage = MilestoneUpdate {
        observed: None,
        unreachable: Some(Some(RunUnreachable {
            since_ms: 30,
            reason: "target_unavailable".into(),
        })),
    };
    assert!(
        fixture
            .registry
            .observe_milestone(OWNER, &key(), outage.clone())
            .unwrap()
    );
    assert!(
        !fixture
            .registry
            .observe_milestone(OWNER, &key(), outage)
            .unwrap()
    );
    let records = fixture.registry.milestones(OWNER).unwrap();
    assert_eq!(records[0].facts.observed.as_ref(), Some(&newer));
    assert!(records[0].facts.unreachable.is_some());
    // A milestone no step requires is not kept.
    let elsewhere = (id(3), MILESTONE.to_string());
    assert!(
        !fixture
            .registry
            .observe_milestone(OWNER, &elsewhere, update(newer))
            .unwrap()
    );
    // A malformed read is refused before anything is written.
    let bad = MilestoneSeen {
        members: (0..257)
            .map(|n| member(&n.to_string(), "started"))
            .collect(),
        ..read("open", None, Vec::new())
    };
    assert!(
        fixture
            .registry
            .observe_milestone(OWNER, &key(), update(bad))
            .is_err()
    );

    // Removing the step forgets the read; the file is back in its earlier shape.
    fixture
        .registry
        .remove(
            OWNER,
            &step.step_id,
            &mut Transaction {
                clock: &fixture.clock,
                rng: &mut fixture.rng,
            },
        )
        .unwrap();
    assert!(fixture.registry.milestones(OWNER).unwrap().is_empty());
    assert!(fixture.file().get("milestones").is_none());
}
