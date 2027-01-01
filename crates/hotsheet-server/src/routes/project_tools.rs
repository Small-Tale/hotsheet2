//! Reports, commands, custom views, notifications, and speech routes.

use crate::api_error::ApiError;
use crate::events::ChangeEvent;
use crate::routes::checkouts::{checkout_entries, checkout_lookup_error};
use crate::{AppState, commands, custom_views, notifications, tts};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use hotsheet_jobs::{
    Job, JobError, JobStore, JobView, PROJECT_COMMAND_KIND, ProducerFamily, TicketLink,
};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::commands::{CommandDefinition, CommandKind};
use hotsheet_ticketing::{Settings, TicketQuery, ops};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub(crate) async fn ticket_flow_summary(
    State(state): State<AppState>,
) -> Result<Json<hotsheet_ticketing::analytics::TicketFlowSummary>, ApiError> {
    let tickets = ops::query(&state.store, &TicketQuery::default())
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(hotsheet_ticketing::analytics::ticket_flow(&tickets)))
}

/// `GET /stores/{store_id}/analytics/tickets`: the same summary for one store the host serves
/// (HS2-82A7A7). The machine host is anchored on an empty bootstrap store, so a CLI read names
/// the project's store instead of relying on the host's default.
pub(crate) async fn store_ticket_flow_summary(
    State(state): State<AppState>,
    Path(store_id): Path<String>,
) -> Result<Json<hotsheet_ticketing::analytics::TicketFlowSummary>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let entry = crate::routes::store_scoped::served_store_entry(&state, &store_id)?;
        let tickets = ops::query(&entry.store, &TicketQuery::default())
            .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(hotsheet_ticketing::analytics::ticket_flow(&tickets)))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

/// One linked Git store's analytics. Keeping the store identity lets a client show project
/// details while counting a store linked to two checkouts only once in cross-project totals.
#[derive(Serialize)]
pub(crate) struct AnalyticsStore {
    store_id: String,
    ticket_flow: hotsheet_ticketing::analytics::TicketFlowSummary,
    usage: hotsheet_ticketing::metrics::Rollup,
}

#[derive(Serialize)]
pub(crate) struct UnavailableAnalyticsSource {
    connection_id: String,
    provider: String,
}

#[derive(Serialize)]
pub(crate) struct CheckoutAnalytics {
    stores: Vec<AnalyticsStore>,
    unavailable_sources: Vec<UnavailableAnalyticsSource>,
}

