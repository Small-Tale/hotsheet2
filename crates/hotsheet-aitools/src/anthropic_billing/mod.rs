//! Explicit Anthropic Admin billing GETs (HS2-1JGQBW). The caller selects a local
//! binding and supplies an authorized Admin key for this read only. Like the OpenAI
//! read (HS2-GBRC9J), this module keeps no credential or response cache and never
//! takes part in inference requests.
//!
//! Usage and cost come from the beta Usage and Cost Analytics API, filtered to the
//! documented API products. Spend limits come from the separate early-access List
//! Spend Limits API, so a refused preview leaves usage and cost intact.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hotsheet_sync::secret::SecretString;
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use ureq::http::HeaderValue;

use crate::openai_billing::{BillingReading, BillingReason, http_reason, opaque_label};

mod wire;

const ORIGIN: &str = "https://api.anthropic.com";
/// Pinned `anthropic-version` sent with every billing read.
const API_VERSION: &str = "2026-10-21";
const ANALYTICS_BETA: &str = "analytics-usage-cost-2026-08-24";
const SPEND_LIMITS_BETA: &str = "spend-limit-reads-2026-09-26";
const DAY: u64 = 24 * 60 * 60;
const MAX_DAYS: u64 = 31;
/// The analytics API serves nothing before 2026-01-01T00:00:00Z.
const EARLIEST_START: u64 = 1_767_225_600;
const LOOKBACK_DAYS: u64 = 365;
/// Only these products are Claude API traffic; consumer and Claude Code use stay out.
const API_PRODUCTS: [&str; 3] = ["messages_api", "message_batches_api", "managed_agents_api"];
const MAX_PAGES: usize = 4;
const PAGE_ROWS: usize = 100;
const MAX_ROWS: usize = 128;
const MAX_SPEND_LIMITS: usize = 64;
const MAX_BODY: u64 = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);

pub struct BillingQuery {
    binding: String,
    workspace_id: Option<String>,
    start_time: u64,
    end_time: u64,
}

impl BillingQuery {
    /// `now` (Unix seconds) bounds the documented 365-day lookback and the end of range.
    pub fn new(
        binding: String,
        workspace_id: Option<String>,
        start_time: u64,
        end_time: u64,
        now: u64,
    ) -> Result<Self, QueryError> {
        if !opaque_label(&binding, 64) {
            return Err(QueryError::Binding);
        }
        if workspace_id
            .as_deref()
            .is_some_and(|id| !id.starts_with("wrkspc_") || id.len() <= 7 || !opaque_label(id, 128))
        {
            return Err(QueryError::Workspace);
        }
        let latest_end = now.div_ceil(DAY) * DAY;
        if !start_time.is_multiple_of(DAY)
            || !end_time.is_multiple_of(DAY)
            || end_time <= start_time
            || end_time - start_time > MAX_DAYS * DAY
            || start_time < EARLIEST_START
            || start_time < now.saturating_sub(LOOKBACK_DAYS * DAY)
            || end_time > latest_end
        {
            return Err(QueryError::Range);
        }
        Ok(Self {
            binding,
            workspace_id,
            start_time,
            end_time,
        })
    }

