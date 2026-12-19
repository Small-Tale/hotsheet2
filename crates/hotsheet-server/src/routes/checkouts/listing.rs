//! Checkout ticket listing: merged multi-source pages and corrupt-ticket diagnostics and repair (HS2-YMG48C).

use crate::api_error::ApiError;
use crate::dto::{ListParams, parse_fields};
use crate::multistore::StoreEntry;
use crate::routes::checkouts::{checkout_entries, checkout_lookup_error, code_review_api_error};
use crate::routes::project_tools::checkout_settings;
use crate::routes::providers::{
    connection_disabled, provider_for_summary, provider_read_query_after, provider_transfer_error,
};
use crate::routes::tickets::{api_ticket, api_ticket_with_settings, contextualize_api_ticket};
use crate::{AppState, code_review, now};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hotsheet_index::TicketSummary;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::checkout_order::{AfterKey, MergeKey};
use hotsheet_ticketing::corrupt_repair::{
    NEWER_FORMAT_MESSAGE, RepairTicketOutcome, file_repair_ticket,
};
use hotsheet_ticketing::project_time_zone::{ProjectTimeZone, project_time_zone};
use hotsheet_ticketing::search_expression::{CheckoutSearchContext, CommitReferences, SearchTerm};
use hotsheet_ticketing::wire::TicketRow;
use hotsheet_ticketing::{
    AttachmentNameRepairSummary, CorruptAttachmentNameRepair, ProviderError, TicketProvider,
    auto_context, checkout_page,
};
use serde::{Deserialize, Serialize};
use std::path::Path as FsPath;
use std::sync::Arc;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// List a checkout's tickets. `page_size` selects the bounded page envelope with a
/// continuation cursor; otherwise the response is a plain array capped by `limit`,
/// the shape MCP `hotsheet_query` and client search/lookup use. Both shapes share one
/// global order across every local and hosted-provider source (HS2-M0YTB6).
/// Response header set when an explicitly `limit`ed unpaged checkout array omitted
/// further matching rows (HS2-CYXS0N).
pub(crate) const TRUNCATED_HEADER: &str = "x-hotsheet-truncated";

/// `GET /checkouts/{reference}/tickets`. With `page_size` it returns the bounded page
/// envelope. Without it, a plain row array in the same global order, bounded by
/// `CHECKOUT_READ_MAX_ROWS` (HS2-CYXS0N): a caller's explicit `limit` truncates, flagged by
/// `x-hotsheet-truncated: true`, while an implicit read that would exceed the bound fails
/// with 400 so a large checkout is never serialized into one response or silently cut.
/// A read that omitted a failed source sets `x-hotsheet-partial: true` and names each one
/// in `x-hotsheet-source-errors`, the paged envelope's `source_errors` (HS2-2MHFEB).
pub(crate) async fn list_checkout_tickets(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Query(params): Query<ListParams>,
) -> Result<axum::response::Response, ApiError> {
    if params.page_size.is_some() {
        return list_checkout_ticket_page(&state, &reference, params)
            .map(|page| Json(page).into_response());
    }
    if params.cursor.is_some() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "cursor requires page_size",
        ));
    }
    let cap = match params.limit {
        None => CHECKOUT_READ_MAX_ROWS,
        Some(limit) if limit <= CHECKOUT_READ_MAX_ROWS => limit,
        Some(_) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "limit must be at most {CHECKOUT_READ_MAX_ROWS}; page larger reads with page_size and cursor"
                ),
            ));
        }
    };
    if cap == 0 {
        // Still validate the checkout and query even though no row is wanted.
        merge_checkout_page(&state, &reference, &params, 1, false)?;
        return Ok(Json(serde_json::Value::Array(Vec::new())).into_response());
    }
    let (items, _, _, source_errors, truncated) =
        merge_checkout_page(&state, &reference, &params, cap, false)?;
    if truncated && params.limit.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "more than {CHECKOUT_READ_MAX_ROWS} tickets match; pass limit (at most {CHECKOUT_READ_MAX_ROWS}) or page with page_size and cursor"
            ),
        ));
    }
    let mut response = Json(serde_json::Value::Array(items)).into_response();
    if truncated {
        response.headers_mut().insert(
            TRUNCATED_HEADER,
            axum::http::HeaderValue::from_static("true"),
        );
    }
    if !source_errors.is_empty() {
        response.headers_mut().insert(
            "x-hotsheet-partial",
            axum::http::HeaderValue::from_static("true"),
        );
        // HS2-2MHFEB: name the omitted sources as a paged envelope does, so the HTTP
        // MCP backend reports them; the encoding is printable ASCII by construction.
        if let Ok(value) = axum::http::HeaderValue::from_str(
            &checkout_page::encode_source_errors_header(&source_errors),
        ) {
            response
                .headers_mut()
                .insert(checkout_page::SOURCE_ERRORS_HEADER, value);
        }
    }
    Ok(response)
}