/// `GET /checkouts/{reference}/analytics`: summarize every distinct linked Git store and
/// explicitly identify provider sources whose native history/usage cannot be read here.
pub(crate) async fn checkout_analytics(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<CheckoutAnalytics>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let checkout = state
            .checkout_registry
            .resolve(&reference)
            .map_err(checkout_lookup_error)?;
        let unavailable_sources = checkout
            .sources
            .iter()
            .filter(|source| source.is_external_provider())
            .map(|source| UnavailableAnalyticsSource {
                connection_id: source.connection_id.clone(),
                provider: source.provider.clone(),
            })
            .collect();
        let mut seen = BTreeSet::new();
        let mut stores = Vec::new();
        for (store_id, entry) in checkout_entries(&state, &reference)? {
            if !seen.insert(store_id.clone()) {
                continue;
            }
            let tickets = ops::query(&entry.store, &TicketQuery::default()).map_err(|error| {
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            })?;
            let usage =
                hotsheet_ticketing::metrics::summary_settled(&entry.store).map_err(|error| {
                    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                })?;
            stores.push(AnalyticsStore {
                store_id,
                ticket_flow: hotsheet_ticketing::analytics::ticket_flow(&tickets),
                usage,
            });
        }
        stores.sort_by(|left, right| left.store_id.cmp(&right.store_id));
        Ok(Json(CheckoutAnalytics {
            stores,
            unavailable_sources,
        }))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

/// `GET /confidence-report`: completion-confidence calibration for the default store
/// (HS2-Q1WCCY), the same report as `hotsheet-cli confidence-report --json`.
pub(crate) async fn confidence_report(
    State(state): State<AppState>,
) -> Result<Json<hotsheet_ticketing::calibration::CalibrationReport>, ApiError> {
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        let tickets = store.list_tickets_resilient()?.tickets;
        Ok(Json(hotsheet_ticketing::calibration::calibration(&tickets)))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

/// `GET /checkouts/{reference}/confidence-report`: calibration across every git store the
/// checkout links (HS2-Q1WCCY). External trackers are not included; their reopen history
/// lives in native events.
pub(crate) async fn checkout_confidence_report(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<hotsheet_ticketing::calibration::CalibrationReport>, ApiError> {
    tokio::task::spawn_blocking(move || {
        let mut tickets = Vec::new();
        for (_, entry) in checkout_entries(&state, &reference)? {
            tickets.extend(entry.store.list_tickets_resilient()?.tickets);
        }
        Ok(Json(hotsheet_ticketing::calibration::calibration(&tickets)))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

/// `since`/`until` for the phase report: a `YYYY-MM-DD` day or an RFC 3339 instant.
#[derive(Deserialize)]
pub(crate) struct PhaseReportParams {
    since: Option<String>,
    until: Option<String>,
}

type ReportBounds = (
    Option<hotsheet_model::Timestamp>,
    Option<hotsheet_model::Timestamp>,
);

fn phase_report_bounds(params: &PhaseReportParams) -> Result<ReportBounds, ApiError> {
    let bound = |name: &str, raw: &Option<String>| {
        raw.as_deref()
            .filter(|raw| !raw.is_empty())
            .map(|raw| hotsheet_ticketing::phase_report::parse_report_bound(name, raw))
            .transpose()
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
    };
    Ok((
        bound("since", &params.since)?,
        bound("until", &params.until)?,
    ))
}

fn phase_report_of(
    tickets: &[hotsheet_model::Ticket],
    (since, until): &ReportBounds,
) -> hotsheet_ticketing::phase_report::PhaseReport {
    hotsheet_ticketing::phase_report::phase_report(
        tickets,
        since.as_ref(),
        until.as_ref(),
        time::OffsetDateTime::now_utc(),
    )
}

/// `GET /phase-report?since=&until=`: per-phase durations of completed tickets in the
/// default store (HS2-8N7QZ2), the same report as `hotsheet-cli phase-report --json`.
pub(crate) async fn phase_report(
    State(state): State<AppState>,
    Query(params): Query<PhaseReportParams>,
) -> Result<Json<hotsheet_ticketing::phase_report::PhaseReport>, ApiError> {
    let bounds = phase_report_bounds(&params)?;
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        let tickets = store.list_tickets_resilient()?.tickets;
        Ok(Json(phase_report_of(&tickets, &bounds)))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

/// `GET /checkouts/{reference}/phase-report?since=&until=`: the phase report across every
/// git store the checkout links (HS2-8N7QZ2), like its confidence report.
pub(crate) async fn checkout_phase_report(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(params): Query<PhaseReportParams>,
) -> Result<Json<hotsheet_ticketing::phase_report::PhaseReport>, ApiError> {
    let bounds = phase_report_bounds(&params)?;
    tokio::task::spawn_blocking(move || {
        let mut tickets = Vec::new();
        for (_, entry) in checkout_entries(&state, &reference)? {
            tickets.extend(entry.store.list_tickets_resilient()?.tickets);
        }
        Ok(Json(phase_report_of(&tickets, &bounds)))
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

pub(crate) async fn usage_metrics_summary(
    State(state): State<AppState>,
) -> Result<Json<hotsheet_ticketing::metrics::Rollup>, ApiError> {
    hotsheet_ticketing::metrics::summary_settled(&state.store)
        .map(Json)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn command_revision<T: Serialize>(value: &T) -> Result<String, ApiError> {
    let mut value = serde_json::to_value(value)
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    // The settings writer owns `cleanup_since` (HS2-27C161), so an editor that never saw the
    // stamp it added is not a conflicting write.
    if let Some(items) = value.as_array_mut() {
        for item in items {
            if let Some(object) = item.as_object_mut() {
                object.remove(hotsheet_ticketing::command_cleanup::CLEANUP_SINCE_FIELD);
            }
        }
    }
    let bytes = serde_json::to_vec(&value)
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    Ok(format!("\"{:x}\"", Sha256::digest(bytes)))
}

fn persisted_commands_match(value: Option<&serde_json::Value>, expected: &str) -> bool {
    let definitions: Vec<hotsheet_ticketing::commands::CommandDefinition> = match value {
        Some(value) => match serde_json::from_value(value.clone()) {
            Ok(definitions) => definitions,
            Err(_) => return false,
        },
        None => Vec::new(),
    };
    command_revision(&definitions).is_ok_and(|revision| revision == expected)
}

fn persisted_groups_match(value: Option<&serde_json::Value>, expected: &str) -> bool {
    let groups: Vec<String> = match value {
        Some(value) => match serde_json::from_value(value.clone()) {
            Ok(groups) => groups,
            Err(_) => return false,
        },
        None => Vec::new(),
    };
    let groups = hotsheet_ticketing::commands::normalize_groups(groups);
    command_revision(&groups).is_ok_and(|revision| revision == expected)
}

fn revision_response<T: Serialize>(value: T) -> Result<(HeaderMap, Json<T>), ApiError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::ETAG,
        command_revision(&value)?.parse().map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("invalid command revision: {error}"),
            )
        })?,
    );
    Ok((headers, Json(value)))
}

/// A derived program Job key is response metadata, never persisted settings or part
/// of the optimistic editing revision. This also lets newer clients distinguish a
/// host that supports program Jobs from an older command-only host.
#[derive(Serialize)]
pub(crate) struct CommandDefinitionView {
    #[serde(flatten)]
    definition: CommandDefinition,
    #[serde(skip_serializing_if = "Option::is_none")]
    job_key: Option<String>,
}

fn command_definition_response(
    definitions: Vec<CommandDefinition>,
) -> Result<(HeaderMap, Json<Vec<CommandDefinitionView>>), ApiError> {
    let (headers, Json(definitions)) = revision_response(definitions)?;
    let views = definitions
        .into_iter()
        .map(|definition| CommandDefinitionView {
            job_key: (definition.kind == CommandKind::Program)
                .then(|| crate::command_jobs::job_key(&definition.id)),
            definition,
        })
        .collect();
    Ok((headers, Json(views)))
}

fn expected_command_revision(headers: &HeaderMap) -> Result<&str, ApiError> {
    let value = headers.get(header::IF_MATCH).ok_or_else(|| {
        ApiError::new(
            StatusCode::PRECONDITION_REQUIRED,
            "command settings writes require If-Match",
        )
    })?;
    value
        .to_str()
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "invalid If-Match revision"))
}

pub(crate) async fn list_commands(
    State(state): State<AppState>,
) -> Result<(HeaderMap, Json<Vec<CommandDefinitionView>>), ApiError> {
    state.commands.with_settings_lock(|| {
        let definitions =
            hotsheet_ticketing::commands::from_settings(&Settings::new(state.store.root()))
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        state.commands.replace_definitions(definitions.clone());
        command_definition_response(definitions)
    })
}

fn validate_command_definitions(
    definitions: &[hotsheet_ticketing::commands::CommandDefinition],
) -> Result<(), ApiError> {
    use hotsheet_ticketing::commands::CommandKind;
    use std::collections::HashSet;
    let mut ids = HashSet::new();
    if definitions.iter().any(|definition| {
        definition.id.trim().is_empty()
            || definition.title.trim().is_empty()
            || match definition.kind {
                CommandKind::Program => definition.program.trim().is_empty(),
                CommandKind::Shell => definition
                    .command
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty()),
                CommandKind::Ai => definition
                    .prompt
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty()),
            }
            || !ids.insert(definition.id.as_str())
    }) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "commands require unique non-empty ids and titles plus their kind-specific executable content",
        ));
    }
    Ok(())
}

