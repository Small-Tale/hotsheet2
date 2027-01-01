//! Scheduled shell and program commands (HS2-8J7ZRF, `docs/04-core-server-cli.md` §4.6.2).
//!
//! A **Run Command** occurrence reuses the AI schedule's occurrence ticket and skip guard.
//! The scheduler claims that exact ticket, then starts the configured command as an owned
//! background `project-command` Job linked to it. Nothing is interactive: saving the
//! schedule was the command's confirmation. The Job record holds the output and outcome and
//! writes the ticket's result note (HS2-BDH12X).
//!
//! A successful run completes the ticket. A failed, cancelled or lost run leaves it open, so
//! the "open ticket from this command" guard skips later occurrences until someone handles
//! it. An occurrence whose host stopped mid-run settles from its Job record when the Job
//! finished; otherwise it is `delivery_uncertain` and never reruns automatically.

use std::sync::mpsc;
use std::time::Duration;

use hotsheet_jobs::{Job, JobStore, Status as JobStatus, TicketLink};
use hotsheet_model::{NoteActor, NoteKind, Status, Ulid};
use hotsheet_ticketing::command_schedules::{
    CommandDeliveryFailure, CommandDeliveryStage, DeliveryRetry, OccurrenceOutcome,
    OccurrenceResult,
};
use hotsheet_ticketing::commands::{CommandDefinition, CommandKind};
use hotsheet_ticketing::{Settings, ops};

use super::claims;
use super::command_schedules::{emit_changed, records, write_records};
use crate::AppState;
use crate::api_error::ApiError;

/// The actor every scheduler write names, as the AI scheduler's notes already do.
const SCHEDULER_ACTOR: &str = "hotsheet-command-scheduler";
/// The run's claim lease. A renewal thread extends it while the Job runs, so a host that
/// dies mid-run hands the ticket back within one lease.
const LEASE_MINUTES: i64 = 30;
const RENEW_EVERY: Duration = Duration::from_secs(10 * 60);

/// One due occurrence of a shell or program schedule.
pub(super) struct Occurrence<'a> {
    pub(super) reference: &'a str,
    pub(super) checkout: &'a hotsheet_ticketing::checkouts::Checkout,
    pub(super) settings: &'a Settings,
    pub(super) definitions: &'a [CommandDefinition],
    pub(super) command: &'a CommandDefinition,
    pub(super) key: &'a str,
    pub(super) ticket_id: &'a str,
    pub(super) now_ms: i64,
}

/// The claim worker of one occurrence ticket: stable, so restart recovery releases exactly
/// the claim its run took.
fn worker_id(native_id: &str) -> String {
    format!("{SCHEDULER_ACTOR}-{}", native_id.to_ascii_lowercase())
}

fn actor() -> NoteActor {
    NoteActor {
        role: hotsheet_model::AttachmentActorRole::System,
        id: Some(SCHEDULER_ACTOR.into()),
        on_behalf_of: None,
    }
}

/// Apply `change` to the occurrence's history item when it returns true. A concurrent
/// settings writer retries the read; a missing item is no change.
fn update_item(
    settings: &Settings,
    command_id: &str,
    key: &str,
    ticket_id: &str,
    mut change: impl FnMut(&mut OccurrenceResult) -> bool,
) -> Result<bool, ApiError> {
    for _ in 0..4 {
        let prior = records(settings)?;
        let mut next = prior.clone();
        let Some(item) =
            next.iter_mut()
                .find(|record| record.schedule.command_id == command_id)
                .and_then(|record| {
                    record.history.iter_mut().find(|item| {
                        item.key() == key && item.ticket_id.as_deref() == Some(ticket_id)
                    })
                })
        else {
            return Ok(false);
        };
        if !change(item) {
            return Ok(false);
        }
        if write_records(settings, &prior, &next).is_ok() {
            return Ok(true);
        }
    }
    Err(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "scheduled command history changed; retry on next wake",
    ))
}

