use super::*;
use hotsheet_model::{Timestamp, Ulid};
use hotsheet_ticketing::NewTicket;

fn planned(
    ticket: &hotsheet_model::Ticket,
    source: &str,
    worker: &str,
    operation: &str,
) -> NextPlanEntry {
    NextPlanEntry {
        operation: operation.into(),
        worker: worker.into(),
        generation: "generation-1".into(),
        ticket: TicketRef {
            connection_id: source.into(),
            native_id: ticket.id.to_string(),
        },
        slug: ticket.slug.clone(),
        priority_at_plan: None,
        updated_at_plan: None,
        scope: Vec::new(),
    }
}

fn assert_conflict(error: &CoordinationError, message: &str) {
    assert!(matches!(error, CoordinationError::Conflict(_)));
    assert_eq!(error.code(), "conflict");
    assert_eq!(error.status(), 409);
    assert_eq!(error.to_string(), message);
}

#[test]
fn hs2_xcmavt_revision_generation_and_manual_assignment_reconcile_without_claim() {
    let (_root, coordinator) = tests::fixture();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let at = Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(now).unwrap());
    let store = FsStore::open(&coordinator.source).unwrap();
    let source = git_connection_id(&store);
    let ticket = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at,
        NewTicket {
            title: "Synthetic planned task".into(),
            up_next: true,
            ..NewTicket::default()
        },
    )
    .unwrap();
    tests::register(
        &coordinator,
        Role::Integrator,
        "integrator",
        "generation-1",
        now,
    );
    tests::register(&coordinator, Role::Worker, "worker-a", "generation-1", now);
    tests::register(&coordinator, Role::Worker, "worker-b", "generation-1", now);
    let entry = planned(&ticket, &source, "worker-a", "plan-one");
    let before = coordinator.state().unwrap();
    assert_eq!(before.version, 3);
    let error = coordinator
        .replace_next_plan(
            "integrator",
            "generation-1",
            &|| now,
            0,
            vec![entry.clone()],
            false,
        )
        .unwrap_err();
    assert_conflict(
        &error,
        "stop old participants and upgrade to schema seven before publishing a next plan",
    );
    assert_eq!(coordinator.state().unwrap(), before);
    assert!(
        coordinator
            .replace_next_plan(
                "integrator",
                "generation-1",
                &|| now,
                0,
                vec![
                    entry.clone(),
                    planned(&ticket, &source, "worker-b", "plan-two")
                ],
                true
            )
            .is_err()
    );
    assert_eq!(
        coordinator
            .replace_next_plan(
                "integrator",
                "generation-1",
                &|| now,
                0,
                vec![entry.clone()],
                true
            )
            .unwrap(),
        1
    );
    let before = coordinator.state().unwrap();
    assert_eq!(before.version, 7);
    let mut stale_worker = entry;
    stale_worker.generation = "replaced-worker".into();
    let error = coordinator
        .replace_next_plan(
            "integrator",
            "generation-1",
            &|| now,
            0,
            vec![stale_worker.clone()],
            false,
        )
        .unwrap_err();
    assert_conflict(&error, "plan revision conflict: current 1 expected 0");
    let error = coordinator
        .replace_next_plan(
            "integrator",
            "generation-1",
            &|| now,
            1,
            vec![stale_worker],
            false,
        )
        .unwrap_err();
    assert_conflict(
        &error,
        "planned worker generation is unknown or replaced: worker-a",
    );
    assert_eq!(coordinator.state().unwrap(), before);
    let snapshot = coordinator.snapshot(now).unwrap();
    assert!(
        snapshot.planned[0].reasons.is_empty(),
        "{:?}",
        snapshot.planned[0].reasons
    );
    assert_eq!(store.read_ticket(&ticket.id).unwrap().claimed_by, None);
    assert_eq!(coordinator.next_plan_events(0).unwrap().len(), 1);
    let mut assignment = tests::assignment("manual", "worker-b", &ticket.id.to_string());
    assignment.ticket.connection_id = source.clone();
    assignment.slug = ticket.slug.clone();
    coordinator
        .assign("integrator", "generation-1", now, assignment)
        .unwrap();
    let state = coordinator.state().unwrap();
    assert!(state.next_plan.is_empty());
    assert_eq!(state.plan_revision, 2);
    assert_eq!(state.plan_events[1].kind, PlanEventKind::Assigned);
    assert_eq!(store.read_ticket(&ticket.id).unwrap().claimed_by, None);
    assert_eq!(coordinator.next_plan_events(1).unwrap().len(), 1);
}

