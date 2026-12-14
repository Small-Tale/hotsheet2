//! Unprefixed (primary-store) ticket handlers.

use crate::api_error::ApiError;
use crate::dto::{ListParams, parse_fields, rows_to_json};
use crate::multistore::StoreEntry;
use crate::routes::checkouts::TRUNCATED_HEADER;
use crate::{AppState, LifecycleControl, health_scan, multistore};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hotsheet_model::{
    Ticket, Ulid,
    note_doctor::{
        NoteDoctorReport, NoteDoctorSweep, diagnose_notes, parse_finding_filter, sweep_notes,
    },
};
use hotsheet_sync::LockExt;
use hotsheet_ticketing::note_doctor_checkout::{CheckoutNoteDoctorSweep, sweep_checkout_notes};
use hotsheet_ticketing::{ApiTicket, Settings, auto_context, ops};
use serde::Deserialize;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

// ---- handlers --------------------------------------------------------------------

pub(crate) async fn health(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Err(error) = state.require_primary_store_identity() {
        // `/health` is the machine server's liveness probe for *every* hosted project.
        // Keep it healthy without reading ticket data from the replacement primary.
        return Ok(Json(serde_json::json!({
            "status": "ok",
            "generation": "hs2",
            "api_version": 1,
            "primary_store": { "status": "conflict", "error": error.message },
            "api_offload": crate::blocking_offload::stats(),
        })));
    }
    let metadata = state.store.metadata()?;
    let (listing, source) = state.health_listing().await?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "generation": "hs2",
        "api_version": 1,
        "ticket_prefix": metadata.ticket_prefix,
        "store_schema": metadata.schema_version,
        "tickets": listing.tickets,
        "corrupt": listing.corrupt,
        "listing": source,
        "launcher": state.launcher(),
        "executable": state.executable(),
        // Request-pool saturation: slots in use, requests queued, long waits parked (HS2-V3S89Q).
        "api_offload": crate::blocking_offload::stats(),
    })))
}

impl AppState {
    /// The primary store's ticket count and corrupt files for `GET /health`.
    ///
    /// Resilient enumeration (HS2-PRVPCQ): a single corrupt ticket file must not make the
    /// whole store un-openable, so healthy tickets are counted and unparseable files are
    /// surfaced separately. That walk parses every ticket, so it runs on the blocking pool,
    /// single-flight, and is awaited only for [`health_scan::HEALTH_SCAN_BUDGET`]
    /// (HS2-9PPDR1): a large or blocked store never stalls the liveness probe. Past the
    /// budget the answer is the last completed scan (`"cached"`), or, before any scan has
    /// completed, the index's row count with no corrupt entries (`"index"`).
    async fn health_listing(
        &self,
    ) -> Result<(Arc<health_scan::HealthListing>, &'static str), ApiError> {
        use health_scan::{HealthListing, Resolution, ScanFailure};
        let store = self.store.clone();
        let resolution = self
            .health_scan
            .resolve(move || {
                let listing = store.list_tickets_resilient().map_err(|error| {
                    let error = ApiError::from(error);
                    ScanFailure {
                        status: error.status,
                        message: error.message,
                    }
                })?;
                Ok(Arc::new(HealthListing {
                    tickets: listing.tickets.len(),
                    corrupt: listing
                        .corrupt
                        .iter()
                        .map(|c| {
                            serde_json::json!({
                                "path": c.path.display().to_string(),
                                "id": c.id.map(|id| id.to_string()),
                                "slug": c.slug,
                                "error": c.error,
                                "error_code": c.error_code,
                            })
                        })
                        .collect(),
                }))
            })
            .await;
        match resolution {
            Resolution::Fresh(Ok(listing)) => Ok((listing, "fresh")),
            Resolution::Fresh(Err(failure)) => Err(ApiError::new(failure.status, failure.message)),
            Resolution::Cached(listing) => Ok((listing, "cached")),
            Resolution::Pending => {
                let tickets = self
                    .default_entry()
                    .read_index(hotsheet_index::Index::ticket_count)?;
                Ok((
                    Arc::new(HealthListing {
                        tickets,
                        corrupt: Vec::new(),
                    }),
                    "index",
                ))
            }
        }
    }
}

pub(crate) struct ActiveMutation(pub(crate) Arc<LifecycleControl>);

impl Drop for ActiveMutation {
    fn drop(&mut self) {
        self.0.active_mutations.fetch_sub(1, Ordering::Release);
    }
}