/// Whether the item is a run in progress: fenced, or started and not yet finished.
fn running(item: &OccurrenceResult) -> bool {
    matches!(
        item.outcome,
        OccurrenceOutcome::DeliveryDispatching | OccurrenceOutcome::Delivered
    ) && item.turn_completed == Some(false)
}

/// Start one due occurrence. A ticket claimed by someone else waits for the next pass.
pub(super) fn deliver(state: &AppState, occurrence: Occurrence<'_>) -> Result<(), ApiError> {
    let Occurrence {
        reference,
        checkout,
        settings,
        command,
        key,
        ticket_id,
        now_ms,
        ..
    } = occurrence;
    let fail = |reason: &'static str, retryable: bool| {
        fail_preparation(state, &occurrence, reason, retryable)
    };
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return fail("ticket_source_unavailable", true);
    };
    let ticket = match entry.resolve(&native_id) {
        Ok(Some(ticket)) => ticket,
        Ok(None) => return fail("ticket_unavailable", false),
        Err(_) => return fail("ticket_unavailable", true),
    };
    if !ticket.status.is_active() {
        return fail("ticket_inactive", false);
    }
    let Ok(focus) = settings.milestone_focus() else {
        return fail("milestone_focus_unavailable", false);
    };
    let worker = worker_id(&ticket.id.to_string());
    let now = crate::now();
    // The claim comes before anything runs (HS2-8J7ZRF).
    match ops::claim_with_options_in_focus(
        &entry.store,
        &ticket.id,
        &now,
        now.plus_minutes(LEASE_MINUTES),
        &worker,
        Some("Scheduled command".into()),
        None,
        ops::ClaimStart::Start,
        Some(&actor()),
        &focus,
    ) {
        Ok(claimed) => state.changed_in(&entry, "claimed", &claimed),
        Err(ops::OpError::ClaimUnavailable {
            reason: "outside focused milestones",
            ..
        }) => return fail("outside_focused_milestones", false),
        Err(ops::OpError::WrongWorker { .. } | ops::OpError::ClaimUnavailable { .. }) => {
            return Ok(());
        }
        Err(_) => return fail("ticket_claim_failed", true),
    }
    let release = || release_claim(state, reference, ticket_id, &worker);
    // Fence before the Job exists: a restart between here and the Job's finish must not
    // run the command again.
    let fenced = update_item(settings, &command.id, key, ticket_id, |item| {
        if !item.delivery_due(now_ms) {
            return false;
        }
        item.outcome = OccurrenceOutcome::DeliveryDispatching;
        item.turn_completed = Some(false);
        if let Some(retry) = &mut item.delivery_retry {
            retry.retry_after_ms = None;
        }
        true
    });
    if !matches!(fenced, Ok(true)) {
        release();
        return fenced.map(|_| ());
    }
    emit_changed(state, &checkout.id, &command.id);
    state.commands.replace_project(
        checkout.id.clone(),
        checkout.root.clone().into(),
        occurrence.definitions.to_vec(),
    );
    let Ok(prepared) = state.commands.prepare_for(&checkout.id, &command.id) else {
        release();
        return fail("command_unavailable", false);
    };
    if state.start_job_watcher().is_err() {
        release();
        return fail("job_watch_unavailable", true);
    }
    let Some((connection_id, native)) = ticket_id.split_once(':') else {
        release();
        return fail("ticket_unavailable", false);
    };
    let link = TicketLink {
        connection_id: connection_id.into(),
        native_id: native.into(),
    };
    let renewal = spawn_renewal(state, reference, ticket_id, &worker);
    let journal = state
        .commands
        .journal_context(hotsheet_process_journal::ProcessJournal::at(
            state.machine_home(),
        ));
    let machine = state.clone();
    let settle_with = Settle {
        state: state.clone(),
        reference: reference.to_owned(),
        checkout_id: checkout.id.clone(),
        settings: checkout.settings(),
        command_id: command.id.clone(),
        key: key.to_owned(),
        ticket_id: ticket_id.to_owned(),
        worker: worker.clone(),
    };
    let started = state.command_jobs.start(
        JobStore::at(state.machine_home()),
        checkout.id.clone(),
        prepared,
        crate::command_jobs::JobLinks {
            ticket: Some(link),
            finished: Some(Box::new(move |job| {
                drop(renewal);
                settle_with.settle(job.as_ref());
            })),
        },
        journal,
        move || super::jobs::announce(&machine),
    );
    match started {
        Ok(view) => {
            // The Job may already have finished and settled the item; only a fenced run
            // records its start.
            let recorded = update_item(settings, &command.id, key, ticket_id, |item| {
                if item.outcome != OccurrenceOutcome::DeliveryDispatching {
                    return false;
                }
                item.outcome = OccurrenceOutcome::Delivered;
                item.job_id = Some(view.job.id.clone());
                true
            })?;
            if recorded {
                emit_changed(state, &checkout.id, &command.id);
            }
            Ok(())
        }
        Err(error) => {
            release();
            let reason = match error {
                crate::command_jobs::StartError::Stopping => "host_stopping",
                crate::command_jobs::StartError::Job(_) => "command_start_failed",
            };
            fail(reason, true)
        }
    }
}

