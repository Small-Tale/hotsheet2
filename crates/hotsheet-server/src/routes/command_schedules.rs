//! Checkout-local AI command schedules (HS2-G5J2E7).

use crate::api_error::ApiError;
use crate::dto::CreateReq;
use crate::events::ChangeEvent;
use crate::routes::checkout_tickets::checkout_source_for_create;
use crate::routes::command_provider_order::{CommandProvider, command_providers};
use crate::routes::permissions::{
    DRIVE_CANDIDATE_UNAVAILABLE, DRIVE_PREPARE_FAILED, DrivenTurnCompletion,
};
use crate::routes::project_tools::checkout_settings;
use crate::routes::providers::{do_provider_create, provider_for};
use crate::routes::ticket_writes::do_create;
use crate::routes::{claims, permissions};
use crate::{AppState, multistore};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use hotsheet_model::Ulid;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::claim_gate;
use hotsheet_ticketing::command_schedules::{
    self, CommandDeliveryFailure, CommandDeliveryStage, CommandSchedule, DeliveryRetry,
    OccurrenceOutcome, OccurrenceResult, Recurrence, ScheduleAction, ScheduleRecord,
};
use hotsheet_ticketing::commands::{self, CommandDefinition, CommandKind};
use hotsheet_ticketing::sync_ai::{ProviderLimit, ProviderLimitKind};
use hotsheet_ticketing::{ApiTicket, Scope, Settings, TicketQuery, ops};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use time::{
    Date, Duration, OffsetDateTime, PrimitiveDateTime, format_description::well_known::Rfc3339,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScheduleInput {
    time_zone: String,
    local_time: String,
    /// Absent or null inherits the command's action (HS2-17Y2EC).
    #[serde(default)]
    action: Option<ScheduleAction>,
    #[serde(default)]
    paused: bool,
    recurrence: Recurrence,
}

#[derive(Debug, Serialize)]
pub(crate) struct ScheduleView {
    schedule: CommandSchedule,
    /// The action the next occurrence performs: the override, else the command's action,
    /// else ticket-only. Absent while the command is unavailable (HS2-17Y2EC).
    #[serde(skip_serializing_if = "Option::is_none")]
    effective_action: Option<ScheduleAction>,
    next_runs: Vec<String>,
    history: Vec<OccurrenceResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<String>,
}

fn invalid(message: impl ToString) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, message.to_string())
}

pub(super) fn emit_changed(state: &AppState, checkout: &str, command_id: &str) {
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: checkout.into(),
        kind: "command_schedules_updated".into(),
        id: command_id.into(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
}

pub(super) fn records(settings: &Settings) -> Result<Vec<ScheduleRecord>, ApiError> {
    command_schedules::from_settings(settings).map_err(invalid)
}

pub(super) fn write_records(
    settings: &Settings,
    prior: &[ScheduleRecord],
    next: &[ScheduleRecord],
) -> Result<(), ApiError> {
    let prior = serde_json::to_value(prior).map_err(invalid)?;
    let next = serde_json::to_value(next).map_err(invalid)?;
    let written = settings
        .set_if(command_schedules::SETTING, next, Scope::Local, |current| {
            current.cloned().unwrap_or_else(|| serde_json::json!([])) == prior
        })
        .map_err(invalid)?;
    if written {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "command schedules changed; reload and retry",
        ))
    }
}

fn view(
    record: ScheduleRecord,
    now: Timestamp,
    command: Option<&CommandDefinition>,
) -> Result<ScheduleView, ApiError> {
    // HS2-8J7ZRF: a command whose kind changed under an incompatible override waits, like a
    // missing one, until the schedule is saved again.
    let mismatch = command.is_some_and(|command| {
        command_schedules::check_action(command.kind, record.schedule.action).is_err()
    });
    let command = command.filter(|_| !mismatch);
    let available = command.is_some();
    let next_runs = if available {
        next_runs(&record.schedule, now)?
    } else {
        Vec::new()
    };
    Ok(ScheduleView {
        effective_action: command.map(|command| record.schedule.effective_action_for(command)),
        schedule: record.schedule,
        next_runs,
        history: record.history,
        unavailable: (!available).then(|| {
            if mismatch {
                "The schedule's action does not suit this command; save the schedule again".into()
            } else {
                "Command is missing".into()
            }
        }),
    })
}

fn next_runs(schedule: &CommandSchedule, now: Timestamp) -> Result<Vec<String>, ApiError> {
    Ok(command_schedules::saving::next_runs(schedule, now, 3)
        .map_err(invalid)?
        .into_iter()
        .map(|instant| instant.to_string())
        .collect())
}

fn local_date(zone: &TimeZone, now: Timestamp) -> Result<Date, ApiError> {
    command_schedules::zoned::local_date(zone, now).map_err(invalid)
}

/// HS2-KXKA7X: the schedule's recurrence as the shared host engine reads it.
fn zoned(schedule: &CommandSchedule) -> command_schedules::zoned::Zoned<'_> {
    command_schedules::zoned::Zoned {
        time_zone: &schedule.time_zone,
        local_time: &schedule.local_time,
        recurrence: &schedule.recurrence,
    }
}

/// Resolve a local date and time. A gap advances to the first valid minute; a fold
/// chooses its first occurrence. The occurrence's calendar date remains its identity.
pub(crate) fn occurrence_instant(
    schedule: &CommandSchedule,
    date: Date,
) -> Result<Timestamp, ApiError> {
    zoned(schedule).date_instant(date).map_err(invalid)
}

fn local_now(zone: &TimeZone, now: Timestamp) -> Result<PrimitiveDateTime, ApiError> {
    command_schedules::zoned::local_now(zone, now).map_err(invalid)
}

/// Resolve sub-day slots to instants (HS2-29V4ZG), through the shared host engine.
fn sub_day_instants(
    schedule: &CommandSchedule,
    zone: &TimeZone,
    after: PrimitiveDateTime,
    through: PrimitiveDateTime,
    limit: usize,
) -> Result<Vec<(PrimitiveDateTime, Timestamp)>, ApiError> {
    zoned(schedule)
        .sub_day_instants(zone, after, through, limit)
        .map_err(invalid)
}

const SUB_DAY_MARGIN: Duration = command_schedules::zoned::SUB_DAY_MARGIN;

fn next_sub_day_instants(
    schedule: &CommandSchedule,
    now: Timestamp,
    count: usize,
) -> Result<Vec<(PrimitiveDateTime, Timestamp)>, ApiError> {
    zoned(schedule)
        .next_sub_day_instants(now, count)
        .map_err(invalid)
}

pub(crate) async fn list(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<Vec<ScheduleView>>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    let definitions = commands::from_settings(&settings).map_err(invalid)?;
    let mut result = Vec::new();
    for record in records(&settings)? {
        let command = definitions
            .iter()
            .find(|command| command.id == record.schedule.command_id);
        result.push(view(record, Timestamp::now(), command)?);
    }
    Ok(Json(result))
}

/// Preview the draft's next three instants before it is saved.
pub(crate) async fn preview(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(input): Json<ScheduleInput>,
) -> Result<Json<serde_json::Value>, ApiError> {
    checkout_settings(&state, &reference)?;
    let schedule = CommandSchedule {
        command_id: "preview".into(),
        time_zone: input.time_zone,
        local_time: input.local_time,
        action: input.action,
        paused: input.paused,
        recurrence: input.recurrence,
    };
    schedule.validate().map_err(invalid)?;
    let zone = hotsheet_ticketing::zone_database::named(&schedule.time_zone).map_err(invalid)?;
    if zone.is_unknown() {
        return Err(invalid("unknown time zone"));
    }
    Ok(Json(
        serde_json::json!({"next_runs": next_runs(&schedule, Timestamp::now())?}),
    ))
}

pub(crate) async fn put(
    State(state): State<AppState>,
    Path((reference, command_id)): Path<(String, String)>,
    Json(input): Json<ScheduleInput>,
) -> Result<Json<ScheduleView>, ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let definitions = commands::from_settings(&settings).map_err(invalid)?;
    let Some(command) = definitions.iter().find(|command| command.id == command_id) else {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "schedules require an existing command",
        ));
    };
    // HS2-8J7ZRF: shell and program schedules run the command or create a ticket only.
    command_schedules::check_action(command.kind, input.action)
        .map_err(|reason| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, reason))?;
    let schedule = CommandSchedule {
        command_id: command_id.clone(),
        time_zone: input.time_zone,
        local_time: input.local_time,
        action: input.action,
        paused: input.paused,
        recurrence: input.recurrence,
    };
    // The same save the CLI's server-less fallback makes (HS2-ZYWCKS).
    let prior = records(&settings)?;
    let (next, record) =
        command_schedules::saving::upsert(&prior, schedule, Timestamp::now()).map_err(invalid)?;
    write_records(&settings, &prior, &next)?;
    state.command_schedule_kick.notify_one();
    emit_changed(&state, &checkout.id, &command_id);
    Ok(Json(view(record, Timestamp::now(), Some(command))?))
}

pub(crate) async fn delete(
    State(state): State<AppState>,
    Path((reference, command_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let prior = records(&settings)?;
    let next: Vec<_> = prior
        .iter()
        .filter(|record| record.schedule.command_id != command_id)
        .cloned()
        .collect();
    if next.len() != prior.len() {
        write_records(&settings, &prior, &next)?;
        state.command_schedule_kick.notify_one();
        emit_changed(&state, &checkout.id, &command_id);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// How a manual or headless AI command run ended (HS2-17Y2EC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AiRunDelivery {
    /// Create Ticket Only: the ticket is queued for any worker.
    Queued,
    /// The selected session claimed the ticket and accepted its turn.
    Started,
    /// The ticket exists, but no session could take it; `reason` says why.
    Failed,
}

#[derive(Debug, Serialize)]
pub(crate) struct AiRunView {
    action: ScheduleAction,
    delivery: AiRunDelivery,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    ticket: ApiTicket,
    run: crate::commands::CommandRun,
}

/// Run an AI command's configured action (HS2-17Y2EC): create its command ticket, then for a
/// session action claim that exact ticket under the selected session worker and hand it off
/// through the same path a scheduled occurrence uses. A command without an action runs as
/// **Create Ticket Only** here; the client's legacy click adds its idle-session signal itself.
pub(crate) async fn run_ai(
    State(state): State<AppState>,
    Path((reference, command_id)): Path<(String, String)>,
) -> Result<Json<AiRunView>, ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let definitions = commands::from_settings(&settings).map_err(invalid)?;
    let Some(command) = definitions
        .iter()
        .find(|command| command.id == command_id && command.kind == CommandKind::Ai)
        .cloned()
    else {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "only an existing AI command can run an AI action",
        ));
    };
    let action = command_schedules::resolve_action(None, command.action);
    let ticket = {
        let state = state.clone();
        let reference = reference.clone();
        let command = command.clone();
        tokio::task::spawn_blocking(move || {
            let source = checkout_source_for_create(&state, &reference, None)?;
            let ticket = create_occurrence_ticket(&state, &reference, &source, &command, None)?;
            // Each run also tidies earlier completed tickets no change event reached (HS2-27C161).
            crate::command_cleanup::sweep(&state, &source.connection_id, &command);
            Ok::<_, ApiError>(ticket)
        })
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??
    };
    let (delivery, failure, tool, pending) = if action == ScheduleAction::CreateTicket {
        (AiRunDelivery::Queued, None, None, None)
    } else {
        match deliver_one(
            &state,
            DeliveryTarget {
                reference: &reference,
                project: &checkout.root,
                settings: &settings,
                command: &command,
                action,
                ticket_id: &ticket.qualified_id,
                ticket_slug: &ticket.slug,
                occurrence_date: None,
                prompt: None,
                keep_status: false,
                hold_claim: true,
                now_ms: Timestamp::now().as_millisecond(),
            },
        )
        .await
        {
            DeliveryAttempt::Accepted(accepted) => (
                AiRunDelivery::Started,
                None,
                Some(accepted.tool.clone()),
                Some(accepted),
            ),
            DeliveryAttempt::AwaitClaim => (
                AiRunDelivery::Failed,
                Some(DeliveryFailure::preparation("ticket_claimed", false)),
                None,
                None,
            ),
            DeliveryAttempt::Failed(failure) => (AiRunDelivery::Failed, Some(failure), None, None),
        }
    };
    state.commands.replace_project(
        checkout.id.clone(),
        checkout.root.clone().into(),
        definitions,
    );
    let run = state
        .commands
        .record_launch_with_failure_for(
            &checkout.id,
            &command_id,
            crate::commands::CommandLaunch {
                kind: crate::commands::LaunchKind::Ai,
                ticket_id: Some(ticket.id.clone()),
                ticket_slug: Some(ticket.slug.clone()),
                tool,
                terminal_id: None,
                terminal_label: None,
            },
            failure.map(DeliveryFailure::diagnostic),
        )
        .map_err(invalid);
    if let Some(failure) = failure {
        note_manual_failure(&state, &reference, &ticket.qualified_id, failure);
    }
    if let Some(accepted) = pending {
        let ticket_id = ticket.qualified_id.clone();
        let ticket_slug = ticket.slug.clone();
        let run_id = run.as_ref().ok().map(|run| run.id.clone());
        tokio::spawn(async move {
            let target = DeliveryTarget {
                reference: &reference,
                project: &checkout.root,
                settings: &settings,
                command: &command,
                action,
                ticket_id: &ticket_id,
                ticket_slug: &ticket_slug,
                occurrence_date: None,
                prompt: None,
                keep_status: false,
                hold_claim: true,
                now_ms: Timestamp::now().as_millisecond(),
            };
            let result = wait_for_delivery(&state, &target, accepted, |tool| {
                if let Some(id) = &run_id {
                    state.commands.set_delivery_tool(id, tool);
                }
            })
            .await;
            if let Err((failure, claim)) = result {
                if let Some(id) = run_id {
                    state
                        .commands
                        .set_delivery_failure(&id, failure.diagnostic());
                }
                note_manual_failure(&state, &reference, &ticket_id, failure);
                if let Some(claim) = claim {
                    release_delivery_claim(&state, &reference, &ticket_id, &claim).await;
                }
            }
        });
    }
    Ok(Json(AiRunView {
        action,
        delivery,
        reason: failure.map(|failure| failure.reason),
        ticket,
        run: run?,
    }))
}

/// What an automation rule's session start reports (HS2-DFC0T3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TicketSessionStart {
    /// A session accepted its turn on this AI tool. HS2-0AK8SE: a background session holds no
    /// work claim while it runs; a terminal session holds its terminal's claim.
    Started { tool: String },
    /// No session could take it; the reason is a stable delivery code.
    Failed { reason: &'static str },
}

/// The AI command a ticket session runs: a saved command by id (HS2-DFC0T3), or one an
/// automation rule builds from its own instructions (HS2-V34WMB). An inline command is never
/// added to the project's commands, so its session joins no command's run history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandSource<'a> {
    Saved(&'a str),
    Inline(Box<CommandDefinition>),
}

/// A ticket session's AI command resolved: its checkout, the checkout's settings, and the
/// providers to try in order (HS2-DFC0T3, HS2-NEHY0F).
pub(crate) struct TicketCommand {
    pub(crate) checkout: hotsheet_ticketing::checkouts::Checkout,
    pub(crate) settings: Settings,
    pub(crate) command: CommandDefinition,
    /// Every command of the checkout, for the run history.
    pub(crate) definitions: Vec<CommandDefinition>,
    pub(crate) candidates: Vec<CommandProvider>,
}

impl CommandSource<'_> {
    /// Whether this is one of the project's saved commands, whose runs join its history.
    pub(crate) fn is_saved(&self) -> bool {
        matches!(self, Self::Saved(_))
    }
}

/// Resolve `source`'s AI command for checkout `reference` and its providers: the project's
/// ordered tools with their backups, or only `tool` when one is named. The error is a stable
/// delivery reason code.
pub(crate) async fn ticket_command(
    state: &AppState,
    reference: &str,
    source: CommandSource<'_>,
    tool: Option<&str>,
) -> Result<TicketCommand, &'static str> {
    let (checkout, settings) =
        checkout_settings(state, reference).map_err(|_| "checkout_unavailable")?;
    let definitions = commands::from_settings(&settings).map_err(|_| "command_unavailable")?;
    let command = match source {
        CommandSource::Saved(command_id) => definitions
            .iter()
            .find(|command| command.id == command_id && command.kind == CommandKind::Ai)
            .cloned()
            .ok_or("command_unavailable")?,
        CommandSource::Inline(command) if command.kind == CommandKind::Ai => *command,
        CommandSource::Inline(_) => return Err("command_unavailable"),
    };
    let candidates = command_providers(state, &settings, &command, tool)
        .await
        .map_err(|_| "ai_provider_unavailable")?;
    Ok(TicketCommand {
        checkout,
        settings,
        command,
        definitions,
        candidates,
    })
}

/// Start an AI session with an AI command for an existing ticket (HS2-DFC0T3, HS2-V34WMB):
/// the session claims that exact ticket and receives `prompt`, through the same provider
/// order, claim fence, backup and failure notes as a manual AI command run. `tool` narrows the
/// candidates to one AI tool. Nothing is created: the rule's ticket is the one worked.
///
/// HS2-0AK8SE: the session holds no work claim while it runs. The launch claim only fences the
/// start and is handed back before the turn is sent, so a worker can claim the ticket while the
/// session sets a milestone or other fields. A started session also returns its turn's waiter,
/// which ends with the turn after releasing any claim the session's worker took for itself.
pub(crate) async fn start_ai_session_for_ticket(
    state: &AppState,
    reference: &str,
    source: CommandSource<'_>,
    ticket_id: &str,
    ticket_slug: &str,
    tool: Option<&str>,
    prompt: &str,
) -> (TicketSessionStart, Option<tokio::task::JoinHandle<()>>) {
    let saved = source.is_saved();
    let TicketCommand {
        checkout,
        settings,
        command,
        definitions,
        candidates,
    } = match ticket_command(state, reference, source, tool).await {
        Ok(resolved) => resolved,
        Err(reason) => return (TicketSessionStart::Failed { reason }, None),
    };
    let target = DeliveryTarget {
        reference,
        project: &checkout.root,
        settings: &settings,
        command: &command,
        action: ScheduleAction::NewAiSession,
        ticket_id,
        ticket_slug,
        occurrence_date: None,
        now_ms: Timestamp::now().as_millisecond(),
        prompt: Some(prompt),
        keep_status: true,
        hold_claim: false,
    };
    let attempt = try_command_providers(state, &target, candidates.into_iter(), false).await;
    let (start, failure, pending) = match attempt {
        DeliveryAttempt::Accepted(accepted) => (
            TicketSessionStart::Started {
                tool: accepted.tool.clone(),
            },
            None,
            Some(accepted),
        ),
        DeliveryAttempt::AwaitClaim => {
            let failure = DeliveryFailure::preparation("ticket_claimed", false);
            (
                TicketSessionStart::Failed {
                    reason: failure.reason,
                },
                Some(failure),
                None,
            )
        }
        DeliveryAttempt::Failed(failure) => (
            TicketSessionStart::Failed {
                reason: failure.reason,
            },
            Some(failure),
            None,
        ),
    };
    // Only a saved command has a run history to join (HS2-V34WMB).
    let run = saved.then(|| {
        state.commands.replace_project(
            checkout.id.clone(),
            checkout.root.clone().into(),
            definitions,
        );
        state.commands.record_launch_with_failure_for(
            &checkout.id,
            &command.id,
            crate::commands::CommandLaunch {
                kind: crate::commands::LaunchKind::Ai,
                ticket_id: ticket_id
                    .split_once(':')
                    .map(|(_, native)| native.to_owned()),
                ticket_slug: Some(ticket_slug.to_owned()),
                tool: match &start {
                    TicketSessionStart::Started { tool } => Some(tool.clone()),
                    TicketSessionStart::Failed { .. } => None,
                },
                terminal_id: None,
                terminal_label: None,
            },
            failure.map(DeliveryFailure::diagnostic),
        )
    });
    if let Some(failure) = failure {
        note_manual_failure(state, reference, ticket_id, failure);
    }
    let turn = pending.map(|accepted| {
        let state = state.clone();
        let reference = reference.to_owned();
        let ticket_id = ticket_id.to_owned();
        let ticket_slug = ticket_slug.to_owned();
        let prompt = prompt.to_owned();
        let run_id = run.and_then(Result::ok).map(|run| run.id);
        tokio::spawn(async move {
            let target = DeliveryTarget {
                reference: &reference,
                project: &checkout.root,
                settings: &settings,
                command: &command,
                action: ScheduleAction::NewAiSession,
                ticket_id: &ticket_id,
                ticket_slug: &ticket_slug,
                occurrence_date: None,
                now_ms: Timestamp::now().as_millisecond(),
                prompt: Some(&prompt),
                keep_status: true,
                hold_claim: false,
            };
            let result = wait_for_delivery(&state, &target, accepted, |tool| {
                if let Some(id) = &run_id {
                    state.commands.set_delivery_tool(id, tool);
                }
            })
            .await;
            let worker = match result {
                Ok(delivered) => Some(delivered.worker),
                Err((failure, claim)) => {
                    if let Some(id) = run_id {
                        state
                            .commands
                            .set_delivery_failure(&id, failure.diagnostic());
                    }
                    note_manual_failure(&state, &reference, &ticket_id, failure);
                    claim.map(|claim| claim.worker)
                }
            };
            // HS2-0AK8SE: the turn is over, so nothing the session's worker still holds on the
            // ticket may block a worker until its lease runs out.
            if let Some(worker) = worker {
                release_worker_claim(&state, &reference, &ticket_id, &worker).await;
            }
        })
    });
    (start, turn)
}

fn note_manual_failure(
    state: &AppState,
    reference: &str,
    ticket_id: &str,
    failure: DeliveryFailure,
) {
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return;
    };
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return;
    };
    let guidance = match failure.stage {
        CommandDeliveryStage::Preparation => "The ticket stays queued for any worker.",
        CommandDeliveryStage::AcceptedTurn | CommandDeliveryStage::Uncertain => {
            "Review the ticket and provider session before resuming."
        }
    };
    if let Ok(ticket) = ops::add_note_with_metadata(
        &entry.store,
        &ticket.id,
        hotsheet_model::Ulid::new(),
        crate::now(),
        hotsheet_model::NoteKind::Regular,
        ops::NoteMetadataInput {
            summary: Some(
                match failure.stage {
                    CommandDeliveryStage::Preparation => "AI command session did not start",
                    CommandDeliveryStage::AcceptedTurn => "AI command turn failed",
                    CommandDeliveryStage::Uncertain => "AI command turn outcome is uncertain",
                }
                .into(),
            ),
            actor: Some(hotsheet_model::NoteActor {
                role: hotsheet_model::AttachmentActorRole::System,
                id: Some("hotsheet-command-runner".into()),
                on_behalf_of: None,
            }),
            ..ops::NoteMetadataInput::default()
        },
        format!("{} {guidance}", failure.description()),
    ) {
        state.changed_in(&entry, "note_added", &ticket);
    }
}