impl AppState {
    pub(crate) fn begin_mutation(&self) -> Option<ActiveMutation> {
        if self.lifecycle.quiescing.load(Ordering::Acquire) {
            return None;
        }
        self.lifecycle
            .active_mutations
            .fetch_add(1, Ordering::AcqRel);
        if self.lifecycle.quiescing.load(Ordering::Acquire) {
            self.lifecycle
                .active_mutations
                .fetch_sub(1, Ordering::Release);
            None
        } else {
            Some(ActiveMutation(self.lifecycle.clone()))
        }
    }

    pub(crate) fn begin_background_work(&self) -> Option<ActiveBackgroundWork> {
        if self.lifecycle.quiescing.load(Ordering::Acquire) {
            return None;
        }
        self.lifecycle
            .active_background
            .fetch_add(1, Ordering::AcqRel);
        if self.lifecycle.quiescing.load(Ordering::Acquire) {
            self.lifecycle
                .active_background
                .fetch_sub(1, Ordering::Release);
            None
        } else {
            Some(ActiveBackgroundWork(self.lifecycle.clone()))
        }
    }
}

pub(crate) struct ActiveBackgroundWork(pub(crate) Arc<LifecycleControl>);

impl Drop for ActiveBackgroundWork {
    fn drop(&mut self) {
        self.0.active_background.fetch_sub(1, Ordering::Release);
    }
}

pub(crate) async fn lifecycle_quiescence(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "quiescing": state.lifecycle.quiescing.load(Ordering::Acquire),
        "report": state.quiescence_report(),
    }))
}

pub(crate) async fn lifecycle_restart(State(state): State<AppState>) -> Response {
    if state
        .lifecycle
        .quiescing
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "a safe restart is already being evaluated"
            })),
        )
            .into_response();
    }
    let report = state.quiescence_report();
    if !report.quiescent {
        state.lifecycle.reopen_admission();
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "server is not quiescent; active work was preserved",
                "quiescence": report,
            })),
        )
            .into_response();
    }
    state.lifecycle.shutdown.notify_one();
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "restarting": true })),
    )
        .into_response()
}

const API_PROTOCOL_MIN: u32 = 1;
const API_PROTOCOL_MAX: u32 = 1;

/// Authenticated build metadata and protocol compatibility. Exact application/revision
/// equality is informational; clients make hard decisions from the inclusive range.
pub(crate) async fn compatibility(State(state): State<AppState>) -> Json<serde_json::Value> {
    let started_at = state
        .instance
        .with_lock(|instance| instance.as_ref().map(|value| value.started_at.clone()));
    let source = state.source_revision.status();
    Json(serde_json::json!({
        "generation": "hs2",
        "application_version": env!("CARGO_PKG_VERSION"),
        "build_revision": source.build_revision,
        "source_revision": source.source_revision,
        "source_stale": source.source_stale,
        "protocol": { "min": API_PROTOCOL_MIN, "max": API_PROTOCOL_MAX },
        "store_schema": { "min": 1, "max": hotsheet_ticketing::STORE_SCHEMA_VERSION },
        "capabilities": {
            "lifecycle_restart": true,
            "remote_registry_v1": true,
            "lifecycle_quiescence": true
        },
        "started_at": started_at,
        "launcher": state.launcher(),
        "executable": state.executable()
    }))
}

pub(crate) async fn list_tickets(
    State(state): State<AppState>,
    Query(params): Query<ListParams>,
) -> Result<Response, ApiError> {
    let entry = state.default_entry();
    list_entry_tickets(&entry, &multistore::store_url_id(&state.store), params)
}

impl From<ops::StoreReadBoundError> for ApiError {
    fn from(error: ops::StoreReadBoundError) -> Self {
        ApiError::new(StatusCode::BAD_REQUEST, error.to_string())
    }
}

