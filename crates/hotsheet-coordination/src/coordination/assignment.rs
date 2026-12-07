//! Direct assignment of an exact ticket under the coordinator's reservation locks.

use hotsheet_model::{NoteKind, Ticket, Ulid};
use hotsheet_ticketing::provisional::SpeculationPolicy;
use hotsheet_ticketing::{FsStore, Settings, TicketRef, git_connection_id};
use serde::Deserialize;
use time::OffsetDateTime;

use super::eligibility;
use super::{
    Assignment, CoordinationError, Coordinator, Phase, ReservationCheck, ReservationRecord,
    ReturnRoute,
};

pub struct DirectAssignment {
    pub operation: String,
    pub worker: String,
    pub worker_generation: String,
    pub ticket: TicketRef,
    pub slug: String,
    pub base: String,
    /// Alternate route and its addressing evidence on the ticket itself.
    pub route_override: Option<(ReturnRoute, String)>,
    pub scope: Vec<String>,
}

impl Coordinator {
    /// Reserve a direct assignment using fresh local ticket data. An exact replay
    /// acknowledges the existing reservation and can repair its speculation record.
    pub fn assign_ticket(
        &self,
        authority: &str,
        generation: &str,
        request: DirectAssignment,
    ) -> Result<Assignment, CoordinationError> {
        let state = self.state()?;
        if !self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            return Err(CoordinationError::Conflict(
                "provider dispatch verification is unsupported for this selected source (HS2-3ETJ26)".into(),
            ));
        }
        let store = FsStore::open_without_maintenance(&self.source)?;
        if request.ticket.connection_id != git_connection_id(&store) {
            let source = self.unsupported_source(&request.ticket.connection_id)?;
            return Err(CoordinationError::Conflict(format!(
                "provider dispatch verification is unsupported for this connection (HS2-3ETJ26); {source}"
            )));
        }
        let ticket_id = request
            .ticket
            .native_id
            .parse::<Ulid>()
            .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
        let speculation = SpeculationPolicy::read(&Settings::for_project(&self.project))?;
        let probe = speculation
            .enabled
            .then(|| self.speculation_probe(&speculation));
        let default_route = &state
            .integrator
            .as_ref()
            .ok_or_else(|| CoordinationError::Conflict("register integrator first".into()))?
            .return_route;
        // A retry without an override keeps the original route across integrator
        // registration changes (HS2-HM9FRV).
        let return_route = request
            .route_override
            .as_ref()
            .map(|(route, _)| route)
            .unwrap_or_else(|| {
                state
                    .assignments
                    .get(&request.operation)
                    .map_or(default_route, |assignment| &assignment.return_route)
            })
            .clone();
        let reserved = std::cell::RefCell::new(None);
        let check: ReservationCheck<'_> = Box::new(|current, replayed| {
            let ticket = store.read_ticket(&ticket_id)?;
            if replayed.is_none() || probe.is_some() {
                let tickets = store.list_tickets()?;
                if replayed.is_none() {
                    let stacked = eligibility::stacked_prerequisites(
                        current,
                        &self.project,
                        &ticket,
                        &request.ticket.connection_id,
                        &request.base,
                    );
                    eligibility::check(
                        &ticket,
                        &tickets,
                        &request.worker,
                        OffsetDateTime::now_utc(),
                        None,
                        probe.is_none(),
                        &stacked,
                    )?;
                }
                if let Some(probe) = &probe {
                    let result = self.speculation_reservation(
                        &speculation,
                        probe,
                        &ticket,
                        &tickets,
                        &request.base,
                    );
                    // A replay can repair an interrupted ledger write but does not
                    // refuse the durable assignment when readiness has changed.
                    *reserved.borrow_mut() = if replayed.is_some() {
                        result.ok().flatten()
                    } else {
                        result?
                    };
                }
            }
            if let Some((route, note_id)) = &request.route_override {
                verify_addressed_route(
                    &ticket,
                    note_id,
                    &request,
                    route,
                    replayed.is_none().then_some(authority),
                )?;
            }
            Ok(())
        });
        let clock = || OffsetDateTime::now_utc().unix_timestamp();
        let record: ReservationRecord<'_> = Box::new(|coordinator, state, assigned| {
            if let Some(reservation) = reserved.borrow().as_ref() {
                coordinator.record_reserved(
                    state,
                    assigned,
                    reservation,
                    speculation.integration,
                    clock(),
                )?;
            }
            Ok(())
        });
        let assigned = self.assign_recorded(
            authority,
            generation,
            &clock,
            Assignment {
                id: request.operation.clone(),
                worker: request.worker.clone(),
                generation: request.worker_generation.clone(),
                ticket: request.ticket.clone(),
                slug: request.slug.clone(),
                base: request.base.clone(),
                phase: Phase::Offered,
                commit: None,
                handoff: None,
                return_route,
                recovery_note: None,
                suspension: None,
                suspension_history: Vec::new(),
                scope: request.scope.clone(),
                transitions: Vec::new(),
                retirement_note: None,
                worktree: None,
            },
            check,
            record,
        )?;
        if let Some(reservation) = reserved.into_inner() {
            self.speculation_watch_reserved(
                &speculation,
                &assigned.ticket.connection_id,
                &reservation.gates,
            );
        }
        Ok(assigned)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddressedRouteEvidence {
    operation: String,
    worker: String,
    generation: String,
    route: String,
}