fn query_tag(
    state: &AppState,
    source_id: &str,
    tag: String,
    open_only: bool,
) -> Result<Option<ApiTicket>, ApiError> {
    provider_for(state, source_id)?
        .query(&TicketQuery {
            tags: vec![tag.clone()],
            open_only,
            ..TicketQuery::default()
        })
        .map(|tickets| {
            tickets.into_iter().find(|ticket| {
                ticket.tags.iter().any(|candidate| candidate == &tag)
                    && (!open_only
                        || !matches!(
                            ticket.status,
                            hotsheet_model::Status::Completed
                                | hotsheet_model::Status::Verified
                                | hotsheet_model::Status::Deleted
                                | hotsheet_model::Status::Archive
                                | hotsheet_model::Status::Moved
                        ))
            })
        })
        .map_err(|error| ApiError::new(StatusCode::BAD_GATEWAY, error.to_string()))
}

/// A command ticket carries the command provenance tag; a scheduled one also carries its
/// occurrence identity, and a manual or headless run (HS2-17Y2EC) has none.
fn create_occurrence_ticket(
    state: &AppState,
    reference: &str,
    source: &hotsheet_ticketing::checkouts::TicketSource,
    command: &CommandDefinition,
    occurrence_tag: Option<String>,
) -> Result<ApiTicket, ApiError> {
    let req = CreateReq {
        title: command.title.trim().into(),
        category: Some("task".into()),
        priority: Some("highest".into()),
        status: Some("not_started".into()),
        details: command.prompt.as_deref().map(str::trim).map(str::to_owned),
        tags: Some(
            std::iter::once(command_schedules::command_tag(&command.id))
                .chain(occurrence_tag)
                .collect(),
        ),
        up_next: Some(true),
        blocked_by: None,
        follow_up_to: None,
        group: None,
        group_resolved: false,
        actor: None,
        on_behalf_of: None,
        due_on: None,
        milestone: None,
        milestone_resolved: false,
    };
    if source.is_native_store() {
        let entry = state.hosted_source(source).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                format!("checkout {reference} has an unhosted ticket source"),
            )
        })?;
        do_create(state, &entry, req)
    } else {
        // HS2-K9H38S: a provider without Up Next refuses it, so queue the command ticket only
        // where the provider can hold that state.
        let up_next = provider_for(state, &source.connection_id)?
            .descriptor()
            .capabilities
            .up_next;
        do_provider_create(
            state,
            &source.connection_id,
            CreateReq {
                up_next: Some(up_next),
                ..req
            },
        )
    }
}

/// Reuse the occurrence's ticket, skip when the command already has an open ticket, or
/// create the occurrence ticket. Shared by date and sub-day recurrences (HS2-29V4ZG).
fn occurrence_ticket(
    state: &AppState,
    reference: &str,
    schedule: &CommandSchedule,
    command: &CommandDefinition,
    occurrence_tag: String,
) -> Result<(ApiTicket, command_schedules::OccurrenceOutcome), ApiError> {
    let source = checkout_source_for_create(state, reference, None)?;
    // Each occurrence also tidies earlier completed tickets no change event reached (HS2-27C161).
    crate::command_cleanup::sweep(state, &source.connection_id, command);
    // HS2-17Y2EC: the schedule's override, else the command's action, else ticket-only.
    let queued = if schedule.effective_action_for(command) == ScheduleAction::CreateTicket {
        command_schedules::OccurrenceOutcome::Created
    } else {
        command_schedules::OccurrenceOutcome::DeliveryPending
    };
    if let Some(ticket) = query_tag(state, &source.connection_id, occurrence_tag.clone(), false)? {
        return Ok((ticket, queued));
    }
    if let Some(ticket) = query_tag(
        state,
        &source.connection_id,
        command_schedules::command_tag(&schedule.command_id),
        true,
    )? {
        return Ok((
            ticket,
            command_schedules::OccurrenceOutcome::SkippedOpenTicket,
        ));
    }
    Ok((
        create_occurrence_ticket(state, reference, &source, command, Some(occurrence_tag))?,
        queued,
    ))
}

/// Evaluate one sub-day schedule (HS2-29V4ZG). Missed slots coalesce into the latest due
/// slot, so a host that was offline runs once on return instead of replaying a backlog.
/// The overlap policy is the date kinds' `skipped_open_ticket`; consecutive skips against
/// the same open ticket record one history entry so the bounded history stays useful.
fn process_sub_day(
    state: &AppState,
    reference: &str,
    checkout_id: &str,
    settings: &Settings,
    snapshot: &ScheduleRecord,
    command: &CommandDefinition,
    now: Timestamp,
) -> Result<Option<Timestamp>, ApiError> {
    let schedule = &snapshot.schedule;
    let zone = hotsheet_ticketing::zone_database::named(&schedule.time_zone).map_err(invalid)?;
    let local = local_now(&zone, now)?;
    let cursor = snapshot.sub_day_cursor();
    let due = match cursor {
        Some(cursor) => {
            let after = cursor.max(local.saturating_sub(Duration::days(2)));
            // Two days and the margin at the five-minute floor is under 650 slots.
            sub_day_instants(
                schedule,
                &zone,
                after,
                local.saturating_add(SUB_DAY_MARGIN),
                2048,
            )?
            .into_iter()
            .rfind(|(_, instant)| *instant <= now)
        }
        None => None,
    };
    if due.is_some() || cursor.is_none() {
        // A record written without a cursor (for example through `settings set`) starts
        // at the current local minute rather than backfilling earlier slots.
        let (slot, ticket) = match due {
            Some((slot, _)) => {
                let date = slot.date().to_string();
                let time = command_schedules::format_local_time(slot.time());
                let tag = command_schedules::occurrence_tag_at(&schedule.command_id, &date, &time);
                (
                    slot,
                    Some(occurrence_ticket(state, reference, schedule, command, tag)?),
                )
            }
            None => (local.replace_second(0).map_err(invalid)?, None),
        };
        let date = slot.date().to_string();
        let time = command_schedules::format_local_time(slot.time());
        // Re-read after the side effect; a concurrent edit must not be overwritten.
        let prior = records(settings)?;
        let mut next = prior.clone();
        if let Some(record) = next
            .iter_mut()
            .find(|record| record.schedule.command_id == schedule.command_id)
            && record.schedule == *schedule
        {
            record.last_processed_date = Some(date.clone());
            record.last_processed_time = Some(time.clone());
            if let Some((ticket, outcome)) = ticket {
                let key = command_schedules::occurrence_key(&date, Some(&time));
                let repeated_skip = outcome
                    == command_schedules::OccurrenceOutcome::SkippedOpenTicket
                    && record.history.last().is_some_and(|last| {
                        last.outcome == command_schedules::OccurrenceOutcome::SkippedOpenTicket
                            && last.ticket_id.as_deref() == Some(ticket.qualified_id.as_str())
                    });
                if !repeated_skip && !record.history.iter().any(|item| item.key() == key) {
                    record.history.push(OccurrenceResult {
                        occurrence_date: date,
                        occurrence_time: Some(time),
                        outcome,
                        ticket_id: Some(ticket.qualified_id),
                        ticket_slug: Some(ticket.slug),
                        turn_completed: (schedule.effective_action_for(command)
                            != ScheduleAction::CreateTicket)
                            .then_some(false),
                        delivery_retry: None,
                        delivery_failure: None,
                        delivery_tool: None,
                        job_id: None,
                    });
                    if record.history.len() > command_schedules::HISTORY_LIMIT {
                        record.history.remove(0);
                    }
                }
            }
            write_records(settings, &prior, &next)?;
            emit_changed(state, checkout_id, &schedule.command_id);
        }
    }
    Ok(next_sub_day_instants(schedule, now, 1)?
        .first()
        .map(|(_, instant)| *instant))
}

/// One durable evaluation pass. A ticket carries its occurrence identity before the
/// local cursor advances, so a crash between create and cursor write reuses it.
pub(crate) fn process_checkout(
    state: &AppState,
    reference: &str,
    now: Timestamp,
) -> Result<Option<Timestamp>, ApiError> {
    let (checkout, settings) = checkout_settings(state, reference)?;
    let definitions = commands::from_settings(&settings).map_err(invalid)?;
    let mut next_wake = None;
    for snapshot in records(&settings)? {
        let schedule = &snapshot.schedule;
        if schedule.paused {
            continue;
        }
        let Some(command) = definitions
            .iter()
            .find(|command| command.id == schedule.command_id)
            .filter(|command| {
                command_schedules::check_action(command.kind, schedule.action).is_ok()
            })
        else {
            // Preserve the schedule and history if its command is edited or deleted, or its
            // kind no longer suits the schedule's action (HS2-8J7ZRF).
            continue;
        };
        if schedule.recurrence.kind.is_sub_day() {
            if let Some(instant) = process_sub_day(
                state,
                reference,
                &checkout.id,
                &settings,
                &snapshot,
                command,
                now,
            )? {
                next_wake =
                    Some(next_wake.map_or(instant, |previous: Timestamp| previous.min(instant)));
            }
            continue;
        }
        let zone =
            hotsheet_ticketing::zone_database::named(&schedule.time_zone).map_err(invalid)?;
        let today = local_date(&zone, now)?;
        let after = snapshot
            .last_processed_date
            .as_deref()
            .map(command_schedules::parse_date)
            .transpose()
            .map_err(invalid)?
            .unwrap_or_else(|| today.previous_day().unwrap_or(today));
        let through = today.next_day().unwrap_or(today);
        let dates = command_schedules::dates_through(&schedule.recurrence, after, through, 65)
            .map_err(invalid)?;
        let full_batch = dates.len() == 65;
        for date in dates {
            let instant = occurrence_instant(schedule, date)?;
            if instant > now {
                next_wake =
                    Some(next_wake.map_or(instant, |previous: Timestamp| previous.min(instant)));
                break;
            }
            let occurrence_tag =
                command_schedules::occurrence_tag(&schedule.command_id, &date.to_string());
            let (ticket, outcome) =
                occurrence_ticket(state, reference, schedule, command, occurrence_tag)?;
            // Re-read after the side effect; a concurrent edit must not be overwritten.
            let prior = records(&settings)?;
            let mut next = prior.clone();
            let Some(record) = next
                .iter_mut()
                .find(|record| record.schedule.command_id == schedule.command_id)
            else {
                break;
            };
            if record.schedule != *schedule {
                break;
            }
            let date_string = date.to_string();
            record.last_processed_date = Some(date_string.clone());
            if !record
                .history
                .iter()
                .any(|item| item.occurrence_date == date_string)
            {
                record.history.push(OccurrenceResult {
                    occurrence_date: date_string,
                    occurrence_time: None,
                    outcome,
                    ticket_id: Some(ticket.qualified_id),
                    ticket_slug: Some(ticket.slug),
                    turn_completed: (schedule.effective_action_for(command)
                        != ScheduleAction::CreateTicket)
                        .then_some(false),
                    delivery_retry: None,
                    delivery_failure: None,
                    delivery_tool: None,
                    job_id: None,
                });
                if record.history.len() > command_schedules::HISTORY_LIMIT {
                    record.history.remove(0);
                }
            }
            write_records(&settings, &prior, &next)?;
            emit_changed(state, &checkout.id, &schedule.command_id);
        }
        if full_batch {
            // Large offline backlogs continue promptly, without skipping occurrences.
            next_wake = Some(now);
        }
        let after = today;
        let future = after
            .checked_add(Duration::days(366 * 20))
            .unwrap_or(Date::MAX);
        if let Some(date) = command_schedules::dates_through(&schedule.recurrence, after, future, 1)
            .map_err(invalid)?
            .first()
        {
            let instant = occurrence_instant(schedule, *date)?;
            next_wake =
                Some(next_wake.map_or(instant, |previous: Timestamp| previous.min(instant)));
        }
    }
    Ok(next_wake)
}

/// A refused claim is not a delivery failure: another worker owns the exact ticket.
enum DeliveryAttempt {
    Accepted(AcceptedDelivery),
    AwaitClaim,
    Failed(DeliveryFailure),
}

struct AcceptedDelivery {
    completed: tokio::sync::oneshot::Receiver<DrivenTurnCompletion>,
    claim: DeliveryClaim,
    tool: String,
    remaining: std::vec::IntoIter<CommandProvider>,
}

/// A delivered turn that ended: the AI tool that ran it and its session's worker id.
struct DeliveredTurn {
    tool: String,
    worker: String,
}

impl DeliveredTurn {
    fn of(tool: String, claim: DeliveryClaim) -> Self {
        Self {
            tool,
            worker: claim.worker,
        }
    }
}

struct DeliveryClaim {
    worker: String,
    attempt: Ulid,
    ticket: Ulid,
    store: String,
    store_instance: Option<String>,
}

#[derive(Clone, Copy)]
struct DeliveryFailure {
    reason: &'static str,
    retryable: bool,
    stage: CommandDeliveryStage,
    provider_limit: Option<ProviderLimit>,
}

impl DeliveryFailure {
    fn preparation(reason: &'static str, retryable: bool) -> Self {
        Self {
            reason,
            retryable,
            stage: CommandDeliveryStage::Preparation,
            provider_limit: None,
        }
    }

    fn accepted_turn(provider_limit: Option<ProviderLimit>) -> Self {
        Self {
            reason: "ai_turn_failed",
            retryable: false,
            stage: CommandDeliveryStage::AcceptedTurn,
            provider_limit,
        }
    }

    fn uncertain() -> Self {
        Self {
            reason: "ai_turn_uncertain",
            retryable: false,
            stage: CommandDeliveryStage::Uncertain,
            provider_limit: None,
        }
    }

    fn diagnostic(self) -> CommandDeliveryFailure {
        CommandDeliveryFailure {
            stage: self.stage,
            reason: self.reason.into(),
            provider_limit: self.provider_limit,
        }
    }

    fn description(self) -> String {
        let stage = match self.stage {
            CommandDeliveryStage::Preparation => {
                "The AI command session could not take this ticket"
            }
            CommandDeliveryStage::AcceptedTurn => {
                "The AI session accepted the command, but its turn failed"
            }
            CommandDeliveryStage::Uncertain => {
                "The host could not confirm whether the AI command turn finished"
            }
        };
        let mut message = format!("{stage} ({}).", self.reason);
        if let Some(limit) = self.provider_limit {
            let reason = match limit.kind {
                ProviderLimitKind::RateLimit => "a request rate limit",
                ProviderLimitKind::UsageLimit => "an account usage limit",
            };
            message.push_str(&format!(" The provider reported {reason}."));
            if let Some(reset) = limit
                .resets_at_ms
                .and_then(|ms| {
                    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
                })
                .and_then(|reset| reset.format(&Rfc3339).ok())
            {
                message.push_str(&format!(" The provider reported a reset at {reset}."));
            }
        }
        message
    }

    fn retry(reason: &'static str) -> DeliveryAttempt {
        DeliveryAttempt::Failed(Self::preparation(reason, true))
    }

    fn stop(reason: &'static str) -> DeliveryAttempt {
        DeliveryAttempt::Failed(Self::preparation(reason, false))
    }

    fn from_api(reason: &'static str, error: ApiError) -> DeliveryAttempt {
        if error.has_code(DRIVE_PREPARE_FAILED) {
            return Self::retry(reason);
        }
        match error.status {
            StatusCode::BAD_REQUEST
            | StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::METHOD_NOT_ALLOWED
            | StatusCode::UNPROCESSABLE_ENTITY => Self::stop(reason),
            _ => Self::retry(reason),
        }
    }
}

/// Reuse a live session only when its checkout, ticket source, and provider settings agree.
struct DeliverySession<'a> {
    project: &'a str,
    source: &'a str,
    provider: &'a CommandProvider,
    action: ScheduleAction,
    ticket_id: &'a str,
    scheduled: bool,
}

fn delivery_connection(state: &AppState, target: DeliverySession<'_>) -> (String, Option<String>) {
    let mut own_id = format!(
        "hotsheet-{}-{}",
        if target.scheduled {
            "scheduled"
        } else {
            "command"
        },
        target.ticket_id.to_ascii_lowercase()
    );
    if !target.provider.is_preferred {
        own_id.push('-');
        own_id.push_str(&target.provider.tool);
    }
    if target.action == ScheduleAction::ReuseOrNewAiSession {
        let mut live = state.client_drives.list();
        live.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(connection) = live.into_iter().find(|connection| {
            connection.project == target.project
                && connection.source == target.source
                && connection.tool == target.provider.tool
                && !connection.busy
                && connection.actions.iter().any(|item| item == "send_turn")
                && target
                    .provider
                    .model
                    .as_deref()
                    .is_none_or(|value| connection.model.as_deref() == Some(value))
                && target
                    .provider
                    .effort
                    .as_deref()
                    .is_none_or(|value| connection.effort.as_deref() == Some(value))
                && target.provider.permission_mode.as_ref() == connection.permission_mode.as_ref()
        }) {
            return (connection.id, None);
        }
        // After a host restart, the durable session catalog can resume a compatible
        // provider session even though its live connection has gone away.
        if target.provider.model.is_none()
            && target.provider.effort.is_none()
            && target.provider.permission_mode.is_none()
            && let Some(session) = state
                .client_drives
                .sessions(target.project)
                .into_iter()
                .filter(|session| session.tool == target.provider.tool)
                .max_by_key(|session| session.updated_at_ms)
        {
            return (own_id, Some(session.session_id));
        }
    }
    (own_id, None)
}

struct DeliveryTarget<'a> {
    reference: &'a str,
    project: &'a str,
    settings: &'a Settings,
    command: &'a CommandDefinition,
    action: ScheduleAction,
    ticket_id: &'a str,
    ticket_slug: &'a str,
    /// The occurrence key: a date, or `date T time` for sub-day kinds (HS2-29V4ZG). `None`
    /// is a manual or headless run of the command (HS2-17Y2EC), which has no occurrence
    /// ledger to update.
    occurrence_date: Option<&'a str>,
    now_ms: i64,
    /// The turn's text when it is not the standard "work this ticket" prompt: an automation
    /// rule's command prompt for the new ticket it matched (HS2-DFC0T3).
    prompt: Option<&'a str>,
    /// HS2-QZVKDV: an automation rule's session claims without starting a Not Started
    /// ticket; its prompt tells it to start the ticket before working it.
    keep_status: bool,
    /// HS2-0AK8SE: whether the session keeps the launch claim while its turn runs. An
    /// automation rule's background session does not: the launch claim only fences the start
    /// (no rule starts on a ticket a worker holds) and is released before the turn is sent, so
    /// a worker's `claim` is never refused while the session sets a milestone or other fields.
    hold_claim: bool,
}

/// HS2-QZVKDV: how a delivery claims its ticket. A rule session keeps the ticket's status,
/// Backlog included (HS2-GC7T9C); every other delivery starts it.
pub(crate) fn rule_claim_start(keep_status: bool) -> ops::ClaimStart {
    if keep_status {
        ops::ClaimStart::Keep
    } else {
        ops::ClaimStart::Start
    }
}

/// HS2-7P7ZXK: whether an automation rule's session may start on a ticket in `status`. Rules
/// run on new Not Started and Backlog tickets, and a Backlog match stays Backlog while its
/// session runs (HS2-GC7T9C, docs/39 §39.2); every other caller keeps its active-status guard.
pub(crate) fn rule_session_may_start(status: hotsheet_model::Status) -> bool {
    status.is_active() || status == hotsheet_model::Status::Backlog
}

async fn deliver_one(state: &AppState, target: DeliveryTarget<'_>) -> DeliveryAttempt {
    let candidates = match command_providers(state, target.settings, target.command, None).await {
        Ok(candidates) => candidates,
        Err(error) => return DeliveryFailure::from_api("ai_provider_unavailable", error),
    };
    try_command_providers(state, &target, candidates.into_iter(), false).await
}

/// HS2-A3CS42: the system actor a command delivery's claim start activity names: the
/// same ids its failure notes already use.
fn command_claim_actor_id(scheduled: bool) -> &'static str {
    if scheduled {
        "hotsheet-command-scheduler"
    } else {
        "hotsheet-command-runner"
    }
}