/// One store's unpaged list, served from its index under the bounded-response contract
/// (HS2-3JEFQT): at most `STORE_READ_MAX_ROWS` rows, an implicit overflow fails with 400,
/// and an explicit `limit` truncates with `x-hotsheet-truncated: true`. Larger reads page
/// with `limit` + `page_after`.
pub(crate) fn list_entry_tickets(
    entry: &StoreEntry,
    connection_id: &str,
    params: ListParams,
) -> Result<Response, ApiError> {
    let compact = params.compact.unwrap_or(true);
    let fields = parse_fields(&params.fields)?;
    let mut query = params.into_query(entry.store.root())?;
    let bound = ops::StoreReadBound::new(query.limit)?;
    query.limit = Some(bound.fetch_limit());
    let started = Instant::now();
    #[cfg(test)]
    index_wait_probe::attempting(&entry.index);
    let (mut rows, typical_phases, locked, queried) = entry.read_index(|index| {
        let locked = started.elapsed();
        let rows = index.query(&query)?;
        let queried = started.elapsed();
        let phases = rows
            .iter()
            .filter_map(hotsheet_ticketing::phase_timing::row_estimate_phase);
        let typical = index.typical_phase_durations(phases)?;
        Ok((rows, typical, locked, queried))
    })?;
    let unlocked = started.elapsed();
    let truncated = bound.finish(&mut rows)?;
    for row in &mut rows {
        row.set_connection(connection_id);
    }
    if compact {
        for row in &mut rows {
            row.make_compact();
        }
    }
    let contexts = auto_context::effective(&Settings::new(entry.store.root()))
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let settings_read = started.elapsed();
    // HS2-ZR8B4N: provisional and lost claims, read once for the page.
    let standings = hotsheet_ticketing::claim_gate::ClaimStandings::read(&entry.store);
    for row in &mut rows {
        row.add_auto_context(&contexts);
        hotsheet_ticketing::phase_timing::apply_phase_estimate(row, &typical_phases);
        standings.apply_row(row);
    }
    let mut response = Json(rows_to_json(rows, &fields)).into_response();
    // Where a slow list spends its time (HS2-P867K1): waiting for the index mutex, the SQLite
    // query and phase scan under it, the settings read, and JSON encoding after it.
    let ms = |from: Duration, to: Duration| to.saturating_sub(from).as_secs_f64() * 1000.0;
    let timing = format!(
        "index-wait;dur={:.1}, index-query;dur={:.1}, index-phases;dur={:.1}, settings;dur={:.1}, encode;dur={:.1}",
        ms(Duration::ZERO, locked),
        ms(locked, queried),
        ms(queried, unlocked),
        ms(unlocked, settings_read),
        ms(settings_read, started.elapsed()),
    );
    if let Ok(value) = axum::http::HeaderValue::from_str(&timing) {
        response.headers_mut().append("server-timing", value);
    }
    if truncated {
        response.headers_mut().insert(
            TRUNCATED_HEADER,
            axum::http::HeaderValue::from_static("true"),
        );
    }
    Ok(response)
}

pub(crate) async fn get_ticket(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiTicket>, ApiError> {
    let ticket = state
        .default_entry()
        .resolve(&id)?
        .ok_or_else(|| ApiError::not_found(&id))?;
    Ok(Json(api_ticket(&state.default_entry(), &ticket)?))
}

#[derive(Deserialize)]
pub(crate) struct NoteDoctorQuery {
    pub(crate) note: Option<String>,
}

pub(crate) fn note_doctor_report(
    ticket: &Ticket,
    query: NoteDoctorQuery,
) -> Result<NoteDoctorReport, ApiError> {
    let note_id = query
        .note
        .as_deref()
        .map(Ulid::from_string)
        .transpose()
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    if let Some(id) = note_id
        && !ticket.notes.iter().any(|candidate| candidate.id == id)
    {
        return Err(ApiError::not_found(&id.to_string()));
    }
    Ok(diagnose_notes(ticket, note_id))
}

pub(crate) async fn get_ticket_note_doctor(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<NoteDoctorQuery>,
) -> Result<Json<NoteDoctorReport>, ApiError> {
    let ticket = state
        .default_entry()
        .resolve(&id)?
        .ok_or_else(|| ApiError::not_found(&id))?;
    Ok(Json(note_doctor_report(&ticket, query)?))
}

#[derive(Deserialize)]
pub(crate) struct NoteDoctorSweepQuery {
    pub(crate) finding: Option<String>,
}

/// The read-only store-wide note-doctor sweep (HS2-AYSFZ1): the index lists the open
/// tickets (its lock is held only for that query), then only those files are read.
pub(crate) fn note_doctor_sweep(
    entry: &StoreEntry,
    finding: Option<&str>,
) -> Result<NoteDoctorSweep, ApiError> {
    parse_finding_filter(finding)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    sweep_notes(&open_tickets(entry)?, finding)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

/// The open tickets of one hosted store: the index lists them (its lock is held only for
/// that query), then only those files are read.
fn open_tickets(entry: &StoreEntry) -> Result<Vec<Ticket>, ApiError> {
    let ids = entry.read_index(hotsheet_index::Index::open_ticket_ids)?;
    Ok(hotsheet_index::read_listed_tickets(&entry.store, &ids)?)
}

/// The read-only checkout-wide sweep (HS2-ZD72B0): every linked Markdown/Git store is swept
/// through its index, each finding labelled with its source; every other provider is
/// listed as unsupported and an unreadable Git store as unavailable.
pub(crate) fn checkout_note_doctor_sweep(
    state: &AppState,
    reference: &str,
    finding: Option<&str>,
) -> Result<CheckoutNoteDoctorSweep, ApiError> {
    parse_finding_filter(finding)
        .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(crate::routes::checkouts::checkout_lookup_error)?;
    sweep_checkout_notes(&checkout.id, &checkout.sources, finding, |source| {
        let entry = state
            .hosted_source(source)
            .ok_or_else(|| "linked Git store is unavailable".to_owned())?;
        open_tickets(&entry)
            .map_err(|error| format!("linked Git store could not be read: {}", error.message))
    })
    .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.to_string()))
}

