//! Release train departures, status, promotion records and policy fences (HS2-RCKZSE).

use std::collections::BTreeMap;
use std::fs;

use hotsheet_ticketing::Settings;
use hotsheet_ticketing::orchestration::TriggerSchedule;

use super::batch::{
    BatchConclusion, BatchLedger, LEDGER_FILE, LEDGER_VERSION_COMPLETION, LEDGER_VERSION_TRAIN,
};
use super::batch_staged::StagingOpen;
use super::development_strategy::{
    CustomDevelopmentStrategy, DEVELOPMENT_POLICY_VERSION_CUSTOM, DEVELOPMENT_POLICY_VERSION_TRAIN,
    DevelopmentPolicy, LocalGate, RedCiRecovery, RiskTier, TestPlanTiming,
};
use super::release_train::{
    DepartureSource, ReleaseTrain, TrainDeparture, next_departure, open_departure, train_status,
};
use super::strategy::{CircuitBreaker, StrategyPolicy, StrategyPolicyError};
use super::tests::{NOW, SHA, assignment, fixture, register};
use super::*;

const MAIN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const S1: &str = "1111111111111111111111111111111111111111";
const S2: &str = "2222222222222222222222222222222222222222";
const LIMITS: CircuitBreaker = CircuitBreaker {
    max_red_batches: 2,
    max_red_minutes: 120,
};
const I: &str = "integrator";
const G: &str = "generation-1";
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

/// Daily at 09:00 UTC; the fixture's NOW is 2027-01-15 08:00 UTC, so the first departure
/// is an hour later.
fn daily() -> ReleaseTrain {
    ReleaseTrain {
        schedule: Some(TriggerSchedule {
            time_zone: "UTC".into(),
            local_time: "09:00".into(),
            recurrence: serde_json::from_value(
                serde_json::json!({"kind": "daily", "start_date": "2027-01-01", "every": 1}),
            )
            .unwrap(),
        }),
    }
}

fn custom(train: Option<ReleaseTrain>) -> CustomDevelopmentStrategy {
    CustomDevelopmentStrategy {
        integration: IntegrationStrategy::CiStaged,
        local_gate: LocalGate::Targeted,
        minimum_tier: RiskTier::T1,
        budget_minutes: None,
        browser: false,
        platform: false,
        perf: false,
        test_plan_timing: TestPlanTiming::BeforeWork,
        ci_gate: "CI".into(),
        staging_branch: Some("integration".into()),
        green_main_goal_minutes: None,
        red_ci_recovery: RedCiRecovery::FallbackToSerial,
        release_train: train,
    }
}

fn train_policy(train: ReleaseTrain) -> DevelopmentPolicy {
    DevelopmentPolicy {
        version: DEVELOPMENT_POLICY_VERSION_TRAIN,
        default_custom: Some("nightly".into()),
        custom: BTreeMap::from([("nightly".to_owned(), custom(Some(train)))]),
        configured: true,
        ..DevelopmentPolicy::default()
    }
}

fn staged_allowed() -> StrategyPolicy {
    let mut policy = StrategyPolicy::default();
    policy
        .allow(IntegrationStrategy::CiStaged, "synthetic release train")
        .unwrap();
    policy
}

/// A ci-staged pool with ready handoffs `a0`.. whose project strategy runs `train`.
fn pool(count: usize, train: ReleaseTrain) -> (tempfile::TempDir, Coordinator) {
    let (root, c) = fixture();
    let settings = Settings::for_project(root.path().join("project"));
    staged_allowed().write(&settings).unwrap();
    train_policy(train).write(&settings).unwrap();
    renew(&c, NOW);
    for index in 0..count {
        let worker = format!("worker-{index}");
        let id = format!("a{index}");
        register(&c, Role::Worker, &worker, G, NOW);
        c.assign(
            I,
            G,
            NOW,
            assignment(&id, &worker, &format!("native-{index}")),
        )
        .unwrap();
        c.worker_transition(&worker, G, &id, Phase::Accepted, None)
            .unwrap();
        c.worker_transition(&worker, G, &id, Phase::Handoff, Some(SHA.into()))
            .unwrap();
    }
    (root, c)
}