async fn try_command_providers(
    state: &AppState,
    target: &DeliveryTarget<'_>,
    mut remaining: std::vec::IntoIter<CommandProvider>,
    mut fenced: bool,
) -> DeliveryAttempt {
    let (entry, native_id) =
        match claims::checkout_claim_entry(state, target.reference, target.ticket_id) {
            Ok(owner) => owner,
            Err(error) => return DeliveryFailure::from_api("ticket_source_unavailable", error),
        };
    let ticket = match entry.resolve(&native_id) {
        Ok(Some(ticket)) => ticket,
        Ok(None) => return DeliveryFailure::stop("ticket_unavailable"),
        Err(_) => return DeliveryFailure::retry("ticket_unavailable"),
    };
    // HS2-7P7ZXK: only a rule session (which keeps the status) may start on a Backlog ticket.
    let startable = if target.keep_status {
        rule_session_may_start(ticket.status)
    } else {
        ticket.status.is_active()
    };
    if !startable {
        return DeliveryFailure::stop("ticket_inactive");
    }
    let source = multistore::store_url_id(&entry.store);
    let ticket_id = ticket.id.to_string();
    let mut attempt = DeliveryFailure::stop("ai_provider_unavailable");
    while let Some(provider) = remaining.next() {
        if state.is_stopping() {
            return DeliveryFailure::retry("host_stopping");
        }
        let (connection_id, session_id) = delivery_connection(
            state,
            DeliverySession {
                project: target.project,
                source: &source,
                provider: &provider,
                action: target.action,
                ticket_id: &ticket_id,
                scheduled: target.occurrence_date.is_some(),
            },
        );
        let worker = hotsheet_aitools::session_worker_id(&provider.tool, &connection_id);
        let now = crate::now();
        let focus = if target.keep_status {
            Default::default()
        } else {
            match target.settings.milestone_focus() {
                Ok(focus) => focus,
                Err(_) => return DeliveryFailure::stop("milestone_focus_unavailable"),
            }
        };
        let claim = match ops::claim_with_options_in_focus(
            &entry.store,
            &ticket.id,
            &now,
            now.plus_minutes(30),
            &worker,
            Some(
                if target.occurrence_date.is_some() {
                    "Scheduled AI command"
                } else {
                    "AI command"
                }
                .into(),
            ),
            None,
            rule_claim_start(target.keep_status),
            // HS2-A3CS42: Hot Sheet claims for the session it launches, so the start
            // activity names the component that started it; the session's worker stays
            // in claim_history.
            Some(&hotsheet_model::NoteActor {
                role: hotsheet_model::AttachmentActorRole::System,
                id: Some(command_claim_actor_id(target.occurrence_date.is_some()).into()),
                on_behalf_of: None,
            }),
            &focus,
        ) {
            Ok(ticket) => {
                state.changed_in(&entry, "claimed", &ticket);
                let Some(attempt) = claim_gate::attempt_id(&ticket, &worker) else {
                    return DeliveryAttempt::Failed(DeliveryFailure::uncertain());
                };
                DeliveryClaim {
                    worker,
                    attempt,
                    ticket: ticket.id,
                    store: source.clone(),
                    store_instance: entry.instance_id.clone(),
                }
            }
            Err(ops::OpError::ClaimUnavailable {
                reason: "outside focused milestones",
                ..
            }) => {
                return DeliveryFailure::stop("outside_focused_milestones");
            }
            Err(ops::OpError::WrongWorker { .. } | ops::OpError::ClaimUnavailable { .. }) => {
                return if fenced {
                    DeliveryFailure::stop("ticket_claimed")
                } else {
                    DeliveryAttempt::AwaitClaim
                };
            }
            Err(_) => return DeliveryFailure::retry("ticket_claim_failed"),
        };
        // Keep the restart ambiguity fence through the whole in-process provider pass.
        if !fenced && !target.record_change(DeliveryChange::Dispatching(target.now_ms)) {
            return if release_delivery_claim(state, target.reference, target.ticket_id, &claim)
                .await
            {
                DeliveryAttempt::AwaitClaim
            } else {
                DeliveryAttempt::Failed(DeliveryFailure::uncertain())
            };
        }
        fenced = true;
        // HS2-0AK8SE: a rule session's claim only fenced the start; hand it back before the
        // turn so the session holds no work claim while it runs.
        if !target.hold_claim
            && !release_worker_claim(state, target.reference, target.ticket_id, &claim.worker).await
        {
            return DeliveryAttempt::Failed(DeliveryFailure::uncertain());
        }
        let prompt = target.prompt.map_or_else(
            || {
                format!(
                    "$hotsheet Work the exact ticket {} (qualified id {}) now. Read its full details and notes before acting. The ticket is already claimed by this AI session.",
                    target.ticket_slug, target.ticket_id
                )
            },
            str::to_owned,
        );
        let delivered = permissions::send_scheduled_drive_turn(
            state,
            permissions::ScheduledDriveTurn {
                retire_created: target.occurrence_date.is_some(),
                checkout: target.reference.to_owned(),
                project: target.project.to_owned(),
                source: source.clone(),
                connection_id,
                session_id,
                tool: provider.tool.clone(),
                model: provider.model,
                effort: provider.effort,
                permission_mode: provider.permission_mode,
                content: prompt,
            },
        )
        .await;
        match delivered {
            Ok(completed) => {
                return DeliveryAttempt::Accepted(AcceptedDelivery {
                    completed,
                    claim,
                    tool: provider.tool,
                    remaining,
                });
            }
            Err(error) => {
                if !release_launch_claim(state, target, &claim).await {
                    return DeliveryAttempt::Failed(DeliveryFailure::uncertain());
                }
                let candidate_unavailable = error.has_code(DRIVE_PREPARE_FAILED)
                    || error.has_code(DRIVE_CANDIDATE_UNAVAILABLE);
                attempt = DeliveryFailure::from_api("ai_handoff_failed", error);
                if !candidate_unavailable {
                    return attempt;
                }
            }
        }
    }
    attempt
}

/// A backup can receive the original prompt only if the observed outcome establishes
/// that the accepted turn was refused before executing it.
async fn wait_for_delivery(
    state: &AppState,
    target: &DeliveryTarget<'_>,
    mut accepted: AcceptedDelivery,
    on_backup: impl Fn(&str),
) -> Result<DeliveredTurn, (DeliveryFailure, Option<DeliveryClaim>)> {
    loop {
        let limit = match accepted.completed.await {
            Ok(DrivenTurnCompletion::Succeeded) => {
                return Ok(DeliveredTurn::of(accepted.tool, accepted.claim));
            }
            Ok(DrivenTurnCompletion::Interrupted) if target.occurrence_date.is_none() => {
                return Ok(DeliveredTurn::of(accepted.tool, accepted.claim));
            }
            Ok(DrivenTurnCompletion::Failed(limit)) => limit,
            _ => return Err((DeliveryFailure::uncertain(), Some(accepted.claim))),
        };
        let refusal = DeliveryFailure::accepted_turn(limit);
        if !limit.is_some_and(|limit| limit.refused_before_execution)
            || accepted.remaining.as_slice().is_empty()
            || state.is_stopping()
        {
            return Err((refusal, Some(accepted.claim)));
        }
        if !release_launch_claim(state, target, &accepted.claim).await {
            return Err((refusal, None));
        }
        if !target.record_change(DeliveryChange::Continue) {
            return Err((refusal, None));
        }
        accepted = match try_command_providers(state, target, accepted.remaining, true).await {
            DeliveryAttempt::Accepted(next) => next,
            DeliveryAttempt::AwaitClaim => return Err((refusal, None)),
            DeliveryAttempt::Failed(failure) => {
                let terminal = if failure.stage == CommandDeliveryStage::Uncertain {
                    failure
                } else {
                    refusal
                };
                return Err((terminal, None));
            }
        };
        if !target.record_change(DeliveryChange::Accepted(accepted.tool.clone())) {
            // A launch is in progress. Drain its completion but stop this candidate pass.
            let completion = accepted.completed.await;
            return match completion {
                Ok(DrivenTurnCompletion::Succeeded) => {
                    Ok(DeliveredTurn::of(accepted.tool, accepted.claim))
                }
                _ => Err((DeliveryFailure::uncertain(), Some(accepted.claim))),
            };
        }
        on_backup(&accepted.tool);
    }
}

impl DeliveryTarget<'_> {
    fn record_change(&self, change: DeliveryChange) -> bool {
        self.occurrence_date.is_none_or(|occurrence_date| {
            matches!(
                set_delivery_outcome(
                    self.settings,
                    &self.command.id,
                    occurrence_date,
                    self.ticket_id,
                    change,
                ),
                Ok(Some(_))
            )
        })
    }
}

/// Release a delivery's launch claim after its turn failed or was refused. HS2-0AK8SE: a rule
/// session's launch claim was already handed back before its turn, so only a claim its session
/// worker took for itself is released.
async fn release_launch_claim(
    state: &AppState,
    target: &DeliveryTarget<'_>,
    claim: &DeliveryClaim,
) -> bool {
    if target.hold_claim {
        release_delivery_claim(state, target.reference, target.ticket_id, claim).await
    } else {
        release_worker_claim(state, target.reference, target.ticket_id, &claim.worker).await
    }
}

/// HS2-0AK8SE: release `worker`'s claim on the ticket, if it holds it, as that holder's own
/// release. True when the ticket is left without `worker`'s claim; a claim someone else holds is
/// never touched.
pub(crate) async fn release_worker_claim(
    state: &AppState,
    reference: &str,
    ticket_id: &str,
    worker: &str,
) -> bool {
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return false;
    };
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return false;
    };
    if ticket.claimed_by.as_deref() != Some(worker) {
        return true;
    }
    let store = entry.store.clone();
    let holder = worker.to_owned();
    let id = ticket.id;
    let outcome = tokio::task::spawn_blocking(move || {
        ops::release(&store, &id, crate::now(), &holder, false)
    })
    .await;
    match outcome {
        Ok(Ok(ticket)) => {
            state.changed_in(&entry, "released", &ticket);
            true
        }
        _ => false,
    }
}

async fn release_delivery_claim(
    state: &AppState,
    reference: &str,
    ticket_id: &str,
    claim: &DeliveryClaim,
) -> bool {
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return false;
    };
    if multistore::store_url_id(&entry.store) != claim.store
        || entry.instance_id != claim.store_instance
    {
        return false;
    }
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return false;
    };
    if ticket.id != claim.ticket {
        return false;
    }
    let store = entry.store.clone();
    let worker = claim.worker.clone();
    let attempt = claim.attempt;
    let id = claim.ticket;
    let outcome = tokio::task::spawn_blocking(move || {
        ops::release_automatic(&store, &id, crate::now(), &worker, attempt)
    })
    .await;
    match outcome {
        Ok(Ok(ops::AutomaticRelease::Released(ticket))) => {
            state.changed_in(&entry, "released", &ticket);
            true
        }
        Ok(Ok(ops::AutomaticRelease::AlreadyClear)) => true,
        _ => false,
    }
}

enum DeliveryChange {
    Dispatching(i64),
    Continue,
    Accepted(String),
    Failed {
        failure: DeliveryFailure,
        now_ms: i64,
    },
    Uncertain,
}

/// Persist at most two retries for any occurrence. Backoff uses the wall clock so
/// restart keeps the same budget and cannot immediately resend a failed turn.
fn delivery_retry(
    previous: Option<DeliveryRetry>,
    failure: DeliveryFailure,
    now_ms: i64,
) -> DeliveryRetry {
    let failure_count = previous.map_or(1, |retry| retry.failure_count.saturating_add(1));
    let retry_after_ms = match (failure.retryable, failure_count) {
        (true, 1) => Some(now_ms.saturating_add(60_000)),
        (true, 2) => Some(now_ms.saturating_add(300_000)),
        _ => None,
    };
    DeliveryRetry {
        failure_count,
        retry_after_ms,
    }
}

/// Persist the outcome against the same ticket identity, even if another settings
/// writer changed a different schedule while the provider was being prepared.
fn set_delivery_outcome(
    settings: &Settings,
    command_id: &str,
    occurrence_date: &str,
    ticket_id: &str,
    change: DeliveryChange,
) -> Result<Option<OccurrenceResult>, ApiError> {
    for _ in 0..4 {
        let prior = records(settings)?;
        let mut next = prior.clone();
        let Some(item) = next
            .iter_mut()
            .find(|record| record.schedule.command_id == command_id)
            .and_then(|record| {
                record.history.iter_mut().find(|item| {
                    item.key() == occurrence_date && item.ticket_id.as_deref() == Some(ticket_id)
                })
            })
        else {
            return Ok(None);
        };
        match change {
            DeliveryChange::Dispatching(now_ms) if item.delivery_due(now_ms) => {
                item.outcome = OccurrenceOutcome::DeliveryDispatching;
                item.turn_completed = Some(false);
                if let Some(retry) = &mut item.delivery_retry {
                    retry.retry_after_ms = None;
                }
            }
            DeliveryChange::Continue
                if item.outcome == OccurrenceOutcome::Delivered
                    && item.turn_completed == Some(false) =>
            {
                item.outcome = OccurrenceOutcome::DeliveryDispatching;
            }
            DeliveryChange::Accepted(ref tool)
                if item.outcome == OccurrenceOutcome::DeliveryDispatching =>
            {
                item.outcome = OccurrenceOutcome::Delivered;
                item.delivery_tool = Some(tool.clone());
            }
            DeliveryChange::Failed { failure, now_ms }
                if if failure.stage == CommandDeliveryStage::AcceptedTurn {
                    matches!(
                        item.outcome,
                        OccurrenceOutcome::Delivered | OccurrenceOutcome::DeliveryDispatching
                    ) && item.turn_completed == Some(false)
                } else {
                    item.outcome == OccurrenceOutcome::DeliveryDispatching
                        || item.delivery_due(now_ms)
                } =>
            {
                item.outcome = OccurrenceOutcome::DeliveryFailed;
                item.delivery_retry = Some(delivery_retry(item.delivery_retry, failure, now_ms));
                item.delivery_failure = Some(failure.diagnostic());
            }
            DeliveryChange::Uncertain
                if matches!(
                    item.outcome,
                    OccurrenceOutcome::Delivered | OccurrenceOutcome::DeliveryDispatching
                ) && item.turn_completed == Some(false) =>
            {
                item.outcome = OccurrenceOutcome::DeliveryUncertain;
                item.delivery_retry = None;
                item.delivery_failure = Some(DeliveryFailure::uncertain().diagnostic());
            }
            _ => return Ok(None),
        }
        let updated = item.clone();
        if write_records(settings, &prior, &next).is_ok() {
            return Ok(Some(updated));
        }
    }
    Err(ApiError::new(
        StatusCode::CONFLICT,
        "command delivery history changed; retry on next wake",
    ))
}

fn mark_turn_completed(
    settings: &Settings,
    command_id: &str,
    occurrence_date: &str,
    ticket_id: &str,
    tool: &str,
) -> Result<bool, ApiError> {
    for _ in 0..4 {
        let prior = records(settings)?;
        let mut next = prior.clone();
        let Some(item) = next
            .iter_mut()
            .find(|record| record.schedule.command_id == command_id)
            .and_then(|record| {
                record.history.iter_mut().find(|item| {
                    item.key() == occurrence_date && item.ticket_id.as_deref() == Some(ticket_id)
                })
            })
        else {
            return Ok(false);
        };
        if !matches!(
            item.outcome,
            OccurrenceOutcome::DeliveryDispatching | OccurrenceOutcome::Delivered
        ) || item.turn_completed != Some(false)
        {
            return Ok(false);
        }
        item.outcome = OccurrenceOutcome::Delivered;
        item.delivery_tool = Some(tool.to_owned());
        item.turn_completed = Some(true);
        item.delivery_retry = None;
        item.delivery_failure = None;
        if write_records(settings, &prior, &next).is_ok() {
            return Ok(true);
        }
    }
    Err(ApiError::new(
        StatusCode::CONFLICT,
        "command completion history changed",
    ))
}

/// The prior process cannot prove whether an accepted provider turn finished.
/// Keep the exact ticket visible for deliberate reconciliation instead of replaying it.
fn reconcile_interrupted_checkout(state: &AppState, reference: &str) -> Result<(), ApiError> {
    let (checkout, settings) = checkout_settings(state, reference)?;
    for _ in 0..4 {
        let prior = records(&settings)?;
        let mut next = prior.clone();
        let mut uncertain = Vec::new();
        let mut changed_commands = Vec::new();
        for record in &mut next {
            for item in &mut record.history {
                let unproven_retry = item.outcome == OccurrenceOutcome::DeliveryFailed
                    && item
                        .delivery_retry
                        .is_none_or(|retry| retry.retry_after_ms.is_some())
                    && item
                        .delivery_failure
                        .as_ref()
                        .is_none_or(|failure| failure.stage != CommandDeliveryStage::Preparation);
                if item.outcome == OccurrenceOutcome::DeliveryDispatching
                    || (item.outcome == OccurrenceOutcome::Delivered
                        && item.turn_completed == Some(false))
                    || unproven_retry
                {
                    let completed = item.ticket_id.as_deref().is_some_and(|id| {
                        claims::checkout_claim_entry(state, reference, id)
                            .ok()
                            .and_then(|(entry, native_id)| entry.resolve(&native_id).ok().flatten())
                            .is_some_and(|ticket| {
                                matches!(
                                    ticket.status,
                                    hotsheet_model::Status::Completed
                                        | hotsheet_model::Status::Verified
                                        | hotsheet_model::Status::Archive
                                )
                            })
                    });
                    if completed {
                        item.outcome = command_schedules::OccurrenceOutcome::Delivered;
                        item.turn_completed = Some(true);
                        item.delivery_failure = None;
                    } else {
                        item.outcome = command_schedules::OccurrenceOutcome::DeliveryUncertain;
                        item.delivery_failure = Some(DeliveryFailure::uncertain().diagnostic());
                    }
                    item.delivery_retry = None;
                    if !completed && let Some(id) = &item.ticket_id {
                        uncertain.push(id.clone());
                    }
                    changed_commands.push(record.schedule.command_id.clone());
                }
            }
        }
        if next == prior {
            return Ok(());
        }
        if write_records(&settings, &prior, &next).is_ok() {
            for command_id in changed_commands {
                emit_changed(state, &checkout.id, &command_id);
            }
            for ticket_id in uncertain {
                note_delivery_uncertain(state, reference, &ticket_id);
            }
            return Ok(());
        }
    }
    Err(ApiError::new(
        StatusCode::CONFLICT,
        "command recovery history changed",
    ))
}

fn note_delivery_uncertain(state: &AppState, reference: &str, ticket_id: &str) {
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return;
    };
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return;
    };
    if let Ok(ticket) = ops::add_note_with_metadata(
        &entry.store,
        &ticket.id,
        hotsheet_model::Ulid::new(),
        crate::now(),
        hotsheet_model::NoteKind::Regular,
        ops::NoteMetadataInput {
            summary: Some("Scheduled AI turn needs reconciliation".into()),
            actor: Some(hotsheet_model::NoteActor {
                role: hotsheet_model::AttachmentActorRole::System,
                id: Some("hotsheet-command-scheduler".into()),
                on_behalf_of: None,
            }),
            ..ops::NoteMetadataInput::default()
        },
        "The host could not confirm whether this scheduled AI turn finished. Inspect this exact ticket and the provider session before resuming. The scheduler will not send the prompt again automatically.".into(),
    ) {
        state.changed_in(&entry, "note_added", &ticket);
    }
}

fn note_delivery_failure(
    state: &AppState,
    reference: &str,
    ticket_id: &str,
    failure: DeliveryFailure,
    retry: DeliveryRetry,
    previous: Option<&CommandDeliveryFailure>,
) {
    if failure.reason == "ticket_inactive"
        || (retry.failure_count > 1
            && retry.retry_after_ms.is_some()
            && (failure.provider_limit.is_none() || previous == Some(&failure.diagnostic())))
    {
        return;
    }
    let Ok((entry, native_id)) = claims::checkout_claim_entry(state, reference, ticket_id) else {
        return;
    };
    let Ok(Some(ticket)) = entry.resolve(&native_id) else {
        return;
    };
    let (summary, guidance) = if retry.retry_after_ms.is_some() {
        (
            "Scheduled AI delivery will retry",
            "The scheduler will retry this same ticket after a delay.",
        )
    } else {
        (
            "Scheduled AI delivery stopped",
            "Automatic retries have stopped. Review the failure and resume this exact ticket manually.",
        )
    };
    let note = ops::add_note_with_metadata(
        &entry.store,
        &ticket.id,
        hotsheet_model::Ulid::new(),
        crate::now(),
        hotsheet_model::NoteKind::Regular,
        ops::NoteMetadataInput {
            summary: Some(summary.into()),
            actor: Some(hotsheet_model::NoteActor {
                role: hotsheet_model::AttachmentActorRole::System,
                id: Some("hotsheet-command-scheduler".into()),
                on_behalf_of: None,
            }),
            ..ops::NoteMetadataInput::default()
        },
        format!("{} {guidance}", failure.description()),
    );
    if let Ok(ticket) = note {
        state.changed_in(&entry, "note_added", &ticket);
    }
}

async fn deliver_pending(state: &AppState, reference: &str) -> Result<(), ApiError> {
    deliver_pending_at(state, reference, Timestamp::now().as_millisecond()).await
}

