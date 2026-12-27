//! The Codex ChatGPT allowance adapter (HS2-81BSTR), moved out of the host's tool-neutral
//! `hotsheet_aitools::provider_usage` (HS2-HSPDJM): it reads the app-server's
//! `account/read`, `account/rateLimits/read` and `account/rateLimits/updated` into the
//! host's sanitized allowance shapes. Only the selected typed fields cross this boundary.
//! Provider response bodies, identities and messages do not.

use hotsheet_aitools::provider_usage::{
    AllowanceUpdate, MAX_BUCKETS, allowance_identifier, percent,
};
use hotsheet_ticketing::provider_usage::{
    AllowanceBucket, AllowanceCreditBalance, AllowanceCredits, AllowanceResetCredits,
    AllowanceWindow, SubscriptionAllowance, UsageAvailability,
};
use serde_json::Value;

/// The bucket id of the legacy single-bucket view, which names none.
const LEGACY_CODEX_BUCKET: &str = "codex";

/// The account mode relevant to the ChatGPT allowance read, with no provider identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexAllowanceAuth {
    ChatGpt,
    SignedOut,
    Unsupported,
}

/// Read the discriminator from `account/read`; ignore email, account id and plan text.
pub fn codex_allowance_auth(result: &Value) -> Option<CodexAllowanceAuth> {
    let account = result.get("account")?;
    if account.is_null() {
        return Some(CodexAllowanceAuth::SignedOut);
    }
    Some(match account.get("type")?.as_str()? {
        "chatgpt" => CodexAllowanceAuth::ChatGpt,
        _ => CodexAllowanceAuth::Unsupported,
    })
}

/// Parse the full `account/rateLimits/read` response. The bucket map supersedes the
/// legacy single-bucket view when supplied. Free-form names and reset-credit ids are ignored.
pub fn codex_allowance_read(result: &Value, observed_at_ms: u64) -> SubscriptionAllowance {
    let mut allowance = SubscriptionAllowance::default();
    if let Some(by_id) = result
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .filter(|map| !map.is_empty())
    {
        for (id, bucket) in by_id.iter().take(MAX_BUCKETS) {
            if let (Some(id), Some(bucket)) = (
                allowance_identifier(id),
                codex_bucket(bucket, observed_at_ms),
            ) {
                allowance.buckets.insert(id.to_owned(), bucket);
            }
        }
    } else if let Some(snapshot) = result.get("rateLimits")
        && let (Some(id), Some(bucket)) = (
            codex_bucket_id(snapshot),
            codex_bucket(snapshot, observed_at_ms),
        )
    {
        allowance.buckets.insert(id.to_owned(), bucket);
    }

    allowance.reset_credits = result
        .pointer("/rateLimitResetCredits/availableCount")
        .and_then(Value::as_u64)
        .map(|available_count| AllowanceResetCredits {
            available_count,
            observed_at_ms,
        });

    allowance
}

/// The sanitized single-bucket update of an `account/rateLimits/updated` notification.
pub fn codex_allowance_update(
    notification: &Value,
    observed_at_ms: u64,
) -> Option<AllowanceUpdate> {
    if notification.get("method").and_then(Value::as_str) != Some("account/rateLimits/updated") {
        return None;
    }
    let snapshot = notification.pointer("/params/rateLimits")?;
    Some(AllowanceUpdate::new(
        codex_bucket_id(snapshot)?.to_owned(),
        codex_bucket(snapshot, observed_at_ms)?,
    ))
}

fn codex_bucket_id(snapshot: &Value) -> Option<&str> {
    match snapshot.get("limitId") {
        None | Some(Value::Null) => Some(LEGACY_CODEX_BUCKET),
        Some(value) => allowance_identifier(value.as_str()?),
    }
}

fn codex_bucket(snapshot: &Value, observed_at_ms: u64) -> Option<AllowanceBucket> {
    let mut bucket = AllowanceBucket::default();
    for key in ["primary", "secondary"] {
        if let Some(window) = snapshot
            .get(key)
            .and_then(|window| codex_window(window, observed_at_ms))
        {
            bucket.windows.insert(key.to_owned(), window);
        }
    }
    bucket.credits = snapshot.get("credits").and_then(|credits| {
        Some(AllowanceCredits {
            has_credits: credits.get("hasCredits")?.as_bool()?,
            unlimited: credits.get("unlimited")?.as_bool()?,
            balance: credits
                .get("balance")
                .and_then(Value::as_str)
                .filter(|value| decimal(value))
                .map(|value| AllowanceCreditBalance {
                    amount: value.to_owned(),
                    observed_at_ms,
                }),
            observed_at_ms,
        })
    });
    (!bucket.windows.is_empty() || bucket.credits.is_some()).then_some(bucket)
}

fn codex_window(window: &Value, observed_at_ms: u64) -> Option<AllowanceWindow> {
    let used = window
        .get("usedPercent")?
        .as_f64()
        .filter(|used| percent(*used))?;
    Some(AllowanceWindow {
        availability: UsageAvailability::Available,
        percent_remaining: Some(100.0 - used),
        duration_minutes: window
            .get("windowDurationMins")
            .and_then(Value::as_u64)
            .filter(|duration| *duration > 0),
        resets_at_ms: window
            .get("resetsAt")
            .and_then(Value::as_u64)
            .and_then(|seconds| seconds.checked_mul(1_000)),
        observed_at_ms,
    })
}

fn decimal(value: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    value.len() <= 32
        && match value.split_once('.') {
            Some((whole, fraction)) => digits(whole) && digits(fraction),
            None => digits(value),
        }
}

#[cfg(test)]
mod tests;
