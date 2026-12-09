//! Allowance adapters for supported provider reports (HS2-81BSTR). Only the selected
//! typed fields cross this boundary. Provider response bodies, identities and messages do not.

use hotsheet_ticketing::provider_usage::{
    AllowanceBucket, AllowanceCreditBalance, AllowanceCredits, AllowanceResetCredits,
    AllowanceWindow, SubscriptionAllowance, UsageAvailability,
};
use serde_json::Value;

const MAX_BUCKETS: usize = 64;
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
            if let (Some(id), Some(bucket)) = (identifier(id), codex_bucket(bucket, observed_at_ms))
            {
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

/// A sanitized single-bucket rolling update. It carries neither account identity nor
/// a copy of the native notification.
#[derive(Debug, Clone, PartialEq)]
pub struct CodexAllowanceUpdate {
    id: String,
    bucket: AllowanceBucket,
}

pub fn codex_allowance_update(
    notification: &Value,
    observed_at_ms: u64,
) -> Option<CodexAllowanceUpdate> {
    if notification.get("method").and_then(Value::as_str) != Some("account/rateLimits/updated") {
        return None;
    }
    let snapshot = notification.pointer("/params/rateLimits")?;
    Some(CodexAllowanceUpdate {
        id: codex_bucket_id(snapshot)?.to_owned(),
        bucket: codex_bucket(snapshot, observed_at_ms)?,
    })
}

/// Merge one sparse update. Independent windows and null account metadata keep
/// their earlier observation times.
pub fn merge_codex_allowance_update(
    allowance: &mut SubscriptionAllowance,
    update: CodexAllowanceUpdate,
) -> bool {
    let CodexAllowanceUpdate { id, bucket: update } = update;
    if allowance.buckets.len() >= MAX_BUCKETS && !allowance.buckets.contains_key(&id) {
        return false;
    }

    let bucket = allowance.buckets.entry(id).or_default();
    let mut changed = false;
    for (key, mut window) in update.windows {
        if let Some(prior) = bucket.windows.get(&key) {
            if window.observed_at_ms < prior.observed_at_ms {
                continue;
            }
            window.duration_minutes = window.duration_minutes.or(prior.duration_minutes);
            window.resets_at_ms = window.resets_at_ms.or(prior
                .resets_at_ms
                .filter(|reset| *reset > window.observed_at_ms));
        }
        if bucket.windows.get(&key) != Some(&window) {
            bucket.windows.insert(key, window);
            changed = true;
        }
    }
    if let Some(mut credits) = update.credits
        && bucket
            .credits
            .as_ref()
            .is_none_or(|prior| credits.observed_at_ms >= prior.observed_at_ms)
    {
        if credits.balance.is_none() && credits.has_credits && !credits.unlimited {
            credits.balance = bucket
                .credits
                .as_ref()
                .and_then(|prior| prior.balance.clone());
        }
        if bucket.credits.as_ref() != Some(&credits) {
            bucket.credits = Some(credits);
            changed = true;
        }
    }
    changed
}

/// Reuse the typed Antigravity buckets without changing their use in limit recovery.
pub fn antigravity_allowance(
    buckets: &[crate::usage_resets::QuotaBucket],
    observed_at_ms: u64,
) -> SubscriptionAllowance {
    let mut allowance = SubscriptionAllowance::default();
    let windows = buckets.iter().take(MAX_BUCKETS).filter_map(|bucket| {
        let id = identifier(&bucket.id)?;
        let window = bucket
            .window
            .as_deref()
            .and_then(identifier)
            // A key, not a name: the client labels this window by its reset
            // (`UNNAMED_WINDOW` in `clients/web/src/provider-allowances.ts`, HS2-BQCQ7V).
            .unwrap_or("reported");
        let remaining = bucket
            .remaining_fraction
            .filter(|value| percent(*value * 100.0));
        let resets_at_ms = u64::try_from(bucket.resets_at.unix_timestamp_nanos() / 1_000_000).ok();
        Some((
            id,
            window,
            AllowanceWindow {
                availability: UsageAvailability::Available,
                percent_remaining: remaining.map(|value| value * 100.0),
                duration_minutes: None,
                resets_at_ms,
                observed_at_ms,
            },
        ))
    });
    for (id, window, observation) in windows {
        allowance
            .buckets
            .entry(id.to_owned())
            .or_default()
            .windows
            .insert(window.to_owned(), observation);
    }
    allowance
}

fn identifier(text: &str) -> Option<&str> {
    (!text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')))
    .then_some(text)
}

fn codex_bucket_id(snapshot: &Value) -> Option<&str> {
    match snapshot.get("limitId") {
        None | Some(Value::Null) => Some(LEGACY_CODEX_BUCKET),
        Some(value) => identifier(value.as_str()?),
    }
}

fn percent(value: f64) -> bool {
    (0.0..=100.0).contains(&value)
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