pub(super) async fn deliver_pending_at(
    state: &AppState,
    reference: &str,
    now_ms: i64,
) -> Result<(), ApiError> {
    let (checkout, settings) = checkout_settings(state, reference)?;
    let definitions = commands::from_settings(&settings).map_err(invalid)?;
    for record in records(&settings)? {
        let Some(command) = definitions.iter().find(|command| {
            command.id == record.schedule.command_id
                && command_schedules::check_action(command.kind, record.schedule.action).is_ok()
        }) else {
            continue;
        };
        // Resolve at delivery time (HS2-17Y2EC): an inheriting schedule follows its command's
        // current action, and an occurrence whose command is gone waits until it returns.
        let action = record.schedule.effective_action_for(command);
        if action == ScheduleAction::CreateTicket {
            continue;
        }
        if action == ScheduleAction::RunCommand {
            // HS2-8J7ZRF: a shell or program occurrence runs as a background Job.
            for item in record
                .history
                .iter()
                .filter(|item| item.delivery_due(now_ms))
            {
                let Some(ticket_id) = item.ticket_id.as_deref() else {
                    continue;
                };
                super::scheduled_commands::deliver(
                    state,
                    super::scheduled_commands::Occurrence {
                        reference,
                        checkout: &checkout,
                        settings: &settings,
                        definitions: &definitions,
                        command,
                        key: &item.key(),
                        ticket_id,
                        now_ms,
                    },
                )?;
            }
            continue;
        }
        for item in record
            .history
            .iter()
            .filter(|item| item.delivery_due(now_ms))
        {
            let Some(ticket_id) = item.ticket_id.as_deref() else {
                continue;
            };
            let Some(ticket_slug) = item.ticket_slug.as_deref() else {
                continue;
            };
            let occurrence_date = item.key();
            let result = deliver_one(
                state,
                DeliveryTarget {
                    reference,
                    project: &checkout.root,
                    settings: &settings,
                    command,
                    action,
                    ticket_id,
                    ticket_slug,
                    occurrence_date: Some(&occurrence_date),
                    prompt: None,
                    keep_status: false,
                    hold_claim: true,
                    now_ms,
                },
            )
            .await;
            let (change, failure, pending) = match result {
                DeliveryAttempt::Accepted(accepted) => (
                    DeliveryChange::Accepted(accepted.tool.clone()),
                    None,
                    Some(accepted),
                ),
                DeliveryAttempt::AwaitClaim => continue,
                DeliveryAttempt::Failed(failure) => (
                    if failure.stage == CommandDeliveryStage::Uncertain {
                        DeliveryChange::Uncertain
                    } else {
                        DeliveryChange::Failed {
                            failure,
                            now_ms: now_ms.max(Timestamp::now().as_millisecond()),
                        }
                    },
                    Some(failure),
                    None,
                ),
            };
            let updated = set_delivery_outcome(
                &settings,
                &record.schedule.command_id,
                &occurrence_date,
                ticket_id,
                change,
            );
            if let Ok(Some(updated)) = &updated {
                emit_changed(state, &checkout.id, &record.schedule.command_id);
                if let Some(failure) = failure {
                    if let Some(retry) = updated.delivery_retry {
                        note_delivery_failure(
                            state,
                            reference,
                            ticket_id,
                            failure,
                            retry,
                            item.delivery_failure.as_ref(),
                        );
                    } else {
                        note_delivery_uncertain(state, reference, ticket_id);
                    }
                }
            }
            if let Some(accepted) = pending {
                let state = state.clone();
                let reference = reference.to_owned();
                let checkout_id = checkout.id.clone();
                let project = checkout.root.clone();
                let settings = checkout.settings();
                let command = command.clone();
                let ticket_id = ticket_id.to_owned();
                let ticket_slug = ticket_slug.to_owned();
                let previous_failure = item.delivery_failure.clone();
                tokio::spawn(async move {
                    let target = DeliveryTarget {
                        reference: &reference,
                        project: &project,
                        settings: &settings,
                        command: &command,
                        action,
                        ticket_id: &ticket_id,
                        ticket_slug: &ticket_slug,
                        occurrence_date: Some(&occurrence_date),
                        prompt: None,
                        keep_status: false,
                        hold_claim: true,
                        now_ms,
                    };
                    let result = wait_for_delivery(&state, &target, accepted, |_| {
                        emit_changed(&state, &checkout_id, &command.id);
                    })
                    .await;
                    match result {
                        Ok(delivered) => {
                            if let Ok(true) = mark_turn_completed(
                                &settings,
                                &command.id,
                                &occurrence_date,
                                &ticket_id,
                                &delivered.tool,
                            ) {
                                emit_changed(&state, &checkout_id, &command.id);
                            }
                        }
                        Err((failure, claim)) => {
                            let change = if failure.stage == CommandDeliveryStage::Uncertain {
                                DeliveryChange::Uncertain
                            } else {
                                DeliveryChange::Failed {
                                    failure,
                                    now_ms: now_ms.max(Timestamp::now().as_millisecond()),
                                }
                            };
                            if let Ok(Some(updated)) = set_delivery_outcome(
                                &settings,
                                &command.id,
                                &occurrence_date,
                                &ticket_id,
                                change,
                            ) {
                                emit_changed(&state, &checkout_id, &command.id);
                                if let Some(retry) = updated.delivery_retry {
                                    note_delivery_failure(
                                        &state,
                                        &reference,
                                        &ticket_id,
                                        failure,
                                        retry,
                                        previous_failure.as_ref(),
                                    );
                                } else {
                                    note_delivery_uncertain(&state, &reference, &ticket_id);
                                }
                            }
                            if let Some(claim) = claim {
                                release_delivery_claim(&state, &reference, &ticket_id, &claim)
                                    .await;
                            }
                        }
                    }
                });
            }
            // Even when persisting acceptance fails, keep draining the in-process turn.
            // A confirmed completion can still settle this exact dispatch fence.
            updated?;
        }
    }
    Ok(())
}