/// Bounded automatic retries for a failure known to precede the run, as the AI scheduler
/// keeps them (HS2-NAB1DA): one minute, then five, then stop.
fn retry_after(previous: Option<DeliveryRetry>, retryable: bool, now_ms: i64) -> DeliveryRetry {
    let failure_count = previous.map_or(1, |retry| retry.failure_count.saturating_add(1));
    let retry_after_ms = match (retryable, failure_count) {
        (true, 1) => Some(now_ms.saturating_add(60_000)),
        (true, 2) => Some(now_ms.saturating_add(300_000)),
        _ => None,
    };
    DeliveryRetry {
        failure_count,
        retry_after_ms,
    }
}

/// Record a failure before the command ran. The ticket stays open and unclaimed.
fn fail_preparation(
    state: &AppState,
    occurrence: &Occurrence<'_>,
    reason: &'static str,
    retryable: bool,
) -> Result<(), ApiError> {
    let now_ms = occurrence
        .now_ms
        .max(jiff::Timestamp::now().as_millisecond());
    let mut stopped = false;
    let changed = update_item(
        occurrence.settings,
        &occurrence.command.id,
        occurrence.key,
        occurrence.ticket_id,
        |item| {
            if item.outcome != OccurrenceOutcome::DeliveryDispatching && !item.delivery_due(now_ms)
            {
                return false;
            }
            let retry = retry_after(item.delivery_retry, retryable, now_ms);
            stopped = retry.retry_after_ms.is_none();
            item.outcome = OccurrenceOutcome::DeliveryFailed;
            item.delivery_retry = Some(retry);
            item.delivery_failure = Some(CommandDeliveryFailure {
                stage: CommandDeliveryStage::Preparation,
                reason: reason.into(),
                provider_limit: None,
            });
            true
        },
    )?;
    if changed {
        emit_changed(state, &occurrence.checkout.id, &occurrence.command.id);
        if stopped && reason != "ticket_inactive" {
            add_note(
                state,
                occurrence.reference,
                occurrence.ticket_id,
                "Scheduled command did not start",
                format!(
                    "The scheduler could not start this command ({reason}). Automatic retries have stopped; run the command or complete this ticket to let the schedule continue."
                ),
            );
        }
    }
    Ok(())
}

/// Keeps the run's claim alive while its Job runs. Dropping the handle stops it.
struct Renewal {
    /// Never sent on: its drop is the stop signal.
    _stop: mpsc::Sender<()>,
}

