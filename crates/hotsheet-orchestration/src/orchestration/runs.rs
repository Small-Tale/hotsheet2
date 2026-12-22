//! HS2-EBHDSB: dispatching work to an exact target ticket and supervising the run.
//!
//! The target ticket's own claim is the only lock. `direct` takes that claim for a
//! named worker through the target's claim and lease operations; `dispatcher` marks
//! the ticket Up Next and lets the target's own dispatcher assign it. Integration and
//! pushing stay with the target's workflow.
use std::sync::atomic::AtomicU64;

use hotsheet_model::{NoteKind, OrchestrationLink, OrchestrationRelation, Timestamp, Ulid};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::orchestration::DenialReason;
use hotsheet_ticketing::orchestration::{
    DispatchMode, NewRun, ReadinessError, Run, RunControl, RunError, RunEvent, RunEventEntry,
    RunEventJournal, RunEventKind, RunEventPage, RunEventSource, RunObservation, RunOperationGuard,
    RunRegistry, RunState, RunTarget, RunTicket, RunUnreachable, RunUpdate, TargetAction,
    TargetFacts, TargetOpError, align,
};
use hotsheet_ticketing::{ApiTicket, FsStore, OpError, ops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::tickets::{encode, identifier, native, timestamp};
use super::*;

/// The shared ticket-claim default (HS2-1D5NM4); runs keep their own 5 to 240 bounds.
pub const DEFAULT_LEASE_MINUTES: u32 = hotsheet_ticketing::ops::DEFAULT_LEASE_MINUTES as u32;
pub const MAX_LEASE_MINUTES: u32 = 240;
static RUN_EVENT_WRITE_FAILURES: AtomicU64 = AtomicU64::new(0);

/// Hosted exact claim, renewal or release of one ticket for a worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostedClaim {
    pub connection_id: String,
    pub native_id: String,
    pub worker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_minutes: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchRun {
    pub ticket: OrchestrationTicket,
    #[serde(flatten)]
    pub target: TargetTicket,
    /// Retain across retries: the same id is the same run.
    pub operation_id: String,
    /// `direct` (the default) or `dispatcher`.
    #[serde(default)]
    pub mode: Option<DispatchMode>,
    /// Required for `direct`; the target's dispatcher chooses otherwise.
    #[serde(default)]
    pub worker_id: Option<String>,
    #[serde(default)]
    pub worker_label: Option<String>,
    #[serde(default)]
    pub lease_minutes: Option<u32>,
    /// HS2-42TARA: ask a person to let this exact operation start although the plan
    /// says its work is not ready. Never set by automation on its own.
    #[serde(default)]
    pub override_readiness: bool,
    /// HS2-061YTB: start this operation although the target's machine does not meet,
    /// or did not report, a requirement of its plan step. A person's own override goes
    /// ahead; the orchestrator's waits on a decision. Never set by automation on its own.
    #[serde(default)]
    pub override_requirements: bool,
    /// HS2-061YTB: the scheduler placed this dispatch against the target's capacity
    /// snapshot it just read, so the requirement guard does not read it again. Never
    /// read from a request.
    #[serde(skip)]
    pub requirements_checked: bool,
}

/// The longest one events request waits; a client re-polls with its cursor.
pub const MAX_EVENT_WAIT_MS: u64 = 20_000;

/// HS2-7QHWHJ: a run for a viewer, with how far its target state can be trusted.
#[derive(Debug, Clone, Serialize)]
pub struct RunStatus {
    #[serde(flatten)]
    pub run: Run,
    /// `reachable`, `unreachable` or `unknown` (never observed yet).
    pub reachability: &'static str,
    /// The observed target state may no longer be true.
    pub stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_confirmed_at_ms: Option<u64>,
    /// HS2-JSF985: the run's work was started ahead of a pending gate: which gates,
    /// and what became of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provisional: Option<ProvisionalWork>,
}

/// A run with what could not be confirmed against the target just now.
#[derive(Debug, Clone, Serialize)]
pub struct RunView {
    #[serde(flatten)]
    pub run: Run,
    /// Names of external state this answer could not verify, such as `target_claim`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<&'static str>,
}

impl From<Run> for RunView {
    fn from(run: Run) -> Self {
        Self {
            run,
            unverified: Vec::new(),
        }
    }
}

fn lease(minutes: Option<u32>) -> Result<u32, OrchestrationError> {
    let minutes = minutes.unwrap_or(DEFAULT_LEASE_MINUTES);
    if !(5..=MAX_LEASE_MINUTES).contains(&minutes) {
        return Err(OrchestrationError::Invalid(
            "lease minutes must be 5 to 240",
        ));
    }
    Ok(minutes)
}

fn claim_error(error: OpError) -> OrchestrationError {
    OrchestrationError::TargetOperation(match error {
        // Someone else holds it, it is closed, or it is not claimed by this worker.
        OpError::WrongWorker { .. } | OpError::NotClaimed(_) | OpError::ClaimUnavailable { .. } => {
            TargetOpError::Conflict
        }
        OpError::Store(error) if error.is_io_kind(std::io::ErrorKind::NotFound) => {
            TargetOpError::NotFound
        }
        _ => TargetOpError::Failed,
    })
}

fn after(now: &Timestamp, minutes: u32) -> Timestamp {
    let at = now.instant().unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
        + time::Duration::minutes(i64::from(minutes));
    Timestamp::from_datetime(at)
}

/// Milliseconds of an RFC 3339 field of a wire ticket, when present and parseable.
pub(super) fn field_ms(ticket: &Value, key: &str) -> Option<u64> {
    let text = ticket.get(key)?.as_str()?;
    let at = Timestamp::new(text).instant()?;
    u64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

pub(super) fn text<'a>(ticket: &'a Value, key: &str) -> Option<&'a str> {
    ticket.get(key).and_then(Value::as_str)
}

