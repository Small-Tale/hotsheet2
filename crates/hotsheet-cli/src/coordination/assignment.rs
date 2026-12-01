//! Direct assignment of an exact ticket under the coordinator's reservation locks.

use anyhow::{Result, ensure};
use hotsheet_model::{NoteKind, Ticket, Ulid};
use hotsheet_ticketing::provisional::SpeculationPolicy;
use hotsheet_ticketing::{FsStore, Settings, TicketRef, git_connection_id};
use serde::Deserialize;
use time::OffsetDateTime;

use super::eligibility;
use super::{Assignment, Coordinator, Phase, ReservationCheck, ReservationRecord, ReturnRoute};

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
    ) -> Result<Assignment> {
        let state = self.state()?;
        ensure!(
            self.source
                .join(hotsheet_ticketing::STORE_METADATA_FILE)
                .exists(),
            "provider dispatch verification is unsupported for this selected source (HS2-3ETJ26)"
        );
        let store = FsStore::open_without_maintenance(&self.source)?;
        ensure!(
            request.ticket.connection_id == git_connection_id(&store),
            "provider dispatch verification is unsupported for this connection (HS2-3ETJ26); {}",
            self.unsupported_source(&request.ticket.connection_id)?
        );
        let ticket_id: Ulid = request.ticket.native_id.parse()?;
        let speculation = SpeculationPolicy::read(&Settings::for_project(&self.project))?;
        let probe = speculation
            .enabled
            .then(|| self.speculation_probe(&speculation));
        let default_route = &state
            .integrator
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("register integrator first"))?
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
        let check: ReservationCheck<'_> = Box::new(|_, replayed| {
            let ticket = store.read_ticket(&ticket_id)?;
            if replayed.is_none() || probe.is_some() {
                let tickets = store.list_tickets()?;
                if replayed.is_none() {
                    eligibility::check(
                        &ticket,
                        &tickets,
                        &request.worker,
                        OffsetDateTime::now_utc(),
                        None,
                        probe.is_none(),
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
) -> Result<()> {
    let id = Ulid::from_string(note_id)?;
    let note = ticket
        .notes
        .iter()
        .find(|note| note.id == id)
        .ok_or_else(|| anyhow::anyhow!("route evidence note is absent from this exact ticket"))?;
    ensure!(
        note.kind == NoteKind::Regular,
        "route evidence must be a regular note"
    );
    if let Some(author) = author {
        ensure!(
            note.actor.as_ref().and_then(|actor| actor.id.as_deref()) == Some(author),
            "route evidence must be a regular note authored by the exact active assignment authority"
        );
    }
    let body = note
        .text
        .strip_prefix("## Assignment return route\n")
        .ok_or_else(|| anyhow::anyhow!("route evidence must start with the exact heading"))?;
    let evidence: AddressedRouteEvidence = serde_json::from_str(body.trim())?;
    let addressed_route: ReturnRoute = evidence.route.parse().map_err(anyhow::Error::msg)?;
    ensure!(
        evidence.operation == request.operation
            && evidence.worker == request.worker
            && evidence.generation == request.worker_generation
            && addressed_route == *route,
        "route evidence must address this exact operation, worker, generation and route"
    );
    Ok(())
}
