//! Revisioned tentative worker intent over the existing assignment authority (HS2-XCMAVT).

use std::collections::BTreeSet;

use hotsheet_ticketing::{FsStore, TicketRef, git_connection_id};
use time::OffsetDateTime;

use super::contract::{NextPlanEntry, PlanEvent, PlanEventKind};
use super::{
    Assignment, CoordinationError, Coordinator, Phase, ReservationCheck, State, eligibility, scope,
};

const MAX_PLAN: usize = 128;
const MAX_EVENTS: usize = 128;

impl Coordinator {
    /// Replace ordered intent under the same generation fence as assignment. The
    /// caller supplies the revision it read; a stale writer receives a conflict.
    pub fn replace_next_plan(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> i64,
        expected_revision: u64,
        entries: Vec<NextPlanEntry>,
        all_participants_upgraded: bool,
    ) -> Result<u64, CoordinationError> {
        if entries.len() > MAX_PLAN {
            return Err(CoordinationError::Invalid(format!(
                "next plan exceeds {MAX_PLAN} rows"
            )));
        }
        let mut operations = BTreeSet::new();
        let mut tickets = BTreeSet::new();
        let local_tickets = if self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            let store = FsStore::open_without_maintenance(&self.source)?;
            Some((git_connection_id(&store), store.list_tickets()?))
        } else {
            None
        };
        let entries = entries
            .into_iter()
            .map(|mut entry| {
                ensure_coordination!(
                    !entry.operation.trim().is_empty()
                        && !entry.worker.trim().is_empty()
                        && !entry.generation.trim().is_empty()
                        && !entry.ticket.connection_id.trim().is_empty()
                        && !entry.ticket.native_id.trim().is_empty(),
                    CoordinationError::Invalid(
                        "next plan requires operation, worker generation, and qualified ticket"
                            .into(),
                    )
                );
                ensure_coordination!(
                    operations.insert(entry.operation.clone()),
                    CoordinationError::Invalid("duplicate plan operation id".into())
                );
                ensure_coordination!(
                    tickets.insert(entry.ticket.qualified()),
                    CoordinationError::Invalid("ticket has duplicate planned placements".into())
                );
                entry.scope = scope::normalized_scope(&entry.scope)
                    .map_err(|error| CoordinationError::Invalid(error.to_string()))?;
                entry.priority_at_plan = None;
                entry.updated_at_plan = None;
                if let Some((connection, tickets)) = &local_tickets
                    && entry.ticket.connection_id == *connection
                    && let Some(ticket) = tickets
                        .iter()
                        .find(|ticket| ticket.id.to_string() == entry.ticket.native_id)
                {
                    entry.priority_at_plan = Some(ticket.priority);
                    entry.updated_at_plan = Some(ticket.updated_at.as_str().to_owned());
                }
                Ok(entry)
            })
            .collect::<Result<Vec<_>, CoordinationError>>()?;
        self.change_transaction(|state| {
            Self::assignment_authority(state, authority, generation, clock())?;
            ensure_coordination!(
                state.stopped.is_none(),
                CoordinationError::Conflict("coordination run is stopped".into())
            );
            ensure_coordination!(
                state.plan_revision == expected_revision,
                CoordinationError::Conflict(format!(
                    "plan revision conflict: current {} expected {expected_revision}",
                    state.plan_revision
                ))
            );
            if state.version < 7 {
                ensure_coordination!(
                    all_participants_upgraded,
                    CoordinationError::Conflict(
                        "stop old participants and upgrade to schema seven before publishing a next plan".into()
                    )
                );
                state.version = 7;
            }
            for entry in &entries {
                ensure_coordination!(
                    state.workers.get(&entry.worker).is_some_and(|session| session.generation == entry.generation),
                    CoordinationError::Conflict(format!(
                        "planned worker generation is unknown or replaced: {}",
                        entry.worker
                    ))
                );
                ensure_coordination!(
                    !state.assignments.values().any(|assignment| assignment.ticket == entry.ticket && assignment.phase.pending() && !assignment.returned_for_review()),
                    CoordinationError::Conflict(
                        "ticket already assigned or awaiting integration/CI".into()
                    )
                );
            }
            if state.next_plan != entries {
                state.next_plan = entries.clone();
                Self::record_plan_event(state, PlanEventKind::Replaced, entries);
            }
            Ok(state.plan_revision)
        })
    }

    pub fn next_plan_events(
        &self,
        after_revision: u64,
    ) -> Result<Vec<PlanEvent>, CoordinationError> {
        let state = self.state()?;
        if after_revision > state.plan_revision {
            return Err(CoordinationError::Conflict("future plan revision".into()));
        }
        if after_revision == state.plan_revision {
            return Ok(Vec::new());
        }
        if state
            .plan_events
            .first()
            .is_none_or(|event| event.revision > after_revision + 1)
        {
            return Err(CoordinationError::Conflict(
                "plan event replay overflow; fetch a fresh workers snapshot".into(),
            ));
        }
        Ok(state
            .plan_events
            .into_iter()
            .filter(|event| event.revision > after_revision)
            .collect())
    }

    pub(super) fn record_plan_event(
        state: &mut State,
        kind: PlanEventKind,
        entries: Vec<NextPlanEntry>,
    ) {
        state.plan_revision += 1;
        state.plan_events.push(PlanEvent {
            revision: state.plan_revision,
            kind,
            entries,
        });
        let excess = state.plan_events.len().saturating_sub(MAX_EVENTS);
        state.plan_events.drain(..excess);
    }

    pub(super) fn consume_planned_assignment(state: &mut State, assignment: &Assignment) {
        if let Some(index) = state
            .next_plan
            .iter()
            .position(|entry| entry.ticket == assignment.ticket)
        {
            let entry = state.next_plan.remove(index);
            Self::record_plan_event(state, PlanEventKind::Assigned, vec![entry]);
        }
    }

    /// Promote one matching plan row through the existing ticket-transaction and
    /// verified reservation path. The worker still claims the exact ticket itself.
    pub fn dispatch_next_plan(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> OffsetDateTime,
        expected_revision: u64,
        operation: &str,
        base: &str,
    ) -> Result<Assignment, CoordinationError> {
        self.dispatch_next_plan_probed(
            authority,
            generation,
            clock,
            expected_revision,
            operation,
            base,
            None,
        )
    }

    /// [`Self::dispatch_next_plan`] with an injected gate probe for an enabled
    /// speculation policy; `None` uses the live probe of this pool's checkout.
    ///
    /// HS2-J77XJA: with the project's opt-in, the dependency check is the one
    /// `coordination assign` runs: a prerequisite awaiting CI with a pushed gate commit
    /// satisfies it provisionally, `base` must contain that commit, and the reservation
    /// is recorded in the speculation ledger. Disabled, the check is unchanged.
    #[allow(clippy::too_many_arguments)] // HS2-J77XJA: the public form keeps its arguments.
    pub fn dispatch_next_plan_probed(
        &self,
        authority: &str,
        generation: &str,
        clock: &dyn Fn() -> OffsetDateTime,
        expected_revision: u64,
        operation: &str,
        base: &str,
        probe: Option<&dyn super::speculation_runtime::BaseProbe>,
    ) -> Result<Assignment, CoordinationError> {
        let speculation = hotsheet_ticketing::provisional::SpeculationPolicy::read(
            &hotsheet_ticketing::Settings::for_project(&self.project),
        )?;
        let live =
            (speculation.enabled && probe.is_none()).then(|| self.speculation_probe(&speculation));
        let probe: Option<&dyn super::speculation_runtime::BaseProbe> = if speculation.enabled {
            probe.or(live.as_ref().map(|live| live as _))
        } else {
            None
        };
        let reserved = std::cell::RefCell::new(None);
        let (reserved_at, speculation_at) = (&reserved, &speculation);
        let state = self.state()?;
        let entry = if state.plan_revision == expected_revision {
            state
                .next_plan
                .iter()
                .find(|entry| entry.operation == operation)
        } else {
            // A lost response can retry the same promotion. Its exact consumed
            // event proves which revision and operation the caller observed.
            state
                .plan_events
                .iter()
                .find(|event| {
                    Some(event.revision) == expected_revision.checked_add(1)
                        && event.kind == PlanEventKind::Assigned
                })
                .and_then(|event| {
                    event
                        .entries
                        .iter()
                        .find(|entry| entry.operation == operation)
                })
        }
        .ok_or_else(|| {
            CoordinationError::Conflict(
                "plan revision conflict or unknown planned operation".into(),
            )
        })?
        .clone();
        if !self
            .source
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists()
        {
            return Err(CoordinationError::UnsupportedSource(
                "provider dispatch verification is unsupported for this source (HS2-3ETJ26)".into(),
            ));
        }
        let store = FsStore::open_without_maintenance(&self.source)?;
        if entry.ticket.connection_id != git_connection_id(&store) {
            return Err(CoordinationError::UnsupportedSource(
                "provider dispatch verification is unsupported for this connection (HS2-3ETJ26)"
                    .into(),
            ));
        }
        let ticket_id = entry
            .ticket
            .native_id
            .parse::<hotsheet_model::Ulid>()
            .map_err(|error| CoordinationError::Invalid(error.to_string()))?;
        let route = state
            .integrator
            .as_ref()
            .ok_or_else(|| CoordinationError::Conflict("register integrator first".into()))?
            .return_route
            .clone();
        let check_entry = entry.clone();
        let check: ReservationCheck<'_> = Box::new(move |current, replayed| {
            ensure_coordination!(
                current.plan_revision == expected_revision || replayed.is_some(),
                CoordinationError::Conflict("plan revision conflict".into())
            );
            ensure_coordination!(
                current
                    .next_plan
                    .iter()
                    .any(|planned| planned == &check_entry)
                    || replayed.is_some(),
                CoordinationError::Conflict("planned operation changed before dispatch".into())
            );
            let ticket = store.read_ticket(&ticket_id)?;
            if replayed.is_some() {
                // A replay repairs a ledger write interrupted after the reservation;
                // it never refuses the durable reservation it acknowledges.
                if let Some(probe) = probe {
                    let tickets = store.list_tickets()?;
                    *reserved_at.borrow_mut() = self
                        .speculation_reservation(speculation_at, probe, &ticket, &tickets, base)
                        .ok()
                        .flatten();
                }
            }
            if replayed.is_none() {
                let tickets = store.list_tickets()?;
                let stacked = eligibility::stacked_prerequisites(
                    current,
                    &self.project,
                    &ticket,
                    &check_entry.ticket.connection_id,
                    base,
                );
                eligibility::check(
                    &ticket,
                    &tickets,
                    &check_entry.worker,
                    clock(),
                    Some(&check_entry),
                    probe.is_none(),
                    &stacked,
                )?;
                if let Some(probe) = probe {
                    *reserved_at.borrow_mut() = self.speculation_reservation(
                        speculation_at,
                        probe,
                        &ticket,
                        &tickets,
                        base,
                    )?;
                }
            }
            Ok(())
        });
        // HS2-26JAEN: the ledger record is written in the reservation's own lock
        // session, so no reader sees the reservation without it.
        let integration = speculation.integration;
        let record: super::ReservationRecord<'_> = Box::new(move |c, state, assigned| {
            if let Some(reservation) = reserved_at.borrow().as_ref() {
                c.speculation_locked(state, |state, ledger| {
                    Self::record_reservation(
                        state,
                        ledger,
                        &assigned.id,
                        reservation.depth,
                        integration,
                        reservation.gates.clone(),
                        clock().unix_timestamp(),
                    )
                })?;
            }
            Ok(())
        });
        let assigned = self.assign_recorded(
            authority,
            generation,
            &|| clock().unix_timestamp(),
            Assignment {
                id: entry.operation,
                worker: entry.worker,
                generation: entry.generation,
                ticket: TicketRef {
                    connection_id: entry.ticket.connection_id,
                    native_id: entry.ticket.native_id,
                },
                slug: entry.slug,
                base: base.into(),
                phase: Phase::Offered,
                commit: None,
                handoff: None,
                return_route: route,
                recovery_note: None,
                suspension: None,
                suspension_history: Vec::new(),
                scope: entry.scope,
                transitions: Vec::new(),
                retirement_note: None,
                worktree: None,
            },
            check,
            record,
        )?;
        if let Some(reservation) = reserved.into_inner() {
            let gates = reservation.gates;
            // HS2-X6FB9V: follow the pending gates from now on.
            self.speculation_watch_reserved(&speculation, &assigned.ticket.connection_id, &gates);
        }
        Ok(assigned)
    }
}