/// Register, or renew, the ci-staged integrator's availability at `now`.
fn renew(c: &Coordinator, now: i64) {
    c.register_with_strategy(
        Role::Integrator,
        I,
        G,
        now,
        HOUR,
        ReturnRoute::HumanRelay,
        StrategyRequest {
            requested: Some(IntegrationStrategy::CiStaged),
            default: IntegrationStrategy::Serial,
            all_participants_upgraded: true,
        },
    )
    .unwrap();
}

fn stage(c: &Coordinator, batch: &str, id: &str, sha: &str, now: i64) {
    c.batch_open_staged(
        I,
        G,
        now,
        batch,
        vec![(id.to_owned(), vec![format!("src/{id}.rs")])],
        LIMITS,
        StagingOpen {
            branch: "integration".into(),
            main_commit: MAIN.into(),
        },
    )
    .unwrap();
    c.batch_staged(
        I,
        G,
        now,
        batch,
        sha,
        BTreeMap::from([(id.to_owned(), vec![sha.to_owned()])]),
        vec!["cargo lint".into()],
    )
    .unwrap();
}

fn conclude(c: &Coordinator, batch: &str, conclusion: BatchConclusion, now: i64) {
    c.batch_result(
        I,
        G,
        now,
        batch,
        &format!("run-{batch}"),
        conclusion,
        LIMITS,
    )
    .unwrap();
}

fn ledger(c: &Coordinator) -> BatchLedger {
    c.batch_ledger().unwrap().unwrap()
}

#[test]
fn hs2_rckzse_policy_needs_ci_staged_a_valid_schedule_and_version_three() {
    let integration = staged_allowed();
    train_policy(daily())
        .validate_against(&integration)
        .unwrap();
    // A command-only train has no schedule.
    train_policy(ReleaseTrain::default())
        .validate_against(&integration)
        .unwrap();

    let mut serial = train_policy(daily());
    let strategy = serial.custom.get_mut("nightly").unwrap();
    strategy.integration = IntegrationStrategy::Serial;
    strategy.staging_branch = None;
    strategy.red_ci_recovery = RedCiRecovery::AttributeAndRetry;
    let error = serial.validate_against(&integration).unwrap_err();
    assert!(error.to_string().contains("needs ci-staged"), "{error}");

    let mut zone = daily();
    zone.schedule.as_mut().unwrap().time_zone = "Mars/Olympus".into();
    let error = train_policy(zone)
        .validate_against(&integration)
        .unwrap_err();
    assert!(error.to_string().contains("time zone"), "{error}");
    let mut clock = daily();
    clock.schedule.as_mut().unwrap().local_time = "25:00".into();
    assert!(train_policy(clock).validate_against(&integration).is_err());

    // A version-two policy cannot hold a train, so older readers never meet one.
    let mut old = train_policy(daily());
    old.version = DEVELOPMENT_POLICY_VERSION_CUSTOM;
    assert!(matches!(
        old.validate(),
        Err(StrategyPolicyError::Invalid(message)) if message.contains("version 3")
    ));
    assert_eq!(old.custom_version(), DEVELOPMENT_POLICY_VERSION_TRAIN);
    old.custom.get_mut("nightly").unwrap().release_train = None;
    assert_eq!(old.custom_version(), DEVELOPMENT_POLICY_VERSION_CUSTOM);
    old.validate().unwrap();

    // Unknown train fields are refused, like every other policy field.
    let unknown = serde_json::json!({"schedule": null, "auto": true});
    assert!(serde_json::from_value::<ReleaseTrain>(unknown).is_err());
    let mut future = serde_json::to_value(train_policy(daily())).unwrap();
    future["version"] = 4.into();
    let future: DevelopmentPolicy = serde_json::from_value(future).unwrap();
    assert!(matches!(
        future.validate(),
        Err(StrategyPolicyError::Unsupported(_))
    ));
}