pub(crate) async fn save_commands(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(definitions): Json<Vec<hotsheet_ticketing::commands::CommandDefinition>>,
) -> Result<(HeaderMap, Json<Vec<CommandDefinitionView>>), ApiError> {
    validate_command_definitions(&definitions)?;
    let order = command_write_order(&headers)?;
    let expected = expected_command_revision(&headers)?;
    let next_revision = command_revision(&definitions)?;
    let settings = Settings::new(state.store.root());
    let current_revision = || {
        let current = hotsheet_ticketing::commands::from_settings(&settings)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        command_revision(&current)
    };
    let written = state.commands.write_if_current(
        "",
        order
            .as_ref()
            .map(|(session, seq)| (session.as_str(), *seq)),
        expected,
        &next_revision,
        current_revision,
        |checked_revision| {
            let written = settings
                .set_if(
                    "commands",
                    serde_json::to_value(&definitions).map_err(|error| {
                        ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                    })?,
                    hotsheet_ticketing::Scope::Local,
                    |current| {
                        expected == "*" || persisted_commands_match(current, checked_revision)
                    },
                )
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
            if !written {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "command settings changed during this write",
                ));
            }
            state.commands.replace_definitions(definitions.clone());
            Ok::<(), ApiError>(())
        },
    )?;
    if written.is_none() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "a newer command settings write already completed",
        ));
    }
    command_definition_response(definitions)
}