/// How many claims a wire ticket has seen, when its provider counts them.
pub(super) fn claim_count(ticket: &Value) -> Option<u32> {
    ticket
        .get("claim_count")
        .and_then(Value::as_u64)
        .and_then(|count| u32::try_from(count).ok())
}

/// What one successful read of a wire target ticket says, for the run's record.
pub(super) fn target_observation(ticket: &Value, at_ms: u64) -> RunObservation {
    RunObservation {
        at_ms,
        status: text(ticket, "status").unwrap_or_default().into(),
        started_phase: text(ticket, "started_phase").map(Into::into),
        claimed_by: text(ticket, "claimed_by").map(Into::into),
        lease_expires_at_ms: field_ms(ticket, "claim_lease_expires_at"),
        claim_count: claim_count(ticket),
    }
}

impl OrchestrationRuntime {
    // ---- Hosted half ----

    /// The git store of one hosted source. Exact claims exist only there; another
    /// provider reports the operation as unsupported rather than approximating it.
    fn hosted_claim_store(
        &self,
        checkout_id: &str,
        request: &HostedClaim,
    ) -> Result<(FsStore, Ulid), OrchestrationError> {
        identifier(&request.connection_id, "bounded connection id required")?;
        identifier(&request.worker, "bounded worker id required")?;
        native(&request.native_id)?;
        let checkout = self.owner(checkout_id)?;
        let Some(source) = checkout.source(&request.connection_id) else {
            return Err(OrchestrationError::TargetOperation(TargetOpError::NotFound));
        };
        if source.is_external_provider() {
            return Err(OrchestrationError::TargetOperation(
                TargetOpError::Unsupported,
            ));
        }
        let store = checkout
            .verified_git_source(&request.connection_id)
            .map_err(checkout_error)?;
        let id = ops::resolve(&store, &request.native_id)
            .map_err(|_| OrchestrationError::TargetOperation(TargetOpError::Failed))?
            .ok_or(OrchestrationError::TargetOperation(TargetOpError::NotFound))?
            .id;
        Ok((store, id))
    }

    fn hosted_claim_reply(
        ticket: &hotsheet_model::Ticket,
        connection_id: &str,
    ) -> Result<HostedTicket, OrchestrationError> {
        Ok(HostedTicket {
            ticket: serde_json::to_value(ApiTicket::from_provider(ticket, connection_id, None))
                .map_err(|_| OrchestrationError::Corrupt)?,
            created: false,
            due: None,
            work_focus_admitted: None,
            work_focus_settings_unavailable: false,
        })
    }

    /// Take the exact ticket's claim for `worker`. A ticket another worker holds, or
    /// one that cannot be claimed, is a conflict; nothing is forced.
    pub fn hosted_claim(
        &self,
        checkout_id: &str,
        request: HostedClaim,
        tx: &mut Transaction<'_>,
    ) -> Result<HostedTicket, OrchestrationError> {
        let minutes = lease(request.lease_minutes)?;
        let (store, id) = self.hosted_claim_store(checkout_id, &request)?;
        let now = timestamp(tx);
        let focus = self
            .owner(checkout_id)?
            .settings()
            .milestone_focus()
            .map_err(|_| OrchestrationError::Readiness(ReadinessError::OutsideFocusedMilestones))?;
        let ticket = ops::claim_with_options_in_focus(
            &store,
            &id,
            &now,
            after(&now, minutes),
            &request.worker,
            request.label.clone(),
            None,
            ops::ClaimStart::Start,
            None,
            &focus,
        )
        .map_err(claim_error)?;
        Self::hosted_claim_reply(&ticket, &request.connection_id)
    }

    pub fn hosted_claim_renew(
        &self,
        checkout_id: &str,
        request: HostedClaim,
        tx: &mut Transaction<'_>,
    ) -> Result<HostedTicket, OrchestrationError> {
        let minutes = lease(request.lease_minutes)?;
        let (store, id) = self.hosted_claim_store(checkout_id, &request)?;
        let now = timestamp(tx);
        let lease_expires = after(&now, minutes);
        let ticket = ops::renew_with_eta(&store, &id, now, lease_expires, &request.worker, None)
            .map_err(claim_error)?;
        Self::hosted_claim_reply(&ticket, &request.connection_id)
    }

    /// Release the worker's own claim. Idempotent when already released; never forces
    /// another holder's claim away.
    pub fn hosted_claim_release(
        &self,
        checkout_id: &str,
        request: HostedClaim,
        tx: &mut Transaction<'_>,
    ) -> Result<HostedTicket, OrchestrationError> {
        let (store, id) = self.hosted_claim_store(checkout_id, &request)?;
        let ticket = ops::release(&store, &id, timestamp(tx), &request.worker, false)
            .map_err(claim_error)?;
        Self::hosted_claim_reply(&ticket, &request.connection_id)
    }