#[test]
fn hs2_rckzse_scheduled_departure_opens_at_its_instant_and_coalesces_missed_ones() {
    let (_root, c) = pool(1, daily());
    stage(&c, "b1", "a0", S1, NOW);
    conclude(&c, "b1", BatchConclusion::Success, NOW + 60);
    let ledger = ledger(&c);
    let train = daily();

    // Before the departure: green and waiting, never promoted early.
    let before = train_status(&ledger, &train, NOW + HOUR - 1);
    assert_eq!(before.open_departure, None);
    assert_eq!(before.next_departure_at, Some(NOW + HOUR));
    assert_eq!(before.ready_batch.as_deref(), Some("b1"));
    assert_eq!(before.ready_commit.as_deref(), Some(S1));
    assert_eq!(before.pending_tickets, vec!["HS-1".to_owned()]);
    assert!(before.scheduled);
    assert_eq!(before.blocked, None);

    let at = train_status(&ledger, &train, NOW + HOUR);
    let open = at.open_departure.unwrap();
    assert_eq!(open.source, DepartureSource::Schedule);
    assert_eq!(open.at, NOW + HOUR);
    assert_eq!(open.coalesced, 0);
    assert!(open.id.starts_with("schedule-"), "{}", open.id);
    assert_eq!(at.next_departure_at, Some(NOW + HOUR + DAY));

    // A restart three days later recomputes one departure covering the missed ones.
    let late = open_departure(&ledger, &train, NOW + HOUR + 3 * DAY + 5).unwrap();
    assert_eq!(late.at, NOW + HOUR + 3 * DAY);
    assert_eq!(late.coalesced, 3);
    assert_ne!(late.id, open.id);
}

#[test]
fn hs2_rckzse_red_or_pending_tip_holds_main_and_a_partial_train_leaves_with_green() {
    let (_root, c) = pool(2, daily());
    let train = daily();
    stage(&c, "b1", "a0", S1, NOW);
    let departed = NOW + HOUR + 1;
    let in_ci = train_status(&ledger(&c), &train, departed);
    assert!(in_ci.open_departure.is_some());
    assert_eq!(in_ci.blocked.as_deref(), Some("tip_in_ci"));
    assert_eq!(in_ci.ready_batch, None);

    conclude(&c, "b1", BatchConclusion::Failure, NOW + 120);
    let red = train_status(&ledger(&c), &train, departed);
    assert_eq!(red.blocked.as_deref(), Some("red_tip"));
    assert_eq!(red.ready_batch, None);

    // Re-staged and fixed: the departure stays open, and the train leaves with the newest
    // green tip; a batch stacked above it in CI waits for the next train.
    c.batch_follow_ups(
        I,
        G,
        NOW + 130,
        "b1",
        vec![super::batch::BatchFailure {
            key: "lint".into(),
            follow_up: "HS2-FOLLOW".into(),
            follow_up_ticket: None,
            suspects: vec!["a0".into()],
        }],
    )
    .unwrap();
    c.batch_restage(I, G, NOW + 140, "b1", "red: lint", vec![])
        .unwrap();
    stage(&c, "b2", "a0", S1, NOW + 200);
    conclude(&c, "b2", BatchConclusion::Success, NOW + 300);
    stage(&c, "b3", "a1", S2, NOW + 400);
    let partial = train_status(&ledger(&c), &train, departed + HOUR);
    assert_eq!(partial.blocked, None);
    assert_eq!(partial.ready_batch.as_deref(), Some("b2"));
    assert_eq!(partial.ready_commit.as_deref(), Some(S1));
    assert_eq!(partial.pending_tickets, vec!["HS-1".to_owned()]);
    let departure = partial.open_departure.unwrap();
    renew(&c, departed + HOUR);
    let promoted = c
        .batch_promote_on_train(I, G, departed + HOUR, "b2", S1, Some(&departure.id))
        .unwrap();
    assert_eq!(
        promoted.staging.unwrap().train.as_deref(),
        Some(departure.id.as_str())
    );
    let after = train_status(&ledger(&c), &train, departed + HOUR + 1);
    assert_eq!(
        after.open_departure, None,
        "a promotion closes the departure"
    );
    assert_eq!(after.last_train.as_deref(), Some(departure.id.as_str()));
    assert_eq!(after.pending_tickets, vec!["HS-1".to_owned()]);
    assert_eq!(after.next_departure_at, Some(NOW + HOUR + DAY));
}