impl From<checkout_page::CheckoutPageError> for ApiError {
    fn from(error: checkout_page::CheckoutPageError) -> Self {
        use checkout_page::CheckoutPageError;
        let status = match error {
            CheckoutPageError::StaleCursor
            | CheckoutPageError::InvalidCursor
            | CheckoutPageError::InvalidSummaryDays
            | CheckoutPageError::InvalidCounts => StatusCode::BAD_REQUEST,
            CheckoutPageError::NonAdvancing | CheckoutPageError::Internal(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        ApiError::new(status, error.to_string())
    }
}

/// Fold an index summary into checkout counts.
fn index_summary(summary: TicketSummary) -> hotsheet_ticketing::ProviderTicketSummary {
    hotsheet_ticketing::ProviderTicketSummary {
        total: summary.total,
        queued: summary.queued,
        backlog: summary.backlog,
        archive: summary.archive,
        trash: summary.trash,
        open: summary.open,
        up_next: summary.up_next,
        active: summary.active,
        remote_active: summary.remote_active,
        started: summary.started,
        verified: summary.verified,
        completed_today: summary.completed_today,
        completion_trend: summary.completion_trend,
    }
}

use hotsheet_ticketing::checkout_order::CHECKOUT_READ_MAX_ROWS;

fn list_checkout_ticket_page(
    state: &AppState,
    reference: &str,
    params: ListParams,
) -> Result<serde_json::Value, ApiError> {
    state.retire_detached_installed_sources();
    let page_size = params.page_size.unwrap_or(checkout_page::DEFAULT_PAGE_SIZE);
    if page_size == 0 || page_size > CHECKOUT_READ_MAX_ROWS {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("page_size must be between 1 and {CHECKOUT_READ_MAX_ROWS}"),
        ));
    }
    let with_counts = params.counts.unwrap_or(true);
    let (items, next_cursor, counts, source_errors, _) =
        merge_checkout_page(state, reference, &params, page_size, with_counts)?;
    let mut page = serde_json::to_value(checkout_page::CheckoutTicketPage {
        items,
        next_cursor,
        counts: with_counts.then_some(counts),
        source_errors,
    })
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    // HS2-27QCGC: tell the client its Boolean search ran in every source, so a host that
    // predates `expr` (and ignores it) is never mistaken for a filtered page.
    if params
        .expr
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty())
    {
        page["expression_applied"] = serde_json::Value::Bool(true);
    }
    Ok(page)
}

/// One bounded page of the checkout-wide merge: at most `page_size` rows in the global
/// order, the continuation cursor when a row remains, and (when requested) exact counts.
/// Both the paged envelope and the capped unpaged array read through here; the merge and
/// cursor codec are shared with the serverless MCP backend (`checkout_page`, HS2-JVF20F).
type CheckoutMergeResult = (
    Vec<serde_json::Value>,
    Option<String>,
    checkout_page::CheckoutTicketCounts,
    Vec<String>,
    // HS2-EN7JHZ: rows remain after the page (a cursor can also only retry a source).
    bool,
);

