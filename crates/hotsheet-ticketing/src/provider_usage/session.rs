//! Provider measurements belonging to one authenticated session (HS2-B93V1H).

use serde::{Deserialize, Serialize};

use super::{MAX_OBSERVATION_AGE_MS, SubscriptionAllowance, UsageAvailability};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionUsageSnapshot {
    pub provider: String,
    pub as_of_ms: u64,
    pub observation: Option<SessionUsageObservation>,
}

/// A snapshot from one provider session. Account-wide aggregation requires a separate
/// verified account binding.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionUsageObservation {
    pub observed_at_ms: u64,
    pub subscription: SubscriptionAllowance,
    pub gateway_spend: Option<GatewaySpendLimit>,
    pub context: Option<SessionContextUsage>,
}

impl SessionUsageObservation {
    pub fn refresh_availability(&mut self, now_ms: u64) {
        for bucket in self.subscription.buckets.values_mut() {
            for window in bucket.windows.values_mut() {
                window.availability = window.availability_at(now_ms);
            }
        }
        if let Some(spend) = &mut self.gateway_spend {
            spend.availability =
                observation_availability(spend.observed_at_ms, spend.resets_at_ms, now_ms);
        }
        if let Some(context) = &mut self.context {
            context.refresh_availability(now_ms);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionContextUsage {
    pub observed_at_ms: u64,
    pub availability: UsageAvailability,
    pub context_window_tokens: Option<u64>,
    pub used_tokens: Option<u64>,
    pub used_percentage: Option<f64>,
    pub remaining_percentage: Option<f64>,
    pub total_input_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
    pub current_usage: Option<ContextTokenUsage>,
}

impl SessionContextUsage {
    pub fn refresh_availability(&mut self, now_ms: u64) {
        if self.availability == UsageAvailability::Available {
            self.availability = observation_availability(self.observed_at_ms, None, now_ms);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextTokenUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
}

/// Claude's gateway estimate and configured limit in USD. Neither amount establishes
/// the customer's billed cost, and the percentage can be newer than the amounts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatewaySpendLimit {
    pub observed_at_ms: u64,
    pub availability: UsageAvailability,
    pub used_percentage: Option<f64>,
    pub resets_at_ms: Option<u64>,
    pub used_usd: Option<f64>,
    pub limit_usd: Option<f64>,
    pub period: Option<GatewaySpendPeriod>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewaySpendPeriod {
    Daily,
    Weekly,
    Monthly,
}

fn observation_availability(
    observed_at_ms: u64,
    resets_at_ms: Option<u64>,
    now_ms: u64,
) -> UsageAvailability {
    if resets_at_ms.is_some_and(|reset| now_ms >= reset)
        || now_ms.saturating_sub(observed_at_ms) >= MAX_OBSERVATION_AGE_MS
    {
        UsageAvailability::Stale
    } else {
        UsageAvailability::Available
    }
}
