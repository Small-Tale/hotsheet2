//! Ticket eligibility shared by direct assignment and plan dispatch (HS2-DFGCY5).

use hotsheet_model::{Ticket, Timestamp};
use hotsheet_ticketing::ops;
use time::OffsetDateTime;

use super::{CoordinationError, NextPlanEntry};

/// Check a fresh ticket and claims under the reservation transaction. A provisional
/// caller checks dependency readiness separately through the project's gate policy.
pub(super) fn check(
    ticket: &Ticket,
    tickets: &[Ticket],
    worker: &str,
    now: OffsetDateTime,
    planned: Option<&NextPlanEntry>,
    confirmed_only: bool,
) -> Result<(), CoordinationError> {
    let at = Timestamp::from_datetime(now);
    if tickets
        .iter()
        .any(|t| t.claimed_by.as_deref() == Some(worker) && !ops::claim_available(t, &at))
    {
        return Err(CoordinationError::Conflict(
            "worker already holds a live ticket claim; finish or release it before another assignment"
                .into(),
        ));
    }
    if !ticket.up_next
        || !ops::auto_selectable(ticket)
        || ticket
            .blocked_reason
            .as_ref()
            .is_some_and(|reason| !reason.trim().is_empty())
        || !ops::claim_available(ticket, &at)
    {
        return Err(CoordinationError::Conflict(
            "ticket is not eligible for a new assignment; inspect status, blockers and live claim"
                .into(),
        ));
    }
    if let Some(planned) = planned {
        if planned
            .priority_at_plan
            .is_some_and(|priority| priority != ticket.priority)
        {
            return Err(CoordinationError::Conflict(
                "ticket priority changed; replace the next plan before dispatch".into(),
            ));
        }
        if ticket.slug != planned.slug {
            return Err(CoordinationError::Conflict(
                "ticket slug changed; replace the next plan before dispatch".into(),
            ));
        }
    }
    if confirmed_only {
        dependencies_closed(ticket, tickets)?;
    }
    Ok(())
}

