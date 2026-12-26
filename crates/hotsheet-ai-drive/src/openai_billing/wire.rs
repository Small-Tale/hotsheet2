//! The minimal wire fields used by the OpenAI billing collector. Discard all
//! unrequested dimensions, identifiers, errors and notification recipients.

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;

use super::{
    BillingBucket, BillingQuery, BillingReason, BillingScope, CompletionUsage, CostAmount,
    Enforcement, SpendLimit,
};

const MAX_CURSOR: usize = 1024;
const MAX_DECIMAL: usize = 128;

#[derive(Deserialize)]
struct Page<T> {
    object: String,
    data: Vec<Bucket<T>>,
    has_more: bool,
    next_page: Option<String>,
}

#[derive(Deserialize)]
struct Bucket<T> {
    object: String,
    start_time: u64,
    end_time: u64,
    results: Vec<T>,
}

#[derive(Deserialize)]
struct UsageResult {
    object: String,
    project_id: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    input_cached_tokens: Option<u64>,
    num_model_requests: u64,
}

#[derive(Deserialize)]
struct CostsResult {
    object: String,
    project_id: Option<String>,
    amount: Option<Amount>,
}

#[derive(Deserialize)]
struct Amount {
    value: Option<Box<RawValue>>,
    currency: Option<String>,
}

#[derive(Deserialize)]
struct SpendResult {
    object: String,
    project_id: Option<String>,
    threshold_amount: u64,
    currency: String,
    interval: String,
    enforcement: WireEnforcement,
}

#[derive(Deserialize)]
struct WireEnforcement {
    status: String,
}

pub(super) struct ReportPage<T> {
    pub buckets: Vec<BillingBucket<T>>,
    pub next_page: Option<String>,
}

fn report<T: DeserializeOwned, U>(
    bytes: &[u8],
    query: &BillingQuery,
    result: impl Fn(T) -> Result<U, BillingReason>,
) -> Result<ReportPage<U>, BillingReason> {
    let page: Page<T> = parse(bytes)?;
    if page.object != "page" {
        return Err(BillingReason::InvalidResponse);
    }
    let next_page = if page.has_more {
        Some(
            page.next_page
                .filter(|cursor| {
                    !cursor.is_empty()
                        && cursor.len() <= MAX_CURSOR
                        && cursor.bytes().all(|byte| byte.is_ascii_graphic())
                })
                .ok_or(BillingReason::InvalidResponse)?,
        )
    } else {
        None
    };
    let buckets = page
        .data
        .into_iter()
        .map(|bucket| {
            if bucket.object != "bucket"
                || bucket.start_time < query.start_time
                || bucket.end_time > query.end_time
                || bucket.end_time <= bucket.start_time
            {
                return Err(BillingReason::InvalidResponse);
            }
            Ok(BillingBucket {
                start_time: bucket.start_time,
                end_time: bucket.end_time,
                results: bucket
                    .results
                    .into_iter()
                    .map(&result)
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(ReportPage { buckets, next_page })
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, BillingReason> {
    serde_json::from_slice(bytes).map_err(|_| BillingReason::InvalidResponse)
}

fn verify_project(query: &BillingQuery, project: Option<&str>) -> Result<(), BillingReason> {
    if query.project_id.as_deref() != project {
        return Err(BillingReason::InvalidResponse);
    }
    Ok(())
}

pub(super) fn usage(
    bytes: &[u8],
    query: &BillingQuery,
) -> Result<ReportPage<CompletionUsage>, BillingReason> {
    report(bytes, query, |row: UsageResult| {
        if row.object != "organization.usage.completions.result" {
            return Err(BillingReason::InvalidResponse);
        }
        verify_project(query, row.project_id.as_deref())?;
        Ok(CompletionUsage {
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            input_cached_tokens: row.input_cached_tokens,
            requests: row.num_model_requests,
        })
    })
}

pub(super) fn costs(
    bytes: &[u8],
    query: &BillingQuery,
) -> Result<ReportPage<Option<CostAmount>>, BillingReason> {
    report(bytes, query, |row: CostsResult| {
        if row.object != "organization.costs.result" {
            return Err(BillingReason::InvalidResponse);
        }
        verify_project(query, row.project_id.as_deref())?;
        let Some(Amount {
            value: Some(raw),
            currency: Some(currency),
        }) = row.amount
        else {
            return Ok(None);
        };
        let amount = raw.get();
        if amount.len() > MAX_DECIMAL
            || serde_json::from_str::<serde_json::Number>(amount).is_err()
            || !valid_currency(&currency)
        {
            return Err(BillingReason::InvalidResponse);
        }
        Ok(Some(CostAmount {
            amount: amount.to_owned(),
            currency,
        }))
    })
}

pub(super) fn spend_limit(bytes: &[u8], query: &BillingQuery) -> Result<SpendLimit, BillingReason> {
    let row: SpendResult = parse(bytes)?;
    let expected_object = match query.scope() {
        BillingScope::Organization => "organization.spend_limit",
        BillingScope::Project => "project.spend_limit",
    };
    if row.object != expected_object || row.interval != "month" || !valid_currency(&row.currency) {
        return Err(BillingReason::InvalidResponse);
    }
    // The documented schema omits an ID. If a response supplies one, it must match.
    if row.project_id.is_some() {
        verify_project(query, row.project_id.as_deref())?;
    }
    Ok(SpendLimit {
        amount_cents: row.threshold_amount,
        currency: row.currency,
        enforcement: match row.enforcement.status.as_str() {
            "enforcing" => Enforcement::Enforcing,
            "inactive" => Enforcement::Inactive,
            _ => Enforcement::Unknown,
        },
        interval: "month".to_owned(),
    })
}

fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_alphabetic())
}