    // ---- Orchestrating half ----

    pub(super) fn runs(&self) -> RunRegistry {
        RunRegistry::new(&self.home)
    }

    /// HS2-EZV83C: hold while reading a run, acting on its target and recording the
    /// outcome, so a concurrent sync never records the orchestrator's own change
    /// half-way through as someone else's.
    pub(super) fn run_lock(
        &self,
        owner_id: &str,
        run_id: &str,
    ) -> Result<RunOperationGuard, OrchestrationError> {
        self.runs().operation_lock(owner_id, run_id)
    }

    /// HS2-A7QXH9: report a failed best-effort journal write using IDs and codes.
    pub(super) fn record_run_event(&self, owner_id: &str, event: RunEvent) {
        Self::record_run_event_with(owner_id, event, |event| {
            RunEventJournal::new(&self.home, owner_id)?.record(event)
        });
    }

    /// Reuse a journal for a batch of readiness or provisional events (HS2-NA5TH8).
    pub(super) fn record_run_event_with(
        owner_id: &str,
        event: RunEvent,
        append: impl FnOnce(RunEvent) -> Result<(RunEventEntry, bool), OrchestrationError>,
    ) {
        let run_id = event.run_id.clone();
        let step_id = event.step_id.clone();
        let gate_id = event.gate_id.clone();
        let kind = event.kind;
        if let Err(error) = append(event) {
            let failures =
                hotsheet_sync::atomic::saturating_increment_relaxed(&RUN_EVENT_WRITE_FAILURES);
            let valid_id =
                |id: &str| hotsheet_ticketing::orchestration::valid_identifier(id).is_ok();
            tracing::warn!(
                operation = "run_event_record",
                owner_checkout_id = valid_id(owner_id).then_some(owner_id),
                run_id = run_id.as_deref().filter(|id| valid_id(id)),
                step_id = step_id.as_deref().filter(|id| valid_id(id)),
                gate_id = gate_id.as_deref().filter(|id| valid_id(id)),
                event = ?kind,
                error = error.code(),
                failures,
                "run event journal entry not written"
            );
        }
    }

    /// HS2-7QHWHJ: record one fact in the owner's run event stream and update readiness.
    pub(super) fn run_event(&self, owner_id: &str, event: RunEvent) {
        let at_ms = event.at_ms;
        self.record_run_event(owner_id, event);
        // HS2-42TARA: whatever changed may change what is ready.
        self.readiness_reevaluate(owner_id, at_ms);
    }

    /// Apply a change to a run and publish what actually changed as events. Every run
    /// update goes through here, so the stream and the record cannot drift apart.
    pub(super) fn run_apply(
        &self,
        owner_id: &str,
        run_id: &str,
        update: RunUpdate,
        tx: &mut Transaction<'_>,
    ) -> Result<Run, OrchestrationError> {
        let before = self.runs().get(owner_id, run_id)?;
        let source = if update.from_target {
            RunEventSource::Target
        } else {
            RunEventSource::Orchestrator
        };
        let actor_id = update.actor_id.clone();
        let after = self.runs().update(owner_id, run_id, update, tx)?;
        self.finish_milestone_replacement(owner_id, &after);
        let event = |kind, state, reason: Option<String>, at_ms, dedupe: Option<String>| RunEvent {
            at_ms,
            run_id: Some(run_id.into()),
            step_id: None,
            kind,
            source,
            state,
            reason,
            actor_id: actor_id.clone(),
            dedupe,
            gate_id: None,
            gate_state: None,
        };
        let now_ms = after.updated_at_ms;
        // A full history drops an old entry for each new one, so its length alone does
        // not show a transition (HS2-WBREDM).
        if after.history.len() != before.history.len()
            || after.history.last() != before.history.last()
        {
            // Keyed by position in the run's history: reported once however many
            // callers observed the same transition.
            self.run_event(
                owner_id,
                event(
                    // HS2-WBREDM: a control action is published as what it was.
                    match after.history.last().and_then(|entry| entry.control) {
                        None => RunEventKind::State,
                        Some(RunControl::Pause) => RunEventKind::Paused,
                        Some(RunControl::Resume) => RunEventKind::Resumed,
                        Some(RunControl::Handoff) => RunEventKind::Handoff,
                        Some(RunControl::Correct) => RunEventKind::Corrected,
                    },
                    Some(after.state),
                    after.history.last().and_then(|entry| entry.reason.clone()),
                    now_ms,
                    Some(format!(
                        "state-{}-{}",
                        after.history.len(),
                        after.updated_at_ms
                    )),
                ),
            );
        } else if after.lease_expires_at_ms != before.lease_expires_at_ms
            && after.lease_expires_at_ms.is_some()
        {
            self.run_event(
                owner_id,
                event(RunEventKind::Lease, None, None, now_ms, None),
            );
        }
        if after.cancel_requested && !before.cancel_requested {
            self.run_event(
                owner_id,
                event(RunEventKind::CancelRequested, None, None, now_ms, None),
            );
        }
        if let Some(observed) = after
            .observed
            .as_ref()
            .filter(|observed| before.observed.as_ref() != Some(*observed))
        {
            // Only a change of facts is news; re-reading the same facts is not.
            if before
                .observed
                .as_ref()
                .is_none_or(|previous| !previous.same_facts(observed))
            {
                self.run_event(
                    owner_id,
                    event(
                        RunEventKind::Observed,
                        None,
                        Some(observed.status.clone()),
                        observed.at_ms,
                        // Keyed by the facts, so two readers of one change record it once
                        // while a later change at the same instant is still its own event.
                        Some(format!(
                            "observed-{}-{}-{}-{}",
                            observed.at_ms,
                            observed.status,
                            observed.claimed_by.as_deref().unwrap_or("none"),
                            observed.lease_expires_at_ms.unwrap_or(0)
                        )),
                    ),
                );
            }
        }
        match (&before.unreachable, &after.unreachable) {
            (None, Some(down)) => self.run_event(
                owner_id,
                event(
                    RunEventKind::TargetUnreachable,
                    None,
                    Some(down.reason.clone()),
                    down.since_ms,
                    None,
                ),
            ),
            (Some(_), None) => self.run_event(
                owner_id,
                event(RunEventKind::TargetReachable, None, None, now_ms, None),
            ),
            _ => {}
        }
        // HS2-WBREDM: a reconciliation that reached a new outcome is news; re-checking
        // an unchanged world stored nothing and reports nothing.
        if let Some(found) = after
            .reconciliation
            .as_ref()
            .filter(|found| before.reconciliation.as_ref() != Some(*found))
        {
            self.run_event(
                owner_id,
                RunEvent {
                    at_ms: found.at_ms,
                    run_id: Some(run_id.into()),
                    step_id: None,
                    kind: RunEventKind::Reconciled,
                    source: RunEventSource::Orchestrator,
                    // The run's state did not change by being reconciled; a state
                    // change it led to is its own `state` event.
                    state: None,
                    reason: Some(found.disposition.code().into()),
                    actor_id: actor_id.clone(),
                    dedupe: None,
                    gate_id: None,
                    gate_state: None,
                },
            );
        }
        Ok(after)
    }

