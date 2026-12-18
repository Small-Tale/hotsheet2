//! Scoped provider allowance observations (HS2-81BSTR). These describe measurements, not
//! the scheduler's tool-capacity decisions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub mod account_activity;
pub mod api;
pub mod billing;
pub mod session;

/// The freshness window for a passive observation when no earlier provider reset applies.
const MAX_OBSERVATION_AGE_MS: u64 = 15 * 60 * 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageAvailability {
    Available,
    Stale,
    Unavailable,
    Unsupported,
}

/// A provider subscription window. Its key is the provider's window identity, not a
/// promise that `primary` is five hours or `secondary` is a week.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AllowanceWindow {
    pub availability: UsageAvailability,
    pub percent_remaining: Option<f64>,
    pub duration_minutes: Option<u64>,
    pub resets_at_ms: Option<u64>,
    pub observed_at_ms: u64,
}

impl AllowanceWindow {
    pub fn availability_at(&self, now_ms: u64) -> UsageAvailability {
        if self.availability != UsageAvailability::Available {
            self.availability
        } else if self.resets_at_ms.is_some_and(|reset| now_ms >= reset)
            || now_ms.saturating_sub(self.observed_at_ms) >= MAX_OBSERVATION_AGE_MS
        {
            UsageAvailability::Stale
        } else {
            UsageAvailability::Available
        }
    }
}

/// A credit balance in the provider's native credit unit. The decimal text preserves the
/// reported precision and is validated by the collector. It is distinct from reset credits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowanceCredits {
    pub has_credits: bool,
    pub unlimited: bool,
    pub balance: Option<AllowanceCreditBalance>,
    pub observed_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowanceCreditBalance {
    pub amount: String,
    pub observed_at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AllowanceBucket {
    pub windows: BTreeMap<String, AllowanceWindow>,
    pub credits: Option<AllowanceCredits>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowanceResetCredits {
    pub available_count: u64,
    pub observed_at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionAllowance {
    pub buckets: BTreeMap<String, AllowanceBucket>,
    pub reset_credits: Option<AllowanceResetCredits>,
}

impl SubscriptionAllowance {
    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty() && self.reset_credits.is_none()
    }

    pub fn availability_at(&self, now_ms: u64) -> UsageAvailability {
        let age_ok = |observed: u64| now_ms.saturating_sub(observed) < MAX_OBSERVATION_AGE_MS;
        if self.buckets.values().any(|bucket| {
            bucket
                .windows
                .values()
                .any(|window| window.availability_at(now_ms) == UsageAvailability::Available)
                || bucket
                    .credits
                    .as_ref()
                    .is_some_and(|credits| age_ok(credits.observed_at_ms))
        }) || self
            .reset_credits
            .as_ref()
            .is_some_and(|credits| age_ok(credits.observed_at_ms))
        {
            UsageAvailability::Available
        } else if self.is_empty() {
            UsageAvailability::Unavailable
        } else {
            UsageAvailability::Stale
        }
    }
}

/// One configured local provider context. The account is Hot Sheet's binding label,
/// never an email or an identifier from the provider's authentication response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderAccountUsage {
    pub provider: String,
    pub account: String,
    pub availability: UsageAvailability,
    pub subscription: SubscriptionAllowance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_activity: Option<account_activity::AccountTokenActivity>,
    /// What the reading covers. Omitted for an account reading.
    #[serde(default, skip_serializing_if = "UsageScope::is_account")]
    pub scope: UsageScope,
}

/// HS2-6Q98HJ: a `session` reading is the newest observation from one bound provider session,
/// such as a Claude Code status line. No verified account binding establishes which account it
/// belongs to, so it is never presented as an account-wide reading (HS2-YF1NRT, HS2-62M866).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageScope {
    #[default]
    Account,
    Session,
}

impl UsageScope {
    pub fn is_account(&self) -> bool {
        *self == Self::Account
    }
}

/// HS2-6Q98HJ: the account label of a session-scoped reading. It is not a binding label.
pub const SESSION_ACCOUNT: &str = "session";

impl ProviderAccountUsage {
    /// Evaluate freshness at snapshot time, without changing the stored observation.
    pub fn refresh_availability(&mut self, now_ms: u64) {
        let disconnected = self.availability == UsageAvailability::Stale;
        if self.availability == UsageAvailability::Available {
            self.availability = self.subscription.availability_at(now_ms);
        }
        for bucket in self.subscription.buckets.values_mut() {
            for window in bucket.windows.values_mut() {
                window.availability = if disconnected {
                    UsageAvailability::Stale
                } else {
                    window.availability_at(now_ms)
                };
            }
        }
        if let Some(activity) = self.token_activity.as_mut() {
            activity.refresh_availability(now_ms);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderUsageSnapshot {
    pub host_id: Option<String>,
    pub as_of_ms: u64,
    pub accounts: Vec<ProviderAccountUsage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api_accounts: Vec<api::ApiAccountUsage>,
    /// HS2-CAJY7Q: billing for configured shares, separate from throughput so a
    /// billing-only binding never yields a throughput entry older clients cannot read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api_billing_accounts: Vec<billing::ApiBillingAccountUsage>,
}