impl AppState {
    /// Run once at startup and after schedule writes; the fallback wake only reads
    /// checkout-local settings, never the network (HS2-G5J2E7).
    pub fn spawn_command_schedule_runner(&self) {
        let state = self.clone();
        tokio::spawn(async move {
            let mut startup = true;
            loop {
                if state.is_stopping() {
                    return;
                }
                let work = state.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let mut next = None;
                    let mut checkouts = Vec::new();
                    let mut recovery_failed = false;
                    for checkout in work.checkout_registry.list().map_err(invalid)? {
                        if startup
                            && let Err(error) = super::scheduled_commands::reconcile(&work, &checkout.id)
                                .and_then(|()| reconcile_interrupted_checkout(&work, &checkout.id)) {
                                tracing::warn!(checkout = %checkout.id, error = %error.message, "scheduled AI recovery failed");
                                recovery_failed = true;
                            }
                        match process_checkout(&work, &checkout.id, Timestamp::now()) {
                            Ok(Some(instant)) => next = Some(next.map_or(instant, |old: Timestamp| old.min(instant))),
                            Ok(None) => {},
                            Err(error) => tracing::warn!(checkout = %checkout.id, error = %error.message, "command schedule evaluation failed"),
                        }
                        checkouts.push(checkout.id);
                    }
                    Ok::<_, ApiError>((next, checkouts, recovery_failed))
                }).await;
                let (next, checkouts, recovery_failed) = match result {
                    Ok(Ok(result)) => result,
                    Ok(Err(error)) => {
                        tracing::warn!(error = %error.message, "command schedule scan failed");
                        (None, Vec::new(), true)
                    }
                    Err(error) => {
                        tracing::warn!(%error, "command schedule worker failed");
                        (None, Vec::new(), true)
                    }
                };
                startup = recovery_failed;
                for checkout in checkouts {
                    if let Err(error) = deliver_pending(&state, &checkout).await {
                        tracing::warn!(checkout, error = %error.message, "scheduled AI delivery failed");
                    }
                }
                let sleep = next
                    .and_then(|instant| {
                        let nanos =
                            (instant.as_nanosecond() - Timestamp::now().as_nanosecond()).max(0);
                        u64::try_from(nanos)
                            .ok()
                            .map(std::time::Duration::from_nanos)
                    })
                    .unwrap_or(std::time::Duration::from_secs(60))
                    .min(std::time::Duration::from_secs(60));
                tokio::select! {
                    _ = tokio::time::sleep(sleep) => {},
                    _ = state.command_schedule_kick.notified() => {},
                    _ = state.stopping() => return,
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_drive::{
        ClientDriveBackend, ClientTurnRequest, PrepareDrive, PreparedClientDrive,
    };
    use axum::{body::Body, http::Request};
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    use serde_json::json;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use time::Time;
    use tower::ServiceExt;

    type PreparationRecord = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );

    /// HS2-0AK8SE: what the fake session does during its turn, given its store and worker id.
    type TurnHook = Arc<dyn Fn(&FsStore, &str) + Send + Sync>;

    #[derive(Default, Clone)]
    struct ScheduledFakeDrive {
        temporary_root: Option<std::path::PathBuf>,
        temporary_paths: Arc<Mutex<Vec<std::path::PathBuf>>>,
        preparations: Arc<Mutex<Vec<PreparationRecord>>>,
        turns: Arc<Mutex<Vec<String>>>,
        before_prepare: Option<fn(&FsStore, &str)>,
        fail_prepare_once: Arc<AtomicBool>,
        fail_provider: Option<&'static str>,
        fail_turn_once: Arc<AtomicBool>,
        limit_once: Arc<Mutex<Option<ProviderLimit>>>,
        lose_turn_once: Arc<AtomicBool>,
        during_turn: Option<TurnHook>,
    }

    struct ScheduledPreparedDrive {
        _temporary: Option<tempfile::TempDir>,
        tool: String,
        turns: Arc<Mutex<Vec<String>>>,
        fail_turn_once: Arc<AtomicBool>,
        limit_once: Arc<Mutex<Option<ProviderLimit>>>,
        lose_turn_once: Arc<AtomicBool>,
        store_path: std::path::PathBuf,
        worker: String,
        during_turn: Option<TurnHook>,
    }

    impl ClientDriveBackend for ScheduledFakeDrive {
        fn prepare(&self, request: PrepareDrive) -> Result<Arc<dyn PreparedClientDrive>, String> {
            let store = FsStore::open(&request.store_path).map_err(|error| error.to_string())?;
            let claimed = ops::query(&store, &TicketQuery::default())
                .map_err(|error| error.to_string())?
                .first()
                .and_then(|ticket| ticket.claimed_by.clone());
            self.preparations.lock().unwrap().push((
                request.tool.clone(),
                request.model,
                request.effort,
                claimed,
                request.permission_mode,
            ));
            if let Some(before_prepare) = self.before_prepare {
                before_prepare(&store, &request.tool);
            }
            if self.fail_provider == Some(request.tool.as_str())
                || self.fail_prepare_once.swap(false, Ordering::SeqCst)
            {
                return Err("synthetic provider unavailable".into());
            }
            let temporary = self.temporary_root.as_ref().map(|root| {
                let guard = tempfile::tempdir_in(root).unwrap();
                std::fs::write(guard.path().join("synthetic-shim"), "synthetic").unwrap();
                self.temporary_paths
                    .lock()
                    .unwrap()
                    .push(guard.path().to_path_buf());
                guard
            });
            let worker = request
                .env
                .iter()
                .find_map(|entry| {
                    entry
                        .strip_prefix(hotsheet_aitools::WORKER_ID_ENV)
                        .and_then(|rest| rest.strip_prefix('='))
                })
                .unwrap_or_default()
                .to_owned();
            Ok(Arc::new(ScheduledPreparedDrive {
                _temporary: temporary,
                tool: request.tool,
                turns: self.turns.clone(),
                fail_turn_once: self.fail_turn_once.clone(),
                limit_once: self.limit_once.clone(),
                lose_turn_once: self.lose_turn_once.clone(),
                store_path: request.store_path,
                worker,
                during_turn: self.during_turn.clone(),
            }))
        }
    }

    impl PreparedClientDrive for ScheduledPreparedDrive {
        fn tool(&self) -> &str {
            &self.tool
        }
        fn supports_interrupt(&self) -> bool {
            false
        }
        fn run_turn(
            &self,
            request: ClientTurnRequest<'_>,
            _on_event: &mut dyn FnMut(&hotsheet_aitools::TurnEvent),
        ) -> Result<hotsheet_aitools::TurnDone, String> {
            self.turns.lock().unwrap().push(request.prompt.into());
            if let Some(during_turn) = &self.during_turn {
                let store = FsStore::open(&self.store_path).map_err(|error| error.to_string())?;
                during_turn(&store, &self.worker);
            }
            if self.lose_turn_once.swap(false, Ordering::SeqCst) {
                return Err("synthetic provider connection lost during turn".into());
            }
            if let Some(limit) = self.limit_once.lock().unwrap().take() {
                return Ok(hotsheet_aitools::TurnDone {
                    reason: hotsheet_aitools::DoneReason::Failed {
                        exit_code: 1,
                        message: Some("synthetic-provider-output-must-stay-private".into()),
                        error_type: None,
                        provider_limit: Some(limit),
                    },
                    session_id: Some("synthetic-session".into()),
                    session_cost_usd: None,
                });
            }
            if self.fail_turn_once.swap(false, Ordering::SeqCst) {
                return Ok(hotsheet_aitools::TurnDone {
                    reason: hotsheet_aitools::DoneReason::failed(1, "synthetic provider limit"),
                    session_id: Some("synthetic-session".into()),
                    session_cost_usd: None,
                });
            }
            Ok(hotsheet_aitools::TurnDone {
                reason: hotsheet_aitools::DoneReason::Completed,
                session_id: Some("synthetic-session".into()),
                session_cost_usd: None,
            })
        }
    }

    #[tokio::test]
    async fn hs2_n7g94f_completed_scheduled_connections_drop_launch_guards() {
        for outcome in ["success", "failed", "transport"] {
            let (root, state, checkout, settings, store) = fixture();
            let backend = ScheduledFakeDrive {
                temporary_root: Some(root.path().to_path_buf()),
                ..Default::default()
            };
            backend
                .fail_turn_once
                .store(outcome == "failed", Ordering::SeqCst);
            backend
                .lose_turn_once
                .store(outcome == "transport", Ordering::SeqCst);
            let state = with_scheduled_backend(state, backend.clone());
            let mut changes = state.events.subscribe();
            due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
            deliver_pending(&state, &checkout).await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    let item = records(&settings).unwrap().remove(0).history.remove(0);
                    if item.turn_completed == Some(true)
                        || matches!(
                            item.outcome,
                            OccurrenceOutcome::DeliveryFailed
                                | OccurrenceOutcome::DeliveryUncertain
                        )
                    {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(
                state.client_drives.list().is_empty(),
                "{outcome}: connection retained"
            );
            assert!(
                ops::query(&store, &TicketQuery::default()).unwrap()[0]
                    .claimed_by
                    .is_none()
            );
            let paths = backend.temporary_paths.lock().unwrap();
            assert_eq!(paths.len(), 1);
            assert!(!paths[0].exists(), "{outcome}: launch guard retained");
            let mut drive_updates = 0;
            while let Ok(event) = changes.try_recv() {
                if event.kind == "drive_updated" {
                    drive_updates += 1;
                }
            }
            assert_eq!(
                drive_updates, 3,
                "create, turn start and removal invalidations"
            );
        }
    }

    /// HS2-8N9945: launch resources never accumulate across one server's sequential scheduled
    /// launches. Each finished launch drops its guard (MCP config, shim dir and isolated home
    /// in production) before the next one starts.
    #[tokio::test]
    async fn hs2_8n9945_sequential_scheduled_launches_retain_no_launch_guards() {
        const LAUNCHES: usize = 4;
        let (root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive {
            temporary_root: Some(root.path().to_path_buf()),
            ..Default::default()
        };
        let state = with_scheduled_backend(state, backend.clone());
        settings
            .set(
                command_schedules::SETTING,
                json!([sample_record("2026-03-07", ScheduleAction::NewAiSession)]),
                Scope::Local,
            )
            .unwrap();
        for launch in 0..LAUNCHES {
            // One daily occurrence per pass: each creates its own ticket and launch.
            let day = i64::try_from(launch).unwrap() * 86_400;
            process_checkout(
                &state,
                &checkout,
                Timestamp::from_second(1_772_980_200 + day).unwrap(),
            )
            .unwrap();
            deliver_pending(&state, &checkout).await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    let history = records(&settings).unwrap().remove(0).history;
                    if history.len() == launch + 1
                        && history.iter().all(|item| item.turn_completed == Some(true))
                    {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(
                state.client_drives.list().is_empty(),
                "launch {launch}: connection retained"
            );
            let paths = backend.temporary_paths.lock().unwrap();
            assert_eq!(paths.len(), launch + 1, "one guard per launch");
            for path in paths.iter() {
                assert!(!path.exists(), "launch {launch}: guard {path:?} retained");
            }
            drop(paths);
            // A schedule opens its next ticket only once the previous one is closed.
            for ticket in ops::query(&store, &TicketQuery::default()).unwrap() {
                ops::update(
                    &store,
                    &ticket.id,
                    crate::now(),
                    ops::TicketPatch {
                        status: Some(hotsheet_model::Status::Completed),
                        ..Default::default()
                    },
                )
                .unwrap();
            }
        }
        assert_eq!(backend.preparations.lock().unwrap().len(), LAUNCHES);
    }

    #[tokio::test]
    async fn hs2_n7g94f_rejected_new_launch_drops_guards_without_retiring_reused_connections() {
        let (root, state, checkout, _settings, store) = fixture();
        let backend = ScheduledFakeDrive {
            temporary_root: Some(root.path().to_path_buf()),
            ..Default::default()
        };
        let state = with_scheduled_backend(state, backend.clone());
        let request = |id: &str, retire_created, content: &str| permissions::ScheduledDriveTurn {
            retire_created,
            checkout: checkout.clone(),
            project: state.checkout_registry.resolve(&checkout).unwrap().root,
            source: multistore::store_url_id(&store),
            connection_id: id.into(),
            session_id: None,
            tool: "codex".into(),
            model: None,
            effort: None,
            permission_mode: None,
            content: content.into(),
        };
        assert!(
            permissions::send_scheduled_drive_turn(&state, request("rejected", true, ""))
                .await
                .is_err()
        );
        assert!(state.client_drives.list().is_empty());
        assert!(!backend.temporary_paths.lock().unwrap()[0].exists());
        permissions::send_scheduled_drive_turn(&state, request("user-session", false, "synthetic"))
            .await
            .unwrap()
            .await
            .unwrap();
        assert!(
            permissions::send_scheduled_drive_turn(&state, request("user-session", true, ""))
                .await
                .is_err()
        );
        assert!(state.client_drives.get("user-session").is_ok());
        assert!(backend.temporary_paths.lock().unwrap()[1].exists());
    }

    #[tokio::test]
    async fn hs2_n7g94f_store_loss_before_turn_spawn_releases_prepared_resources() {
        let (root, state, checkout, _settings, store) = fixture();
        let backend = ScheduledFakeDrive {
            temporary_root: Some(root.path().to_path_buf()),
            before_prepare: Some(|store, _| {
                std::fs::rename(store.root(), store.root().with_extension("unavailable")).unwrap();
            }),
            ..Default::default()
        };
        let state = with_scheduled_backend(state, backend.clone());
        let result = permissions::send_scheduled_drive_turn(
            &state,
            permissions::ScheduledDriveTurn {
                retire_created: true,
                checkout: checkout.clone(),
                project: state.checkout_registry.resolve(&checkout).unwrap().root,
                source: multistore::store_url_id(&store),
                connection_id: "synthetic-lost-store".into(),
                session_id: None,
                tool: "codex".into(),
                model: None,
                effort: None,
                permission_mode: None,
                content: "synthetic".into(),
            },
        )
        .await;
        assert!(result.is_err());
        assert!(state.client_drives.list().is_empty());
        assert!(backend.turns.lock().unwrap().is_empty());
        let paths = backend.temporary_paths.lock().unwrap();
        assert_eq!(paths.len(), 1);
        assert!(!paths[0].exists());
    }

    fn with_scheduled_backend(state: AppState, backend: ScheduledFakeDrive) -> AppState {
        state
            .with_ai_tool_discovery(std::time::Duration::from_secs(3600), |_, _, _| {
                vec![
                    hotsheet_plugins::AiToolDescriptor {
                        id: "codex".into(),
                        display_name: "Codex".into(),
                        ..Default::default()
                    },
                    hotsheet_plugins::AiToolDescriptor {
                        id: "claude".into(),
                        display_name: "Claude".into(),
                        models: vec![hotsheet_plugins::ModelSpec {
                            id: "backup-model".into(),
                            label: "Backup model".into(),
                            effort_levels: vec!["medium".into()],
                        }],
                        permission_modes: vec![hotsheet_plugins::PermissionModeSpec {
                            id: "ask".into(),
                            label: "Ask".into(),
                            description: None,
                            warning: None,
                        }],
                        ..Default::default()
                    },
                ]
            })
            .with_client_drive_backend(Arc::new(backend))
    }

    fn fixture() -> (tempfile::TempDir, AppState, String, Settings, FsStore) {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let store_path = root.path().join("tickets");
        std::fs::create_dir(&project).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&project)
                .status()
                .unwrap()
                .success()
        );
        let store = FsStore::init_git(&store_path, &StoreMetadata::new("SY")).unwrap();
        let state = AppState::new(store.clone(), "synthetic-secret".into())
            .unwrap()
            .with_checkout_registry(root.path().join("checkouts.json"));
        let checkout = state
            .checkout_registry
            .register(&project, None, None, vec![store_path])
            .unwrap();
        let settings = checkout.settings();
        settings.set("commands", json!([{"id":"daily-summary","title":"Daily summary","kind":"ai","prompt":"Summarize synthetic work"}]), Scope::Local).unwrap();
        (root, state, checkout.id, settings, store)
    }

    fn sample_record(cursor: &str, action: ScheduleAction) -> ScheduleRecord {
        ScheduleRecord {
            schedule: CommandSchedule {
                command_id: "daily-summary".into(),
                time_zone: "America/New_York".into(),
                local_time: "09:00".into(),
                action: Some(action),
                paused: false,
                recurrence: Recurrence {
                    kind: command_schedules::RecurrenceKind::Daily,
                    date: None,
                    start_date: Some("2026-03-07".into()),
                    every: Some(1),
                    weekdays: Vec::new(),
                    on: None,
                    month: None,
                    dates: Vec::new(),
                    end_date: None,
                    count: None,
                    include_dates: Vec::new(),
                    exclude_dates: Vec::new(),
                },
            },
            last_processed_date: Some(cursor.into()),
            last_processed_time: None,
            history: Vec::new(),
        }
    }

    fn due_ticket(
        state: &AppState,
        checkout: &str,
        settings: &Settings,
        action: ScheduleAction,
    ) -> (String, String) {
        settings
            .set(
                command_schedules::SETTING,
                json!([sample_record("2026-03-07", action)]),
                Scope::Local,
            )
            .unwrap();
        process_checkout(
            state,
            checkout,
            Timestamp::from_second(1_772_980_200).unwrap(),
        )
        .unwrap();
        let item = records(settings).unwrap()[0].history[0].clone();
        (item.ticket_id.unwrap(), item.ticket_slug.unwrap())
    }

    #[tokio::test]
    async fn hs2_mb3bqe_new_session_claims_exact_ticket_before_handoff() {
        let (_root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, ticket_slug) =
            due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        let history = records(&settings).unwrap()[0].history.clone();
        assert_eq!(
            history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(history[0].ticket_id.as_deref(), Some(ticket_id.as_str()));
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(ticket.slug, ticket_slug);
        let expected_worker = hotsheet_aitools::session_worker_id(
            "codex",
            &format!(
                "hotsheet-scheduled-{}",
                ticket.id.to_string().to_ascii_lowercase()
            ),
        );
        {
            let preparations = backend.preparations.lock().unwrap();
            assert_eq!(preparations.len(), 1);
            assert_eq!(preparations[0].0, "codex");
            assert_eq!(preparations[0].3.as_deref(), Some(expected_worker.as_str()));
        }
        // HS2-A3CS42: the scheduler started the ticket, so its start activity names it.
        assert_start_activity_by(&ticket, "hotsheet-command-scheduler");
        // HS2-N7G94F: the exact launch claim is recorded above; completion releases it.
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while records(&settings).unwrap()[0].history[0].turn_completed != Some(true) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            ops::query(&store, &TicketQuery::default()).unwrap()[0]
                .claimed_by
                .is_none()
        );
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
        let response = crate::app(state)
            .oneshot(
                Request::builder()
                    .uri(format!("/checkouts/{checkout}/command-schedules"))
                    .header("x-hotsheet-secret", "synthetic-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let listed: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(listed[0]["history"][0]["outcome"], "delivered");
        assert_eq!(listed[0]["history"][0]["ticket_id"], ticket_id);
    }

    #[tokio::test]
    async fn hs2_mb3bqe_command_provider_override_and_ticket_only_action() {
        let (_root, state, checkout, settings, _store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        due_ticket(&state, &checkout, &settings, ScheduleAction::CreateTicket);
        deliver_pending(&state, &checkout).await.unwrap();
        assert!(backend.preparations.lock().unwrap().is_empty());
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Created
        );
        let (_root, state, checkout, settings, _store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        settings
            .set(
                "commands",
                json!([{"id":"daily-summary","title":"Daily summary","kind":"ai","prompt":"Synthetic work","tool":"claude"}]),
                Scope::Local,
            )
            .unwrap();
        due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(backend.preparations.lock().unwrap()[0].0, "claude");
    }

    #[tokio::test]
    async fn hs2_mb3bqe_reuse_waits_for_claim_then_uses_compatible_idle_session() {
        let (root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive {
            temporary_root: Some(root.path().to_path_buf()),
            ..Default::default()
        };
        let state = with_scheduled_backend(state, backend.clone());
        let source = multistore::store_url_id(&store);
        std::mem::drop(
            permissions::send_scheduled_drive_turn(
                &state,
                permissions::ScheduledDriveTurn {
                    retire_created: false,
                    checkout: checkout.clone(),
                    project: state.checkout_registry.resolve(&checkout).unwrap().root,
                    source: source.clone(),
                    connection_id: "existing-session".into(),
                    session_id: None,
                    tool: "codex".into(),
                    model: None,
                    effort: None,
                    permission_mode: None,
                    content: "synthetic setup".into(),
                },
            )
            .await
            .unwrap(),
        );
        let project = state.checkout_registry.resolve(&checkout).unwrap();
        let (mismatched, _) = delivery_connection(
            &state,
            DeliverySession {
                project: &project.root,
                source: &source,
                provider: &CommandProvider {
                    tool: "codex".into(),
                    model: Some("another-model".into()),
                    effort: None,
                    permission_mode: None,
                    is_preferred: true,
                },
                action: ScheduleAction::ReuseOrNewAiSession,
                ticket_id: "synthetic-ticket-id",
                scheduled: true,
            },
        );
        assert_ne!(mismatched, "existing-session");
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while state.client_drives.get("existing-session").unwrap().busy {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let (ticket_id, _) = due_ticket(
            &state,
            &checkout,
            &settings,
            ScheduleAction::ReuseOrNewAiSession,
        );
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        let now = crate::now();
        ops::claim(
            &store,
            &ticket.id,
            &now,
            now.plus_minutes(30),
            "another-worker",
            None,
        )
        .unwrap();
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::DeliveryPending
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        ops::release(&store, &ticket.id, crate::now(), "another-worker", false).unwrap();
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(
            records(&settings).unwrap()[0].history[0]
                .ticket_id
                .as_deref(),
            Some(ticket_id.as_str())
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(
            ticket.claimed_by.as_deref(),
            Some(hotsheet_aitools::session_worker_id("codex", "existing-session").as_str())
        );
        // HS2-N7G94F: a reused user connection still owns its reusable launch resources.
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while state.client_drives.get("existing-session").unwrap().busy {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(state.client_drives.list().len(), 1);
        assert!(
            backend
                .temporary_paths
                .lock()
                .unwrap()
                .iter()
                .all(|path| path.exists())
        );
    }

    #[tokio::test]
    async fn hs2_mb3bqe_failed_delivery_retries_same_ticket_after_host_restart() {
        let (root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        backend.fail_prepare_once.store(true, Ordering::SeqCst);
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::DeliveryFailed
        );
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert!(ticket.claimed_by.is_none());
        assert!(
            ticket
                .notes
                .iter()
                .any(|note| note.text.contains("will retry this same ticket"))
        );
        let recovered = AppState::new(store.clone(), "synthetic-secret".into())
            .unwrap()
            .with_checkout_registry(root.path().join("checkouts.json"));
        let recovered = with_scheduled_backend(recovered, backend.clone());
        let retry = records(&settings).unwrap()[0].history[0]
            .delivery_retry
            .unwrap();
        let retry_at = retry.retry_after_ms.unwrap();
        deliver_pending_at(&recovered, &checkout, retry_at - 1)
            .await
            .unwrap();
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        deliver_pending_at(&recovered, &checkout, retry_at)
            .await
            .unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(
            records(&settings).unwrap()[0].history[0]
                .ticket_id
                .as_deref(),
            Some(ticket_id.as_str())
        );
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn hs2_nr0vrf_restart_preserves_uncertain_exact_turn_without_replay() {
        for accepted in [false, true] {
            let (root, state, checkout, settings, store) = fixture();
            let backend = ScheduledFakeDrive::default();
            let state = with_scheduled_backend(state, backend.clone());
            let (ticket_id, _) =
                due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
            let date = records(&settings).unwrap()[0].history[0]
                .occurrence_date
                .clone();
            let outcome = if accepted {
                command_schedules::OccurrenceOutcome::Delivered
            } else {
                command_schedules::OccurrenceOutcome::DeliveryDispatching
            };
            let mut stored = records(&settings).unwrap();
            stored[0].history[0].outcome = outcome;
            settings
                .set(command_schedules::SETTING, json!(stored), Scope::Local)
                .unwrap();

            let recovered = AppState::new(store.clone(), "synthetic-secret".into())
                .unwrap()
                .with_checkout_registry(root.path().join("checkouts.json"));
            let recovered = with_scheduled_backend(recovered, backend.clone());
            reconcile_interrupted_checkout(&recovered, &checkout).unwrap();
            assert_eq!(
                records(&settings).unwrap()[0].history[0].outcome,
                command_schedules::OccurrenceOutcome::DeliveryUncertain,
            );
            deliver_pending(&recovered, &checkout).await.unwrap();
            assert!(backend.preparations.lock().unwrap().is_empty());
            assert!(backend.turns.lock().unwrap().is_empty());
            assert_eq!(
                records(&settings).unwrap()[0].history[0]
                    .ticket_id
                    .as_deref(),
                Some(ticket_id.as_str())
            );
            assert_eq!(
                records(&settings).unwrap()[0].history[0].occurrence_date,
                date
            );
            assert_eq!(
                ops::query(&store, &TicketQuery::default()).unwrap().len(),
                1
            );
            let notes = &ops::query(&store, &TicketQuery::default()).unwrap()[0].notes;
            assert!(
                notes
                    .iter()
                    .any(|note| note.text.contains("will not send the prompt again"))
            );
            // A second restart is idempotent, including its note history.
            let note_count = notes.len();
            reconcile_interrupted_checkout(&recovered, &checkout).unwrap();
            assert_eq!(
                ops::query(&store, &TicketQuery::default()).unwrap()[0]
                    .notes
                    .len(),
                note_count
            );
        }
    }

    #[tokio::test]
    async fn hs2_nr0vrf_confirmed_turn_stays_delivered_on_restart() {
        let (_root, state, checkout, settings, _store) = fixture();
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let mut stored = records(&settings).unwrap();
        stored[0].history[0].outcome = command_schedules::OccurrenceOutcome::Delivered;
        stored[0].history[0].turn_completed = Some(true);
        settings
            .set(command_schedules::SETTING, json!(stored), Scope::Local)
            .unwrap();
        reconcile_interrupted_checkout(&state, &checkout).unwrap();
        let item = &records(&settings).unwrap()[0].history[0];
        assert_eq!(
            item.outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(item.turn_completed, Some(true));
        assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
        // Older accepted records lacked completion evidence. Preserve their
        // historical outcome rather than marking every prior run uncertain.
        let mut legacy = records(&settings).unwrap();
        legacy[0].history[0].turn_completed = None;
        settings
            .set(command_schedules::SETTING, json!(legacy), Scope::Local)
            .unwrap();
        reconcile_interrupted_checkout(&state, &checkout).unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
    }

    #[tokio::test]
    async fn hs2_3wzt3w_failed_provider_turn_releases_claim_without_replay() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "codex");
        let backend = ScheduledFakeDrive::default();
        backend.fail_turn_once.store(true, Ordering::SeqCst);
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        let item =
            wait_for_failed_delivery(&settings, &store, OccurrenceOutcome::DeliveryFailed).await;
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert!(ticket.claimed_by.is_none());
        assert!(
            ticket
                .notes
                .iter()
                .any(|note| note.text.contains("ai_turn_failed"))
        );
        assert_eq!(item.delivery_tool.as_deref(), Some("codex"));
        assert_eq!(item.delivery_retry.unwrap().retry_after_ms, None);
        deliver_pending_at(&state, &checkout, i64::MAX)
            .await
            .unwrap();
        assert_eq!(backend.turns.lock().unwrap().len(), 1);
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::DeliveryFailed
        );
        assert_eq!(
            records(&settings).unwrap()[0].history[0]
                .ticket_id
                .as_deref(),
            Some(ticket_id.as_str())
        );
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
    }

    fn configure_backup(settings: &Settings, primary: &str) {
        settings
            .set(
                "ai.defaults",
                json!({
                    "tool": [primary, "claude"],
                    "providers": {
                        "claude": {"model": "backup-model", "effort": "medium", "permission_mode": "ask"}
                    }
                }),
                Scope::Local,
            )
            .unwrap();
    }

    fn synthetic_quota() -> ProviderLimit {
        let reset = OffsetDateTime::now_utc() + Duration::hours(1);
        ProviderLimit {
            kind: ProviderLimitKind::UsageLimit,
            resets_at_ms: Some(u64::try_from(reset.unix_timestamp()).unwrap() * 1_000),
            refused_before_execution: false,
        }
    }

    fn assert_safe_limit_note(store: &FsStore, limit: ProviderLimit) {
        let ticket = ops::query(store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(ticket.claimed_by, None);
        let notes = ticket
            .notes
            .iter()
            .map(|note| note.text.as_str())
            .collect::<Vec<_>>();
        let note = notes
            .iter()
            .find(|note| note.contains("its turn failed"))
            .unwrap();
        assert!(note.contains("account usage limit"));
        let reset = OffsetDateTime::from_unix_timestamp(
            i64::try_from(limit.resets_at_ms.unwrap() / 1_000).unwrap(),
        )
        .unwrap()
        .format(&Rfc3339)
        .unwrap();
        assert!(note.contains(&reset), "{note}");
        assert!(
            !notes
                .iter()
                .any(|note| note.contains("synthetic-provider-output-must-stay-private"))
        );
    }

    #[tokio::test]
    async fn hs2_tb7whr_scheduled_turn_records_unproven_limit_and_releases_claim() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "codex");
        let backend = ScheduledFakeDrive::default();
        let limit = synthetic_quota();
        *backend.limit_once.lock().unwrap() = Some(limit);
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        let item =
            wait_for_failed_delivery(&settings, &store, OccurrenceOutcome::DeliveryFailed).await;
        assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
        assert_eq!(
            item.delivery_failure,
            Some(DeliveryFailure::accepted_turn(Some(limit)).diagnostic())
        );
        assert_eq!(item.delivery_retry.unwrap().failure_count, 1);
        assert_eq!(item.delivery_retry.unwrap().retry_after_ms, None);
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        assert_safe_limit_note(&store, limit);
    }

    fn assert_backup_claim(store: &FsStore, backend: &ScheduledFakeDrive, scheduled: bool) {
        let tickets = ops::query(store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        let ticket = &tickets[0];
        let preparations = backend.preparations.lock().unwrap();
        let backup = preparations.last().unwrap();
        assert_eq!(backup.0, "claude");
        assert_eq!(backup.1.as_deref(), Some("backup-model"));
        assert_eq!(backup.2.as_deref(), Some("medium"));
        assert_eq!(backup.4.as_deref(), Some("ask"));
        let kind = if scheduled { "scheduled" } else { "command" };
        let connection = format!(
            "hotsheet-{kind}-{}-claude",
            ticket.id.to_string().to_ascii_lowercase()
        );
        let expected = hotsheet_aitools::session_worker_id("claude", &connection);
        assert_eq!(backup.3.as_deref(), Some(expected.as_str()));
        if !scheduled || ticket.claimed_by.is_some() {
            assert_eq!(backup.3, ticket.claimed_by);
        }
        if preparations.len() == 2 {
            assert_ne!(preparations[0].3, backup.3);
        }
        assert!(
            backend
                .turns
                .lock()
                .unwrap()
                .iter()
                .all(|turn| turn.contains(&ticket.slug))
        );
    }

    #[tokio::test]
    async fn hs2_3wzt3w_checkout_ai_settings_preserve_order_after_discovery_promotes_backup() {
        let (_root, state, checkout, settings, _store) = fixture();
        configure_backup(&settings, "missing-tool");
        let state = with_scheduled_backend(state, ScheduledFakeDrive::default());
        let router = crate::app(state);
        let (status, body) = send_json(
            &router,
            "GET",
            &format!("/checkouts/{checkout}/ai-settings"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["tool"], "claude");
        assert_eq!(
            body["configured_tool_order"],
            json!(["missing-tool", "claude"])
        );
    }

    #[tokio::test]
    async fn hs2_2949ej_delayed_cleanup_does_not_release_the_same_workers_replacement() {
        let (_root, state, checkout, settings, store) = fixture();
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let (entry, native_id) =
            claims::checkout_claim_entry(&state, &checkout, &ticket_id).unwrap();
        let id = entry.resolve(&native_id).unwrap().unwrap().id;
        let at = crate::now();
        let worker = "synthetic-worker";
        let first = ops::claim(&store, &id, &at, at.plus_minutes(30), worker, None).unwrap();
        let claim = DeliveryClaim {
            worker: worker.into(),
            attempt: claim_gate::attempt_id(&first, worker).unwrap(),
            ticket: id,
            store: multistore::store_url_id(&entry.store),
            store_instance: entry.instance_id,
        };
        ops::release(&store, &id, at.plus_minutes(1), worker, false).unwrap();
        let replacement = ops::claim(
            &store,
            &id,
            &at.plus_minutes(2),
            at.plus_minutes(32),
            worker,
            None,
        )
        .unwrap();
        assert_ne!(
            claim_gate::attempt_id(&replacement, worker),
            Some(claim.attempt)
        );
        assert!(!release_delivery_claim(&state, &checkout, &ticket_id, &claim).await);
        assert_eq!(store.read_ticket(&id).unwrap(), replacement);
    }

    #[tokio::test]
    async fn hs2_2949ej_reserved_command_claim_never_allows_the_backup_provider() {
        use hotsheet_ticketing::claim_backends::{
            BackendConfiguration, BackendKind, Scope, git_store_sources,
        };
        use hotsheet_ticketing::gitref_cas::{Acquired, GitRefCas};

        for before_execution in [false, true] {
            let (root, state, checkout, settings, store) = fixture();
            let receiver = root.path().join("claim-receiver.git");
            let git = |cwd: &std::path::Path, args: &[&str]| {
                let result = hotsheet_ticketing::git::launch("git")
                    .current_dir(cwd)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
            };
            git(
                root.path(),
                &["init", "--bare", "-q", receiver.to_str().unwrap()],
            );
            git(
                store.root(),
                &["remote", "add", "origin", receiver.to_str().unwrap()],
            );
            let sources = git_store_sources(&store);
            Scope::Project {
                root: store.root().to_path_buf(),
            }
            .update(|registry| {
                registry.upsert_configuration(BackendConfiguration::new(
                    "synthetic",
                    BackendKind::GitRef,
                )?)?;
                registry.bind_source(&sources[0], "synthetic");
                Ok(())
            })
            .unwrap();
            configure_backup(&settings, "codex");
            let backend = ScheduledFakeDrive {
                before_prepare: Some(|store, tool| {
                    if tool != "codex" {
                        return;
                    }
                    let ticket = ops::query(store, &TicketQuery::default())
                        .unwrap()
                        .remove(0);
                    let gate = claim_gate::ticket_gate(store).unwrap().unwrap();
                    let name = GitRefCas::ticket_ref(&ticket.id);
                    let (_, mut marker) = gate.cas.read(&name).unwrap().unwrap();
                    marker.metadata.insert(
                        "hotsheet.completion-reservation".into(),
                        Ulid::new().to_string(),
                    );
                    let now = u64::try_from(Timestamp::now().as_millisecond()).unwrap();
                    assert!(matches!(
                        gate.cas.acquire(&name, marker, now).unwrap(),
                        Acquired::Won(_)
                    ));
                }),
                ..Default::default()
            };
            let expected = if before_execution {
                *backend.limit_once.lock().unwrap() = Some(ProviderLimit {
                    refused_before_execution: true,
                    ..synthetic_quota()
                });
                OccurrenceOutcome::DeliveryFailed
            } else {
                backend.fail_prepare_once.store(true, Ordering::SeqCst);
                OccurrenceOutcome::DeliveryUncertain
            };
            let state = with_scheduled_backend(state, backend.clone());
            let (ticket_id, _) =
                due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
            deliver_pending(&state, &checkout).await.unwrap();
            let result = tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    let item = records(&settings).unwrap()[0].history[0].clone();
                    if matches!(
                        item.outcome,
                        OccurrenceOutcome::DeliveryFailed | OccurrenceOutcome::DeliveryUncertain
                    ) || item.turn_completed == Some(true)
                    {
                        break item;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(result.outcome, expected);
            assert_eq!(result.ticket_id.as_deref(), Some(ticket_id.as_str()));
            let ticket = ops::query(&store, &TicketQuery::default())
                .unwrap()
                .remove(0);
            {
                let preparation = backend.preparations.lock().unwrap();
                assert_eq!(preparation.len(), 1);
                assert_eq!(preparation[0].0, "codex");
                assert_eq!(ticket.claimed_by, preparation[0].3);
            }
            assert!(ticket.claimed_by.is_some());
            let gate = claim_gate::ticket_gate(&store).unwrap().unwrap();
            let (_, marker) = gate
                .cas
                .read(&GitRefCas::ticket_ref(&ticket.id))
                .unwrap()
                .unwrap();
            assert!(
                marker
                    .metadata
                    .contains_key("hotsheet.completion-reservation")
            );
            assert_ne!(
                ticket.claim_history.last().map(|event| event.kind),
                Some(hotsheet_model::ClaimEventKind::Release)
            );
            deliver_pending_at(&state, &checkout, i64::MAX)
                .await
                .unwrap();
            assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn hs2_3wzt3w_scheduled_handoff_records_the_safe_backup_on_the_same_occurrence() {
        for scenario in ["unavailable", "stale-options", "preparation", "refusal"] {
            let (_root, state, checkout, settings, store) = fixture();
            let backend = ScheduledFakeDrive::default();
            configure_backup(
                &settings,
                if scenario == "unavailable" {
                    "missing-tool"
                } else {
                    "codex"
                },
            );
            if scenario == "stale-options" {
                let mut saved = settings.get("ai.defaults", Scope::Local).unwrap().unwrap();
                saved["model"] = json!("codex-model");
                saved["effort"] = json!("no-longer-supported");
                settings.set("ai.defaults", saved, Scope::Local).unwrap();
            }
            if scenario == "preparation" {
                backend.fail_prepare_once.store(true, Ordering::SeqCst);
            }
            if scenario == "refusal" {
                *backend.limit_once.lock().unwrap() = Some(ProviderLimit {
                    refused_before_execution: true,
                    ..synthetic_quota()
                });
            }
            let state = with_scheduled_backend(state, backend.clone());
            let (ticket_id, _) =
                due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
            deliver_pending(&state, &checkout).await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    let history = records(&settings).unwrap().remove(0).history;
                    assert_eq!(history.len(), 1);
                    let item = &history[0];
                    assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
                    if item.turn_completed == Some(true) {
                        assert_eq!(item.outcome, OccurrenceOutcome::Delivered);
                        assert_eq!(item.delivery_tool.as_deref(), Some("claude"));
                        assert!(item.delivery_failure.is_none());
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect(scenario);
            assert_backup_claim(&store, &backend, true);
            assert_eq!(
                backend.turns.lock().unwrap().len(),
                if scenario == "refusal" { 2 } else { 1 }
            );
            deliver_pending_at(&state, &checkout, i64::MAX)
                .await
                .unwrap();
            assert_eq!(
                backend.preparations.lock().unwrap().len(),
                if matches!(scenario, "unavailable" | "stale-options") {
                    1
                } else {
                    2
                }
            );
        }
    }

    #[tokio::test]
    async fn hs2_3wzt3w_manual_run_updates_the_same_history_entry_after_safe_refusal() {
        for refused in [false, true] {
            let (_root, state, checkout, settings, store) = fixture();
            configure_backup(&settings, "codex");
            set_command_action(&settings, Some("new_ai_session"));
            let backend = ScheduledFakeDrive::default();
            if refused {
                *backend.limit_once.lock().unwrap() = Some(ProviderLimit {
                    refused_before_execution: true,
                    ..synthetic_quota()
                });
            } else {
                backend.fail_prepare_once.store(true, Ordering::SeqCst);
            }
            let router = crate::app(with_scheduled_backend(state, backend.clone()));
            let (status, launched) = send_json(
                &router,
                "POST",
                &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{launched}");
            assert_eq!(launched["delivery"], "started");
            assert_eq!(
                launched["run"]["launch"]["tool"],
                if refused { "codex" } else { "claude" }
            );
            let history = format!("/checkouts/{checkout}/command-runs");
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    let (_, runs) = send_json(&router, "GET", &history, None).await;
                    assert_eq!(runs.as_array().unwrap().len(), 1);
                    assert_eq!(runs[0]["id"], launched["run"]["id"]);
                    if runs[0]["launch"]["tool"] == "claude" {
                        assert!(runs[0].get("delivery_failure").is_none());
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            wait_for_turns(&backend, if refused { 2 } else { 1 }).await;
            assert_backup_claim(&store, &backend, false);
        }
    }

    #[tokio::test]
    async fn hs2_3wzt3w_exhausted_candidates_leave_one_ticket_queued() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "missing-tool");
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        backend.fail_prepare_once.store(true, Ordering::SeqCst);
        let router = crate::app(with_scheduled_backend(state, backend.clone()));
        let (status, launched) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{launched}");
        assert_eq!(launched["delivery"], "failed");
        assert!(launched["run"]["launch"].get("tool").is_none());
        assert!(backend.turns.lock().unwrap().is_empty());
        assert_eq!(launched["reason"], "ai_handoff_failed", "{launched}");
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        let tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        assert!(tickets[0].claimed_by.is_none());
        assert!(tickets[0].up_next);
    }

    #[tokio::test]
    async fn hs2_3wzt3w_busy_connection_at_send_advances_to_backup() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "codex");
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        let id = format!(
            "hotsheet-scheduled-{}",
            ticket.id.to_string().to_ascii_lowercase()
        );
        let project = state.checkout_registry.resolve(&checkout).unwrap();
        state
            .client_drives
            .create_or_attach(
                PrepareDrive {
                    journal_home: None,
                    store_path: store.root().into(),
                    source_id: multistore::store_url_id(&store),
                    project_path: project.root.into(),
                    tool: "codex".into(),
                    env: Vec::new(),
                    permission_bridge: state.permission_bridge(),
                    persistent_home: None,
                    model: None,
                    effort: None,
                    permission_mode: None,
                    ai_drive: None,
                },
                Some(id.clone()),
                None,
            )
            .unwrap();
        // Simulate a turn reserving this connection before this command hands over its prompt.
        let busy = state
            .client_drives
            .begin_correlated_turn(&id, None, None, None, None)
            .unwrap();
        deliver_pending(&state, &checkout).await.unwrap();
        wait_for_turns(&backend, 1).await;
        let item = &records(&settings).unwrap()[0].history[0];
        assert_eq!(item.outcome, OccurrenceOutcome::Delivered);
        assert_eq!(item.delivery_tool.as_deref(), Some("claude"));
        assert_backup_claim(&store, &backend, true);
        state
            .client_drives
            .finish_turn(&busy, &Err("synthetic reservation ended".into()));
    }

    #[test]
    fn hs2_3wzt3w_confirmed_backup_closes_the_exact_unsettled_fence() {
        let (_root, state, checkout, settings, _store) = fixture();
        let (ticket, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let key = records(&settings).unwrap()[0].history[0].key();
        let updated = set_delivery_outcome(
            &settings,
            "daily-summary",
            &key,
            &ticket,
            DeliveryChange::Dispatching(0),
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated.outcome, OccurrenceOutcome::DeliveryDispatching);
        assert!(
            !mark_turn_completed(
                &settings,
                "daily-summary",
                &key,
                "different-ticket",
                "claude"
            )
            .unwrap()
        );
        assert!(mark_turn_completed(&settings, "daily-summary", &key, &ticket, "claude").unwrap());
        let stored = records(&settings).unwrap();
        let item = &stored[0].history[0];
        assert_eq!(item.outcome, OccurrenceOutcome::Delivered);
        assert_eq!(item.delivery_tool.as_deref(), Some("claude"));
        assert_eq!(item.turn_completed, Some(true));
        assert!(!mark_turn_completed(&settings, "daily-summary", &key, &ticket, "codex").unwrap());
    }

    #[tokio::test]
    async fn hs2_3wzt3w_keeps_typed_refusal_when_backup_cannot_prepare() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "codex");
        let limit = ProviderLimit {
            refused_before_execution: true,
            ..synthetic_quota()
        };
        let backend = ScheduledFakeDrive {
            fail_provider: Some("claude"),
            ..Default::default()
        };
        *backend.limit_once.lock().unwrap() = Some(limit);
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        let item =
            wait_for_failed_delivery(&settings, &store, OccurrenceOutcome::DeliveryFailed).await;
        assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
        assert_eq!(item.delivery_tool.as_deref(), Some("codex"));
        assert_eq!(
            item.delivery_failure,
            Some(DeliveryFailure::accepted_turn(Some(limit)).diagnostic())
        );
        assert_eq!(item.delivery_retry.unwrap().retry_after_ms, None);
        assert_eq!(backend.preparations.lock().unwrap().len(), 2);
        assert_eq!(backend.turns.lock().unwrap().len(), 1);
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
    }

    async fn wait_for_failed_delivery(
        settings: &Settings,
        store: &FsStore,
        outcome: OccurrenceOutcome,
    ) -> OccurrenceResult {
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                let item = records(settings).unwrap()[0].history[0].clone();
                let ticket = ops::query(store, &TicketQuery::default())
                    .unwrap()
                    .remove(0);
                if item.outcome == outcome && ticket.claimed_by.is_none() {
                    return item;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn hs2_nab1da_preparation_exhausts_budget_on_exact_ticket_with_two_notes() {
        let (_root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let mut due_at = Timestamp::now().as_millisecond();
        for failure_count in 1..=3 {
            backend.fail_prepare_once.store(true, Ordering::SeqCst);
            deliver_pending_at(&state, &checkout, due_at).await.unwrap();
            let item =
                wait_for_failed_delivery(&settings, &store, OccurrenceOutcome::DeliveryFailed)
                    .await;
            let retry = item.delivery_retry.unwrap();
            assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
            assert_eq!(retry.failure_count, failure_count);
            assert_eq!(
                backend.preparations.lock().unwrap().len(),
                usize::from(failure_count)
            );
            if let Some(retry_at) = retry.retry_after_ms {
                deliver_pending_at(&state, &checkout, retry_at - 1)
                    .await
                    .unwrap();
                assert_eq!(
                    backend.preparations.lock().unwrap().len(),
                    usize::from(failure_count)
                );
                due_at = retry_at;
            } else {
                assert_eq!(failure_count, 3);
            }
        }
        reconcile_interrupted_checkout(&state, &checkout).unwrap();
        deliver_pending_at(&state, &checkout, i64::MAX)
            .await
            .unwrap();
        assert_eq!(backend.preparations.lock().unwrap().len(), 3);
        let mut tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        let notes = tickets.remove(0).notes;
        let delivery_notes: Vec<_> = notes
            .iter()
            .filter(|note| note.text.contains("ai_handoff_failed"))
            .collect();
        assert_eq!(delivery_notes.len(), 2);
        assert!(delivery_notes[0].text.contains("will retry"));
        assert!(delivery_notes[1].text.contains("retries have stopped"));
    }

    #[tokio::test]
    async fn hs2_3wzt3w_legacy_delivery_failure_without_stage_never_replays() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "codex");
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let mut stored = records(&settings).unwrap();
        let item = &mut stored[0].history[0];
        item.outcome = OccurrenceOutcome::DeliveryFailed;
        item.delivery_retry = Some(DeliveryRetry {
            failure_count: 1,
            retry_after_ms: Some(0),
        });
        settings
            .set(command_schedules::SETTING, json!(stored), Scope::Local)
            .unwrap();
        deliver_pending_at(&state, &checkout, i64::MAX)
            .await
            .unwrap();
        assert!(backend.preparations.lock().unwrap().is_empty());
        reconcile_interrupted_checkout(&state, &checkout).unwrap();
        let item = &records(&settings).unwrap()[0].history[0];
        assert_eq!(item.outcome, OccurrenceOutcome::DeliveryUncertain);
        assert!(item.delivery_retry.is_none());
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn hs2_nab1da_lost_accepted_turn_is_reconciled_without_replay() {
        let (_root, state, checkout, settings, store) = fixture();
        configure_backup(&settings, "codex");
        let backend = ScheduledFakeDrive::default();
        backend.lose_turn_once.store(true, Ordering::SeqCst);
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        let item =
            wait_for_failed_delivery(&settings, &store, OccurrenceOutcome::DeliveryUncertain).await;
        assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
        assert_eq!(item.delivery_retry, None);
        assert_eq!(
            item.delivery_failure,
            Some(DeliveryFailure::uncertain().diagnostic())
        );
        reconcile_interrupted_checkout(&state, &checkout).unwrap();
        deliver_pending_at(&state, &checkout, i64::MAX)
            .await
            .unwrap();
        assert_eq!(backend.turns.lock().unwrap().len(), 1);
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(
            ticket
                .notes
                .iter()
                .filter(|note| note.text.contains("will not send the prompt again"))
                .count(),
            1
        );
    }

    #[test]
    fn hs2_nab1da_configuration_errors_stop_without_consuming_retry_wakeups() {
        let DeliveryAttempt::Failed(failure) = DeliveryFailure::from_api(
            "ai_handoff_failed",
            ApiError::new(StatusCode::BAD_REQUEST, "invalid configured model"),
        ) else {
            panic!("expected a typed failure");
        };
        assert_eq!(delivery_retry(None, failure, 0).retry_after_ms, None);

        let DeliveryAttempt::Failed(failure) = DeliveryFailure::from_api(
            "ai_handoff_failed",
            ApiError::new(StatusCode::BAD_REQUEST, "temporary prepare error")
                .with_code(DRIVE_PREPARE_FAILED),
        ) else {
            panic!("expected a typed failure");
        };
        let first = delivery_retry(None, failure, 0);
        assert_eq!(first.retry_after_ms, Some(60_000));
        assert_eq!(
            delivery_retry(Some(first), failure, 60_000).retry_after_ms,
            Some(360_000)
        );
    }

    #[tokio::test]
    async fn hs2_nab1da_missing_provider_stops_without_claiming_or_replaying() {
        let (_root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = state
            .with_ai_tool_discovery(std::time::Duration::from_secs(3600), |_, _, _| Vec::new())
            .with_client_drive_backend(Arc::new(backend.clone()));
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        deliver_pending_at(&state, &checkout, i64::MAX)
            .await
            .unwrap();
        let record = records(&settings).unwrap().remove(0);
        let item = &record.history[0];
        assert_eq!(item.ticket_id.as_deref(), Some(ticket_id.as_str()));
        assert_eq!(item.outcome, OccurrenceOutcome::DeliveryFailed);
        assert_eq!(
            item.delivery_retry,
            Some(DeliveryRetry {
                failure_count: 1,
                retry_after_ms: None
            })
        );
        assert!(backend.preparations.lock().unwrap().is_empty());
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert!(ticket.claimed_by.is_none());
        assert_eq!(
            ticket
                .notes
                .iter()
                .filter(|note| note.text.contains("ai_provider_unavailable"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn hs2_mb3bqe_host_startup_delivers_existing_pending_one_time_ticket() {
        let (_root, state, checkout, settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket_id, _) = due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        let mut stored = records(&settings).unwrap();
        stored[0].schedule.recurrence.kind = command_schedules::RecurrenceKind::Once;
        stored[0].schedule.recurrence.date = Some("2026-03-08".into());
        stored[0].schedule.recurrence.start_date = None;
        stored[0].last_processed_date = Some("2026-03-08".into());
        settings
            .set(command_schedules::SETTING, json!(stored), Scope::Local)
            .unwrap();

        state.spawn_command_schedule_runner();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while records(&settings).unwrap()[0].history[0].outcome
                != command_schedules::OccurrenceOutcome::Delivered
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        state.begin_stopping();
        assert_eq!(
            records(&settings).unwrap()[0].history[0]
                .ticket_id
                .as_deref(),
            Some(ticket_id.as_str())
        );
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
    }

    #[test]
    fn hs2_g5j2e7_restart_reuses_occurrence_ticket_and_preserves_history() {
        let (_root, state, checkout, settings, store) = fixture();
        settings
            .set(
                command_schedules::SETTING,
                json!([sample_record("2026-03-07", ScheduleAction::CreateTicket)]),
                Scope::Local,
            )
            .unwrap();
        let now = Timestamp::from_second(1_772_980_200).unwrap(); // 2026-03-08 10:30 EDT
        process_checkout(&state, &checkout, now).unwrap();
        let created = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(created.len(), 1);
        assert!(created[0].tags.contains(&command_schedules::occurrence_tag(
            "daily-summary",
            "2026-03-08"
        )));
        assert!(created[0].up_next);
        let mut stale = records(&settings).unwrap();
        stale[0].last_processed_date = Some("2026-03-07".into());
        stale[0].history.clear();
        settings
            .set(command_schedules::SETTING, json!(stale), Scope::Local)
            .unwrap();
        process_checkout(&state, &checkout, now).unwrap();
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
        let recovered = records(&settings).unwrap();
        assert_eq!(recovered[0].history.len(), 1);
        assert_eq!(recovered[0].history[0].occurrence_date, "2026-03-08");
    }

    #[test]
    fn hs2_g5j2e7_manual_incomplete_ticket_skips_scheduled_occurrence() {
        let (_root, state, checkout, settings, store) = fixture();
        settings
            .set(
                command_schedules::SETTING,
                json!([sample_record("2026-03-07", ScheduleAction::CreateTicket)]),
                Scope::Local,
            )
            .unwrap();
        let manual = ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "SY",
            hotsheet_model::Timestamp::new("2026-03-07T00:00:00Z"),
            NewTicket {
                title: "Manual summary".into(),
                category: "task".into(),
                tags: vec![command_schedules::command_tag("daily-summary")],
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let now = Timestamp::from_second(1_772_980_200).unwrap();
        process_checkout(&state, &checkout, now).unwrap();
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
        let history = &records(&settings).unwrap()[0].history;
        assert_eq!(
            history[0].outcome,
            command_schedules::OccurrenceOutcome::SkippedOpenTicket
        );
        assert_eq!(
            history[0].ticket_slug.as_deref(),
            Some(manual.slug.as_str())
        );
    }

    #[test]
    fn hs2_g5j2e7_dst_gap_runs_at_next_valid_time_and_fold_once() {
        let mut schedule = sample_record("2026-03-07", ScheduleAction::CreateTicket).schedule;
        schedule.local_time = "02:30".into();
        let gap = command_schedules::parse_date("2026-03-08").unwrap();
        let instant = occurrence_instant(&schedule, gap).unwrap();
        assert_eq!(instant.to_string(), "2026-03-08T07:00:00Z");
        schedule.local_time = "01:30".into();
        let fold = command_schedules::parse_date("2026-11-01").unwrap();
        let instant = occurrence_instant(&schedule, fold).unwrap();
        assert_eq!(instant.to_string(), "2026-11-01T05:30:00Z");
    }

    #[test]
    fn hs2_g5j2e7_missed_one_time_occurrence_is_created_on_host_return() {
        let (_root, state, checkout, settings, store) = fixture();
        let mut record = sample_record("2026-03-07", ScheduleAction::CreateTicket);
        record.schedule.recurrence.kind = command_schedules::RecurrenceKind::Once;
        record.schedule.recurrence.date = Some("2026-03-08".into());
        record.schedule.recurrence.start_date = None;
        record.schedule.recurrence.every = None;
        settings
            .set(command_schedules::SETTING, json!([record]), Scope::Local)
            .unwrap();
        let host_returns = Timestamp::from_second(1_773_152_000).unwrap();
        process_checkout(&state, &checkout, host_returns).unwrap();
        let tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        assert!(tickets[0].tags.contains(&command_schedules::occurrence_tag(
            "daily-summary",
            "2026-03-08"
        )));
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Created
        );
    }

    #[tokio::test]
    async fn hs2_g5j2e7_schedule_api_persists_lists_and_deletes() {
        let (_root, state, checkout, _settings, _store) = fixture();
        let router = crate::app(state);
        let path = format!("/checkouts/{checkout}/command-schedules/daily-summary");
        let input = json!({
            "time_zone":"America/New_York", "local_time":"09:00",
            "action":"create_ticket", "paused":false,
            "recurrence":{"kind":"monthly", "start_date":"2026-12-01", "every":1,
                "on":{"kind":"weekday_ordinal", "ordinal":1,"weekday":2}}
        });
        let request = |method: &str, uri: &str, body: Option<String>| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("x-hotsheet-secret", "synthetic-secret")
                .header("content-type", "application/json")
                .body(body.map_or_else(Body::empty, Body::from))
                .unwrap()
        };
        let preview = router
            .clone()
            .oneshot(request(
                "POST",
                &format!("/checkouts/{checkout}/command-schedules/preview"),
                Some(input.to_string()),
            ))
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        let body = axum::body::to_bytes(preview.into_body(), usize::MAX)
            .await
            .unwrap();
        let draft: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(draft["next_runs"].as_array().unwrap().len(), 3);
        let saved = router
            .clone()
            .oneshot(request("PUT", &path, Some(input.to_string())))
            .await
            .unwrap();
        assert_eq!(saved.status(), StatusCode::OK);
        let list = router
            .clone()
            .oneshot(request(
                "GET",
                &format!("/checkouts/{checkout}/command-schedules"),
                None,
            ))
            .await
            .unwrap();
        assert_eq!(list.status(), StatusCode::OK);
        let body = axum::body::to_bytes(list.into_body(), usize::MAX)
            .await
            .unwrap();
        let schedules: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(schedules[0]["schedule"]["command_id"], "daily-summary");
        assert_eq!(schedules[0]["next_runs"].as_array().unwrap().len(), 3);
        let deleted = router
            .clone()
            .oneshot(request("DELETE", &path, None))
            .await
            .unwrap();
        assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
        let list = router
            .oneshot(request(
                "GET",
                &format!("/checkouts/{checkout}/command-schedules"),
                None,
            ))
            .await
            .unwrap();
        let body = axum::body::to_bytes(list.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            json!([])
        );
    }

    fn ts(raw: &str) -> Timestamp {
        raw.parse().unwrap()
    }

    fn hourly_record(cursor_date: &str, cursor_time: &str) -> ScheduleRecord {
        let mut record = sample_record(cursor_date, ScheduleAction::CreateTicket);
        record.schedule.recurrence.kind = command_schedules::RecurrenceKind::Hourly;
        record.last_processed_time = Some(cursor_time.into());
        record
    }

    fn sub_day_runs(schedule: &CommandSchedule, after: &str, through: &str) -> Vec<String> {
        let zone = hotsheet_ticketing::zone_database::named(&schedule.time_zone).unwrap();
        let parse = |raw: &str| {
            let (date, time) = raw.split_once('T').unwrap();
            let (hour, minute) = command_schedules::parse_local_time(time).unwrap();
            command_schedules::parse_date(date)
                .unwrap()
                .with_time(Time::from_hms(hour, minute, 0).unwrap())
        };
        sub_day_instants(schedule, &zone, parse(after), parse(through), 100)
            .unwrap()
            .into_iter()
            .map(|(slot, instant)| {
                format!(
                    "{}T{} {instant}",
                    slot.date(),
                    command_schedules::format_local_time(slot.time())
                )
            })
            .collect()
    }

    #[test]
    fn hs2_29v4zg_dst_gap_and_fold_never_double_run_sub_day_slots() {
        let mut schedule = hourly_record("2026-03-07", "00:00").schedule;
        schedule.local_time = "00:00".into();
        schedule.recurrence.start_date = Some("2026-03-08".into());
        // Spring forward in New York: 02:00 does not exist and the 03:00 slot covers it.
        assert_eq!(
            sub_day_runs(&schedule, "2026-03-08T00:30", "2026-03-08T04:00"),
            [
                "2026-03-08T01:00 2026-03-08T06:00:00Z",
                "2026-03-08T03:00 2026-03-08T07:00:00Z",
                "2026-03-08T04:00 2026-03-08T08:00:00Z"
            ]
        );
        // Every 40 minutes: 02:00 and 02:40 both fall in the gap; only the later one runs,
        // at the first valid minute, and 03:20 keeps its own instant.
        schedule.recurrence.kind = command_schedules::RecurrenceKind::Minutely;
        schedule.recurrence.every = Some(40);
        assert_eq!(
            sub_day_runs(&schedule, "2026-03-08T01:00", "2026-03-08T03:20"),
            [
                "2026-03-08T01:20 2026-03-08T06:20:00Z",
                "2026-03-08T02:40 2026-03-08T07:00:00Z",
                "2026-03-08T03:20 2026-03-08T07:20:00Z"
            ]
        );
        // Fall back: the repeated 01:00 hour runs once, at its first (EDT) instant.
        schedule.recurrence.kind = command_schedules::RecurrenceKind::Hourly;
        schedule.recurrence.every = Some(1);
        schedule.recurrence.start_date = Some("2026-11-01".into());
        assert_eq!(
            sub_day_runs(&schedule, "2026-10-31T23:30", "2026-11-01T02:00"),
            [
                "2026-11-01T00:00 2026-11-01T04:00:00Z",
                "2026-11-01T01:00 2026-11-01T05:00:00Z",
                "2026-11-01T02:00 2026-11-01T07:00:00Z"
            ]
        );
    }

    #[test]
    fn hs2_29v4zg_hourly_occurrence_identity_wake_and_restart() {
        let (_root, state, checkout, settings, store) = fixture();
        settings
            .set(
                command_schedules::SETTING,
                json!([hourly_record("2026-03-08", "09:00")]),
                Scope::Local,
            )
            .unwrap();
        // 10:30 EDT: the 10:00 slot is due, and the scheduler wakes for 11:00 EDT.
        let now = ts("2026-03-08T14:30:00Z");
        let wake = process_checkout(&state, &checkout, now).unwrap();
        assert_eq!(wake, Some(ts("2026-03-08T15:00:00Z")));
        let tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        assert!(
            tickets[0]
                .tags
                .contains(&"hs2-occurrence:daily-summary:2026-03-08t1000".to_owned())
        );
        let record = records(&settings).unwrap().remove(0);
        assert_eq!(record.last_processed_date.as_deref(), Some("2026-03-08"));
        assert_eq!(record.last_processed_time.as_deref(), Some("10:00"));
        assert_eq!(record.history.len(), 1);
        assert_eq!(record.history[0].key(), "2026-03-08T10:00");
        // A second pass in the same slot is a no-op.
        assert_eq!(
            process_checkout(&state, &checkout, now).unwrap(),
            Some(ts("2026-03-08T15:00:00Z"))
        );
        assert_eq!(records(&settings).unwrap()[0].history.len(), 1);
        // A crash after the ticket write but before the cursor write reuses the ticket.
        let mut stale = records(&settings).unwrap();
        stale[0].last_processed_time = Some("09:00".into());
        stale[0].history.clear();
        settings
            .set(command_schedules::SETTING, json!(stale), Scope::Local)
            .unwrap();
        process_checkout(&state, &checkout, now).unwrap();
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );
        let record = records(&settings).unwrap().remove(0);
        assert_eq!(record.history.len(), 1);
        assert_eq!(
            record.history[0].outcome,
            command_schedules::OccurrenceOutcome::Created
        );
        assert_eq!(
            next_runs(&record.schedule, now).unwrap(),
            [
                "2026-03-08T15:00:00Z",
                "2026-03-08T16:00:00Z",
                "2026-03-08T17:00:00Z"
            ]
        );
    }

    #[test]
    fn hs2_29v4zg_open_ticket_skips_once_then_next_slot_runs_after_completion() {
        let (_root, state, checkout, settings, store) = fixture();
        settings
            .set(
                command_schedules::SETTING,
                json!([hourly_record("2026-03-08", "09:00")]),
                Scope::Local,
            )
            .unwrap();
        process_checkout(&state, &checkout, ts("2026-03-08T14:05:00Z")).unwrap();
        // The 10:00 ticket is still open at 11:00 and 12:00: one skip entry, no ticket.
        process_checkout(&state, &checkout, ts("2026-03-08T15:05:00Z")).unwrap();
        process_checkout(&state, &checkout, ts("2026-03-08T16:05:00Z")).unwrap();
        let tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        let record = records(&settings).unwrap().remove(0);
        assert_eq!(record.last_processed_time.as_deref(), Some("12:00"));
        let outcomes: Vec<_> = record
            .history
            .iter()
            .map(|item| (item.key(), item.outcome))
            .collect();
        assert_eq!(
            outcomes,
            [
                (
                    "2026-03-08T10:00".to_owned(),
                    command_schedules::OccurrenceOutcome::Created
                ),
                (
                    "2026-03-08T11:00".to_owned(),
                    command_schedules::OccurrenceOutcome::SkippedOpenTicket
                ),
            ]
        );
        assert_eq!(record.history[1].ticket_slug, record.history[0].ticket_slug);
        ops::update(
            &store,
            &tickets[0].id,
            crate::now(),
            ops::TicketPatch {
                status: Some(hotsheet_model::Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        process_checkout(&state, &checkout, ts("2026-03-08T17:05:00Z")).unwrap();
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            2
        );
        let record = records(&settings).unwrap().remove(0);
        assert_eq!(
            record.history.last().map(|item| (item.key(), item.outcome)),
            Some((
                "2026-03-08T13:00".to_owned(),
                command_schedules::OccurrenceOutcome::Created
            ))
        );
    }

    #[test]
    fn hs2_29v4zg_missed_slots_coalesce_and_fold_does_not_replay() {
        let (_root, state, checkout, settings, store) = fixture();
        settings
            .set(
                command_schedules::SETTING,
                json!([hourly_record("2026-03-08", "10:00")]),
                Scope::Local,
            )
            .unwrap();
        // Back at 16:20 EDT after six missed slots: only 16:00 runs.
        process_checkout(&state, &checkout, ts("2026-03-08T20:20:00Z")).unwrap();
        let tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);
        assert!(
            tickets[0]
                .tags
                .contains(&"hs2-occurrence:daily-summary:2026-03-08t1600".to_owned())
        );
        assert_eq!(records(&settings).unwrap()[0].history.len(), 1);

        let (_root, state, checkout, settings, store) = fixture();
        settings
            .set(
                command_schedules::SETTING,
                json!([hourly_record("2026-11-01", "01:00")]),
                Scope::Local,
            )
            .unwrap();
        // 01:30 EST, the second pass through the 01:00 hour: nothing is due again.
        let wake = process_checkout(&state, &checkout, ts("2026-11-01T06:30:00Z")).unwrap();
        assert!(
            ops::query(&store, &TicketQuery::default())
                .unwrap()
                .is_empty()
        );
        assert_eq!(wake, Some(ts("2026-11-01T07:00:00Z")));
    }

    #[test]
    fn hs2_29v4zg_record_without_cursor_starts_now_instead_of_backfilling() {
        let (_root, state, checkout, settings, store) = fixture();
        let mut record = hourly_record("2026-03-08", "09:00");
        record.last_processed_date = None;
        record.last_processed_time = None;
        settings
            .set(command_schedules::SETTING, json!([record]), Scope::Local)
            .unwrap();
        let wake = process_checkout(&state, &checkout, ts("2026-03-08T14:30:45Z")).unwrap();
        assert_eq!(wake, Some(ts("2026-03-08T15:00:00Z")));
        assert!(
            ops::query(&store, &TicketQuery::default())
                .unwrap()
                .is_empty()
        );
        let record = records(&settings).unwrap().remove(0);
        assert_eq!(record.last_processed_date.as_deref(), Some("2026-03-08"));
        assert_eq!(record.last_processed_time.as_deref(), Some("10:30"));
    }

    #[tokio::test]
    async fn hs2_29v4zg_schedule_api_accepts_hourly_and_enforces_minimum_interval() {
        let (_root, state, checkout, settings, _store) = fixture();
        let router = crate::app(state);
        let request = |method: &str, uri: String, body: serde_json::Value| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("x-hotsheet-secret", "synthetic-secret")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        };
        let input = |kind: &str, every: u16| {
            json!({
                "time_zone": "UTC", "local_time": "00:00", "action": "create_ticket",
                "recurrence": {"kind": kind, "start_date": "2026-01-01", "every": every}
            })
        };
        let preview = router
            .clone()
            .oneshot(request(
                "POST",
                format!("/checkouts/{checkout}/command-schedules/preview"),
                input("hourly", 2),
            ))
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        let body = axum::body::to_bytes(preview.into_body(), usize::MAX)
            .await
            .unwrap();
        let runs: Vec<Timestamp> =
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["next_runs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|run| run.as_str().unwrap().parse().unwrap())
                .collect();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[1].as_second() - runs[0].as_second(), 7200);
        assert_eq!(runs[0].as_second() % 7200, 0);
        let refused = router
            .clone()
            .oneshot(request(
                "PUT",
                format!("/checkouts/{checkout}/command-schedules/daily-summary"),
                input("minutely", 4),
            ))
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        // HS2-REAA6X: an hour interval spans days up to a year; past it is refused.
        let preview = router
            .clone()
            .oneshot(request(
                "POST",
                format!("/checkouts/{checkout}/command-schedules/preview"),
                input("hourly", 37),
            ))
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        let body = axum::body::to_bytes(preview.into_body(), usize::MAX)
            .await
            .unwrap();
        let runs: Vec<Timestamp> =
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["next_runs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|run| run.as_str().unwrap().parse().unwrap())
                .collect();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[1].as_second() - runs[0].as_second(), 37 * 3600);
        assert_eq!(runs[2].as_second() - runs[1].as_second(), 37 * 3600);
        let too_long = router
            .clone()
            .oneshot(request(
                "PUT",
                format!("/checkouts/{checkout}/command-schedules/daily-summary"),
                input("hourly", 8761),
            ))
            .await
            .unwrap();
        assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);
        let saved = router
            .oneshot(request(
                "PUT",
                format!("/checkouts/{checkout}/command-schedules/daily-summary"),
                input("minutely", 5),
            ))
            .await
            .unwrap();
        assert_eq!(saved.status(), StatusCode::OK);
        let record = records(&settings).unwrap().remove(0);
        assert_eq!(
            record.schedule.recurrence.kind,
            command_schedules::RecurrenceKind::Minutely
        );
        // The cursor starts at the current minute, so passed slots are not backfilled.
        assert!(record.sub_day_cursor().is_some());
        // The headless settings path validates the same rule.
        let mut invalid_record = record.clone();
        invalid_record.schedule.recurrence.every = Some(1);
        assert!(
            settings
                .set(
                    command_schedules::SETTING,
                    json!([invalid_record]),
                    Scope::Local
                )
                .is_err()
        );
    }

    #[tokio::test]
    async fn hs2_29v4zg_sub_day_delivery_updates_its_exact_occurrence() {
        let (_root, state, checkout, settings, _store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let mut record = hourly_record("2026-03-08", "09:00");
        record.schedule.action = Some(ScheduleAction::NewAiSession);
        settings
            .set(command_schedules::SETTING, json!([record]), Scope::Local)
            .unwrap();
        process_checkout(&state, &checkout, ts("2026-03-08T14:05:00Z")).unwrap();
        // The open ticket skips 11:00; the skip shares the ticket id but not the key.
        process_checkout(&state, &checkout, ts("2026-03-08T15:05:00Z")).unwrap();
        deliver_pending(&state, &checkout).await.unwrap();
        let history = records(&settings).unwrap()[0].history.clone();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].key(), "2026-03-08T10:00");
        assert_eq!(
            history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(
            history[1].outcome,
            command_schedules::OccurrenceOutcome::SkippedOpenTicket
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
    }

    async fn send_json(
        router: &axum::Router,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("x-hotsheet-secret", "synthetic-secret")
                    .header("content-type", "application/json")
                    .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn set_command_action(settings: &Settings, action: Option<&str>) {
        let mut command = json!({"id":"daily-summary","title":"Daily summary","kind":"ai","prompt":"Summarize synthetic work"});
        if let Some(action) = action {
            command["action"] = action.into();
        }
        settings
            .set("commands", json!([command]), Scope::Local)
            .unwrap();
    }

    async fn wait_for_turns(backend: &ScheduledFakeDrive, count: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while backend.turns.lock().unwrap().len() < count {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("fake drive turn");
    }

    /// HS2-17Y2EC: a command whose action starts a new session runs headlessly over HTTP: the
    /// exact ticket is created, claimed by the new session's worker before the handoff, and
    /// recorded as the command's launch.
    #[tokio::test]
    async fn hs2_17y2ec_ai_run_new_session_claims_ticket_and_records_launch() {
        let (_root, state, checkout, settings, store) = fixture();
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        let router = crate::app(with_scheduled_backend(state, backend.clone()));
        let (status, body) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["action"], "new_ai_session");
        assert_eq!(body["delivery"], "started");
        assert!(body.get("reason").is_none());
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(body["ticket"]["slug"], ticket.slug.as_str());
        assert!(
            ticket
                .tags
                .iter()
                .any(|tag| tag == "hs2-command:daily-summary")
        );
        let worker = hotsheet_aitools::session_worker_id(
            "codex",
            &format!(
                "hotsheet-command-{}",
                ticket.id.to_string().to_ascii_lowercase()
            ),
        );
        assert_eq!(ticket.claimed_by.as_deref(), Some(worker.as_str()));
        // HS2-A3CS42: a person or headless caller ran the command; Hot Sheet's runner
        // started the ticket for the session it launched.
        assert_start_activity_by(&ticket, "hotsheet-command-runner");
        assert_eq!(
            backend.preparations.lock().unwrap()[0].3.as_deref(),
            Some(worker.as_str())
        );
        wait_for_turns(&backend, 1).await;
        assert!(backend.turns.lock().unwrap()[0].contains(&ticket.slug));
        assert_eq!(body["run"]["launch"]["kind"], "ai");
        assert_eq!(body["run"]["launch"]["tool"], "codex");
        assert_eq!(body["run"]["launch"]["ticket_slug"], ticket.slug.as_str());
        let (_, runs) = send_json(
            &router,
            "GET",
            &format!("/checkouts/{checkout}/command-runs"),
            None,
        )
        .await;
        assert_eq!(runs[0]["command_id"], "daily-summary");
    }

    /// HS2-A3CS42: the Started and Analyzing activity a delivery's claim wrote names the
    /// Hot Sheet component that started the ticket.
    fn assert_start_activity_by(ticket: &hotsheet_model::Ticket, component: &str) {
        let actor = Some(hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::System,
            id: Some(component.into()),
            on_behalf_of: None,
        });
        let started: Vec<_> = ticket
            .notes
            .iter()
            .filter(|note| {
                note.text == "Status changed from Not Started to Started"
                    || note.text == "Started phase changed from Unspecified to Analyzing"
            })
            .map(|note| note.actor.clone())
            .collect();
        assert_eq!(started, vec![actor.clone(), actor]);
    }

    /// HS2-0AK8SE: start an automation rule's background session ("Determine milestone") on a
    /// new synthetic ticket and wait for its turn to end. Returns the ticket as it is afterwards.
    async fn run_rule_session(
        state: &AppState,
        checkout: &str,
        store: &FsStore,
    ) -> hotsheet_model::Ticket {
        let ticket = ops::create(
            store,
            Ulid::new(),
            "SY",
            crate::now(),
            NewTicket {
                title: "Synthetic new ticket".into(),
                ..NewTicket::default()
            },
        )
        .unwrap();
        let qualified = format!("{}:{}", multistore::store_url_id(store), ticket.id);
        let (start, turn) = start_ai_session_for_ticket(
            state,
            checkout,
            CommandSource::Inline(Box::new(crate::automation::rule_command(
                "milestone",
                "Determine milestone",
            ))),
            &qualified,
            &ticket.slug,
            Some("codex"),
            "Pick a milestone.",
        )
        .await;
        assert_eq!(
            start,
            TicketSessionStart::Started {
                tool: "codex".into()
            }
        );
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            turn.expect("turn waiter"),
        )
        .await
        .expect("the rule turn ends")
        .unwrap();
        store.read_ticket(&ticket.id).unwrap()
    }

    #[tokio::test]
    async fn hs2_t5e0xx_ai_command_admission_is_focused_but_intake_still_runs() {
        let (root, state, checkout, settings, store) = fixture();
        let registry = hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(
            &root.path().join("project"),
        );
        let beta = registry.create("Beta", None, None).unwrap();
        settings
            .set(
                hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING,
                json!([beta.id]),
                Scope::Shared,
            )
            .unwrap();
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let router = crate::app(state.clone());
        let (status, manual) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{manual}");
        assert_eq!(manual["delivery"], "failed");
        assert_eq!(manual["reason"], "outside_focused_milestones");
        let manual_ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert!(manual_ticket.claimed_by.is_none());
        assert_eq!(manual_ticket.status, hotsheet_model::Status::NotStarted);
        // A finished prior command is required before the next scheduled occurrence
        // can create a distinct ticket under the existing open-ticket deduplication rule.
        ops::update(
            &store,
            &manual_ticket.id,
            crate::now(),
            ops::TicketPatch {
                status: Some(hotsheet_model::Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        due_ticket(&state, &checkout, &settings, ScheduleAction::NewAiSession);
        deliver_pending(&state, &checkout).await.unwrap();
        let occurrence = records(&settings).unwrap()[0].history[0].clone();
        assert_eq!(occurrence.outcome, OccurrenceOutcome::DeliveryFailed);
        assert_eq!(
            occurrence.delivery_failure.unwrap().reason,
            "outside_focused_milestones"
        );
        assert!(backend.preparations.lock().unwrap().is_empty());
        let scheduled = ops::query(
            &store,
            &TicketQuery {
                open_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(scheduled.len(), 1);
        assert!(scheduled[0].claimed_by.is_none());
        assert_eq!(scheduled[0].status, hotsheet_model::Status::NotStarted);
        let intake = run_rule_session(&state, &checkout, &store).await;
        assert_eq!(intake.status, hotsheet_model::Status::NotStarted);
        assert!(intake.claimed_by.is_none());
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
    }

    /// HS2-0AK8SE: a milestone rule's background session holds no work claim while its turn
    /// runs. A worker's `claim` during the turn succeeds; the session's milestone edit still
    /// lands, attributed to the session; and no session or launch claim is left, while the
    /// worker's claim is kept.
    #[tokio::test]
    async fn hs2_0ak8se_worker_claims_while_the_milestone_rule_session_runs() {
        let (_root, state, checkout, _settings, store) = fixture();
        let seen = Arc::new(Mutex::new(Vec::<(Option<String>, bool)>::new()));
        let observed = seen.clone();
        let backend = ScheduledFakeDrive {
            during_turn: Some(Arc::new(move |store: &FsStore, worker: &str| {
                let ticket = ops::query(store, &TicketQuery::default())
                    .unwrap()
                    .remove(0);
                let at_turn = ticket.claimed_by.clone();
                let now = crate::now();
                let claimed = ops::claim(
                    store,
                    &ticket.id,
                    &now,
                    now.plus_minutes(30),
                    "synthetic-worker",
                    None,
                )
                .is_ok();
                observed.lock().unwrap().push((at_turn, claimed));
                ops::update(
                    store,
                    &ticket.id,
                    crate::now(),
                    ops::TicketPatch {
                        milestone: Some(Some("2M0SYNTHMS".into())),
                        ..Default::default()
                    },
                )
                .unwrap();
                ops::add_note_with_metadata(
                    store,
                    &ticket.id,
                    Ulid::new(),
                    crate::now(),
                    hotsheet_model::NoteKind::Regular,
                    ops::NoteMetadataInput {
                        summary: Some("Set the milestone".into()),
                        actor: Some(hotsheet_model::NoteActor {
                            role: hotsheet_model::AttachmentActorRole::Ai,
                            id: Some(worker.to_owned()),
                            on_behalf_of: None,
                        }),
                        ..ops::NoteMetadataInput::default()
                    },
                    "Set the milestone.".into(),
                )
                .unwrap();
            })),
            ..Default::default()
        };
        let state = with_scheduled_backend(state, backend.clone());
        let after = run_rule_session(&state, &checkout, &store).await;
        let session = hotsheet_aitools::session_worker_id(
            "codex",
            &format!(
                "hotsheet-command-{}",
                after.id.to_string().to_ascii_lowercase()
            ),
        );
        // Not even while the session was being prepared did a claim remain.
        assert_eq!(backend.preparations.lock().unwrap()[0].3, None);
        assert_eq!(*seen.lock().unwrap(), [(None, true)]);
        assert_eq!(after.claimed_by.as_deref(), Some("synthetic-worker"));
        assert_eq!(after.milestone.as_deref(), Some("2M0SYNTHMS"));
        let note = after
            .notes
            .iter()
            .find(|note| note.text == "Set the milestone.")
            .expect("the session's note");
        assert_eq!(
            note.actor.as_ref().and_then(|actor| actor.id.as_deref()),
            Some(session.as_str())
        );
        // The worker's own claim started the ticket. The launch claim only fenced the start and
        // was released at once, before the turn.
        assert_eq!(after.status, hotsheet_model::Status::Started);
        let session_events: Vec<_> = after
            .claim_history
            .iter()
            .filter(|event| event.worker == session)
            .map(|event| event.kind)
            .collect();
        assert_eq!(
            session_events,
            [
                hotsheet_model::ClaimEventKind::Claim,
                hotsheet_model::ClaimEventKind::Release
            ]
        );
    }

    /// HS2-0AK8SE: a claim the rule session takes for itself (to do the ticket's actual work) is
    /// released when its turn ends, so it never outlives the session's work; with no worker
    /// waiting, the ticket is left unclaimed.
    #[tokio::test]
    async fn hs2_0ak8se_rule_session_claim_is_released_when_its_turn_ends() {
        let (_root, state, checkout, _settings, store) = fixture();
        let backend = ScheduledFakeDrive {
            during_turn: Some(Arc::new(|store: &FsStore, worker: &str| {
                let ticket = ops::query(store, &TicketQuery::default())
                    .unwrap()
                    .remove(0);
                assert_eq!(ticket.claimed_by, None);
                let now = crate::now();
                ops::claim(store, &ticket.id, &now, now.plus_minutes(30), worker, None).unwrap();
            })),
            ..Default::default()
        };
        let state = with_scheduled_backend(state, backend);
        let after = run_rule_session(&state, &checkout, &store).await;
        assert_eq!(after.claimed_by, None);
        assert_eq!(after.claim_lease_expires_at, None);
        // The session's own claim started the ticket; the release keeps that.
        assert_eq!(after.status, hotsheet_model::Status::Started);
    }

    /// HS2-7P7ZXK: a synthetic new ticket created in `status`, with its qualified id.
    fn ticket_in_status(
        store: &FsStore,
        status: hotsheet_model::Status,
    ) -> (hotsheet_model::Ticket, String) {
        let ticket = ops::create(
            store,
            Ulid::new(),
            "SY",
            crate::now(),
            NewTicket {
                title: "Synthetic new ticket".into(),
                status,
                ..NewTicket::default()
            },
        )
        .unwrap();
        let qualified = format!("{}:{}", multistore::store_url_id(store), ticket.id);
        (ticket, qualified)
    }

    #[tokio::test]
    async fn hs2_fx8fzw_background_rule_honors_an_installed_tool_outside_the_order() {
        use hotsheet_model::Status;
        for saved_command in [false, true] {
            let (root, state, checkout, settings, store) = fixture();
            let state = state
                .with_machine_home(root.path().join("machine"))
                .with_checkout_registry(root.path().join("checkouts.json"));
            if saved_command {
                settings
                    .set(
                        "ai.defaults",
                        json!({
                            "tool": ["codex"],
                            "providers": {
                                "claude": {"model": "backup-model", "effort": "medium", "permission_mode": "ask"}
                            }
                        }),
                        Scope::Local,
                    )
                    .unwrap();
                settings
                    .set(
                        "commands",
                        json!([{"id": "daily-summary", "title": "Daily summary", "kind": "ai",
                                "tool": "codex", "model": "codex-model", "effort": "high"}]),
                        Scope::Local,
                    )
                    .unwrap();
            }
            // With no saved default, discovery chooses Codex first. The named Claude is
            // installed but outside both that inferred order and the explicit order above.
            let backend = ScheduledFakeDrive::default();
            let state = with_scheduled_backend(state, backend.clone());
            let (ticket, qualified) = ticket_in_status(&store, Status::Backlog);
            let source = if saved_command {
                CommandSource::Saved("daily-summary")
            } else {
                CommandSource::Inline(Box::new(crate::automation::rule_command(
                    "intake", "Intake",
                )))
            };
            let (start, turn) = start_ai_session_for_ticket(
                &state,
                &checkout,
                source,
                &qualified,
                &ticket.slug,
                Some("claude"),
                "Process the synthetic intake.",
            )
            .await;
            assert_eq!(
                start,
                TicketSessionStart::Started {
                    tool: "claude".into()
                }
            );
            tokio::time::timeout(std::time::Duration::from_secs(5), turn.unwrap())
                .await
                .expect("the rule turn ends")
                .unwrap();
            assert_eq!(
                backend.turns.lock().unwrap().as_slice(),
                ["Process the synthetic intake."]
            );
            let preparations = backend.preparations.lock().unwrap();
            assert_eq!(preparations.len(), 1);
            let (tool, model, effort, claim, permission) = &preparations[0];
            assert_eq!(tool, "claude");
            assert_eq!(model.as_deref(), saved_command.then_some("backup-model"));
            assert_eq!(effort.as_deref(), saved_command.then_some("medium"));
            assert_eq!(permission.as_deref(), saved_command.then_some("ask"));
            assert_eq!(*claim, None);
            let after = store.read_ticket(&ticket.id).unwrap();
            assert_eq!((after.status, after.claimed_by), (Status::Backlog, None));
        }
    }

    #[tokio::test]
    async fn hs2_fx8fzw_background_rule_falls_back_only_without_an_explicit_tool() {
        use hotsheet_model::Status;
        for (tool, expected, prepared) in [
            (
                Some("missing"),
                TicketSessionStart::Failed {
                    reason: "ai_provider_unavailable",
                },
                vec![],
            ),
            (
                Some("codex"),
                TicketSessionStart::Failed {
                    reason: "ai_handoff_failed",
                },
                vec!["codex"],
            ),
            (
                None,
                TicketSessionStart::Started {
                    tool: "claude".into(),
                },
                vec!["codex", "claude"],
            ),
        ] {
            let (_root, state, checkout, settings, store) = fixture();
            configure_backup(&settings, "codex");
            let backend = ScheduledFakeDrive {
                fail_provider: Some("codex"),
                ..Default::default()
            };
            let state = with_scheduled_backend(state, backend.clone());
            let (ticket, qualified) = ticket_in_status(&store, Status::NotStarted);
            let (start, turn) = start_ai_session_for_ticket(
                &state,
                &checkout,
                CommandSource::Inline(Box::new(crate::automation::rule_command(
                    "intake", "Intake",
                ))),
                &qualified,
                &ticket.slug,
                tool,
                "Process the synthetic intake.",
            )
            .await;
            assert_eq!(start, expected);
            if let Some(turn) = turn {
                tokio::time::timeout(std::time::Duration::from_secs(5), turn)
                    .await
                    .expect("the rule turn ends")
                    .unwrap();
                assert_eq!(backend.turns.lock().unwrap().len(), 1);
            } else {
                assert!(backend.turns.lock().unwrap().is_empty());
            }
            let preparations = backend.preparations.lock().unwrap();
            assert_eq!(
                preparations
                    .iter()
                    .map(|record| record.0.as_str())
                    .collect::<Vec<_>>(),
                prepared
            );
            let after = store.read_ticket(&ticket.id).unwrap();
            assert_eq!((after.status, after.claimed_by), (Status::NotStarted, None));
        }
    }

    /// HS2-7P7ZXK: an automation rule's background session starts on a new Backlog ticket
    /// (docs/39 §39.2), and the ticket stays Backlog: its launch claim kept the status and was
    /// released before the turn.
    #[tokio::test]
    async fn hs2_7p7zxk_a_rule_session_starts_on_a_backlog_ticket_and_keeps_it_backlog() {
        let (_root, state, checkout, _settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let (ticket, qualified) = ticket_in_status(&store, hotsheet_model::Status::Backlog);
        let (start, turn) = start_ai_session_for_ticket(
            &state,
            &checkout,
            CommandSource::Inline(Box::new(crate::automation::rule_command(
                "milestone",
                "Determine milestone",
            ))),
            &qualified,
            &ticket.slug,
            Some("codex"),
            "Pick a milestone.",
        )
        .await;
        assert_eq!(
            start,
            TicketSessionStart::Started {
                tool: "codex".into()
            }
        );
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            turn.expect("turn waiter"),
        )
        .await
        .expect("the rule turn ends")
        .unwrap();
        assert!(backend.turns.lock().unwrap()[0].contains("Pick a milestone."));
        let after = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(after.status, hotsheet_model::Status::Backlog);
        assert_eq!(after.claimed_by, None);
        assert!(
            !after
                .notes
                .iter()
                .any(|note| note.text.contains("ticket_inactive")),
            "no failure note"
        );
    }

    /// HS2-7P7ZXK: only the rule session may start on a Backlog ticket. Any other delivery
    /// (one that starts the ticket) keeps its active-status guard, and no caller starts on a
    /// finished ticket.
    #[tokio::test]
    async fn hs2_7p7zxk_other_deliveries_keep_the_active_status_guard() {
        use hotsheet_model::Status;
        for (status, rule) in [
            (Status::NotStarted, true),
            (Status::Started, true),
            (Status::Backlog, true),
            (Status::Completed, false),
            (Status::Archive, false),
        ] {
            assert_eq!(rule_session_may_start(status), rule, "{status:?}");
        }
        let (_root, state, checkout, _settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        for (status, keep_status) in [
            (Status::Backlog, false),
            (Status::Completed, true),
            (Status::Completed, false),
        ] {
            let (ticket, qualified) = ticket_in_status(&store, status);
            let TicketCommand {
                checkout: resolved,
                settings,
                command,
                candidates,
                ..
            } = ticket_command(
                &state,
                &checkout,
                CommandSource::Inline(Box::new(crate::automation::rule_command("r", "Rule"))),
                Some("codex"),
            )
            .await
            .unwrap();
            let target = DeliveryTarget {
                reference: &checkout,
                project: &resolved.root,
                settings: &settings,
                command: &command,
                action: ScheduleAction::NewAiSession,
                ticket_id: &qualified,
                ticket_slug: &ticket.slug,
                occurrence_date: None,
                now_ms: Timestamp::now().as_millisecond(),
                prompt: Some("Do it."),
                keep_status,
                hold_claim: false,
            };
            let attempt =
                try_command_providers(&state, &target, candidates.into_iter(), false).await;
            let DeliveryAttempt::Failed(failure) = attempt else {
                panic!("{status:?} keep_status={keep_status} started");
            };
            assert_eq!(failure.reason, "ticket_inactive", "{status:?}");
            let after = store.read_ticket(&ticket.id).unwrap();
            assert_eq!((after.status, after.claimed_by), (status, None));
        }
        assert!(backend.preparations.lock().unwrap().is_empty());
    }

    /// HS2-7P7ZXK: a terminal rule session passes the status guard for a new Backlog ticket
    /// and leaves it Backlog and unclaimed; a finished ticket is still refused as
    /// `ticket_inactive`. The only discovered tool is a synthetic one with no plugin, so no
    /// real AI tool is launched: the Backlog start ends at the provider
    /// (`ai_provider_unavailable`), past the guard.
    #[tokio::test]
    async fn hs2_7p7zxk_a_terminal_rule_session_passes_the_guard_for_a_backlog_ticket() {
        use hotsheet_model::Status;
        let (_root, state, checkout, _settings, store) = fixture();
        let state =
            state.with_ai_tool_discovery(std::time::Duration::from_secs(3600), |_, _, _| {
                vec![hotsheet_plugins::AiToolDescriptor {
                    id: "synthetic-tool".into(),
                    display_name: "Synthetic".into(),
                    ..Default::default()
                }]
            });
        for (status, refused) in [(Status::Backlog, false), (Status::Completed, true)] {
            let (ticket, qualified) = ticket_in_status(&store, status);
            let (start, done) = crate::routes::ticket_terminals::start_ai_terminal_for_ticket(
                &state,
                crate::routes::ticket_terminals::TicketTerminalStart {
                    reference: &checkout,
                    command: CommandSource::Inline(Box::new(crate::automation::rule_command(
                        "r", "Rule",
                    ))),
                    ticket_id: &qualified,
                    ticket_slug: &ticket.slug,
                    tool: Some("synthetic-tool"),
                    prompt: "Do it.",
                    claim_note: "Automation rule Rule",
                },
            )
            .await;
            assert!(done.is_none());
            let TicketSessionStart::Failed { reason } = start else {
                panic!("no terminal host in this fixture");
            };
            assert_eq!(
                reason,
                if refused {
                    "ticket_inactive"
                } else {
                    "ai_provider_unavailable"
                }
            );
            let after = store.read_ticket(&ticket.id).unwrap();
            assert_eq!((after.status, after.claimed_by), (status, None));
        }
    }

    /// HS2-17Y2EC: a command without an action runs headlessly as Create Ticket Only, the
    /// same queued ticket the legacy click creates, and never prepares a session.
    #[tokio::test]
    async fn hs2_17y2ec_ai_run_without_action_only_queues_the_ticket() {
        let (_root, state, checkout, _settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let router = crate::app(with_scheduled_backend(state, backend.clone()));
        let (status, body) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["action"], "create_ticket");
        assert_eq!(body["delivery"], "queued");
        assert!(body["run"]["launch"].get("tool").is_none());
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(ticket.claimed_by, None);
        assert!(ticket.up_next);
        assert!(backend.preparations.lock().unwrap().is_empty());
        let (status, _) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/missing/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// HS2-17Y2EC: a session action whose provider cannot start still leaves the ticket
    /// queued, unclaimed, with a note, and reports why.
    #[tokio::test]
    async fn hs2_17y2ec_ai_run_failed_handoff_keeps_unclaimed_ticket() {
        let (_root, state, checkout, settings, store) = fixture();
        set_command_action(&settings, Some("reuse_or_new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        backend.fail_prepare_once.store(true, Ordering::SeqCst);
        let router = crate::app(with_scheduled_backend(state, backend.clone()));
        let (status, body) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["delivery"], "failed");
        assert_eq!(body["reason"], "ai_handoff_failed");
        assert_eq!(
            body["run"]["delivery_failure"],
            json!({
                "stage": "preparation",
                "reason": "ai_handoff_failed",
            })
        );
        let ticket = ops::query(&store, &TicketQuery::default())
            .unwrap()
            .remove(0);
        assert_eq!(ticket.claimed_by, None);
        assert!(
            ticket
                .notes
                .iter()
                .any(|note| note.text.contains("ai_handoff_failed"))
        );
    }

    #[tokio::test]
    async fn hs2_tb7whr_manual_run_history_reports_accepted_provider_limit() {
        let (_root, state, checkout, settings, store) = fixture();
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        let limit = synthetic_quota();
        *backend.limit_once.lock().unwrap() = Some(limit);
        let router = crate::app(with_scheduled_backend(state, backend));
        let (status, launched) = send_json(
            &router,
            "POST",
            &format!("/checkouts/{checkout}/commands/daily-summary/ai-run"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{launched}");
        assert_eq!(launched["delivery"], "started");
        let history = format!("/checkouts/{checkout}/command-runs");
        let saved = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                let (_, runs) = send_json(&router, "GET", &history, None).await;
                let released = ops::query(&store, &TicketQuery::default()).unwrap()[0]
                    .claimed_by
                    .is_none();
                if released && !runs[0]["delivery_failure"].is_null() {
                    break runs[0].clone();
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("failed turn releases its claim and updates its run");
        assert_eq!(saved["id"], launched["run"]["id"]);
        assert_eq!(
            saved["delivery_failure"],
            json!(DeliveryFailure::accepted_turn(Some(limit)).diagnostic())
        );
        assert!(
            !saved
                .to_string()
                .contains("synthetic-provider-output-must-stay-private")
        );
        assert_safe_limit_note(&store, limit);
    }

    /// HS2-17Y2EC: an inheriting schedule follows its command's action, an explicit override
    /// wins over it, and the HTTP view reports the effective action.
    #[tokio::test]
    async fn hs2_17y2ec_schedule_inherits_command_action_until_overridden() {
        let (_root, state, checkout, settings, _store) = fixture();
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let mut inherit = sample_record("2026-03-07", ScheduleAction::CreateTicket);
        inherit.schedule.action = None;
        settings
            .set(command_schedules::SETTING, json!([inherit]), Scope::Local)
            .unwrap();
        process_checkout(
            &state,
            &checkout,
            Timestamp::from_second(1_772_980_200).unwrap(),
        )
        .unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::DeliveryPending
        );
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);
        // The stored schedule still inherits; the view resolves it.
        let router = crate::app(state.clone());
        let (_, listed) = send_json(
            &router,
            "GET",
            &format!("/checkouts/{checkout}/command-schedules"),
            None,
        )
        .await;
        assert!(listed[0]["schedule"].get("action").is_none());
        assert_eq!(listed[0]["effective_action"], "new_ai_session");

        // An explicit Create Ticket Only override wins over the command's session action.
        let (_root, state, checkout, settings, _store) = fixture();
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        due_ticket(&state, &checkout, &settings, ScheduleAction::CreateTicket);
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Created
        );
        assert!(backend.preparations.lock().unwrap().is_empty());
        let router = crate::app(state);
        let (_, listed) = send_json(
            &router,
            "GET",
            &format!("/checkouts/{checkout}/command-schedules"),
            None,
        )
        .await;
        assert_eq!(listed[0]["schedule"]["action"], "create_ticket");
        assert_eq!(listed[0]["effective_action"], "create_ticket");
    }

    /// HS2-17Y2EC with HS2-29V4ZG: an inheriting hourly schedule resolves the command's
    /// action in the shared occurrence helper, records its sub-day key, and delivers it.
    #[tokio::test]
    async fn hs2_17y2ec_sub_day_schedule_inherits_command_action() {
        let (_root, state, checkout, settings, _store) = fixture();
        set_command_action(&settings, Some("new_ai_session"));
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        let mut record = hourly_record("2026-03-08", "09:00");
        record.schedule.action = None;
        settings
            .set(command_schedules::SETTING, json!([record]), Scope::Local)
            .unwrap();
        process_checkout(&state, &checkout, ts("2026-03-08T14:05:00Z")).unwrap();
        let history = records(&settings).unwrap()[0].history.clone();
        assert_eq!(history[0].key(), "2026-03-08T10:00");
        assert_eq!(
            history[0].outcome,
            command_schedules::OccurrenceOutcome::DeliveryPending
        );
        assert_eq!(history[0].turn_completed, Some(false));
        deliver_pending(&state, &checkout).await.unwrap();
        assert_eq!(
            records(&settings).unwrap()[0].history[0].outcome,
            command_schedules::OccurrenceOutcome::Delivered
        );
        assert_eq!(backend.preparations.lock().unwrap().len(), 1);

        // The same inheriting hourly schedule stays ticket-only for a command without an action.
        let (_root, state, checkout, settings, _store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        settings
            .set(command_schedules::SETTING, json!([record]), Scope::Local)
            .unwrap();
        process_checkout(&state, &checkout, ts("2026-03-08T14:05:00Z")).unwrap();
        deliver_pending(&state, &checkout).await.unwrap();
        let item = records(&settings).unwrap()[0].history[0].clone();
        assert_eq!(item.outcome, command_schedules::OccurrenceOutcome::Created);
        assert_eq!(item.turn_completed, None);
        assert!(backend.preparations.lock().unwrap().is_empty());
    }

    /// HS2-17Y2EC: the schedule API accepts an omitted action as "Use command default" and
    /// stores no action, so a later command change still applies.
    #[tokio::test]
    async fn hs2_17y2ec_schedule_api_saves_inherited_action() {
        let (_root, state, checkout, settings, _store) = fixture();
        let router = crate::app(state);
        let input = json!({
            "time_zone":"UTC", "local_time":"09:00", "paused":false,
            "recurrence":{"kind":"daily", "start_date":"2026-12-01", "every":1}
        });
        let path = format!("/checkouts/{checkout}/command-schedules/daily-summary");
        let (status, saved) = send_json(&router, "PUT", &path, Some(input.clone())).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert!(saved["schedule"].get("action").is_none());
        assert_eq!(saved["effective_action"], "create_ticket");
        assert_eq!(records(&settings).unwrap()[0].schedule.action, None);
        set_command_action(&settings, Some("reuse_or_new_ai_session"));
        let (_, listed) = send_json(
            &router,
            "GET",
            &format!("/checkouts/{checkout}/command-schedules"),
            None,
        )
        .await;
        assert_eq!(listed[0]["effective_action"], "reuse_or_new_ai_session");
        let mut explicit = input;
        explicit["action"] = "new_ai_session".into();
        let (_, saved) = send_json(&router, "PUT", &path, Some(explicit)).await;
        assert_eq!(saved["schedule"]["action"], "new_ai_session");
        assert_eq!(saved["effective_action"], "new_ai_session");
    }

    /// A GitLab Issues fake that answers issue creation and records each request body.
    #[derive(Default)]
    struct CreatingGitLab {
        bodies: Mutex<Vec<serde_json::Value>>,
    }

    impl hotsheet_extsync::GitHubTransport for CreatingGitLab {
        fn request(
            &self,
            method: &str,
            _: &str,
            _: &[(&str, String)],
            body: Option<&serde_json::Value>,
        ) -> Result<hotsheet_extsync::HttpResponse, String> {
            assert_eq!(method, "POST");
            self.bodies.lock().unwrap().push(body.cloned().unwrap());
            Ok(hotsheet_extsync::HttpResponse {
                status: 201,
                headers: std::collections::HashMap::new(),
                body: json!({
                    "id": 9005, "iid": 5, "project_id": 42,
                    "title": "Daily summary", "description": "Summarize synthetic work",
                    "state": "opened",
                    "web_url": "https://gitlab.test/acme/repo/-/issues/5",
                    "created_at": "2026-11-01T00:00:00.000Z",
                    "updated_at": "2026-11-01T00:00:00.000Z",
                    "closed_at": null, "labels": ["category:task"], "assignees": [],
                    "type": "ISSUE"
                })
                .to_string(),
            })
        }
    }

    /// HS2-K9H38S: GitLab refuses Up Next, so a command ticket created in a GitLab source
    /// is not queued there instead of failing the whole command run.
    #[test]
    fn hs2_k9h38s_command_ticket_skips_up_next_where_the_provider_has_none() {
        let (_root, state, checkout, settings, _store) = fixture();
        let gitlab = Arc::new(CreatingGitLab::default());
        let state = state.with_ticket_provider(Arc::new(hotsheet_extsync::GitLabProvider::new(
            hotsheet_extsync::GitLabConfig {
                connection_id: "gitlab-main".into(),
                project: "acme/repo".into(),
                api_base: "https://gitlab.test/api/v4".into(),
                token: "fixture-token".into(),
                oauth: false,
                default: false,
                group_labels: false,
            },
            gitlab.clone(),
        )));
        let command = commands::from_settings(&settings).unwrap().remove(0);
        let source = hotsheet_ticketing::checkouts::TicketSource {
            connection_id: "gitlab-main".into(),
            provider: "gitlab".into(),
            locator: "acme/repo".into(),
        };
        let ticket = create_occurrence_ticket(&state, &checkout, &source, &command, None).unwrap();
        assert!(!ticket.up_next);
        assert_eq!(ticket.native_id, "5");
        assert_eq!(gitlab.bodies.lock().unwrap().len(), 1);
    }

    /// HS2-SAFSHN: a command shared with the project shares the command only. Two clones
    /// ("machines") commit the same command against one ticket store. Each machine opts into
    /// its own schedule: scheduling on one never writes the committed file or appears on the
    /// other, and a second machine that opts into the same occurrence reuses its ticket
    /// instead of running the command again.
    #[tokio::test]
    async fn hs2_safshn_shared_command_schedules_stay_on_the_machine_that_opted_in() {
        let (root, state, first, first_settings, store) = fixture();
        let backend = ScheduledFakeDrive::default();
        let state = with_scheduled_backend(state, backend.clone());
        // Commit the fixture's command to the project instead of keeping it machine-local.
        let command = first_settings
            .get("commands", Scope::Local)
            .unwrap()
            .unwrap();
        assert!(first_settings.unset("commands", Scope::Local).unwrap());
        first_settings
            .set("commands", command, Scope::Shared)
            .unwrap();
        let first_shared = root.path().join("project/.hotsheet2/settings.json");
        let committed = std::fs::read(&first_shared).unwrap();
        // The teammate's clone has the same committed file and nothing machine-local.
        let clone = root.path().join("clone");
        std::fs::create_dir_all(clone.join(".hotsheet2")).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&clone)
                .status()
                .unwrap()
                .success()
        );
        let second_shared = clone.join(".hotsheet2/settings.json");
        std::fs::write(&second_shared, &committed).unwrap();
        let second_checkout = state
            .checkout_registry
            .register(
                &clone,
                Some("clone"),
                None,
                vec![root.path().join("tickets")],
            )
            .unwrap();
        let (second, second_settings) = (second_checkout.id.clone(), second_checkout.settings());
        assert_eq!(commands::from_settings(&second_settings).unwrap().len(), 1);

        // Opting in on the first machine writes only its own Local scope.
        let router = crate::app(state.clone());
        let (status, saved) = send_json(
            &router,
            "PUT",
            &format!("/checkouts/{first}/command-schedules/daily-summary"),
            Some(json!({
                "time_zone": "UTC", "local_time": "09:00", "action": "create_ticket",
                "recurrence": {"kind": "daily", "start_date": "2031-01-01", "every": 1}
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(records(&first_settings).unwrap().len(), 1);
        assert_eq!(std::fs::read(&first_shared).unwrap(), committed);
        assert_eq!(std::fs::read(&second_shared).unwrap(), committed);
        let (status, listed) = send_json(
            &router,
            "GET",
            &format!("/checkouts/{second}/command-schedules"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed, json!([]));

        // A due occurrence runs on the machine that opted in and nowhere else.
        let due = Timestamp::from_second(1_772_980_200).unwrap();
        let (ticket_id, _) = due_ticket(
            &state,
            &first,
            &first_settings,
            ScheduleAction::CreateTicket,
        );
        assert_eq!(process_checkout(&state, &second, due).unwrap(), None);
        assert!(records(&second_settings).unwrap().is_empty());
        let tickets = ops::query(&store, &TicketQuery::default()).unwrap();
        assert_eq!(tickets.len(), 1);

        // The teammate finishes that ticket. The second machine then opts into the same
        // cadence with an auto-start action and evaluates the same occurrence, for example
        // on returning from offline: it reuses the occurrence ticket, starts no session, and
        // writes nothing to the finished ticket.
        ops::update(
            &store,
            &tickets[0].id,
            crate::now(),
            ops::TicketPatch {
                status: Some(hotsheet_model::Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        let notes_before = store.read_ticket(&tickets[0].id).unwrap().notes.len();
        second_settings
            .set(
                command_schedules::SETTING,
                json!([sample_record("2026-03-07", ScheduleAction::NewAiSession)]),
                Scope::Local,
            )
            .unwrap();
        process_checkout(&state, &second, due).unwrap();
        deliver_pending(&state, &second).await.unwrap();
        let reused = records(&second_settings).unwrap()[0].history[0].clone();
        assert_eq!(reused.ticket_id.as_deref(), Some(ticket_id.as_str()));
        assert_eq!(reused.outcome, OccurrenceOutcome::DeliveryFailed);
        assert_eq!(reused.delivery_failure.unwrap().reason, "ticket_inactive");
        assert!(backend.preparations.lock().unwrap().is_empty());
        let finished = store.read_ticket(&tickets[0].id).unwrap();
        assert_eq!(finished.status, hotsheet_model::Status::Completed);
        assert_eq!(finished.notes.len(), notes_before);
        assert_eq!(
            ops::query(&store, &TicketQuery::default()).unwrap().len(),
            1
        );

        // Turning the schedule off on one machine leaves the other's and the project's alone.
        let (status, _) = send_json(
            &router,
            "DELETE",
            &format!("/checkouts/{first}/command-schedules/daily-summary"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(records(&first_settings).unwrap().is_empty());
        assert_eq!(records(&second_settings).unwrap().len(), 1);
        assert_eq!(std::fs::read(&first_shared).unwrap(), committed);
        assert_eq!(std::fs::read(&second_shared).unwrap(), committed);
    }
}