fn command_write_order(headers: &HeaderMap) -> Result<Option<(String, u64)>, ApiError> {
    let session = headers.get("x-hotsheet-command-write-session");
    let sequence = headers.get("x-hotsheet-command-write-sequence");
    match (session, sequence) {
        (None, None) => Ok(None),
        (Some(session), Some(sequence)) => {
            let session = session.to_str().unwrap_or("");
            let sequence = sequence.to_str().unwrap_or("").parse::<u64>().unwrap_or(0);
            if session.is_empty()
                || session.len() > 64
                || !session
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                || sequence == 0
            {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid command write order",
                ));
            }
            Ok(Some((session.to_owned(), sequence)))
        }
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "incomplete command write order",
        )),
    }
}

pub(crate) fn checkout_settings(
    state: &AppState,
    reference: &str,
) -> Result<(hotsheet_ticketing::checkouts::Checkout, Settings), ApiError> {
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(checkout_lookup_error)?;
    let settings = checkout.settings();
    Ok((checkout, settings))
}

pub(crate) async fn list_checkout_commands(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<(HeaderMap, Json<Vec<CommandDefinitionView>>), ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    state.commands.with_settings_lock(|| {
        let definitions = hotsheet_ticketing::commands::from_settings(&settings)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        state
            .commands
            .replace_project(checkout.id, checkout.root.into(), definitions.clone());
        command_definition_response(definitions)
    })
}

fn read_command_groups(settings: &Settings) -> Result<(HeaderMap, Json<Vec<String>>), ApiError> {
    let groups = hotsheet_ticketing::commands::groups_from_settings(settings)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    revision_response(groups)
}

/// Persist the kept (possibly empty) command groups beside `commands`, in the same
/// machine-local scope, so an "Add group" survives a reload (HS2-EZ5KMC).
fn write_command_groups(
    state: &AppState,
    project: &str,
    settings: &Settings,
    headers: &HeaderMap,
    groups: Vec<String>,
) -> Result<(HeaderMap, Json<Vec<String>>), ApiError> {
    let expected = expected_command_revision(headers)?;
    let groups = hotsheet_ticketing::commands::normalize_groups(groups);
    let next_revision = command_revision(&groups)?;
    let current_revision = || {
        let current = hotsheet_ticketing::commands::groups_from_settings(settings)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        command_revision(&current)
    };
    let written = state.commands.write_if_current(
        &format!("{project}:groups"),
        None,
        expected,
        &next_revision,
        current_revision,
        |checked_revision| {
            let written = settings
                .set_if(
                    hotsheet_ticketing::commands::COMMAND_GROUPS_KEY,
                    serde_json::to_value(&groups).map_err(|error| {
                        ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                    })?,
                    hotsheet_ticketing::Scope::Local,
                    |current| expected == "*" || persisted_groups_match(current, checked_revision),
                )
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
            if !written {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "command groups changed during this write",
                ));
            }
            Ok(())
        },
    )?;
    if written.is_none() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "command groups changed in another editor",
        ));
    }
    revision_response(groups)
}

pub(crate) async fn list_command_groups(
    State(state): State<AppState>,
) -> Result<(HeaderMap, Json<Vec<String>>), ApiError> {
    read_command_groups(&Settings::new(state.store.root()))
}

pub(crate) async fn save_command_groups(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(groups): Json<Vec<String>>,
) -> Result<(HeaderMap, Json<Vec<String>>), ApiError> {
    write_command_groups(
        &state,
        "",
        &Settings::new(state.store.root()),
        &headers,
        groups,
    )
}