fn spawn_renewal(state: &AppState, reference: &str, ticket_id: &str, worker: &str) -> Renewal {
    let (stop, stopped) = mpsc::channel::<()>();
    let state = state.clone();
    let reference = reference.to_owned();
    let ticket_id_for_log = ticket_id.to_owned();
    let ticket_id = ticket_id.to_owned();
    let worker = worker.to_owned();
    let spawned = std::thread::Builder::new()
        .name("scheduled-command-claim".into())
        .spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(RENEW_EVERY) {
                let Ok((entry, native_id)) =
                    claims::checkout_claim_entry(&state, &reference, &ticket_id)
                else {
                    continue;
                };
                let Ok(id) = Ulid::from_string(&native_id) else {
                    return;
                };
                let now = crate::now();
                let expires = now.plus_minutes(LEASE_MINUTES);
                if let Ok(ticket) = ops::renew(&entry.store, &id, now, expires, &worker) {
                    state.changed_in(&entry, "renewed", &ticket);
                }
            }
        });
    if let Err(error) = spawned {
        // The run keeps its initial lease; it only loses renewal if it outlives it.
        tracing::warn!(%error, ticket = %ticket_id_for_log, "scheduled command claim renewal did not start");
    }
    Renewal { _stop: stop }
}

/// Release the run's own claim; a claim someone else took is never touched.
fn release_claim(state: &AppState, reference: &str, ticket_id: &str, worker: &str) {
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return;
    };
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return;
    };
    if ticket.claimed_by.as_deref() != Some(worker) {
        return;
    }
    if let Ok(ticket) = ops::release(&entry.store, &ticket.id, crate::now(), worker, false) {
        state.changed_in(&entry, "released", &ticket);
    }
}

fn add_note(state: &AppState, reference: &str, ticket_id: &str, summary: &str, body: String) {
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return;
    };
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return;
    };
    if let Ok(ticket) = ops::add_note_with_metadata(
        &entry.store,
        &ticket.id,
        Ulid::new(),
        crate::now(),
        NoteKind::Regular,
        ops::NoteMetadataInput {
            summary: Some(summary.into()),
            actor: Some(actor()),
            ..ops::NoteMetadataInput::default()
        },
        body,
    ) {
        state.changed_in(&entry, "note_added", &ticket);
    }
}

/// Everything a finished run needs to settle its occurrence, owned so the Job's producer
/// thread can call it.
struct Settle {
    state: AppState,
    reference: String,
    checkout_id: String,
    settings: Settings,
    command_id: String,
    key: String,
    ticket_id: String,
    worker: String,
}

/// The stable reason a run that did not succeed records, or `None` for success.
fn failure_reason(job: Option<&Job>) -> Option<&'static str> {
    match job.map(|job| job.status) {
        Some(JobStatus::Succeeded) => None,
        Some(JobStatus::Cancelled) => Some("command_cancelled"),
        Some(JobStatus::Failed) => Some("command_failed"),
        _ => Some("command_lost"),
    }
}

impl Settle {
    /// Release the claim, complete the ticket on success or explain the open ticket on
    /// failure, and record the outcome. A second settle of the same run changes nothing.
    fn settle(&self, job: Option<&Job>) {
        let reason = failure_reason(job);
        let job_id = job.map(|job| job.id.clone());
        let settled = update_item(
            &self.settings,
            &self.command_id,
            &self.key,
            &self.ticket_id,
            |item| {
                if !running(item) {
                    return false;
                }
                if item.job_id.is_none() {
                    item.job_id.clone_from(&job_id);
                }
                item.delivery_retry = None;
                match reason {
                    None => {
                        item.outcome = OccurrenceOutcome::Delivered;
                        item.turn_completed = Some(true);
                        item.delivery_failure = None;
                    }
                    Some(reason) => {
                        item.outcome = OccurrenceOutcome::DeliveryFailed;
                        item.delivery_retry = Some(DeliveryRetry {
                            failure_count: 1,
                            retry_after_ms: None,
                        });
                        item.delivery_failure = Some(CommandDeliveryFailure {
                            stage: CommandDeliveryStage::AcceptedTurn,
                            reason: reason.into(),
                            provider_limit: None,
                        });
                    }
                }
                true
            },
        );
        release_claim(&self.state, &self.reference, &self.ticket_id, &self.worker);
        if !matches!(settled, Ok(true)) {
            return;
        }
        match reason {
            None => self.complete_ticket(),
            Some(reason) => add_note(
                &self.state,
                &self.reference,
                &self.ticket_id,
                "Scheduled command failed",
                format!(
                    "The scheduled run did not succeed ({reason}); its Job result note has the outcome. This ticket stays open, so the schedule skips later runs until it is completed or closed."
                ),
            ),
        }
        emit_changed(&self.state, &self.checkout_id, &self.command_id);
    }