fn merge_checkout_page(
    state: &AppState,
    reference: &str,
    params: &ListParams,
    page_size: usize,
    with_counts: bool,
) -> Result<CheckoutMergeResult, ApiError> {
    state.retire_detached_installed_sources();
    // HS2-9KZSD4: a group name matches the ids the project's registry gives it.
    let mut params = params.clone();
    if let Some(input) = params.group.clone() {
        params.group_ids =
            crate::routes::groups::filter_ids_for_checkout(state, reference, &input)?;
    }
    // HS2-A820C1: a milestone title matches the ids the registry gives it, and a due
    // bound also matches the members of open milestones due by then.
    crate::routes::milestones::resolve_list_filters(state, reference, &mut params)?;
    let params = &params;
    let checkout = state
        .checkout_registry
        .resolve(reference)
        .map_err(checkout_lookup_error)?;
    let contexts = auto_context::effective(&checkout.settings())
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let entries = checkout_entries(state, reference)?;
    if let Some(source) = params.source.as_deref()
        && !source.is_native_store()
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "source must be git"));
    }
    // A disabled source is left out of the merged view rather than failing it (HS2-SF6W34).
    let external_sources =
        checkout_page::merged_external_sources(&checkout, params.source.is_some(), |id| {
            connection_disabled(state, id)
        })?;
    let source_keys = entries
        .iter()
        .map(|(store_id, _)| checkout_page::git_source_key(store_id))
        .chain(
            external_sources
                .iter()
                .map(|source| checkout_page::provider_source_key(&source.connection_id)),
        )
        .collect::<Vec<_>>();
    let mut merge_query = params.clone().into_checkout_query(state.store.root())?;
    // HS2-27QCGC: each `group:` term also matches the ids the project's registry gives it.
    if let Some((_, expression)) = merge_query.expression.as_mut() {
        for (key, ids) in expression.group_terms_mut() {
            *ids = crate::routes::groups::filter_ids_for_checkout(state, reference, key)?;
        }
        for (input, ids) in expression.milestone_terms_mut() {
            *ids = crate::routes::milestones::search_term_ids(state, reference, input)?;
        }
    }
    let sort = merge_query.sort;
    let descending = merge_query.descending;
    let filters = checkout_page::filter_fingerprint(&merge_query, params.has_commit);
    // Validate the cursor before paying for counts.
    checkout_page::decode_cursor(
        params.cursor.as_deref(),
        &source_keys,
        sort,
        descending,
        &filters,
    )?;

    let expression_uses = |predicate| {
        merge_query
            .expression
            .as_ref()
            .is_some_and(|(_, expression)| expression.contains_term(predicate))
    };
    let needs_due =
        expression_uses(|term| matches!(term, SearchTerm::Due(_) | SearchTerm::Overdue { .. }));
    let needs_commits = params.has_commit.is_some()
        || expression_uses(|term| matches!(term, SearchTerm::HasCommit));
    let branches = merge_query
        .expression
        .as_ref()
        .map(|(_, expression)| expression.branch_terms())
        .unwrap_or_default();
    if branches.len() > 16 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "a search can name at most 16 distinct Git branches",
        ));
    }
    if needs_due || needs_commits || !branches.is_empty() {
        let branch_references = if branches.is_empty() {
            Default::default()
        } else {
            match hotsheet_ticketing::milestone_git::branch_commit_references(
                FsPath::new(&checkout.root),
                &branches,
            ) {
                Ok(references) => references,
                Err(hotsheet_ticketing::milestone_git::MilestoneGitError::NotRepository) => {
                    Default::default()
                }
                Err(error) => {
                    return Err(ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        error.to_string(),
                    ));
                }
            }
        };
        let commit_references = if needs_commits {
            match code_review::commit_references(FsPath::new(&checkout.root)) {
                Ok(references) => references,
                Err(code_review::CodeReviewError::NotRepository) => CommitReferences::default(),
                Err(error) => return Err(code_review_api_error(error)),
            }
        } else {
            CommitReferences::default()
        };
        let (milestone_dates, time_zone) = if needs_due {
            (
                crate::routes::milestones::search_due_dates(state, reference)?,
                project_time_zone(&checkout.settings()).map_err(|error| {
                    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                })?,
            )
        } else {
            (Default::default(), ProjectTimeZone::utc())
        };
        merge_query.expression_context = Some(Arc::new(CheckoutSearchContext {
            milestone_dates,
            time_zone,
            commit_references,
            branch_references,
        }));
    }

    let now = OffsetDateTime::now_utc();
    let now_text = now
        .format(&Rfc3339)
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let day_starts = checkout_page::completion_day_starts(params.summary_days.as_deref(), now)?;
    let mut counts = checkout_page::CheckoutTicketCounts::for_days(&day_starts);
    for (store_id, entry) in entries.iter().filter(|_| with_counts) {
        let summary = entry
            .index
            .lock_or_recover()
            .summary(&now_text, &day_starts)?;
        // Every clone of a Git store shares its instance id; legacy metadata has none (HS2-AP1ZCS).
        let source = entry.instance_id.as_deref().map_or_else(
            || format!("store:{store_id}"),
            |instance| format!("instance:{instance}"),
        );
        counts.add_source(source, index_summary(summary));
    }
    let mut failed_sources = vec![None; external_sources.len()];
    let mut provider_summaries = vec![None; external_sources.len()];
    for (index, source) in external_sources.iter().enumerate().filter(|_| with_counts) {
        let result = if hotsheet_extsync::is_installed_source(&source.provider) {
            state
                .read_installed_source(&checkout.id, &source.connection_id, |provider| {
                    provider.summary(&now_text, &day_starts)
                })
                .map_err(provider_transfer_error)
        } else {
            provider_for_summary(state, &source.connection_id).and_then(|provider| {
                provider
                    .summary(&now_text, &day_starts)
                    .map_err(provider_transfer_error)
            })
        };
        match result {
            Ok(summary) => provider_summaries[index] = Some(summary),
            Err(error) => {
                failed_sources[index] = Some(checkout_page::source_error(
                    &source.connection_id,
                    &error.message,
                ));
            }
        }
    }

    let compact = params.compact.unwrap_or(true);
    let fields = parse_fields(&params.fields)?;
    let keeps = |slug: &str| {
        params.has_commit.is_none_or(|want| {
            let committed = merge_query
                .expression_context
                .as_ref()
                .is_some_and(|context| context.commit_references.contains(slug));
            committed == want
        })
    };
    // One bounded batch of rows strictly after the last row a source fetched (a value
    // keyset, HS2-74H84S). Rows removed by post-filters still advance the source, and a
    // batch is one index query or one provider keyset read (HS2-BGZ0NY).
    let fetch =
        |request: checkout_page::SourceFetch<'_>| -> Result<checkout_page::SourceBatch, ApiError> {
            if request.source < entries.len() {
                let (store_id, entry) = &entries[request.source];
                let mut query = params.clone().into_checkout_query(entry.store.root())?;
                query.expression.clone_from(&merge_query.expression);
                query
                    .expression_context
                    .clone_from(&merge_query.expression_context);
                query.limit = Some(request.want);
                query.page_after = None;
                query.after_key = request.after.cloned().map(|key| AfterKey {
                    key,
                    connection_id: store_id.clone(),
                });
                let (rows, typical_phases) = entry.read_index(|index| {
                    let rows = index.query(&query)?;
                    let phases = rows
                        .iter()
                        .filter_map(hotsheet_ticketing::phase_timing::row_estimate_phase);
                    let typical = index.typical_phase_durations(phases)?;
                    Ok((rows, typical))
                })?;
                // HS2-ZR8B4N: provisional and lost claims, read once for the batch.
                let standings = hotsheet_ticketing::claim_gate::ClaimStandings::read(&entry.store);
                let exhausted = rows.len() < request.want;
                let mut batch = Vec::with_capacity(rows.len());
                for mut row in rows {
                    row.set_connection(store_id);
                    let key = MergeKey::from_row(&row);
                    if !keeps(&row.slug) {
                        batch.push(checkout_page::SourceRow {
                            key,
                            resume: None,
                            value: None,
                        });
                        continue;
                    }
                    if compact {
                        row.make_compact();
                    }
                    row.add_auto_context(&contexts);
                    hotsheet_ticketing::phase_timing::apply_phase_estimate(
                        &mut row,
                        &typical_phases,
                    );
                    standings.apply_row(&mut row);
                    let mut value = serde_json::to_value(row).map_err(|error| {
                        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                    })?;
                    // Project first: every checkout row keeps its source `store`.
                    hotsheet_ticketing::wire::project_fields(
                        std::slice::from_mut(&mut value),
                        &fields,
                    );
                    if let Some(object) = value.as_object_mut() {
                        object.insert("store".into(), store_id.clone().into());
                    }
                    batch.push(checkout_page::SourceRow {
                        key,
                        resume: None,
                        value: Some(value),
                    });
                }
                return Ok(checkout_page::SourceBatch {
                    rows: batch,
                    exhausted,
                    ..Default::default()
                });
            }
            let source_index = request.source - entries.len();
            let source = external_sources[source_index];
            // HS2-EN7JHZ: a source that failed this request is unavailable, not exhausted,
            // so the cursor resumes it from its own position on the next page.
            if failed_sources[source_index].is_some() {
                return Ok(checkout_page::SourceBatch {
                    unavailable: true,
                    ..Default::default()
                });
            }
            let mut query = params.clone().into_checkout_query(state.store.root())?;
            query.expression.clone_from(&merge_query.expression);
            query
                .expression_context
                .clone_from(&merge_query.expression_context);
            let query = hotsheet_ticketing::unbounded_query(&query);
            let page = if hotsheet_extsync::is_installed_source(&source.provider) {
                state
                    .read_installed_source(&checkout.id, &source.connection_id, |provider| {
                        if !provider.pages_by_keyset() {
                            return Err(ProviderError::Unsupported {
                                connection_id: source.connection_id.clone(),
                                capability: "checkout keyset query",
                            });
                        }
                        provider.query_after(&query, request.after, request.resume, request.want)
                    })
                    .map_err(provider_transfer_error)
            } else {
                provider_read_query_after(
                    state,
                    &source.connection_id,
                    &query,
                    request.after,
                    request.resume,
                    request.want,
                )
            };
            let page = match page {
                Ok(page) => page,
                Err(error) => {
                    failed_sources[source_index] = Some(checkout_page::source_error(
                        &source.connection_id,
                        &error.message,
                    ));
                    return Ok(checkout_page::SourceBatch {
                        unavailable: true,
                        ..Default::default()
                    });
                }
            };
            // HS2-T0ENZG: a bound connection's process claims, read once for the batch.
            let kept: Vec<&str> = page
                .items
                .iter()
                .filter(|item| keeps(&item.ticket.slug))
                .map(|item| item.ticket.native_id.as_str())
                .collect();
            let process_claims = crate::provider_process_claims::ticket_view_claims(
                state,
                FsPath::new(&checkout.root),
                &source.connection_id,
                &kept,
            );
            let mut batch = Vec::with_capacity(page.items.len());
            for item in page.items {
                let mut ticket = item.ticket;
                if let Some(display) = process_claims.get(&ticket.native_id) {
                    crate::provider_process_claims::apply_ticket_view_claim(&mut ticket, display);
                }
                let key = MergeKey::from_ticket(&ticket);
                if !keeps(&ticket.slug) {
                    batch.push(checkout_page::SourceRow {
                        key,
                        resume: item.resume,
                        value: None,
                    });
                    continue;
                }
                ticket.auto_context =
                    auto_context::resolve_fields(&ticket.category, &ticket.tags, &contexts);
                // A compact provider row is the shared compact list row, so it has a Git
                // row's keys: no notes, attachments or claim history (HS2-J4G2WA, the
                // provider-list precedent HS2-DXD7DZ). A full read keeps the whole ticket.
                let value = if compact {
                    serde_json::to_value(TicketRow::compact_from_api(&ticket))
                } else {
                    serde_json::to_value(ticket)
                };
                let mut value = value.map_err(|error| {
                    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                })?;
                hotsheet_ticketing::wire::project_fields(std::slice::from_mut(&mut value), &fields);
                if let Some(object) = value.as_object_mut() {
                    object.insert("store".into(), source.connection_id.clone().into());
                }
                batch.push(checkout_page::SourceRow {
                    key,
                    resume: item.resume,
                    value: Some(value),
                });
            }
            Ok(checkout_page::SourceBatch {
                rows: batch,
                exhausted: page.exhausted,
                ..Default::default()
            })
        };
    let page = checkout_page::merge_page(
        &source_keys,
        params.cursor.as_deref(),
        sort,
        descending,
        &filters,
        page_size,
        fetch,
    )?;
    // A provider can succeed at summary but fail while fetching its page. Its counts are
    // incomplete in that case too, so only add sources whose entire read succeeded.
    for (index, summary) in provider_summaries.into_iter().enumerate() {
        if failed_sources[index].is_none()
            && let Some(summary) = summary
        {
            counts.add_source(
                format!("connection:{}", external_sources[index].connection_id),
                summary,
            );
        }
    }
    Ok((
        page.items,
        page.next_cursor,
        counts,
        failed_sources.into_iter().flatten().collect(),
        page.truncated,
    ))
}