pub(crate) async fn list_checkout_command_groups(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<(HeaderMap, Json<Vec<String>>), ApiError> {
    let (_checkout, settings) = checkout_settings(&state, &reference)?;
    read_command_groups(&settings)
}

pub(crate) async fn save_checkout_command_groups(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    headers: HeaderMap,
    Json(groups): Json<Vec<String>>,
) -> Result<(HeaderMap, Json<Vec<String>>), ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    write_command_groups(&state, &checkout.id, &settings, &headers, groups)
}

pub(crate) async fn save_checkout_commands(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    headers: HeaderMap,
    Json(definitions): Json<Vec<hotsheet_ticketing::commands::CommandDefinition>>,
) -> Result<(HeaderMap, Json<Vec<CommandDefinitionView>>), ApiError> {
    validate_command_definitions(&definitions)?;
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let order = command_write_order(&headers)?;
    let expected = expected_command_revision(&headers)?;
    let next_revision = command_revision(&definitions)?;
    let project = checkout.id.clone();
    let current_revision = || {
        let current = hotsheet_ticketing::commands::from_settings(&settings)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        command_revision(&current)
    };
    let written = state.commands.write_if_current(
        &project,
        order
            .as_ref()
            .map(|(session, seq)| (session.as_str(), *seq)),
        expected,
        &next_revision,
        current_revision,
        |checked_revision| {
            let written = settings
                .set_if(
                    "commands",
                    serde_json::to_value(&definitions).map_err(|error| {
                        ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
                    })?,
                    hotsheet_ticketing::Scope::Local,
                    |current| {
                        expected == "*" || persisted_commands_match(current, checked_revision)
                    },
                )
                .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
            if !written {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "command settings changed during this write",
                ));
            }
            state
                .commands
                .replace_project(checkout.id, checkout.root.into(), definitions.clone());
            Ok::<(), ApiError>(())
        },
    )?;
    if written.is_none() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "a newer command settings write already completed",
        ));
    }
    command_definition_response(definitions)
}

pub(crate) async fn list_custom_views(
    State(state): State<AppState>,
) -> Result<Json<Vec<custom_views::CustomView>>, ApiError> {
    custom_views::from_settings(&Settings::new(state.store.root()))
        .map(Json)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

pub(crate) async fn save_custom_views(
    State(state): State<AppState>,
    Json(views): Json<Vec<custom_views::CustomView>>,
) -> Result<Json<Vec<custom_views::CustomView>>, ApiError> {
    custom_views::validate(&views)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    custom_views::replace(&Settings::new(state.store.root()), &views)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: String::new(),
        kind: "views_updated".into(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
    Ok(Json(views))
}

pub(crate) async fn list_checkout_custom_views(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<Vec<custom_views::CustomView>>, ApiError> {
    let (_, settings) = checkout_settings(&state, &reference)?;
    custom_views::from_settings(&settings)
        .map(Json)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

pub(crate) async fn save_checkout_custom_views(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(views): Json<Vec<custom_views::CustomView>>,
) -> Result<Json<Vec<custom_views::CustomView>>, ApiError> {
    custom_views::validate(&views)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    custom_views::replace(&settings, &views)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: checkout.id,
        kind: "views_updated".into(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
    Ok(Json(views))
}

/// The program response is the ordinary JobView. The old direct shell/AI runner
/// still returns its in-memory run record, as do shell/AI launch receipts.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum CommandRunReceipt {
    Job(Box<JobView>),
    Legacy(Box<commands::CommandRun>),
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunCommandInput {
    /// A caller starting a configured program from an actual ticket context may
    /// explicitly qualify it. A sidebar start sends no ticket.
    ticket: Option<TicketLink>,
}

fn command_input(body: &[u8]) -> Result<RunCommandInput, ApiError> {
    // Historically these routes require no body, including empty requests with a
    // JSON Content-Type header. Preserve that input while accepting explicit context.
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(RunCommandInput::default());
    }
    serde_json::from_slice(body)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

fn legacy_receipt(run: commands::CommandRun) -> CommandRunReceipt {
    CommandRunReceipt::Legacy(Box::new(run))
}

fn job_receipt(view: JobView) -> CommandRunReceipt {
    CommandRunReceipt::Job(Box::new(view))
}

fn primary_command_checkout(state: &AppState) -> Result<String, ApiError> {
    // The historical unscoped API uses the primary store's own path. It must not
    // guess among the potentially many real checkouts that link that store.
    hotsheet_ticketing::checkouts::checkout_id(state.store.root()).map_err(checkout_lookup_error)
}

fn start_configured_command(
    state: &AppState,
    project: &str,
    checkout_id: &str,
    prepared: commands::PreparedCommand,
    ticket: Option<TicketLink>,
) -> Result<CommandRunReceipt, ApiError> {
    let journal = state
        .commands
        .journal_context(hotsheet_process_journal::ProcessJournal::at(
            state.machine_home(),
        ));
    if prepared.definition.kind != CommandKind::Program {
        if ticket.is_some() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "Only program Jobs can link a spawning ticket",
            ));
        }
        return state
            .commands
            .start_legacy(project, prepared, journal)
            .map(legacy_receipt)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error));
    }
    state.start_job_watcher().map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Job change stream unavailable",
        )
        .with_code("job_watch_unavailable")
    })?;
    let store = JobStore::at(state.machine_home());
    let machine = state.clone();
    state
        .command_jobs
        .start(
            store,
            checkout_id.into(),
            prepared,
            crate::command_jobs::JobLinks {
                ticket,
                finished: None,
            },
            journal,
            move || super::jobs::announce(&machine),
        )
        .map(job_receipt)
        .map_err(|error| match error {
            crate::command_jobs::StartError::Stopping => {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Server is stopping")
            }
            crate::command_jobs::StartError::Job(error) => super::jobs::job_error(error),
        })
}

