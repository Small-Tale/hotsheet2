//! Ticket eligibility shared by direct assignment and plan dispatch (HS2-DFGCY5).

use anyhow::{Result, ensure};
use hotsheet_model::{Ticket, Timestamp};
use hotsheet_ticketing::ops;
use time::OffsetDateTime;

use super::NextPlanEntry;

/// Check a fresh ticket and claims under the reservation transaction. A provisional
/// caller checks dependency readiness separately through the project's gate policy.
pub(super) fn check(
    ticket: &Ticket,
    tickets: &[Ticket],
    worker: &str,
    now: OffsetDateTime,
    planned: Option<&NextPlanEntry>,
    confirmed_only: bool,
) -> Result<()> {
    let at = Timestamp::from_datetime(now);
    ensure!(
        !tickets
            .iter()
            .any(|t| t.claimed_by.as_deref() == Some(worker) && !ops::claim_available(t, &at)),
        "worker already holds a live ticket claim; finish or release it before another assignment"
    );
    ensure!(
        ticket.up_next
            && ops::auto_selectable(ticket)
            && ticket
                .blocked_reason
                .as_ref()
                .is_none_or(|reason| reason.trim().is_empty())
            && ops::claim_available(ticket, &at),
        "ticket is not eligible for a new assignment; inspect status, blockers and live claim"
    );
    if let Some(planned) = planned {
        ensure!(
            planned
                .priority_at_plan
                .is_none_or(|priority| priority == ticket.priority),
            "ticket priority changed; replace the next plan before dispatch"
        );
        ensure!(
            ticket.slug == planned.slug,
            "ticket slug changed; replace the next plan before dispatch"
        );
    }
    if confirmed_only {
        dependencies_closed(ticket, tickets)?;
    }
    Ok(())
}

/// Missing dependencies are unknown, not satisfied. Name every blocker.
fn dependencies_closed(ticket: &Ticket, tickets: &[Ticket]) -> Result<()> {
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
    ensure!(
        pending.is_empty(),
        "ticket {} depends on {}; close them or remove the dependency before assigning it",
        ticket.slug,
        pending.join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::Status;
    use time::Duration;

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