    fn complete_ticket(&self) {
        let Ok((entry, native_id)) =
            claims::checkout_claim_entry(&self.state, &self.reference, &self.ticket_id)
        else {
            return;
        };
        let Ok(Some(ticket)) = entry.resolve(&native_id) else {
            return;
        };
        if !ticket.status.is_active() {
            return;
        }
        if let Ok(ticket) = ops::update(
            &entry.store,
            &ticket.id,
            crate::now(),
            ops::TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        ) {
            self.state.changed_in(&entry, "updated", &ticket);
        }
    }
}

/// Startup recovery for shell and program occurrences (HS2-8J7ZRF). A run whose Job
/// finished while the host was down settles from the Job record; any other interrupted run
/// becomes `delivery_uncertain`, releases its claim and never reruns automatically. Runs
/// before the AI recovery, which then finds nothing of these left to reconcile.
pub(super) fn reconcile(state: &AppState, reference: &str) -> Result<(), ApiError> {
    let (checkout, settings) = super::project_tools::checkout_settings(state, reference)?;
    let definitions = hotsheet_ticketing::commands::from_settings(&settings)
        .map_err(|error| ApiError::new(axum::http::StatusCode::BAD_REQUEST, error.to_string()))?;
    let jobs = JobStore::at(state.machine_home());
    for record in records(&settings)? {
        let command_run = definitions.iter().any(|command| {
            command.id == record.schedule.command_id && command.kind != CommandKind::Ai
        });
        for item in record.history.iter().filter(|item| running(item)) {
            let Some(ticket_id) = item.ticket_id.as_deref() else {
                continue;
            };
            if !command_run && item.job_id.is_none() {
                continue;
            }
            let worker = ticket_id
                .split_once(':')
                .map(|(_, native)| worker_id(native))
                .unwrap_or_default();
            let settle = Settle {
                state: state.clone(),
                reference: reference.to_owned(),
                checkout_id: checkout.id.clone(),
                settings: checkout.settings(),
                command_id: record.schedule.command_id.clone(),
                key: item.key(),
                ticket_id: ticket_id.to_owned(),
                worker,
            };
            let finished = item
                .job_id
                .as_deref()
                .and_then(|job_id| jobs.get(&checkout.id, job_id).ok())
                .filter(|job| job.status.is_finished());
            if let Some(job) = finished {
                settle.settle(Some(&job));
                continue;
            }
            let marked = update_item(
                &settings,
                &settle.command_id,
                &settle.key,
                ticket_id,
                |item| {
                    if !running(item) {
                        return false;
                    }
                    item.outcome = OccurrenceOutcome::DeliveryUncertain;
                    item.delivery_retry = None;
                    item.delivery_failure = Some(CommandDeliveryFailure {
                        stage: CommandDeliveryStage::Uncertain,
                        reason: "command_uncertain".into(),
                        provider_limit: None,
                    });
                    true
                },
            )?;
            release_claim(state, reference, ticket_id, &settle.worker);
            if marked {
                emit_changed(state, &checkout.id, &settle.command_id);
                add_note(
                    state,
                    reference,
                    ticket_id,
                    "Scheduled command needs reconciliation",
                    "The host stopped before it could confirm whether this scheduled command finished. Check its Job and this ticket before running it again. The scheduler will not rerun it automatically.".into(),
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "scheduled_commands_tests.rs"]
mod tests;