    /// The run's status for a viewer, without contacting the target: the record, the
    /// last confirmed target state and whether it is stale.
    pub fn run_status(
        &self,
        owner_id: &str,
        run_id: &str,
    ) -> Result<RunStatus, OrchestrationError> {
        let run = self.run(owner_id, run_id)?;
        Ok(RunStatus {
            reachability: match (&run.unreachable, &run.observed) {
                (Some(_), _) => "unreachable",
                (None, Some(_)) => "reachable",
                (None, None) => "unknown",
            },
            stale: run.unreachable.is_some() || run.observed.is_none(),
            last_confirmed_at_ms: run.observed.as_ref().map(|observed| observed.at_ms),
            provisional: self.provisional_on_target(owner_id, &run.target),
            run,
        })
    }

    /// Events after a cursor, for one run or all of the owner's. With `wait_ms`, an
    /// empty answer waits for the next event (woken by the journal changing, never by
    /// a timer loop) and returns empty with the same cursor at the deadline.
    pub fn run_events(
        &self,
        owner_id: &str,
        after: u64,
        limit: usize,
        run_id: Option<&str>,
        wait_ms: u64,
    ) -> Result<RunEventPage, OrchestrationError> {
        let journal = RunEventJournal::new(&self.home, owner_id)?;
        if wait_ms == 0 {
            return journal.read(after, limit, run_id);
        }
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(wait_ms.min(MAX_EVENT_WAIT_MS));
        // HS2-WD475E: an answer already there needs no watcher.
        let page = journal.read(after, limit, run_id)?;
        if !page.entries.is_empty() || page.gap {
            return Ok(page);
        }
        // The watcher starts in the background: until it runs, each wait ends at the
        // one-second safety re-check and the journal is read again, so an event appended
        // meanwhile is found within that interval rather than after a start that took
        // seconds on a loaded machine.
        let waiter = hotsheet_jobs::ChangeWaiter::starting(&[journal.directory()])?;
        loop {
            let page = journal.read(after, limit, run_id)?;
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if !page.entries.is_empty() || page.gap || remaining.is_zero() {
                return Ok(page);
            }
            waiter.wait(remaining);
        }
    }

    pub fn run(&self, owner_id: &str, run_id: &str) -> Result<Run, OrchestrationError> {
        self.runs().get(owner_id, run_id)
    }

    pub fn run_list(&self, owner_id: &str, active: bool) -> Result<Vec<Run>, OrchestrationError> {
        self.runs().list(owner_id, active)
    }

    pub(super) fn run_target(run: &Run) -> TargetTicket {
        TargetTicket {
            target_id: run.target.target_id.clone(),
            connection_id: run.target.connection_id.clone(),
            native_id: run.target.native_id.clone(),
        }
    }

    /// An identifiers-only activity note on the orchestration ticket. Best effort: a
    /// run is never failed because its note could not be written.
    pub(super) fn run_note(
        &self,
        owner_id: &str,
        run: &Run,
        event: &str,
        tx: &mut Transaction<'_>,
    ) {
        let ticket = OrchestrationTicket {
            connection_id: run.ticket.connection_id.clone(),
            native_id: run.ticket.native_id.clone(),
        };
        self.record_best_effort_ticket_note(
            owner_id,
            &ticket,
            "run_activity",
            NoteKind::Activity,
            format!(
                "Orchestration run `{}` {event}: target `{}`, ticket `{}:{}`.",
                run.run_id, run.target.target_id, run.target.connection_id, run.target.native_id
            ),
            tx,
        );
    }

