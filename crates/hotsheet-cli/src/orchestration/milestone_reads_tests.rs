//! HS2-2CR7H3: the hosted milestone answer, from a registry and member tickets built in
//! memory. Synthetic titles and ids only.

use hotsheet_model::{CloseReason, Status, Ticket, Ulid};
use hotsheet_ticketing::milestone_project::ProjectMembers;
use hotsheet_ticketing::milestones::{CloseReason as MilestoneClose, MilestoneRegistry};

use super::*;

struct Project {
    _dir: tempfile::TempDir,
    registry: MilestoneRegistry,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let registry = MilestoneRegistry::for_checkout(&dir.path().join("checkout"));
        Self {
            _dir: dir,
            registry,
        }
    }
}

fn ticket(n: u128, milestone: &str, status: Status, close: Option<CloseReason>) -> Ticket {
    Ticket {
        id: Ulid::from(n),
        slug: format!("API-{n}"),
        title: format!("Ticket {n}"),
        status,
        close_reason: close,
        milestone: Some(milestone.into()),
        ..Ticket::default()
    }
}

#[test]
fn hs2_2cr7h3_hosted_milestone_is_an_authenticated_project_read() {
    let path = "/checkouts/owner/target-milestones?milestone=Synthetic%20release";
    assert!(super::super::is_path(path));
    assert!(!super::super::is_machine_path(path));
}

#[test]
fn hs2_2cr7h3_hosted_answer_lists_the_members_the_roll_up_counts() {
    let project = Project::new();
    let created = project
        .registry
        .create("Toolchain 2.0", None, Some("2026-12-04"))
        .unwrap();
    let other = project.registry.create("Later", None, None).unwrap();
    let mut members = ProjectMembers::default();
    members.add_tickets(
        "tickets",
        &[
            ticket(3, &created.id, Status::Completed, None),
            ticket(1, &created.id, Status::Started, None),
            // Dropped tickets are not members.
            ticket(
                4,
                &created.id,
                Status::Completed,
                Some(CloseReason::NotPlanned),
            ),
            ticket(5, &created.id, Status::Deleted, None),
            ticket(6, &other.id, Status::Started, None),
        ],
    );
    members.add_tickets(
        "second",
        &[ticket(2, &created.id, Status::NotStarted, None)],
    );
    members.unavailable.push("third".into());

    // By title, any case and spacing, and by id: the same answer.
    let by_title = hosted_answer(&project.registry, &members, "  toolchain  2.0 ").unwrap();
    let by_id = hosted_answer(&project.registry, &members, &created.id).unwrap();
    assert_eq!(by_title, by_id);
    assert_eq!(by_id.milestone_id, created.id);
    assert!(by_id.named);
    assert_eq!(
        (
            by_id.state.as_str(),
            by_id.title.as_deref(),
            by_id.due_on.as_deref()
        ),
        ("open", Some("Toolchain 2.0"), Some("2026-12-04"))
    );
    let native = |n: u128| Ulid::from(n).to_string();
    let listed: Vec<(String, String, String, Option<String>)> = by_id
        .members
        .iter()
        .map(|member| {
            (
                member.connection_id.clone(),
                member.native_id.clone(),
                member.status.clone(),
                member.slug.clone(),
            )
        })
        .collect();
    let row = |source: &str, n: u128, status: &str| {
        (
            source.to_string(),
            native(n),
            status.to_string(),
            Some(format!("API-{n}")),
        )
    };
    assert_eq!(
        listed,
        vec![
            row("second", 2, "not_started"),
            row("tickets", 1, "started"),
            row("tickets", 3, "completed"),
        ]
    );
    assert_eq!(by_id.member_count, 3);
    assert_eq!(by_id.unavailable, vec!["third".to_string()]);
    // The observation a plan stores from it.
    let (observed_id, seen) = by_id.clone().into_observation(42).unwrap();
    assert_eq!(observed_id, by_id.milestone_id);
    assert_eq!((seen.at_ms, seen.member_count), (42, 3));
    assert_eq!(seen.members, by_id.members);

    // Closed as completed, then reopened.
    project
        .registry
        .close(&created.id, MilestoneClose::Completed)
        .unwrap();
    let closed = hosted_answer(&project.registry, &members, &created.id).unwrap();
    assert_eq!(
        (closed.state.as_str(), closed.closed_reason.as_deref()),
        ("closed", Some("completed"))
    );
    project.registry.reopen(&created.id).unwrap();
    let reopened = hosted_answer(&project.registry, &members, &created.id).unwrap();
    assert_eq!(
        (reopened.state.as_str(), reopened.closed_reason),
        ("open", None)
    );
}

