//! The minimal wire fields used by the Anthropic billing collector. Only `product`
//! and `workspace_id` are read from a row's group; actor, key and other provider
//! identifiers are never deserialized.

use serde::{Deserialize, de::DeserializeOwned};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{
    API_PRODUCTS, ApiCost, ApiUsage, BillingQuery, BillingReason, CapScope, DAY, DailyRow, SpendCap,
};

const MAX_CURSOR: usize = 1024;
const MAX_DECIMAL: usize = 64;

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<Row<T>>,
    data_refreshed_at: Option<String>,
    has_more: bool,
    next_page: Option<String>,
}

#[derive(Deserialize)]
struct Row<T> {
    starting_at: String,
    ending_at: String,
    group: Group,
    #[serde(alias = "usage", alias = "cost")]
    metrics: T,
}

#[derive(Deserialize)]
struct Group {
    product: Option<String>,
    workspace_id: Option<String>,
}

#[derive(Deserialize)]
struct Usage {
    uncached_input_tokens: u64,
    cache_creation: CacheCreation,
    cache_read_input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
    requests: Option<u64>,
    server_tool_use: Option<ServerToolUse>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default)]
    ephemeral_1h_input_tokens: u64,
    #[serde(default)]
    ephemeral_5m_input_tokens: u64,
}

#[derive(Deserialize)]
struct ServerToolUse {
    web_search_requests: u64,
}

#[derive(Deserialize)]
struct Cost {
    amount: String,
    list_amount: String,
    currency: String,
    requests: Option<u64>,
}

#[derive(Deserialize)]
struct SpendPage {
    data: Vec<WireSpendLimit>,
    next_page: Option<String>,
}

#[derive(Deserialize)]
struct WireSpendLimit {
    #[serde(rename = "type")]
    object: String,
    amount: Option<String>,
    currency: String,
    period: String,
    is_enabled: bool,
    scope: Scope,
}

#[derive(Deserialize)]
struct Scope {
    #[serde(rename = "type")]
    kind: String,
    workspace_id: Option<String>,
}

pub(super) struct ReportPage<T> {
    pub refreshed_at: Option<u64>,
    pub rows: Vec<DailyRow<T>>,
    pub next_page: Option<String>,
}