pub(crate) async fn run_command(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<CommandRunReceipt>), ApiError> {
    super::jobs::blocking(move || {
        if command_input(&body)?.ticket.is_some() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "A spawning ticket requires a checkout-scoped command",
            ));
        }
        let prepared = state
            .commands
            .prepare_for("", &id)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
        let checkout = if prepared.definition.kind == CommandKind::Program {
            primary_command_checkout(&state)?
        } else {
            String::new()
        };
        start_configured_command(&state, "", &checkout, prepared, None)
    })
    .await
    .map(|receipt| (StatusCode::ACCEPTED, receipt))
}

pub(crate) async fn run_checkout_command(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    body: Bytes,
) -> Result<(StatusCode, Json<CommandRunReceipt>), ApiError> {
    super::jobs::blocking(move || {
        let (checkout, settings) = checkout_settings(&state, &reference)?;
        let definitions = hotsheet_ticketing::commands::from_settings(&settings)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
        state
            .commands
            .replace_project(checkout.id.clone(), checkout.root.into(), definitions);
        let prepared = state
            .commands
            .prepare_for(&checkout.id, &id)
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))?;
        let ticket = command_input(&body)?
            .ticket
            .map(|ticket| {
                // Resolve the exact source within this checkout, never a bare slug or
                // the selected UI ticket. Reuse the canonical qualified-reference path.
                if prepared.definition.kind != CommandKind::Program {
                    return Err(ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "Only program Jobs can link a spawning ticket",
                    ));
                }
                let resolved = super::checkout_tickets::resolve_project_ticket_ref(
                    &state,
                    hotsheet_model::ProjectTicketRef {
                        project_id: checkout.id.clone(),
                        connection_id: ticket.connection_id,
                        native_id: ticket.native_id,
                    },
                    Some(&checkout.id),
                )?;
                Ok(TicketLink {
                    connection_id: resolved.connection_id,
                    native_id: resolved.native_id,
                })
            })
            .transpose()?;
        start_configured_command(&state, &checkout.id, &checkout.id, prepared, ticket)
    })
    .await
    .map(|receipt| (StatusCode::ACCEPTED, receipt))
}

/// Record a shell command's terminal launch or an AI command's queued ticket (HS2-PWNPM2).
pub(crate) async fn record_command_launch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(launch): Json<commands::CommandLaunch>,
) -> Result<(StatusCode, Json<commands::CommandRun>), ApiError> {
    state
        .commands
        .record_launch_for("", &id, launch)
        .map(|run| (StatusCode::CREATED, Json(run)))
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))
}