fn verify_addressed_route(
    ticket: &Ticket,
    note_id: &str,
    request: &DirectAssignment,
    route: &ReturnRoute,
    author: Option<&str>,
) -> Result<(), CoordinationError> {
    let id = Ulid::from_string(note_id)
        .map_err(|error| CoordinationError::Conflict(error.to_string()))?;
    let note = ticket
        .notes
        .iter()
        .find(|note| note.id == id)
        .ok_or_else(|| {
            CoordinationError::Conflict(
                "route evidence note is absent from this exact ticket".into(),
            )
        })?;
    if note.kind != NoteKind::Regular {
        return Err(CoordinationError::Conflict(
            "route evidence must be a regular note".into(),
        ));
    }
    if author.is_some_and(|author| {
        note.actor.as_ref().and_then(|actor| actor.id.as_deref()) != Some(author)
    }) {
        return Err(CoordinationError::Conflict(
            "route evidence must be a regular note authored by the exact active assignment authority".into(),
        ));
    }
    let body = note
        .text
        .strip_prefix("## Assignment return route\n")
        .ok_or_else(|| {
            CoordinationError::Conflict("route evidence must start with the exact heading".into())
        })?;
    let evidence: AddressedRouteEvidence = serde_json::from_str(body.trim())?;
    let addressed_route: ReturnRoute = evidence
        .route
        .parse()
        .map_err(CoordinationError::Conflict)?;
    if evidence.operation != request.operation
        || evidence.worker != request.worker
        || evidence.generation != request.worker_generation
        || addressed_route != *route
    {
        return Err(CoordinationError::Conflict(
            "route evidence must address this exact operation, worker, generation and route".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{Note, Timestamp};

    #[test]
    fn hs2_r745nb_direct_assignment_checks_source_then_identity_then_integrator() {
        let (_root, coordinator) = super::super::tests::fixture();
        let store = FsStore::open_without_maintenance(&coordinator.source).unwrap();
        let path = coordinator.directory.join("state.json");
        let before = std::fs::read(&path).unwrap();
        let request = |connection_id: String, native_id: String| DirectAssignment {
            operation: "op".into(),
            worker: "worker".into(),
            worker_generation: "worker-1".into(),
            ticket: TicketRef {
                connection_id,
                native_id,
            },
            slug: "HS-1".into(),
            base: "a".repeat(40),
            route_override: None,
            scope: Vec::new(),
        };
        let foreign = "synthetic-foreign-source";
        let source = coordinator.unsupported_source(foreign).unwrap();
        let invalid = "invalid-id";
        let bad_id = invalid.parse::<Ulid>().unwrap_err();
        let connection = git_connection_id(&store);
        for (request, expected) in [
            (
                request(foreign.into(), invalid.into()),
                format!(
                    "provider dispatch verification is unsupported for this connection (HS2-3ETJ26); {source}"
                ),
            ),
            (
                request(connection.clone(), invalid.into()),
                bad_id.to_string(),
            ),
            (
                request(connection, Ulid::new().to_string()),
                "register integrator first".into(),
            ),
        ] {
            let refusal = coordinator
                .assign_ticket("integrator", "i-1", request)
                .unwrap_err();
            assert_eq!((refusal.code(), refusal.status()), ("conflict", 409));
            assert_eq!(refusal.to_string(), expected);
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn hs2_r745nb_addressed_route_keeps_proof_and_json_classifications() {
        let timestamp = Timestamp::new("2026-01-01T00:00:00Z");
        let mut ticket = Ticket::new(
            Ulid::new(),
            "HS-1",
            "Synthetic route",
            "task",
            timestamp.clone(),
            timestamp.clone(),
        );
        let route = ReturnRoute::HumanRelay;
        let note_id = Ulid::new();
        let note_selector = note_id.to_string();
        let request = DirectAssignment {
            operation: "op".into(),
            worker: "worker".into(),
            worker_generation: "worker-1".into(),
            ticket: TicketRef {
                connection_id: "synthetic-store".into(),
                native_id: ticket.id.to_string(),
            },
            slug: ticket.slug.clone(),
            base: "a".repeat(40),
            route_override: Some((route.clone(), note_selector.clone())),
            scope: Vec::new(),
        };
        let missing =
            verify_addressed_route(&ticket, &note_selector, &request, &route, None).unwrap_err();
        assert_eq!((missing.code(), missing.status()), ("conflict", 409));
        assert_eq!(
            missing.to_string(),
            "route evidence note is absent from this exact ticket"
        );

        ticket.notes.push(Note {
            id: note_id,
            kind: NoteKind::Regular,
            kind_explicit: true,
            created_at: timestamp.clone(),
            edited_at: timestamp,
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "## Assignment return route\n{".into(),
        });
        let corrupt =
            verify_addressed_route(&ticket, &note_selector, &request, &route, None).unwrap_err();
        let diagnostic = serde_json::from_str::<AddressedRouteEvidence>("{")
            .err()
            .unwrap()
            .to_string();
        assert_eq!((corrupt.code(), corrupt.status()), ("corrupt", 500));
        assert_eq!(corrupt.to_string(), diagnostic);

        ticket.notes[0].text = concat!(
            "## Assignment return route\n",
            r#"{"operation":"op","worker":"worker","generation":"worker-1","route":"human"}"#
        )
        .into();
        let unauthored = verify_addressed_route(
            &ticket,
            &note_selector,
            &request,
            &route,
            Some("integrator"),
        )
        .unwrap_err();
        assert_eq!((unauthored.code(), unauthored.status()), ("conflict", 409));
        assert_eq!(
            unauthored.to_string(),
            "route evidence must be a regular note authored by the exact active assignment authority"
        );
        verify_addressed_route(&ticket, &note_selector, &request, &route, None).unwrap();
    }
}
