//! Account-level provider activity measurements (HS2-R9N7D0).

use serde::{Deserialize, Serialize};

use super::{MAX_OBSERVATION_AGE_MS, UsageAvailability};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountTokenSummary {
    pub lifetime_tokens: Option<u64>,
    pub peak_daily_tokens: Option<u64>,
    pub longest_running_turn_seconds: Option<u64>,
    pub current_streak_days: Option<u64>,
    pub longest_streak_days: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyTokenUsage {
    pub start_date: String,
    pub tokens: u64,
}

/// Provider-reported account activity, independent of subscription or session usage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountTokenActivity {
    pub availability: UsageAvailability,
    pub observed_at_ms: Option<u64>,
    pub summary: AccountTokenSummary,
    /// An observed empty series is distinct from an omitted or unavailable series.
    pub daily_usage_buckets: Option<Vec<DailyTokenUsage>>,
}

impl AccountTokenActivity {
    pub fn empty(availability: UsageAvailability) -> Self {
        Self {
            availability,
            observed_at_ms: None,
            summary: AccountTokenSummary::default(),
            daily_usage_buckets: None,
        }
    }

    pub fn refresh_availability(&mut self, now_ms: u64) {
        if self.availability == UsageAvailability::Available
            && self
                .observed_at_ms
                .is_some_and(|observed| now_ms.saturating_sub(observed) >= MAX_OBSERVATION_AGE_MS)
        {
            self.availability = UsageAvailability::Stale;
        }
    }
}
