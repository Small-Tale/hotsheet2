//! Explicit OpenAI Admin billing GETs (HS2-GBRC9J). The caller selects a machine
//! binding and supplies its authorized key for this read. This module holds no
//! credential or response cache and never participates in inference requests.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hotsheet_sync::secret::SecretString;
use serde::Serialize;
use ureq::http::HeaderValue;

mod wire;

const ORIGIN: &str = "https://api.openai.com";
const MAX_RANGE_SECONDS: u64 = 31 * 24 * 60 * 60;
const MAX_PAGES: usize = 4;
const MAX_BUCKETS: usize = 32;
const MAX_BODY: u64 = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);

pub struct BillingQuery {
    binding: String,
    project_id: Option<String>,
    start_time: u64,
    end_time: u64,
}

impl BillingQuery {
    pub fn new(
        binding: String,
        project_id: Option<String>,
        start_time: u64,
        end_time: u64,
    ) -> Result<Self, QueryError> {
        if !opaque_label(&binding, 64) {
            return Err(QueryError::Binding);
        }
        if project_id
            .as_deref()
            .is_some_and(|id| !id.starts_with("proj_") || id.len() <= 5 || !opaque_label(id, 128))
        {
            return Err(QueryError::Project);
        }
        if end_time <= start_time || end_time - start_time > MAX_RANGE_SECONDS {
            return Err(QueryError::Range);
        }
        Ok(Self {
            binding,
            project_id,
            start_time,
            end_time,
        })
    }

    fn scope(&self) -> BillingScope {
        if self.project_id.is_some() {
            BillingScope::Project
        } else {
            BillingScope::Organization
        }
    }
}

pub(crate) fn opaque_label(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error("use an opaque billing binding of 1 to 64 letters, digits, hyphens or underscores")]
    Binding,
    #[error("provide a valid OpenAI project ID")]
    Project,
    #[error("billing time range must be positive and at most 31 days")]
    Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingScope {
    Organization,
    Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingReason {
    InvalidCredential,
    AccessDenied,
    NotFound,
    RateLimited,
    ProviderUnavailable,
    RequestRejected,
    InvalidResponse,
    PageLimit,
    ThroughputUnobserved,
    PrepaidBalanceUnsupported,
    /// Anthropic: the provider expired the pagination cursor (HTTP 410, HS2-1JGQBW).
    CursorExpired,
    /// Anthropic: no data export covers the requested range yet (HS2-1JGQBW).
    NotRefreshed,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BillingReading<T> {
    Available { value: T },
    Unavailable { reason: BillingReason },
    Unsupported { reason: BillingReason },
}

impl<T> From<Result<T, BillingReason>> for BillingReading<T> {
    fn from(result: Result<T, BillingReason>) -> Self {
        match result {
            Ok(value) => Self::Available { value },
            Err(reason) => Self::Unavailable { reason },
        }
    }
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
    pub completions_usage: BillingReading<Vec<BillingBucket<CompletionUsage>>>,
    pub costs: BillingReading<Vec<BillingBucket<Option<CostAmount>>>>,
    pub spend_limit: BillingReading<SpendLimit>,
    pub throughput: BillingReading<()>,
    pub prepaid_balance: BillingReading<()>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct BillingBucket<T> {
    pub start_time: u64,
    pub end_time: u64,
    pub results: Vec<T>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct CompletionUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub input_cached_tokens: Option<u64>,
    pub requests: u64,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct CostAmount {
    /// Cost API amount in the reported currency, preserving the JSON decimal exactly.
    pub amount: String,
    pub currency: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SpendLimit {
    pub amount_cents: u64,
    pub currency: String,
    pub enforcement: Enforcement,
    pub interval: &'static str,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Enforcement {
    Enforcing,
    Inactive,
    Unknown,
}

/// Make a bounded read with a previously configured OpenAI Admin key. Only
/// sanitized results survive the transport. The generic provider snapshot does
/// not call this operation.
pub fn collect(query: &BillingQuery, key: &SecretString) -> BillingSnapshot {
    let authorization = authorization(key);
    let agent = hotsheet_http::build(
        hotsheet_http::config()
            .max_redirects(0)
            .timeout_global(Some(REQUEST_TIMEOUT)),
    );
    collect_with(
        query,
        || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
                .unwrap_or_default()
        },
        |request| {
            let authorization = authorization
                .as_ref()
                .ok_or(BillingReason::InvalidCredential)?;
            get(&agent, authorization, request)
        },
    )
}

fn authorization(key: &SecretString) -> Option<HeaderValue> {
    let value = key.expose();
    if value.is_empty() || value.len() > 4096 || !value.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return None;
    }
    let mut header = HeaderValue::from_str(&format!("Bearer {value}")).ok()?;
    header.set_sensitive(true);
    Some(header)
}

fn get(
    agent: &ureq::Agent,
    authorization: &HeaderValue,
    request: ReadRequest,
) -> Result<Vec<u8>, BillingReason> {
    let url = request_url(&request)?;
    let mut response = agent
        .get(url.as_str())
        .header("authorization", authorization.clone())
        .header("accept", "application/json")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(status) => http_reason(status),
            _ => BillingReason::ProviderUnavailable,
        })?;
    if !response.status().is_success() {
        return Err(http_reason(response.status().as_u16()));
    }
    response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|_| BillingReason::InvalidResponse)
}