#[derive(Serialize)]
pub(crate) struct CheckoutCorruptTicket {
    store: String,
    store_path: String,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slug: Option<String>,
    error: String,
    error_code: &'static str,
}

/// `GET /checkouts/{reference}/corrupt-tickets` — every unparseable ticket file across the
/// checkout's hosted git sources.
///
/// Each hosted store keeps a stat-validated [`hotsheet_ticketing::CorruptTicketCache`]
/// (HS2-KYSBT2): a request lists and `stat`s the ticket tree and re-parses only files
/// whose fingerprint changed, so the answer always matches the disk without a full parse
/// on every project activation. The cache is prewarmed when a store is hosted. The walk
/// still runs on the blocking pool so a cold cache or a slow disk never occupies an async
/// request thread (HS2-QV8B7R). It is not shared with the `/health` single-flight scan:
/// that scan covers only the primary store and may answer from a stale listing, whereas
/// the ticket list filters rows by this response and needs the current state of every
/// linked source.
pub(crate) async fn list_checkout_corrupt_tickets(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> Result<Json<Vec<CheckoutCorruptTicket>>, ApiError> {
    let result = tokio::task::spawn_blocking(move || {
        let mut result = Vec::new();
        for (store_id, entry) in checkout_entries(&state, &reference)? {
            let store_path = entry.store.root().display().to_string();
            let listed = entry
                .corrupt
                .lock_or_recover()
                .corrupt_tickets(&entry.store)?;
            for corrupt in listed {
                result.push(CheckoutCorruptTicket {
                    store: store_id.clone(),
                    store_path: store_path.clone(),
                    path: corrupt.path.display().to_string(),
                    id: corrupt.id.map(|id| id.to_string()),
                    slug: corrupt.slug,
                    error: corrupt.error,
                    error_code: corrupt.error_code,
                });
            }
        }
        Ok::<_, ApiError>(result)
    })
    .await
    .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??;
    Ok(Json(result))
}

/// Fill a newly hosted store's corrupt-ticket cache in the background, so the first
/// project activation's `corrupt-tickets` request finds it warm (or coalesces onto the
/// scan in progress under the cache lock) instead of starting a full parse (HS2-KYSBT2).
pub(crate) fn prewarm_corrupt_tickets(entry: StoreEntry) {
    // A failed spawn only skips the warm-up.
    let _ = std::thread::Builder::new()
        .name("hs-corrupt-prewarm".into())
        .spawn(move || {
            let mut cache = entry.corrupt.lock_or_recover();
            // Warm-up only: a scan failure is reported by the next on-demand read.
            let _ = cache.corrupt_tickets(&entry.store);
        });
}

#[derive(Deserialize)]
pub(crate) struct CorruptTicketRepairReq {
    path: String,
}

/// Create (or return) an Up Next work item that directs an AI worker to repair one
/// currently-corrupt git ticket. The corrupt file itself is never modified by this API.
pub(crate) async fn create_corrupt_ticket_repair(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(req): Json<CorruptTicketRepairReq>,
) -> Result<Response, ApiError> {
    // HS2-CTX7A5: the full store parse runs on the blocking pool, as the corrupt-ticket
    // list does, never on an async request thread.
    tokio::task::spawn_blocking(move || repair_corrupt_ticket(&state, &reference, &req))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
}

fn repair_corrupt_ticket(
    state: &AppState,
    reference: &str,
    req: &CorruptTicketRepairReq,
) -> Result<Response, ApiError> {
    let (_, settings) = checkout_settings(state, reference)?;
    for (_, entry) in checkout_entries(state, reference)? {
        let outcome = file_repair_ticket(&entry.store, &req.path, now(), None, |ticket| {
            state.changed_in(&entry, "created", ticket);
        })?;
        let (status, ticket) = match outcome {
            RepairTicketOutcome::NotCorrupt => continue,
            RepairTicketOutcome::UpgradeRequired => {
                return Err(ApiError::new(StatusCode::CONFLICT, NEWER_FORMAT_MESSAGE));
            }
            RepairTicketOutcome::Existing(ticket) => (
                StatusCode::OK,
                api_ticket_with_settings(&entry, &ticket, &settings)?,
            ),
            RepairTicketOutcome::Created(ticket) => (
                StatusCode::CREATED,
                contextualize_api_ticket(api_ticket(&entry, &ticket)?, &settings)?,
            ),
        };
        return Ok((status, Json(ticket)).into_response());
    }
    Err(ApiError::new(
        StatusCode::NOT_FOUND,
        "The corrupt ticket is no longer present in this checkout.",
    ))
}

/// Run the headless `hotsheet-cli doctor --repair-attachment-names` workflow
/// (HS2-Z8X4XP) on the Git ticket store holding one corrupt ticket whose only damage is
/// an unsafe attachment filename (HS2-39CT3J). The repair is transactional and
/// idempotent and touches only tickets that fail for that reason, so naming one ticket
/// repairs every such ticket in its store.
pub(crate) async fn repair_corrupt_ticket_attachment_names(
    State(state): State<AppState>,
    Path(reference): Path<String>,
    Json(req): Json<CorruptTicketRepairReq>,
) -> Result<Json<AttachmentNameRepairSummary>, ApiError> {
    tokio::task::spawn_blocking(move || repair_attachment_names(&state, &reference, &req))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
        .map(Json)
}

fn repair_attachment_names(
    state: &AppState,
    reference: &str,
    req: &CorruptTicketRepairReq,
) -> Result<AttachmentNameRepairSummary, ApiError> {
    for (_, entry) in checkout_entries(state, reference)? {
        let report = match entry
            .store
            .repair_corrupt_attachment_names(FsPath::new(&req.path), now())?
        {
            CorruptAttachmentNameRepair::NotHere => continue,
            CorruptAttachmentNameRepair::OtherDamage => {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "This ticket is not damaged by an unsafe attachment filename; use its other recovery.",
                ));
            }
            CorruptAttachmentNameRepair::Repaired(report) => report,
        };
        // Each rewritten file is a normal ticket again; announce it like any update.
        for ticket in &report.repaired {
            if let Ok(updated) = entry.store.read_ticket(&ticket.id) {
                state.changed_in(&entry, "updated", &updated);
            }
        }
        return Ok(AttachmentNameRepairSummary::from(&report));
    }
    Err(ApiError::new(
        StatusCode::NOT_FOUND,
        "The corrupt ticket is no longer present in this checkout.",
    ))
}