pub(crate) async fn record_checkout_command_launch(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Json(launch): Json<commands::CommandLaunch>,
) -> Result<(StatusCode, Json<commands::CommandRun>), ApiError> {
    let (checkout, settings) = checkout_settings(&state, &reference)?;
    let definitions = hotsheet_ticketing::commands::from_settings(&settings)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    state
        .commands
        .replace_project(checkout.id.clone(), checkout.root.into(), definitions);
    state
        .commands
        .record_launch_for(&checkout.id, &id, launch)
        .map(|run| (StatusCode::CREATED, Json(run)))
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error))
}

pub(crate) async fn list_command_runs(
    State(state): State<AppState>,
) -> Json<Vec<commands::CommandRun>> {
    Json(state.commands.list())
}

pub(crate) async fn list_checkout_command_runs(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<Vec<commands::CommandRun>>, ApiError> {
    let (checkout, _) = checkout_settings(&state, &reference)?;
    Ok(Json(state.commands.list_for(&checkout.id)))
}

#[derive(Deserialize)]
pub(crate) struct RunOutputQuery {
    #[serde(default)]
    after: u64,
}

fn unknown_command_run() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "unknown command run")
}

/// The compatibility run routes can find a program Job by its exact id and checkout.
/// They never expose other kinds of Jobs through the command API.
fn program_command_job(store: &JobStore, checkout: &str, id: &str) -> Result<Job, ApiError> {
    match store.get(checkout, id) {
        Ok(job)
            if job.kind.family == ProducerFamily::Owned
                && job.kind.name == PROJECT_COMMAND_KIND =>
        {
            Ok(job)
        }
        Ok(_) | Err(JobError::NotFound | JobError::Invalid(_)) => Err(unknown_command_run()),
        Err(error) => Err(super::jobs::job_error(error)),
    }
}

fn program_run_receipt(
    state: &AppState,
    checkout: &str,
    id: &str,
) -> Result<CommandRunReceipt, ApiError> {
    let store = JobStore::at(state.machine_home());
    program_command_job(&store, checkout, id)?;
    super::jobs::reconcile(state, &store, checkout)?;
    Ok(job_receipt(
        program_command_job(&store, checkout, id)?.view(store.now_ms()),
    ))
}

pub(crate) async fn get_command_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RunOutputQuery>,
) -> Result<Json<CommandRunReceipt>, ApiError> {
    super::jobs::blocking(move || {
        if let Some(run) = state.commands.get(&id, query.after) {
            return Ok(legacy_receipt(run));
        }
        let checkout = primary_command_checkout(&state)?;
        program_run_receipt(&state, &checkout, &id)
    })
    .await
}

pub(crate) async fn get_checkout_command_run(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
    Query(query): Query<RunOutputQuery>,
) -> Result<Json<CommandRunReceipt>, ApiError> {
    super::jobs::blocking(move || {
        let (checkout, _) = checkout_settings(&state, &reference)?;
        if let Some(run) = state.commands.get_for(&checkout.id, &id, query.after) {
            return Ok(legacy_receipt(run));
        }
        program_run_receipt(&state, &checkout.id, &id)
    })
    .await
}

/// HS2-PAG7HG: an unknown or evicted run is 404; a run that already settled is not an
/// error (the handler returns its settled view); only a failed kill is a conflict.
fn cancel_error(error: commands::CancelError) -> ApiError {
    let status = match error {
        commands::CancelError::NotFound => StatusCode::NOT_FOUND,
        commands::CancelError::Kill(_) => StatusCode::CONFLICT,
    };
    ApiError::new(status, error.to_string())
}

fn cancel_program_command(
    state: &AppState,
    checkout: &str,
    id: &str,
) -> Result<CommandRunReceipt, ApiError> {
    let store = JobStore::at(state.machine_home());
    let job = program_command_job(&store, checkout, id)?;
    // Retain the command API's repeat-cancel semantics. Normal Job cancellation
    // uses the same durable request, observed by the owned producer.
    let job = if job.status.is_finished() {
        job
    } else {
        match store.request_cancel(checkout, id) {
            Ok(job) => job,
            Err(JobError::NotActive(_)) => {
                let settled = program_command_job(&store, checkout, id)?;
                if !settled.status.is_finished() {
                    return Err(super::jobs::job_error(JobError::NotActive(settled.status)));
                }
                settled
            }
            Err(error) => return Err(super::jobs::job_error(error)),
        }
    };
    super::jobs::announce(state);
    Ok(job_receipt(job.view(store.now_ms())))
}