fn request_url(request: &ReadRequest) -> Result<url::Url, BillingReason> {
    let mut url = url::Url::parse(&format!("{ORIGIN}{}", request.path))
        .map_err(|_| BillingReason::RequestRejected)?;
    if !request.query.is_empty() {
        url.query_pairs_mut().extend_pairs(&request.query);
    }
    Ok(url)
}

pub(crate) fn http_reason(status: u16) -> BillingReason {
    match status {
        401 => BillingReason::InvalidCredential,
        403 => BillingReason::AccessDenied,
        404 => BillingReason::NotFound,
        429 => BillingReason::RateLimited,
        500..=599 => BillingReason::ProviderUnavailable,
        _ => BillingReason::RequestRejected,
    }
}

struct ReadRequest {
    path: String,
    query: Vec<(&'static str, String)>,
}

fn read_report<T>(
    query: &BillingQuery,
    path: &str,
    read: &mut impl FnMut(ReadRequest) -> Result<Vec<u8>, BillingReason>,
    parse: impl Fn(&[u8], &BillingQuery) -> Result<wire::ReportPage<T>, BillingReason>,
) -> Result<Vec<BillingBucket<T>>, BillingReason> {
    let mut cursor = None;
    let mut seen = BTreeSet::new();
    let mut buckets = Vec::<BillingBucket<T>>::new();
    for _ in 0..MAX_PAGES {
        let mut parameters = vec![
            ("start_time", query.start_time.to_string()),
            ("end_time", query.end_time.to_string()),
            ("bucket_width", "1d".to_owned()),
            ("limit", "31".to_owned()),
        ];
        if let Some(project) = &query.project_id {
            parameters.push(("project_ids[]", project.clone()));
            parameters.push(("group_by[]", "project_id".to_owned()));
        }
        if let Some(cursor) = cursor.take() {
            parameters.push(("page", cursor));
        }
        let response = read(ReadRequest {
            path: path.to_owned(),
            query: parameters,
        })?;
        let page = parse(&response, query)?;
        for bucket in page.buckets {
            if buckets.len() >= MAX_BUCKETS
                || buckets
                    .last()
                    .is_some_and(|previous| previous.end_time > bucket.start_time)
            {
                return Err(BillingReason::InvalidResponse);
            }
            buckets.push(bucket);
        }
        let Some(next_page) = page.next_page else {
            return Ok(buckets);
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
    let completions_usage = read_report(
        query,
        "/v1/organization/usage/completions",
        &mut read,
        wire::usage,
    );
    let costs = read_report(query, "/v1/organization/costs", &mut read, wire::costs);
    let spend_path = query.project_id.as_deref().map_or_else(
        || "/v1/organization/spend_limit".to_owned(),
        |project| format!("/v1/organization/projects/{project}/spend_limit"),
    );
    let spend_limit = read(ReadRequest {
        path: spend_path,
        query: Vec::new(),
    })
    .and_then(|body| wire::spend_limit(&body, query));
    BillingSnapshot {
        provider: "openai",
        mode: "api_key",
        binding: query.binding.clone(),
        scope: query.scope(),
        observed_at_ms: now_ms(),
        start_time: query.start_time,
        end_time: query.end_time,
        completions_usage: completions_usage.into(),
        costs: costs.into(),
        spend_limit: spend_limit.into(),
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