#[cfg(test)]
mod checkout_pagination_tests {
    use super::ListParams;
    use hotsheet_ticketing::checkout_page::filter_fingerprint;

    fn fingerprint(query: &str) -> String {
        let params: ListParams = serde_urlencoded_params(query);
        let has_commit = params.has_commit;
        let query = params.into_query(std::path::Path::new(".")).unwrap();
        filter_fingerprint(&query, has_commit)
    }

    fn serde_urlencoded_params(query: &str) -> ListParams {
        let uri: axum::http::Uri = format!("/?{query}").parse().unwrap();
        axum::extract::Query::<ListParams>::try_from_uri(&uri)
            .unwrap()
            .0
    }

    #[test]
    fn filter_fingerprint_ignores_order_and_paging_but_binds_every_filter() {
        let base = fingerprint("tags=a,b&status=started&text=x");
        assert_eq!(base, fingerprint("text=x&tags=b,a,a&status=started"));
        assert_eq!(
            base,
            fingerprint(
                "tags=a,b&status=started&text=x&sort=title&direction=descending&limit=3&page_size=9&cursor=v1.00"
            ),
            "ordering is bound separately; paging parameters are not filters"
        );
        assert_eq!(fingerprint(""), fingerprint("tags=&attachment="));
        // HS2-VGPV7R: `is:` states are a set, so their order does not change the filter.
        assert_eq!(
            fingerprint("tags=a,b&status=started&text=x&is=open,needs-review"),
            fingerprint("tags=a,b&status=started&text=x&is=needs-review,open,open")
        );
        for changed in [
            "tags=a,b&status=started&text=x&is=needs-review",
            "tags=a,b&status=started&text=x&is=backlog",
            "tags=a&status=started&text=x",
            "tags=a,b&status=completed&text=x",
            "tags=a,b&status=started&text=y",
            "tags=a,b&status=started&text=x&up_next=true",
            "tags=a,b&status=started&text=x&has_commit=true",
            "tags=a,b&status=started&text=x&has_commit=false",
            "tags=a,b&status=started&text=x&updated_after=2026-01-01",
            "tags=a,b&status=started&text=x&collection=queue",
            "tags=a,b&status=started&text=x&ai_created=true",
        ] {
            assert_ne!(base, fingerprint(changed), "{changed}");
        }
    }
}