pub(crate) async fn cancel_command_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CommandRunReceipt>, ApiError> {
    super::jobs::blocking(move || match state.commands.cancel(&id) {
        Ok(run) => Ok(legacy_receipt(run)),
        Err(commands::CancelError::NotFound) => {
            cancel_program_command(&state, &primary_command_checkout(&state)?, &id)
        }
        Err(error) => Err(cancel_error(error)),
    })
    .await
}

pub(crate) async fn cancel_checkout_command_run(
    State(state): State<AppState>,
    Path((reference, id)): Path<(String, String)>,
) -> Result<Json<CommandRunReceipt>, ApiError> {
    super::jobs::blocking(move || {
        let (checkout, _) = checkout_settings(&state, &reference)?;
        match state.commands.cancel_for(&checkout.id, &id) {
            Ok(run) => Ok(legacy_receipt(run)),
            Err(commands::CancelError::NotFound) => {
                cancel_program_command(&state, &checkout.id, &id)
            }
            Err(error) => Err(cancel_error(error)),
        }
    })
    .await
}

#[derive(Deserialize)]
pub(crate) struct NotificationQuery {
    checkout: Option<String>,
    store: Option<String>,
    ticket: Option<String>,
    recipient: Option<String>,
}
pub(crate) async fn list_notifications(
    State(state): State<AppState>,
    Query(q): Query<NotificationQuery>,
) -> Result<Json<Vec<notifications::Notification>>, ApiError> {
    let mut items = state.notifications.list(
        None,
        q.store.as_deref(),
        q.ticket.as_deref(),
        q.recipient.as_deref(),
    );
    if let Some(reference) = q.checkout.as_deref() {
        if let Ok(checkout) = state.checkout_registry.resolve(reference) {
            let audience = notifications::InboxAudience::for_checkout(&state, checkout);
            items.retain(|item| audience.contains(item));
        } else {
            // Legacy clients used arbitrary checkout labels before the registry linked stores.
            items.retain(|item| item.checkout.as_deref() == Some(reference));
        }
    }
    Ok(Json(items))
}
pub(crate) async fn publish_notification(
    State(state): State<AppState>,
    Json(body): Json<notifications::NewNotification>,
) -> (StatusCode, Json<notifications::Notification>) {
    let n = state.publish_notification(body);
    (StatusCode::CREATED, Json(n))
}
pub(crate) async fn acknowledge_notification(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<notifications::Notification>, ApiError> {
    let notification = state
        .notifications
        .acknowledge(&id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "unknown notification"))?;
    state.emit(ChangeEvent {
        live: None,
        cursor: None,
        store: notification.store.clone().unwrap_or_default(),
        kind: "notification_acknowledged".into(),
        id: notification.id.clone(),
        slug: notification.ticket.clone().unwrap_or_default(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    });
    Ok(Json(notification))
}
pub(crate) async fn synthesize_speech(
    State(state): State<AppState>,
    Json(body): Json<tts::TtsRequest>,
) -> Result<Response, ApiError> {
    let providers = state.tts.clone();
    let audio = tokio::task::spawn_blocking(move || providers.synthesize(&body))
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "speech worker failed"))?
        .map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", audio.content_type)
        .body(axum::body::Body::from(audio.bytes))
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub(crate) async fn list_tts_providers(State(state): State<AppState>) -> Json<Vec<String>> {
    Json(state.tts.available())
}

#[derive(Deserialize)]
pub(crate) struct TtsVoicesQuery {
    provider: Option<String>,
}

/// The voices a server speech provider offers, for the announcer's Voice menu (HS2-CEZVSE).
pub(crate) async fn list_tts_voices(
    State(state): State<AppState>,
    Query(query): Query<TtsVoicesQuery>,
) -> Result<Json<Vec<tts::TtsVoice>>, ApiError> {
    let providers = state.tts.clone();
    tokio::task::spawn_blocking(move || providers.voices(query.provider.as_deref()))
        .await
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "speech worker failed"))?
        .map(Json)
        .map_err(|error| match error {
            tts::TtsVoicesError::UnknownProvider => ApiError::new(
                StatusCode::NOT_FOUND,
                "no matching TTS provider is configured",
            ),
            tts::TtsVoicesError::Unavailable(message) => {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, message)
            }
        })
}