    /// Dispatch work on one exact target ticket. Repeating the request with the same
    /// operation id returns the same run and never claims twice.
    pub fn run_dispatch(
        &self,
        owner_id: &str,
        request: DispatchRun,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RunView, OrchestrationError> {
        identifier(&request.operation_id, "bounded operation id required")?;
        identifier(
            &request.target.connection_id,
            "bounded connection id required",
        )?;
        native(&request.target.native_id)?;
        let mode = request.mode.unwrap_or(DispatchMode::Direct);
        let minutes = lease(request.lease_minutes)?;
        match (mode, &request.worker_id) {
            (DispatchMode::Direct, None) => {
                return Err(OrchestrationError::Invalid(
                    "a direct dispatch names its worker",
                ));
            }
            (DispatchMode::Dispatcher, Some(_)) => {
                return Err(OrchestrationError::Invalid(
                    "the target's dispatcher chooses the worker",
                ));
            }
            _ => {}
        }
        if let Some(worker) = &request.worker_id {
            identifier(worker, "bounded worker id required")?;
        }
        let target = Self::target_ref(owner_id, &request.target.target_id)?;
        let (store, source_id, source_connection) =
            self.orchestration_store(owner_id, &request.ticket)?;
        let authorized = self.authorize(
            &target,
            actor,
            ActionRequest::new(TargetAction::WorkStart).operation(request.operation_id.clone()),
            tx,
        )?;
        // HS2-XHQ1EH: an Allow Once answer for building ahead, used once the run is.
        let mut ahead = None;
        let outcome = (|| {
            Self::check_source(&authorized, &request.target.connection_id)?;
            let destination = Self::destination(&authorized)?;
            // Read first: a ticket that does not exist is never recorded as a run, and
            // the run names the provider's canonical id whatever the caller typed.
            let seen: HostedTicket = serde_json::from_value(self.hosted_call(
                destination,
                "GET",
                &format!(
                    "?connection_id={}&native_id={}",
                    encode(&request.target.connection_id),
                    encode(&request.target.native_id)
                ),
                None,
                tx,
            )?)
            .map_err(|_| OrchestrationError::Observation(TargetFailure::InvalidResponse))?;
            let native_id = text(&seen.ticket, "native_id")
                .unwrap_or(&request.target.native_id)
                .to_owned();
            let run_target = RunTarget {
                target_id: request.target.target_id.clone(),
                connection_id: request.target.connection_id.clone(),
                native_id: native_id.clone(),
            };
            let sites = self.project_sites(owner_id)?;
            // A second confirmed request cannot replace recovery evidence while
            // the first enters the registry. The source's claim still owns work.
            let admission = self
                .runs()
                .admission_lock(owner_id, &sites.ticket_key(&run_target))?;
            // A work focus is an admission policy, including unplanned and explicitly
            // overridden steps. Replaying an existing operation keeps its recorded run.
            let focus_refused = seen.work_focus_admitted == Some(false)
                && !self
                    .runs()
                    .list(owner_id, false)?
                    .iter()
                    .any(|run| run.operation_id == request.operation_id);
            if focus_refused && !seen.work_focus_settings_unavailable {
                return Err(OrchestrationError::Readiness(
                    ReadinessError::OutsideFocusedMilestones,
                ));
            }
            // HS2-42TARA: planned work starts only when it is ready, or when a person
            // overrides that for this exact operation.
            ahead = self.readiness_guard(
                owner_id,
                &super::readiness::GuardedDispatch {
                    target: &run_target,
                    found: &seen.ticket,
                    work_focus_admitted: seen.work_focus_admitted,
                    work_focus_settings_unavailable: focus_refused
                        && seen.work_focus_settings_unavailable,
                    operation_id: &request.operation_id,
                    override_readiness: request.override_readiness,
                },
                &authorized,
                actor,
                tx,
            )?;
            // HS2-061YTB: and only on a machine that meets its plan step's requirements.
            self.requirement_guard(
                owner_id,
                &super::readiness::RequirementDispatch {
                    target: &run_target,
                    operation_id: &request.operation_id,
                    override_requirements: request.override_requirements,
                    checked: request.requirements_checked,
                },
                actor,
                tx,
            )?;
            // HS2-SHH7WW: one active run per ticket of a project, whichever site.
            let (run, created) = self.runs().begin_in(
                owner_id,
                NewRun {
                    operation_id: request.operation_id.clone(),
                    ticket: RunTicket {
                        connection_id: source_connection.clone(),
                        native_id: source_id.to_string(),
                    },
                    target: run_target,
                    mode,
                    worker_id: request.worker_id.clone(),
                },
                &sites,
                actor.and_then(|actor| actor.id.clone()),
                tx,
            )?;
            drop(admission);
            // HS2-EZV83C: from here the target's claim and the run record change
            // together; a sync waits rather than reading half of it.
            let _operation = self.run_lock(owner_id, &run.run_id)?;
            let run = if created {
                run
            } else {
                self.run(owner_id, &run.run_id)?
            };
            // A duplicate of a dispatch that already went past `requested`.
            if !created && run.state != RunState::Requested {
                return Ok(RunView::from(run));
            }
            // HS2-WBREDM: a paused run asks nothing of its target.
            if run.paused.is_some() {
                return Err(OrchestrationError::Run(RunError::Paused));
            }
            let dispatched = match mode {
                DispatchMode::Direct => {
                    let body = serde_json::to_value(HostedClaim {
                        connection_id: run.target.connection_id.clone(),
                        native_id: native_id.clone(),
                        worker: request.worker_id.clone().unwrap_or_default(),
                        label: request.worker_label.clone(),
                        lease_minutes: Some(minutes),
                    })
                    .map_err(|_| OrchestrationError::Corrupt)?;
                    self.hosted_call_at(destination, "/target-claims", "POST", "", Some(&body), tx)
                        .and_then(|reply| {
                            serde_json::from_value::<HostedTicket>(reply).map_err(|_| {
                                OrchestrationError::Observation(TargetFailure::InvalidResponse)
                            })
                        })
                        .map(|hosted| RunUpdate {
                            to: Some(RunState::Dispatched),
                            reason: Some("claimed".into()),
                            lease_expires_at_ms: Some(field_ms(
                                &hosted.ticket,
                                "claim_lease_expires_at",
                            )),
                            ..RunUpdate::default()
                        })
                }
                DispatchMode::Dispatcher => {
                    let body = json!({"connection_id": run.target.connection_id,
                        "native_id": native_id, "up_next": true});
                    self.hosted_call(destination, "PATCH", "", Some(&body), tx)
                        .map(|_| RunUpdate {
                            to: Some(RunState::Queued),
                            reason: Some("queued_for_dispatcher".into()),
                            ..RunUpdate::default()
                        })
                }
            };
            let update = match dispatched {
                Ok(update) => update,
                // The target said no for good: the run ends, and the same operation id
                // keeps answering with that failed run.
                Err(OrchestrationError::TargetOperation(
                    error @ (TargetOpError::Conflict
                    | TargetOpError::Unsupported
                    | TargetOpError::NotFound
                    | TargetOpError::Invalid
                    | TargetOpError::Disabled),
                )) => {
                    self.run_apply(
                        owner_id,
                        &run.run_id,
                        RunUpdate {
                            to: Some(RunState::Failed),
                            reason: Some(error.code().into()),
                            ..RunUpdate::default()
                        },
                        tx,
                    )?;
                    return Err(OrchestrationError::TargetOperation(error));
                }
                // Anything else may be transient: the run stays `requested` so the
                // same request can be repeated.
                Err(error) => return Err(error),
            };
            let run = self.run_apply(
                owner_id,
                &run.run_id,
                RunUpdate {
                    actor_id: actor.and_then(|actor| actor.id.clone()),
                    ..update
                },
                tx,
            )?;
            if ops::upsert_orchestration_link(
                &store,
                &source_id,
                OrchestrationLink {
                    target_id: run.target.target_id.clone(),
                    connection_id: run.target.connection_id.clone(),
                    native_id: Some(native_id),
                    relation: OrchestrationRelation::Observed,
                    operation_id: None,
                },
                timestamp(tx),
            )
            .is_err()
            {
                record_best_effort_failure(
                    "dispatched_run_link_upsert",
                    Some(owner_id),
                    Some(&run.run_id),
                    "ticket_store_error",
                );
            }
            self.run_note(
                owner_id,
                &run,
                match mode {
                    DispatchMode::Direct => "dispatched to its worker",
                    DispatchMode::Dispatcher => "queued for the target's dispatcher",
                },
                tx,
            );
            Ok(RunView::from(run))
        })();
        self.finish(&target, &authorized, &outcome, tx)?;
        if let (Ok(_), Some(request_id)) = (&outcome, &ahead) {
            self.permission_ledger().used(request_id, tx)?;
        }
        outcome
    }

    /// Extend the lease of a directly dispatched run.
    pub fn run_renew(
        &self,
        owner_id: &str,
        run_id: &str,
        lease_minutes: Option<u32>,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RunView, OrchestrationError> {
        let minutes = lease(lease_minutes)?;
        let _operation = self.run_lock(owner_id, run_id)?;
        let run = self.run(owner_id, run_id)?;
        if run.mode != DispatchMode::Direct || run.state != RunState::Dispatched {
            return Err(OrchestrationError::Run(RunError::NotActive));
        }
        // HS2-WBREDM: a paused run's lease is not extended on the orchestrator's say-so.
        if run.paused.is_some() {
            return Err(OrchestrationError::Run(RunError::Paused));
        }
        let target = Self::target_ref(owner_id, &run.target.target_id)?;
        let authorized = self.authorize(
            &target,
            actor,
            ActionRequest::new(TargetAction::WorkStart)
                .operation(run.operation_id.clone())
                .continuing(),
            tx,
        )?;
        let outcome = (|| {
            let body = serde_json::to_value(HostedClaim {
                connection_id: run.target.connection_id.clone(),
                native_id: run.target.native_id.clone(),
                worker: run.worker_id.clone().unwrap_or_default(),
                label: None,
                lease_minutes: Some(minutes),
            })
            .map_err(|_| OrchestrationError::Corrupt)?;
            let hosted: HostedTicket = serde_json::from_value(self.hosted_call_at(
                Self::destination(&authorized)?,
                "/target-claims",
                "PATCH",
                "",
                Some(&body),
                tx,
            )?)
            .map_err(|_| OrchestrationError::Observation(TargetFailure::InvalidResponse))?;
            self.run_apply(
                owner_id,
                run_id,
                RunUpdate {
                    lease_expires_at_ms: Some(field_ms(&hosted.ticket, "claim_lease_expires_at")),
                    ..RunUpdate::default()
                },
                tx,
            )
            .map(RunView::from)
        })();
        self.finish(&target, &authorized, &outcome, tx)?;
        outcome
    }

    /// Cancel a run: release its claim, or withdraw the Up Next mark it set. If the
    /// target cannot be told, the intent is recorded and the answer says so; the run
    /// stays active until a later cancel or sync confirms it.
    pub fn run_cancel(
        &self,
        owner_id: &str,
        run_id: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RunView, OrchestrationError> {
        // HS2-HV9ED3: a person's cancel is recorded as theirs; the scheduler respects it.
        let reason = if actor
            .is_some_and(|actor| actor.role == hotsheet_ticketing::actor::ActorRole::Human)
        {
            super::cancel_hold::CANCELLED_BY_PERSON
        } else {
            "cancelled"
        };
        self.run_cancel_as(owner_id, run_id, reason, actor, tx)
    }

    /// [`Self::run_cancel`] recording `reason` as the run's reason (HS2-YFPZFP: a
    /// removed plan step cancels its scheduler run as `step_removed`).
    pub(super) fn run_cancel_as(
        &self,
        owner_id: &str,
        run_id: &str,
        reason: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RunView, OrchestrationError> {
        // HS2-EZV83C: releasing the claim and recording the cancel are one step to a
        // concurrent sync; it never sees the release as a person's intervention.
        let _operation = self.run_lock(owner_id, run_id)?;
        let run = self.run(owner_id, run_id)?;
        if run.state.is_terminal() {
            return Err(OrchestrationError::Run(RunError::NotActive));
        }
        let cancelled = |tx: &mut Transaction<'_>| {
            self.run_apply(
                owner_id,
                run_id,
                RunUpdate {
                    to: Some(RunState::Cancelled),
                    reason: Some(reason.into()),
                    actor_id: actor.and_then(|actor| actor.id.clone()),
                    ..RunUpdate::default()
                },
                tx,
            )
        };
        // Nothing is held in the target for these states.
        let holds_claim = run.mode == DispatchMode::Direct && run.state == RunState::Dispatched;
        let holds_queue = run.mode == DispatchMode::Dispatcher && run.state == RunState::Queued;
        if !holds_claim && !holds_queue {
            let run = cancelled(tx)?;
            self.run_note(owner_id, &run, "cancelled", tx);
            return Ok(run.into());
        }
        let target = Self::target_ref(owner_id, &run.target.target_id)?;
        let told = self
            .authorize(
                &target,
                actor,
                ActionRequest::new(TargetAction::WorkStart)
                    .operation(run.operation_id.clone())
                    .reducing(),
                tx,
            )
            .and_then(|authorized| {
                let destination = Self::destination(&authorized)?;
                let outcome = if holds_claim {
                    let body = serde_json::to_value(HostedClaim {
                        connection_id: run.target.connection_id.clone(),
                        native_id: run.target.native_id.clone(),
                        worker: run.worker_id.clone().unwrap_or_default(),
                        label: None,
                        lease_minutes: None,
                    })
                    .map_err(|_| OrchestrationError::Corrupt)?;
                    self.hosted_call_at(
                        destination,
                        "/target-claims",
                        "DELETE",
                        "",
                        Some(&body),
                        tx,
                    )
                } else {
                    let body = json!({"connection_id": run.target.connection_id,
                        "native_id": run.target.native_id, "up_next": false});
                    self.hosted_call(destination, "PATCH", "", Some(&body), tx)
                };
                self.finish(&target, &authorized, &outcome, tx)?;
                outcome
            });
        match told {
            // A claim someone else now holds is theirs; the run just lets go.
            Ok(_) | Err(OrchestrationError::TargetOperation(TargetOpError::Conflict)) => {
                let run = cancelled(tx)?;
                self.run_note(owner_id, &run, "cancelled", tx);
                Ok(run.into())
            }
            // HS2-WC3W2G: the gate refused this actor. That is the answer, typed and
            // audited by the gate; the run records nothing and no later
            // reconciliation repeats a cancel its caller was not allowed to make. A
            // target that could not be resolved is not a refusal of the actor.
            Err(error @ OrchestrationError::Denied(reason))
                if reason != DenialReason::TargetUnavailable =>
            {
                Err(error)
            }
            Err(_) => {
                let run = self.run_apply(
                    owner_id,
                    run_id,
                    RunUpdate {
                        cancel_requested: Some(true),
                        ..RunUpdate::default()
                    },
                    tx,
                )?;
                Ok(RunView {
                    run,
                    unverified: vec![if holds_claim {
                        "target_claim"
                    } else {
                        "target_queue"
                    }],
                })
            }
        }
    }

    /// Read the target ticket and bring the run in line with it: completed when the
    /// ticket is, dispatched when the target's dispatcher assigned it, and intervened
    /// when a person or another worker holds or released the claim. A successful read
    /// becomes the run's last confirmed observation; a target that cannot be confirmed
    /// marks the run unreachable and leaves that observation in place as stale.
    pub fn run_sync(
        &self,
        owner_id: &str,
        run_id: &str,
        actor: Option<&MutationActor>,
        tx: &mut Transaction<'_>,
    ) -> Result<RunView, OrchestrationError> {
        // HS2-EZV83C: read the record and the target, and record what was found, with
        // no other operation on this run in between: a handoff or cancel that is half
        // done is waited for, never recorded as someone else's intervention.
        // HS2-RZQFG1: the lock comes before the finished-run answer below, so a sync
        // that finds the run finished by a concurrent one (the server's follower)
        // answers only after that one published its events and the readiness they
        // change: the record is written before its events.
        let _operation = self.run_lock(owner_id, run_id)?;
        let run = self.run(owner_id, run_id)?;
        if run.state.is_terminal() {
            if self.finish_milestone_replacement(owner_id, &run) {
                self.readiness_reevaluate(owner_id, tx.clock.now_ms());
            }
            return Ok(run.into());
        }
        let actor_id = actor.and_then(|actor| actor.id.clone());
        let unreachable = |reason: &'static str, tx: &mut Transaction<'_>| {
            best_effort(
                "run_unreachable_projection",
                Some(owner_id),
                Some(run_id),
                self.run_apply(
                    owner_id,
                    run_id,
                    RunUpdate {
                        unreachable: Some(Some(RunUnreachable {
                            since_ms: tx.clock.now_ms(),
                            reason: reason.into(),
                        })),
                        from_target: true,
                        ..RunUpdate::default()
                    },
                    tx,
                ),
            );
        };
        let target = Self::target_ref(owner_id, &run.target.target_id)?;
        let authorized = match self.authorize(
            &target,
            actor,
            ActionRequest::new(TargetAction::TicketsRead),
            tx,
        ) {
            Ok(authorized) => authorized,
            Err(error) => {
                // Lost access to the target is an outage of the view, not just a refusal.
                if matches!(
                    error,
                    OrchestrationError::Denied(DenialReason::TargetUnavailable)
                ) {
                    unreachable("target_unavailable", tx);
                }
                return Err(error);
            }
        };
        let outcome = (|| {
            let ticket = match self.read_authorized(&authorized, &Self::run_target(&run), tx) {
                Ok(ticket) => ticket,
                // The ticket is gone from the target: nothing is left to supervise.
                Err(OrchestrationError::TargetOperation(TargetOpError::NotFound)) => {
                    return self
                        .run_apply(
                            owner_id,
                            run_id,
                            RunUpdate {
                                to: Some(RunState::Failed),
                                reason: align(&run, &TargetFacts::missing(), tx.clock.now_ms())
                                    .reason
                                    .map(Into::into),
                                actor_id: actor_id.clone(),
                                from_target: true,
                                ..RunUpdate::default()
                            },
                            tx,
                        )
                        .map(RunView::from);
                }
                Err(error) => {
                    unreachable(error.code(), tx);
                    return Err(error);
                }
            };
            let holder = text(&ticket, "claimed_by");
            let lease = field_ms(&ticket, "claim_lease_expires_at");
            let status = text(&ticket, "status").unwrap_or_default();
            let claim_count = claim_count(&ticket);
            // HS2-WBREDM: the alignment rules live in the pure core, shared with
            // reconciliation.
            let aligned = align(
                &run,
                &TargetFacts {
                    exists: true,
                    status: status.into(),
                    claimed_by: holder.map(Into::into),
                    lease_expires_at_ms: lease,
                    claim_count,
                },
                tx.clock.now_ms(),
            );
            let held = if aligned.to == Some(RunState::Completed)
                && self.milestone_run_pending(owner_id, &run.operation_id)?
            {
                self.provisional_milestone_follow(owner_id, None, tx);
                self.milestone_run_pending(owner_id, &run.operation_id)?
            } else {
                false
            };
            let update = RunUpdate {
                to: if held { None } else { aligned.to },
                reason: if held {
                    Some("milestone_evidence_pending".into())
                } else {
                    aligned.reason.map(Into::into)
                },
                worker_id: aligned.worker_id,
                lease_expires_at_ms: aligned.lease_expires_at_ms,
                ..RunUpdate::default()
            };
            let finished = update.to.is_some_and(RunState::is_terminal);
            let updated = self.run_apply(
                owner_id,
                run_id,
                RunUpdate {
                    actor_id: actor_id.clone(),
                    observed: Some(target_observation(&ticket, tx.clock.now_ms())),
                    unreachable: Some(None),
                    from_target: true,
                    ..update
                },
                tx,
            )?;
            if finished {
                self.run_note(owner_id, &updated, "finished", tx);
            }
            Ok(RunView::from(updated))
        })();
        // HS2-2C5N1W: a concurrent sync (the server's follower) finished the run while
        // this one read the target. A sync of a finished run answers the record, so
        // this one does too, rather than `run_not_active`.
        let outcome = match outcome {
            Err(OrchestrationError::Run(RunError::NotActive)) => self
                .run(owner_id, run_id)
                .ok()
                .filter(|run| run.state.is_terminal())
                .map(RunView::from)
                .ok_or(OrchestrationError::Run(RunError::NotActive)),
            other => other,
        };
        self.finish(&target, &authorized, &outcome, tx)?;
        outcome
    }
}