/// Missing dependencies are unknown, not satisfied. Name every blocker.
fn dependencies_closed(ticket: &Ticket, tickets: &[Ticket]) -> Result<(), CoordinationError> {
    let pending: Vec<_> = ticket
        .blocked_by
        .iter()
        .filter_map(
            |dependency| match tickets.iter().find(|t| t.id == *dependency) {
                Some(t) if !ops::is_open(t) => None,
                Some(t) => {
                    let status = serde_json::to_value(t.status).unwrap_or_default();
                    Some(format!(
                        "{} ({}, {})",
                        t.slug,
                        t.id,
                        status.as_str().unwrap_or("open")
                    ))
                }
                None => Some(format!("{dependency} (not in this source)")),
            },
        )
        .collect();
    if !pending.is_empty() {
        return Err(CoordinationError::Conflict(format!(
            "ticket {} depends on {}; close them or remove the dependency before assigning it",
            ticket.slug,
            pending.join(", ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{Priority, Status, Ulid};
    use hotsheet_ticketing::TicketRef;
    use time::Duration;

    #[test]
    fn hs2_ajk66h_assignment_eligibility_preserves_typed_conflict_precedence() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let mut ticket = Ticket {
            id: Ulid::from(1u128),
            slug: "HS2-WORK".into(),
            blocked_by: [2u128, 3, 4].map(Ulid::from).to_vec(),
            ..Ticket::default()
        };
        let mut tickets = [
            Ticket {
                id: Ulid::from(2u128),
                slug: "HS2-OPEN".into(),
                status: Status::Started,
                claimed_by: Some("worker".into()),
                claim_lease_expires_at: Some(Timestamp::from_datetime(now + Duration::seconds(1))),
                ..Ticket::default()
            },
            Ticket {
                id: Ulid::from(4u128),
                slug: "HS2-DONE".into(),
                status: Status::Completed,
                ..Ticket::default()
            },
        ];
        let mut planned = NextPlanEntry {
            operation: "assignment".into(),
            worker: "worker".into(),
            generation: "generation".into(),
            ticket: TicketRef {
                connection_id: "source".into(),
                native_id: ticket.id.to_string(),
            },
            slug: "HS2-OLD".into(),
            priority_at_plan: Some(Priority::High),
            updated_at_plan: None,
            scope: Vec::new(),
        };
        let verify_conflict =
            |ticket: &Ticket, tickets: &[Ticket], planned: &NextPlanEntry, expected: &str| {
                let error = check(ticket, tickets, "worker", now, Some(planned), true).unwrap_err();
                assert!(matches!(&error, CoordinationError::Conflict(_)));
                assert_eq!(error.code(), "conflict");
                assert_eq!(error.status(), 409);
                assert_eq!(error.to_string(), expected);
            };
        verify_conflict(
            &ticket,
            &tickets,
            &planned,
            "worker already holds a live ticket claim; finish or release it before another assignment",
        );
        tickets[0].claimed_by = None;
        verify_conflict(
            &ticket,
            &tickets,
            &planned,
            "ticket is not eligible for a new assignment; inspect status, blockers and live claim",
        );
        ticket.up_next = true;
        verify_conflict(
            &ticket,
            &tickets,
            &planned,
            "ticket priority changed; replace the next plan before dispatch",
        );
        planned.priority_at_plan = Some(ticket.priority);
        verify_conflict(
            &ticket,
            &tickets,
            &planned,
            "ticket slug changed; replace the next plan before dispatch",
        );
        planned.slug.clone_from(&ticket.slug);
        verify_conflict(
            &ticket,
            &tickets,
            &planned,
            &format!(
                "ticket HS2-WORK depends on HS2-OPEN ({}, started), {} (not in this source); close them or remove the dependency before assigning it",
                tickets[0].id, ticket.blocked_by[1],
            ),
        );
        assert!(check(&ticket, &tickets, "worker", now, Some(&planned), false).is_ok());
        ticket.blocked_by = vec![tickets[1].id];
        assert!(check(&ticket, &tickets, "worker", now, Some(&planned), true).is_ok());
    }

    #[test]
    fn hs2_35r7m3_assignment_eligibility_checks_full_claim_precision() {
        let expiry = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap()
            + Duration::milliseconds(200);
        let mut ticket = Ticket {
            up_next: true,
            claimed_by: Some("worker".into()),
            claim_lease_expires_at: Some(Timestamp::from_datetime(expiry)),
            ..Ticket::default()
        };
        for (now, live) in [
            (expiry - Duration::nanoseconds(1), true),
            (expiry, false),
            (expiry + Duration::nanoseconds(1), false),
        ] {
            for worker in ["worker", "different"] {
                assert_eq!(
                    check(
                        &ticket,
                        std::slice::from_ref(&ticket),
                        worker,
                        now,
                        None,
                        true
                    )
                    .is_ok(),
                    !live
                );
            }
        }
        for expiry in [None, Some(Timestamp::new("invalid"))] {
            ticket.claim_lease_expires_at = expiry;
            assert!(
                check(
                    &ticket,
                    std::slice::from_ref(&ticket),
                    "worker",
                    OffsetDateTime::UNIX_EPOCH,
                    None,
                    true
                )
                .is_ok()
            );
        }
        ticket.up_next = false;
        assert!(check(&ticket, &[], "next", expiry, None, true).is_err());
        ticket.up_next = true;
        ticket.status = Status::Completed;
        assert!(check(&ticket, &[], "next", expiry, None, true).is_err());
        ticket.status = Status::Started;
        ticket.blocked_reason = Some("synthetic blocker".into());
        assert!(check(&ticket, &[], "next", expiry, None, true).is_err());
        ticket.blocked_reason = Some(" ".into());
        assert!(check(&ticket, &[], "next", expiry, None, true).is_ok());
    }
}