#[test]
fn hs2_xcmavt_restart_replacement_and_dispatch_preserve_exact_plan() {
    let (root, coordinator) = tests::fixture();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let at = Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(now).unwrap());
    let store = FsStore::open(&coordinator.source).unwrap();
    let source = git_connection_id(&store);
    let ticket = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at,
        NewTicket {
            title: "Synthetic dispatch".into(),
            up_next: true,
            ..NewTicket::default()
        },
    )
    .unwrap();
    tests::register(
        &coordinator,
        Role::Integrator,
        "integrator",
        "generation-1",
        now,
    );
    tests::register(&coordinator, Role::Worker, "worker", "generation-1", now);
    let entry = planned(&ticket, &source, "worker", "planned-op");
    coordinator
        .replace_next_plan("integrator", "generation-1", &|| now, 0, vec![entry], true)
        .unwrap();
    let reopened = Coordinator::open_with_registry_home(
        &root.path().join("project"),
        &coordinator.source,
        root.path().join("home"),
    )
    .unwrap();
    let before = reopened.state().unwrap();
    assert_eq!(before.next_plan.len(), 1);
    // HS2-F95Q28: check the typed producer before transport mapping.
    for (revision, operation) in [(0, "planned-op"), (1, "unknown-op")] {
        let error = reopened
            .dispatch_next_plan_probed(
                "integrator",
                "generation-1",
                &|| time::OffsetDateTime::from_unix_timestamp(now).unwrap(),
                revision,
                operation,
                tests::SHA,
                None,
            )
            .unwrap_err();
        assert_conflict(
            &error,
            "plan revision conflict or unknown planned operation",
        );
        assert_eq!(reopened.state().unwrap(), before);
    }
    let assigned = reopened
        .dispatch_next_plan(
            "integrator",
            "generation-1",
            &|| time::OffsetDateTime::from_unix_timestamp(now).unwrap(),
            1,
            "planned-op",
            tests::SHA,
        )
        .unwrap();
    assert_eq!(assigned.id, "planned-op");
    assert_eq!(reopened.state().unwrap().plan_revision, 2);
    assert!(reopened.state().unwrap().next_plan.is_empty());
    assert_eq!(
        reopened
            .dispatch_next_plan(
                "integrator",
                "generation-1",
                &|| time::OffsetDateTime::from_unix_timestamp(now).unwrap(),
                1,
                "planned-op",
                tests::SHA
            )
            .unwrap()
            .id,
        "planned-op"
    );
    assert_eq!(store.read_ticket(&ticket.id).unwrap().claimed_by, None);
}

