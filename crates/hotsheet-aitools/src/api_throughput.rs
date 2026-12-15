//! Documented API rate-limit headers from an already authorized inference response
//! (HS2-CAJY7Q). Hot Sheet makes no inference request of its own: a caller that holds the
//! response passes its headers here. Only the documented rate-limit families and
//! `retry-after` are read. Organization, project and request identifiers, cookies and every
//! other header are dropped, and no header text is retained.
//!
//! - Anthropic: `anthropic-ratelimit-{bucket}-{limit|remaining|reset}` and
//!   `anthropic-priority-{bucket}-{limit|remaining|reset}`, resets in RFC 3339.
//!   <https://platform.claude.com/docs/en/api/rate-limits#response-headers>
//! - OpenAI: `x-ratelimit-{limit|remaining|reset}-{bucket}`, resets as durations
//!   such as `6m0s`. <https://developers.openai.com/api/docs/guides/rate-limits>

use std::collections::BTreeMap;

use hotsheet_ticketing::provider_usage::UsageAvailability;
use hotsheet_ticketing::provider_usage::api::{ApiThroughput, ResetBasis, ThroughputBucket};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const MAX_VALUE: usize = 64;
/// The most header pairs one observation may carry.
pub const MAX_HEADERS: usize = 64;

/// A provider whose API-key responses carry documented rate-limit headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApiProvider {
    Anthropic,
    OpenAi,
}

impl ApiProvider {
    /// The configuration and report name, before the snapshot's API-only suffix.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "anthropic" => Some(Self::Anthropic),
            "openai" => Some(Self::OpenAi),
            _ => None,
        }
    }

    /// The snapshot provider id, distinct from the `claude` and `codex` subscription ids.
    pub fn account_provider(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic_api",
            Self::OpenAi => "openai_api",
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Limit,
    Remaining,
    Reset,
}

/// CLI forwarding validates values as well as names, before HTTP. The route parses
/// them again so direct callers cannot broaden the accepted shape.
pub fn is_valid_header(provider: ApiProvider, name: &str, value: &str) -> bool {
    observe(provider, [(name, value)], 0).is_some()
}

fn classify(provider: ApiProvider, name: &str) -> Option<(&'static str, Field)> {
    let (bucket, field) = match provider {
        ApiProvider::Anthropic => {
            let (bucket, field) = if let Some(rest) = name.strip_prefix("anthropic-ratelimit-") {
                let (bucket, field) = rest.rsplit_once('-')?;
                let bucket = match bucket {
                    "requests" => "requests",
                    "tokens" => "tokens",
                    "input-tokens" => "input_tokens",
                    "output-tokens" => "output_tokens",
                    _ => return None,
                };
                (bucket, field)
            } else {
                let (bucket, field) = name.strip_prefix("anthropic-priority-")?.rsplit_once('-')?;
                let bucket = match bucket {
                    "input-tokens" => "priority_input_tokens",
                    "output-tokens" => "priority_output_tokens",
                    _ => return None,
                };
                (bucket, field)
            };
            (bucket, field)
        }
        ApiProvider::OpenAi => {
            let (field, bucket) = name.strip_prefix("x-ratelimit-")?.split_once('-')?;
            let bucket = match bucket {
                "requests" => "requests",
                "tokens" => "tokens",
                "project-tokens" => "project_tokens",
                _ => return None,
            };
            (bucket, field)
        }
    };
    let field = match field {
        "limit" => Field::Limit,
        "remaining" => Field::Remaining,
        "reset" => Field::Reset,
        _ => return None,
    };
    Some((bucket, field))
}

/// Read one response's documented rate-limit headers. Returns `None` when none is present.
/// Malformed values leave only their own field missing.
pub fn observe<'a>(
    provider: ApiProvider,
    headers: impl IntoIterator<Item = (&'a str, &'a str)>,
    observed_at_ms: u64,
) -> Option<ApiThroughput> {
    let mut buckets = BTreeMap::<String, ThroughputBucket>::new();
    let mut retry_at_ms = None;
    for (name, value) in headers.into_iter().take(MAX_HEADERS) {
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if value.len() > MAX_VALUE {
            continue;
        }
        if name == "retry-after" {
            retry_at_ms = retry_at_ms.or_else(|| {
                integer(value)
                    .and_then(|seconds| seconds.checked_mul(1_000))
                    .and_then(|delay| observed_at_ms.checked_add(delay))
            });
            continue;
        }
        let Some((bucket, field)) = classify(provider, &name) else {
            continue;
        };
        let entry = buckets.entry(bucket.to_owned()).or_default();
        match field {
            Field::Limit => entry.limit = entry.limit.or_else(|| integer(value)),
            Field::Remaining => entry.remaining = entry.remaining.or_else(|| integer(value)),
            Field::Reset if entry.resets_at_ms.is_none() => {
                let reset = match provider {
                    ApiProvider::Anthropic => timestamp_ms(value),
                    ApiProvider::OpenAi => {
                        duration_ms(value).and_then(|delay| observed_at_ms.checked_add(delay))
                    }
                };
                if let Some(reset) = reset {
                    entry.resets_at_ms = Some(reset);
                    entry.reset_basis = Some(match provider {
                        ApiProvider::Anthropic => ResetBasis::ProviderTimestamp,
                        ApiProvider::OpenAi => ResetBasis::ObservedDuration,
                    });
                }
            }
            Field::Reset => {}
        }
    }
    buckets.retain(|_, bucket| *bucket != ThroughputBucket::default());
    (!buckets.is_empty() || retry_at_ms.is_some()).then_some(ApiThroughput {
        availability: UsageAvailability::Available,
        observed_at_ms,
        buckets,
        retry_at_ms,
    })
}

fn integer(value: &str) -> Option<u64> {
    (!value.is_empty() && value.len() <= 20 && value.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

fn timestamp_ms(value: &str) -> Option<u64> {
    let time = OffsetDateTime::parse(value, &Rfc3339).ok()?;
    u64::try_from(time.unix_timestamp_nanos() / 1_000_000).ok()
}

/// A Go-style duration (`1s`, `6m0s`, `20ms`, `1h2m3.5s`), floored to whole milliseconds.
fn duration_ms(value: &str) -> Option<u64> {
    let mut rest = value;
    let mut total: u128 = 0;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let number_len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_digit() || *byte == b'.')
            .count();
        let (number, tail) = rest.split_at(number_len);
        let (unit_ms, unit_len): (u128, usize) = if tail.starts_with("ms") {
            (1, 2)
        } else if tail.starts_with('h') {
            (3_600_000, 1)
        } else if tail.starts_with('m') {
            (60_000, 1)
        } else if tail.starts_with('s') {
            (1_000, 1)
        } else {
            return None;
        };
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if whole.is_empty() || fraction.len() > 9 || number.ends_with('.') {
            return None;
        }
        let whole: u128 = whole.parse().ok()?;
        let fraction_ms = if fraction.is_empty() {
            0
        } else {
            let digits: u128 = fraction.parse().ok()?;
            digits * unit_ms / 10u128.pow(u32::try_from(fraction.len()).ok()?)
        };
        total = total.checked_add(whole.checked_mul(unit_ms)?.checked_add(fraction_ms)?)?;
        rest = &tail[unit_len..];
    }
    u64::try_from(total).ok()
}

#[cfg(test)]
#[path = "api_throughput_tests.rs"]
mod tests;