pub(super) struct SpendLimitPage {
    pub caps: Vec<SpendCap>,
    pub next_page: Option<String>,
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, BillingReason> {
    serde_json::from_slice(bytes).map_err(|_| BillingReason::InvalidResponse)
}

fn timestamp(value: &str) -> Result<u64, BillingReason> {
    OffsetDateTime::parse(value, &Rfc3339)
        .ok()
        .and_then(|moment| u64::try_from(moment.unix_timestamp()).ok())
        .ok_or(BillingReason::InvalidResponse)
}

fn cursor(value: Option<String>) -> Result<Option<String>, BillingReason> {
    value
        .map(|cursor| {
            if cursor.is_empty()
                || cursor.len() > MAX_CURSOR
                || !cursor.bytes().all(|byte| byte.is_ascii_graphic())
            {
                Err(BillingReason::InvalidResponse)
            } else {
                Ok(cursor)
            }
        })
        .transpose()
}

fn report<W: DeserializeOwned, T>(
    bytes: &[u8],
    query: &BillingQuery,
    metrics: impl Fn(W) -> Result<T, BillingReason>,
) -> Result<ReportPage<T>, BillingReason> {
    let page: Page<W> = parse(bytes)?;
    let next_page = cursor(page.next_page)?;
    if page.has_more != next_page.is_some() {
        return Err(BillingReason::InvalidResponse);
    }
    let refreshed_at = page
        .data_refreshed_at
        .as_deref()
        .map(timestamp)
        .transpose()?;
    let rows = page
        .data
        .into_iter()
        .map(|row| {
            let start_time = timestamp(&row.starting_at)?;
            let end_time = timestamp(&row.ending_at)?;
            let product = row
                .group
                .product
                .as_deref()
                .and_then(|product| API_PRODUCTS.iter().find(|known| **known == product))
                .copied();
            if start_time % DAY != 0
                || end_time != start_time + DAY
                || start_time < query.start_time
                || end_time > query.end_time
                || row.group.workspace_id != query.workspace_id
            {
                return Err(BillingReason::InvalidResponse);
            }
            Ok(DailyRow {
                start_time,
                end_time,
                product: product.ok_or(BillingReason::InvalidResponse)?.to_owned(),
                refreshed: false,
                value: metrics(row.metrics)?,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(ReportPage {
        refreshed_at,
        rows,
        next_page,
    })
}

pub(super) fn usage(
    bytes: &[u8],
    query: &BillingQuery,
) -> Result<ReportPage<ApiUsage>, BillingReason> {
    report(bytes, query, |usage: Usage| {
        Ok(ApiUsage {
            uncached_input_tokens: usage.uncached_input_tokens,
            cache_creation_1h_input_tokens: usage.cache_creation.ephemeral_1h_input_tokens,
            cache_creation_5m_input_tokens: usage.cache_creation.ephemeral_5m_input_tokens,
            cache_read_input_tokens: usage.cache_read_input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
            requests: usage.requests,
            web_search_requests: usage.server_tool_use.map(|tools| tools.web_search_requests),
        })
    })
}

pub(super) fn costs(
    bytes: &[u8],
    query: &BillingQuery,
) -> Result<ReportPage<ApiCost>, BillingReason> {
    report(bytes, query, |cost: Cost| {
        if !decimal(&cost.amount) || !decimal(&cost.list_amount) || !valid_currency(&cost.currency)
        {
            return Err(BillingReason::InvalidResponse);
        }
        Ok(ApiCost {
            amount_minor: cost.amount,
            list_amount_minor: cost.list_amount,
            currency: cost.currency,
            requests: cost.requests,
        })
    })
}

/// Keep the caps the selected scope owns. A workspace read accepts only its own
/// workspace's cap; an organization read keeps its configured and usage-tier caps
/// and leaves member, group, seat and workspace caps out.
pub(super) fn spend_limits(
    bytes: &[u8],
    query: &BillingQuery,
) -> Result<SpendLimitPage, BillingReason> {
    let page: SpendPage = parse(bytes)?;
    let next_page = cursor(page.next_page)?;
    let mut caps = Vec::new();
    for limit in page.data {
        if limit.object != "spend_limit" {
            return Err(BillingReason::InvalidResponse);
        }
        let scope = match (limit.scope.kind.as_str(), &query.workspace_id) {
            ("workspace", Some(workspace)) => {
                if limit.scope.workspace_id.as_ref() != Some(workspace) {
                    return Err(BillingReason::InvalidResponse);
                }
                CapScope::Workspace
            }
            ("organization", None) => CapScope::Organization,
            ("usage_tier", None) => CapScope::UsageTier,
            (
                "organization"
                | "usage_tier"
                | "workspace"
                | "user"
                | "seat_tier"
                | "rbac_group"
                | "organization_service",
                _,
            ) => continue,
            _ => return Err(BillingReason::InvalidResponse),
        };
        let period = match limit.period.as_str() {
            "daily" => "daily",
            "weekly" => "weekly",
            "monthly" => "monthly",
            _ => return Err(BillingReason::InvalidResponse),
        };
        if !valid_currency(&limit.currency)
            || limit
                .amount
                .as_deref()
                .is_some_and(|amount| !minor_integer(amount))
        {
            return Err(BillingReason::InvalidResponse);
        }
        caps.push(SpendCap {
            scope,
            amount_minor: limit.amount,
            currency: limit.currency,
            period: period.to_owned(),
            enabled: limit.is_enabled,
        });
    }
    Ok(SpendLimitPage { caps, next_page })
}

/// A non-negative decimal string such as `41280.000000`, kept verbatim.
fn decimal(value: &str) -> bool {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, "0"));
    value.len() <= MAX_DECIMAL
        && !whole.is_empty()
        && !fraction.is_empty()
        && whole.bytes().all(|byte| byte.is_ascii_digit())
        && fraction.bytes().all(|byte| byte.is_ascii_digit())
}

fn minor_integer(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_DECIMAL
        && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
}
