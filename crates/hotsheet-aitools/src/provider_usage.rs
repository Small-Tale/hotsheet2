//! Tool-neutral subscription allowance shapes (HS2-81BSTR): the sanitized bucket update a
//! tool's allowance adapter produces, its merge, and the allowance of the host's typed
//! usage-query buckets. Only the selected typed fields cross this boundary. Provider
//! response bodies, identities and messages do not.
//!
//! Reading one tool's own account service is tool-specific: `hotsheet-ai-drive` parses it
//! and serves it through [`crate::account_readings`] (HS2-HSPDJM). This module never names
//! a tool (HS2-WXBD02).

use hotsheet_ticketing::provider_usage::{
    AllowanceBucket, AllowanceWindow, SubscriptionAllowance, UsageAvailability,
};

/// The most buckets one allowance keeps.
pub const MAX_BUCKETS: usize = 64;

/// One sanitized single-bucket rolling update, as a tool's allowance adapter reads it. It
/// carries neither account identity nor a copy of the native notification.
#[derive(Debug, Clone, PartialEq)]
pub struct AllowanceUpdate {
    id: String,
    bucket: AllowanceBucket,
}

impl AllowanceUpdate {
    /// An update of the bucket `id`, which must be an [`allowance_identifier`].
    pub fn new(id: String, bucket: AllowanceBucket) -> Self {
        Self { id, bucket }
    }
}

/// Merge one sparse update. Independent windows and null account metadata keep
/// their earlier observation times.
pub fn merge_allowance_update(
    allowance: &mut SubscriptionAllowance,
    update: AllowanceUpdate,
) -> bool {
    let AllowanceUpdate { id, bucket: update } = update;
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

/// The allowance of a tool's typed usage-query buckets ([`crate::usage_resets`], selected
/// by the manifest's usage-query allowance source), without changing their use in limit
/// recovery.
pub fn quota_bucket_allowance(
    buckets: &[crate::usage_resets::QuotaBucket],
    observed_at_ms: u64,
) -> SubscriptionAllowance {
    let mut allowance = SubscriptionAllowance::default();
    let windows = buckets.iter().take(MAX_BUCKETS).filter_map(|bucket| {
        let id = allowance_identifier(&bucket.id)?;
        let window = bucket
            .window
            .as_deref()
            .and_then(allowance_identifier)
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

/// `text` when it is a safe allowance bucket or window key: 1 to 128 ASCII letters,
/// digits, `_`, `-` or `.`. Free-form provider names never become keys.
pub fn allowance_identifier(text: &str) -> Option<&str> {
    (!text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')))
    .then_some(text)
}

/// Whether `value` is a reported percentage.
pub fn percent(value: f64) -> bool {
    (0.0..=100.0).contains(&value)
}

#[cfg(test)]
mod tests;