#[test]
fn hs2_rckzse_command_departure_is_recorded_idempotent_and_closed_by_promotion() {
    let (root, c) = pool(1, ReleaseTrain::default());
    stage(&c, "b1", "a0", S1, NOW);
    conclude(&c, "b1", BatchConclusion::Success, NOW + 60);
    let status = c.train_status(NOW + 70).unwrap().unwrap();
    assert!(!status.scheduled);
    assert_eq!(status.open_departure, None);
    assert_eq!(
        status.next_departure_at, None,
        "command-only trains never self-schedule"
    );

    let departure = c
        .train_depart(NOW + 80, Some("maintainer"), Some("ship it"))
        .unwrap();
    assert_eq!(departure.source, DepartureSource::Command);
    assert_eq!(departure.at, NOW + 80);
    // Repeating while it is open records nothing new.
    assert_eq!(c.train_depart(NOW + 90, None, None).unwrap(), departure);
    let recorded = ledger(&c);
    assert_eq!(
        recorded.train_departures,
        vec![TrainDeparture {
            id: departure.id.clone(),
            requested_at: NOW + 80,
            requested_by: Some("maintainer".into()),
            reason: Some("ship it".into()),
        }]
    );
    let on_disk: serde_json::Value =
        serde_json::from_slice(&fs::read(c.directory.join(LEDGER_FILE)).unwrap()).unwrap();
    assert_eq!(on_disk["version"], LEDGER_VERSION_TRAIN);

    c.batch_promote_on_train(I, G, NOW + 100, "b1", S1, Some(&departure.id))
        .unwrap();
    let after = c.train_status(NOW + 110).unwrap().unwrap();
    assert_eq!(after.open_departure, None);
    assert_eq!(after.last_train.as_deref(), Some(departure.id.as_str()));
    // A replay of the promotion is idempotent.
    c.batch_promote_on_train(I, G, NOW + 120, "b1", S1, None)
        .unwrap();
    // The next command opens a new departure.
    let next = c.train_depart(NOW + 130, None, None).unwrap();
    assert_ne!(next.id, departure.id);

    assert!(c.train_depart(NOW, Some(""), None).is_err());
    assert!(c.train_depart(NOW, None, Some("two\nlines")).is_err());
    drop(root);
}

#[test]
fn hs2_rckzse_depart_needs_a_train_and_no_train_keeps_status_absent() {
    let (root, c) = fixture();
    assert_eq!(c.train_status(NOW).unwrap(), None);
    let error = c.train_depart(NOW, None, None).unwrap_err();
    assert!(error.to_string().contains("no release train"), "{error}");
    assert!(
        !c.directory.join(LEDGER_FILE).exists(),
        "a refusal writes nothing"
    );
    drop(root);
}

#[test]
fn hs2_rckzse_ledger_below_version_four_cannot_hold_departures() {
    let (_root, c) = pool(0, ReleaseTrain::default());
    let ledger = BatchLedger {
        version: LEDGER_VERSION_COMPLETION,
        train_departures: vec![TrainDeparture {
            id: "command-1".into(),
            requested_at: NOW,
            requested_by: None,
            reason: None,
        }],
        ..BatchLedger::default()
    };
    fs::write(
        c.directory.join(LEDGER_FILE),
        serde_json::to_vec(&ledger).unwrap(),
    )
    .unwrap();
    let error = c.batch_ledger().unwrap_err();
    assert!(error.to_string().contains("release train"), "{error}");
}

#[test]
fn hs2_rckzse_snapshot_and_integrator_wait_carry_the_next_departure() {
    let (_root, c) = pool(1, daily());
    let snapshot = c.snapshot(NOW).unwrap();
    let train = snapshot.batches.as_ref().unwrap().train.as_ref().unwrap();
    assert_eq!(train.next_departure_at, Some(NOW + HOUR));
    assert_eq!(
        super::wait::train_deadline(Role::Integrator, &snapshot, NOW),
        Some(NOW + HOUR)
    );
    assert_eq!(
        super::wait::train_deadline(Role::Worker, &snapshot, NOW),
        None
    );
    assert_eq!(
        super::wait::train_deadline(Role::Dispatcher, &snapshot, NOW),
        None
    );
    // The departure changes the cursor once, so a waiting integrator returns.
    let departed = c.snapshot(NOW + HOUR).unwrap();
    assert_ne!(departed.cursor, snapshot.cursor);
    assert_eq!(
        c.snapshot(NOW + HOUR + 60).unwrap().cursor,
        departed.cursor,
        "no elapsed-time churn between departures"
    );
    assert_eq!(next_departure(&daily(), NOW + HOUR), Some(NOW + HOUR + DAY));
}