pub(crate) async fn get_checkout_note_doctor_sweep(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(query): Query<NoteDoctorSweepQuery>,
) -> Result<Json<CheckoutNoteDoctorSweep>, ApiError> {
    tokio::task::spawn_blocking(move || {
        checkout_note_doctor_sweep(&state, &reference, query.finding.as_deref()).map(Json)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

pub(crate) async fn get_note_doctor_sweep(
    State(state): State<AppState>,
    Query(query): Query<NoteDoctorSweepQuery>,
) -> Result<Json<NoteDoctorSweep>, ApiError> {
    let entry = state.default_entry();
    tokio::task::spawn_blocking(move || {
        note_doctor_sweep(&entry, query.finding.as_deref()).map(Json)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

pub(crate) fn api_ticket(entry: &StoreEntry, ticket: &Ticket) -> Result<ApiTicket, ApiError> {
    api_ticket_with_settings(entry, ticket, &Settings::new(entry.store.root()))
}

pub(crate) fn api_ticket_with_settings(
    entry: &StoreEntry,
    ticket: &Ticket,
    settings: &Settings,
) -> Result<ApiTicket, ApiError> {
    let contexts = auto_context::effective(settings)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut api = ApiTicket::with_provider_auto_context(
        ticket,
        &multistore::store_url_id(&entry.store),
        None,
        &contexts,
    );
    apply_detail_phase_estimate(entry, ticket, &mut api)?;
    apply_detail_claim_standing(entry, &mut api);
    Ok(api)
}

/// HS2-ZR8B4N: a git ticket detail's provisional or lost claim, as its list row shows it.
pub(crate) fn apply_detail_claim_standing(entry: &StoreEntry, api: &mut ApiTicket) {
    hotsheet_ticketing::claim_gate::ClaimStandings::read(&entry.store).apply_ticket(api);
}

/// Give a Git ticket detail the same Started-phase estimate as its list row (HS2-9AP3M3).
pub(crate) fn apply_detail_phase_estimate(
    entry: &StoreEntry,
    ticket: &Ticket,
    api: &mut ApiTicket,
) -> Result<(), ApiError> {
    if api.started_phase_since.is_some()
        && let Some(phase) = ticket.started_phase
    {
        let typical = entry.read_index(|index| index.typical_phase_durations([phase]))?;
        api.started_phase_estimate_ms = typical.get(&phase).copied();
    }
    Ok(())
}

pub(crate) fn contextualize_api_ticket(
    mut ticket: ApiTicket,
    settings: &Settings,
) -> Result<ApiTicket, ApiError> {
    let contexts = auto_context::effective(settings)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    ticket.auto_context = auto_context::resolve_fields(&ticket.category, &ticket.tags, &contexts);
    Ok(ticket)
}

/// HS2-YRHRP7: lets a test observe that a list request has started its `index-wait` timer
/// and is about to take the index lock, so it can gate on that event instead of a sleep.
/// Entries are keyed by the index's address; a test forgets its index before it starts.
#[cfg(test)]
pub(crate) mod index_wait_probe {
    use hotsheet_sync::LockExt;
    use std::sync::{Arc, Mutex};

    static ATTEMPTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    fn key<T>(index: &Arc<Mutex<T>>) -> usize {
        Arc::as_ptr(index).cast::<()>() as usize
    }

    pub(crate) fn attempting<T>(index: &Arc<Mutex<T>>) {
        ATTEMPTS.lock_or_recover().push(key(index));
    }

    pub(crate) fn forget<T>(index: &Arc<Mutex<T>>) {
        let key = key(index);
        ATTEMPTS.lock_or_recover().retain(|seen| *seen != key);
    }

    pub(crate) fn attempted<T>(index: &Arc<Mutex<T>>) -> bool {
        ATTEMPTS.lock_or_recover().contains(&key(index))
    }
}