#[test]
fn hs2_xcmavt_disconnected_and_replaced_worker_retain_blocked_intent() {
    let (_root, coordinator) = tests::fixture();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let at = Timestamp::from_datetime(time::OffsetDateTime::from_unix_timestamp(now).unwrap());
    let store = FsStore::open(&coordinator.source).unwrap();
    let source = git_connection_id(&store);
    let ticket = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at,
        NewTicket {
            title: "Synthetic retained plan".into(),
            up_next: true,
            ..NewTicket::default()
        },
    )
    .unwrap();
    tests::register(
        &coordinator,
        Role::Integrator,
        "integrator",
        "generation-1",
        now,
    );
    tests::register(&coordinator, Role::Worker, "worker", "generation-1", now);
    coordinator
        .replace_next_plan(
            "integrator",
            "generation-1",
            &|| now,
            0,
            vec![planned(&ticket, &source, "worker", "retained-op")],
            true,
        )
        .unwrap();
    let mut reprioritized = store.read_ticket(&ticket.id).unwrap();
    reprioritized.priority = hotsheet_model::Priority::High;
    store.write_ticket(&reprioritized).unwrap();
    assert!(
        coordinator.snapshot(now).unwrap().planned[0]
            .reasons
            .contains(&"priority_changed".to_string())
    );
    assert!(
        coordinator
            .dispatch_next_plan(
                "integrator",
                "generation-1",
                &|| time::OffsetDateTime::from_unix_timestamp(now).unwrap(),
                1,
                "retained-op",
                tests::SHA
            )
            .is_err()
    );
    let disconnected = coordinator.snapshot(now + 121).unwrap();
    assert!(
        disconnected.planned[0]
            .reasons
            .contains(&"worker_disconnected".to_string())
    );
    tests::register(
        &coordinator,
        Role::Worker,
        "worker",
        "generation-2",
        now + 121,
    );
    let replaced = coordinator.snapshot(now + 121).unwrap();
    assert!(
        replaced.planned[0]
            .reasons
            .contains(&"worker_replaced".to_string())
    );
    assert_eq!(
        coordinator.state().unwrap().next_plan[0].operation,
        "retained-op"
    );
    assert_eq!(coordinator.state().unwrap().plan_revision, 1);
}

#[test]
fn hs2_t5e0xx_plan_rechecks_focus_and_names_outside_prerequisite() {
    let (_root, c) = tests::fixture();
    let now = time::OffsetDateTime::now_utc();
    let at = Timestamp::from_datetime(now);
    let store = FsStore::open(&c.source).unwrap();
    let registry = hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(&c.project);
    let beta = registry.create("Beta", None, None).unwrap();
    let future = registry.create("Future", None, None).unwrap();
    let settings = hotsheet_ticketing::Settings::for_project(&c.project);
    let select = |ids: &[&str]| {
        settings
            .set(
                hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING,
                serde_json::json!(ids),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap()
    };
    let mut dependency = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at.clone(),
        NewTicket {
            title: "Dependency".into(),
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap();
    dependency.milestone = Some(future.id.clone());
    store.write_ticket(&dependency).unwrap();
    let mut task = ops::create(
        &store,
        Ulid::new(),
        "HS",
        at,
        NewTicket {
            title: "Beta task".into(),
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap();
    task.milestone = Some(beta.id.clone());
    task.blocked_by.push(dependency.id);
    store.write_ticket(&task).unwrap();
    tests::register(
        &c,
        Role::Integrator,
        "i",
        "generation-1",
        now.unix_timestamp(),
    );
    tests::register(&c, Role::Worker, "w", "generation-1", now.unix_timestamp());
    let entry = planned(&task, &git_connection_id(&store), "w", "op");
    c.replace_next_plan(
        "i",
        "generation-1",
        &|| now.unix_timestamp(),
        0,
        vec![entry],
        true,
    )
    .unwrap();
    select(&[&beta.id]);
    let snapshot = c.snapshot(now.unix_timestamp()).unwrap();
    assert!(
        snapshot.planned[0]
            .reasons
            .contains(&"dependency_outside_focused_milestones".into())
    );
    dependency.status = hotsheet_model::Status::Completed;
    store.write_ticket(&dependency).unwrap();
    assert!(
        !c.snapshot(now.unix_timestamp()).unwrap().planned[0]
            .reasons
            .contains(&"dependency_outside_focused_milestones".into())
    );
    select(&[&future.id]);
    assert!(
        c.snapshot(now.unix_timestamp()).unwrap().planned[0]
            .reasons
            .contains(&"outside_focused_milestones".into())
    );
    let error = c
        .dispatch_next_plan("i", "generation-1", &|| now, 1, "op", tests::SHA)
        .unwrap_err();
    assert!(
        error.to_string().contains("outside focused milestones"),
        "{error}"
    );
    assert!(c.state().unwrap().assignments.is_empty());
}