#[test]
fn hs2_2cr7h3_hosted_answer_reports_unknown_conflicted_and_refused_names() {
    let project = Project::new();
    let named = project.registry.create("Alpha", None, None).unwrap();
    let mut members = ProjectMembers::default();
    members.add_tickets("tickets", &[ticket(1, "7K3M9P2QXA", Status::Started, None)]);
    // An id only tickets name: unknown, with its members, and no title.
    let unknown = hosted_answer(&project.registry, &members, "7K3M9P2QXA").unwrap();
    assert_eq!(
        (
            unknown.named,
            unknown.state.as_str(),
            unknown.title,
            unknown.member_count
        ),
        (false, "unknown", None, 1)
    );
    // An id nothing names (a deleted milestone): unknown and empty, never an error.
    let gone = hosted_answer(&project.registry, &members, "7K3M9P2QXB").unwrap();
    assert_eq!((gone.state.as_str(), gone.member_count), ("unknown", 0));
    // A title nothing names is not found.
    assert!(matches!(
        hosted_answer(&project.registry, &members, "Beta"),
        Err(OrchestrationError::TargetOperation(TargetOpError::NotFound))
    ));
    // A conflicted registry file reads as conflicted.
    let file = project.registry.dir().join(format!("{}.json", named.id));
    std::fs::write(&file, "<<<<<<< ours\n{}\n=======\n{}\n>>>>>>> theirs\n").unwrap();
    let conflicted = hosted_answer(&project.registry, &members, &named.id).unwrap();
    assert_eq!(conflicted.state, "conflicted");
}

/// At most 256 members are listed; the count says how many there are.
#[test]
fn hs2_2cr7h3_hosted_answer_lists_at_most_256_members() {
    let project = Project::new();
    let created = project.registry.create("Big", None, None).unwrap();
    let mut members = ProjectMembers::default();
    let tickets: Vec<Ticket> = (1..=300)
        .map(|n| ticket(n, &created.id, Status::Started, None))
        .collect();
    members.add_tickets("tickets", &tickets);
    let answer = hosted_answer(&project.registry, &members, &created.id).unwrap();
    assert_eq!(answer.member_count, 300);
    assert_eq!(answer.members.len(), MAX_MILESTONE_MEMBERS);
    let (_, seen) = answer.into_observation(1).unwrap();
    assert_eq!(seen.member_count, 300);
    assert_eq!(seen.members.len(), MAX_MILESTONE_MEMBERS);
}

#[test]
fn hs2_2cr7h3_peer_read_refuses_incomplete_or_duplicate_members() {
    let project = Project::new();
    let created = project
        .registry
        .create("Synthetic release", None, None)
        .unwrap();
    let mut members = ProjectMembers::default();
    members.add_tickets(
        "tickets",
        &[ticket(1, &created.id, Status::Completed, None)],
    );
    let valid = hosted_answer(&project.registry, &members, &created.id).unwrap();
    for (count, members) in [
        (1, vec![]),
        (2, valid.members.clone()),
        (257, valid.members.clone()),
        (2, [valid.members.clone(), valid.members.clone()].concat()),
    ] {
        let response = HostedMilestone {
            member_count: count,
            members,
            ..valid.clone()
        };
        assert!(matches!(
            response.into_observation(1),
            Err(OrchestrationError::Observation(
                TargetFailure::InvalidResponse
            ))
        ));
    }
}

#[test]
fn hs2_vpd0zv_member_tags_come_from_the_exact_current_ticket() {
    let member = MilestoneMemberSeen {
        connection_id: "source-a".into(),
        native_id: "T-1".into(),
        status: "started".into(),
        slug: None,
    };
    let mut payload = serde_json::json!({
        "connection_id": "source-a",
        "native_id": "T-1",
        "qualified_id": "source-a:T-1",
        "milestone": "7K3M9P2QXA",
        "status": "started",
        "tags": []
    });
    let read =
        |payload: &Value| member_authority(payload, &member, "7K3M9P2QXA", "speculate:never", 42);
    assert_eq!(read(&payload).unwrap().opted_out, Some(false));
    payload["tags"] = serde_json::json!(["work", " Speculate:Never "]);
    let observed = read(&payload).unwrap();
    assert_eq!(observed.opted_out, Some(true));
    assert_eq!(observed.at_ms, 42);

    for (field, wrong) in [
        ("connection_id", serde_json::json!("source-b")),
        ("native_id", serde_json::json!("T-2")),
        ("qualified_id", serde_json::json!("source-b:T-1")),
        ("milestone", serde_json::json!("7K3M9P2QXB")),
        ("status", serde_json::json!("completed")),
        ("tags", serde_json::json!(["work", false])),
        (
            "pending_operation_ids",
            serde_json::json!(["write-in-flight"]),
        ),
    ] {
        let mut wrong_payload = payload.clone();
        wrong_payload[field] = wrong;
        assert!(matches!(
            read(&wrong_payload),
            Err(OrchestrationError::Observation(
                TargetFailure::InvalidResponse
            ))
        ));
    }
    payload.as_object_mut().unwrap().remove("tags");
    assert!(matches!(
        read(&payload),
        Err(OrchestrationError::Observation(
            TargetFailure::InvalidResponse
        ))
    ));

    let unknown = MilestoneMemberSeen {
        status: "unrecognized".into(),
        ..member
    };
    payload["status"] = serde_json::json!("unrecognized");
    payload["tags"] = serde_json::json!([]);
    assert!(matches!(
        member_authority(&payload, &unknown, "7K3M9P2QXA", "speculate:never", 42),
        Err(OrchestrationError::Observation(
            TargetFailure::InvalidResponse
        ))
    ));
}