    fn scope(&self) -> BillingScope {
        if self.workspace_id.is_some() {
            BillingScope::Workspace
        } else {
            BillingScope::Organization
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("use an opaque billing binding of 1 to 64 letters, digits, hyphens or underscores")]
    Binding,
    #[error("provide a valid Claude Console workspace ID")]
    Workspace,
    #[error(
        "Anthropic billing ranges use whole UTC days, span at most 31 days, start on or after \
         2026-01-01 and within the last 365 days, and end no later than today"
    )]
    Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingScope {
    Organization,
    Workspace,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct BillingSnapshot {
    pub provider: &'static str,
    pub mode: &'static str,
    pub binding: String,
    pub scope: BillingScope,
    pub observed_at_ms: u64,
    pub start_time: u64,
    pub end_time: u64,
    pub usage: BillingReading<Report<ApiUsage>>,
    pub costs: BillingReading<Report<ApiCost>>,
    pub spend_limits: BillingReading<Vec<SpendCap>>,
    pub throughput: BillingReading<()>,
    pub prepaid_balance: BillingReading<()>,
}

/// One analytics report. Days without usage have no row, so a missing day proves
/// zero only when it ends at or before `data_refreshed_at`.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Report<T> {
    /// Unix seconds of the provider's data export watermark.
    pub data_refreshed_at: u64,
    pub rows: Vec<DailyRow<T>>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct DailyRow<T> {
    pub start_time: u64,
    pub end_time: u64,
    pub product: &'static str,
    /// The day ends at or before the watermark; later days are missing or partial.
    pub refreshed: bool,
    #[serde(flatten)]
    pub value: T,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ApiUsage {
    pub uncached_input_tokens: u64,
    pub cache_creation_1h_input_tokens: u64,
    pub cache_creation_5m_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub requests: Option<u64>,
    pub web_search_requests: Option<u64>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ApiCost {
    /// Post-discount, pre-credit amount in the currency's minor unit, exact decimal text.
    pub amount_minor: String,
    /// List-price amount in the currency's minor unit, exact decimal text.
    pub list_amount_minor: String,
    pub currency: String,
    pub requests: Option<u64>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SpendCap {
    pub scope: CapScope,
    /// Integer minor units of `currency`; `None` means no numeric cap at this scope.
    pub amount_minor: Option<String>,
    pub currency: String,
    pub period: &'static str,
    /// `false` only when extra usage is switched off for the organization.
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapScope {
    /// The organization's configured cap.
    Organization,
    /// The read-only cap Anthropic sets from the organization's usage tier.
    UsageTier,
    Workspace,
}

/// Make a bounded read with a previously registered Anthropic Admin key. Only
/// sanitized results survive the transport.
pub fn collect(query: &BillingQuery, key: &SecretString) -> BillingSnapshot {
    let api_key = api_key(key);
    let agent = hotsheet_http::build(
        hotsheet_http::config()
            .max_redirects(0)
            .timeout_global(Some(REQUEST_TIMEOUT)),
    );
    collect_with(query, now_ms, |request| {
        let api_key = api_key.as_ref().ok_or(BillingReason::InvalidCredential)?;
        get(&agent, api_key, &request)
    })
}

/// Unix seconds now, for [`BillingQuery::new`].
pub fn now_seconds() -> u64 {
    now_ms() / 1000
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default()
}

fn api_key(key: &SecretString) -> Option<HeaderValue> {
    let value = key.expose();
    if value.is_empty() || value.len() > 4096 || !value.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return None;
    }
    let mut header = HeaderValue::from_str(value).ok()?;
    header.set_sensitive(true);
    Some(header)
}

fn get(
    agent: &ureq::Agent,
    api_key: &HeaderValue,
    request: &ReadRequest,
) -> Result<Vec<u8>, BillingReason> {
    let url = request_url(request)?;
    let mut response = agent
        .get(url.as_str())
        .header("x-api-key", api_key.clone())
        .header("anthropic-version", API_VERSION)
        .header("anthropic-beta", request.beta)
        .header("accept", "application/json")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(status) => status_reason(status),
            _ => BillingReason::ProviderUnavailable,
        })?;
    if !response.status().is_success() {
        return Err(status_reason(response.status().as_u16()));
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|_| BillingReason::InvalidResponse)
}

fn status_reason(status: u16) -> BillingReason {
    if status == 410 {
        BillingReason::CursorExpired
    } else {
        http_reason(status)
    }
}

fn request_url(request: &ReadRequest) -> Result<url::Url, BillingReason> {
    let mut url = url::Url::parse(&format!("{ORIGIN}{}", request.path))
        .map_err(|_| BillingReason::RequestRejected)?;
    if !request.query.is_empty() {
        url.query_pairs_mut().extend_pairs(&request.query);
    }
    Ok(url)
}

struct ReadRequest {
    path: &'static str,
    beta: &'static str,
    query: Vec<(&'static str, String)>,
}

fn rfc3339(seconds: u64) -> Result<String, BillingReason> {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
        .and_then(|moment| moment.format(&Rfc3339).ok())
        .ok_or(BillingReason::RequestRejected)
}

fn analytics_parameters(
    query: &BillingQuery,
) -> Result<Vec<(&'static str, String)>, BillingReason> {
    let mut parameters = vec![
        ("starting_at", rfc3339(query.start_time)?),
        ("ending_at", rfc3339(query.end_time)?),
        ("time_bucket_width", "1d".to_owned()),
        ("group_by[]", "product".to_owned()),
    ];
    for product in API_PRODUCTS {
        parameters.push(("products[]", product.to_owned()));
    }
    if let Some(workspace) = &query.workspace_id {
        parameters.push(("group_by[]", "workspace_id".to_owned()));
        parameters.push(("workspace_ids[]", workspace.clone()));
    }
    parameters.extend([
        ("order_by", "time".to_owned()),
        ("order", "asc".to_owned()),
        ("limit", PAGE_ROWS.to_string()),
    ]);
    Ok(parameters)
}

/// Read every page of one analytics report. An expired cursor restarts the series
/// once from the first page, as the provider directs; partial series are discarded.
fn read_report<T>(
    query: &BillingQuery,
    path: &'static str,
    read: &mut impl FnMut(ReadRequest) -> Result<Vec<u8>, BillingReason>,
    parse: impl Fn(&[u8], &BillingQuery) -> Result<wire::ReportPage<T>, BillingReason>,
) -> Result<Report<T>, BillingReason> {
    match read_series(query, path, read, &parse) {
        Err(BillingReason::CursorExpired) => read_series(query, path, read, &parse),
        result => result,
    }
}

fn read_series<T>(
    query: &BillingQuery,
    path: &'static str,
    read: &mut impl FnMut(ReadRequest) -> Result<Vec<u8>, BillingReason>,
    parse: &impl Fn(&[u8], &BillingQuery) -> Result<wire::ReportPage<T>, BillingReason>,
) -> Result<Report<T>, BillingReason> {
    let base = analytics_parameters(query)?;
    let mut cursor: Option<String> = None;
    let mut seen_cursors = BTreeSet::new();
    let mut seen_rows = BTreeSet::new();
    let mut watermark: Option<Option<u64>> = None;
    let mut rows = Vec::<DailyRow<T>>::new();
    for _ in 0..MAX_PAGES {
        let mut parameters = base.clone();
        if let Some(cursor) = cursor.take() {
            parameters.push(("page", cursor));
        }
        let page = parse(
            &read(ReadRequest {
                path,
                beta: ANALYTICS_BETA,
                query: parameters,
            })?,
            query,
        )?;
        // Every page of one series must come from the same export.
        if *watermark.get_or_insert(page.refreshed_at) != page.refreshed_at {
            return Err(BillingReason::InvalidResponse);
        }
        for row in page.rows {
            let previous_start = rows.last().map_or(0, |previous| previous.start_time);
            if rows.len() >= MAX_ROWS
                || row.start_time < previous_start
                || !seen_rows.insert((row.start_time, row.product))
            {
                return Err(BillingReason::InvalidResponse);
            }
            rows.push(row);
        }
        let Some(next_page) = page.next_page else {
            let Some(data_refreshed_at) = watermark.flatten() else {
                return Err(if rows.is_empty() {
                    BillingReason::NotRefreshed
                } else {
                    BillingReason::InvalidResponse
                });
            };
            for row in &mut rows {
                row.refreshed = row.end_time <= data_refreshed_at;
            }
            return Ok(Report {
                data_refreshed_at,
                rows,
            });
        };
        if !seen_cursors.insert(next_page.clone()) {
            return Err(BillingReason::InvalidResponse);
        }
        cursor = Some(next_page);
    }
    Err(BillingReason::PageLimit)
}

fn read_spend_limits(
    query: &BillingQuery,
    read: &mut impl FnMut(ReadRequest) -> Result<Vec<u8>, BillingReason>,
) -> Result<Vec<SpendCap>, BillingReason> {
    let mut cursor: Option<String> = None;
    let mut seen = BTreeSet::new();
    let mut caps = Vec::new();
    for _ in 0..MAX_PAGES {
        let mut parameters = vec![("limit", PAGE_ROWS.to_string())];
        if let Some(workspace) = &query.workspace_id {
            parameters.push(("workspace_id", workspace.clone()));
        }
        if let Some(cursor) = cursor.take() {
            parameters.push(("page", cursor));
        }
        let page = wire::spend_limits(
            &read(ReadRequest {
                path: "/v1/organizations/spend_limits",
                beta: SPEND_LIMITS_BETA,
                query: parameters,
            })?,
            query,
        )?;
        caps.extend(page.caps);
        if caps.len() > MAX_SPEND_LIMITS {
            return Err(BillingReason::InvalidResponse);
        }
        let Some(next_page) = page.next_page else {
            return Ok(caps);
        };
        if !seen.insert(next_page.clone()) {
            return Err(BillingReason::InvalidResponse);
        }
        cursor = Some(next_page);
    }
    Err(BillingReason::PageLimit)
}

fn collect_with(
    query: &BillingQuery,
    now_ms: impl FnOnce() -> u64,
    mut read: impl FnMut(ReadRequest) -> Result<Vec<u8>, BillingReason>,
) -> BillingSnapshot {
    let usage = read_report(
        query,
        "/v1/organizations/analytics/usage",
        &mut read,
        wire::usage,
    );
    let costs = read_report(
        query,
        "/v1/organizations/analytics/cost",
        &mut read,
        wire::costs,
    );
    let spend_limits = read_spend_limits(query, &mut read);
    BillingSnapshot {
        provider: "anthropic",
        mode: "api_key",
        binding: query.binding.clone(),
        scope: query.scope(),
        observed_at_ms: now_ms(),
        start_time: query.start_time,
        end_time: query.end_time,
        usage: usage.into(),
        costs: costs.into(),
        spend_limits: spend_limits.into(),
        throughput: BillingReading::Unavailable {
            reason: BillingReason::ThroughputUnobserved,
        },
        prepaid_balance: BillingReading::Unsupported {
            reason: BillingReason::PrepaidBalanceUnsupported,
        },
    }
}

#[cfg(test)]
mod tests;
