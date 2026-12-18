//! HS2-CAJY7Q: sanitized API billing reports shared by the explicit `provider-billing`
//! read and the host snapshot. Collectors in `hotsheet-aitools` produce them; only these
//! typed fields leave a provider response. Amounts keep the provider's exact decimal text
//! and native currency; nothing is converted or summed.

use serde::{Deserialize, Serialize};

use super::UsageAvailability;

/// A daily billing report describes whole UTC days, so it stays current for a day.
pub const BILLING_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// OpenAI Admin usage, cost and spend-limit reads (HS2-GBRC9J).
pub mod openai {
    use serde::{Deserialize, Serialize};

    use super::BillingReading;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum BillingScope {
        Organization,
        Project,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct BillingSnapshot {
        pub provider: String,
        pub mode: String,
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

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct BillingBucket<T> {
        pub start_time: u64,
        pub end_time: u64,
        pub results: Vec<T>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct CompletionUsage {
        pub input_tokens: u64,
        pub output_tokens: u64,
        pub input_cached_tokens: Option<u64>,
        pub requests: u64,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct CostAmount {
        /// Cost API amount in the reported currency, preserving the JSON decimal exactly.
        pub amount: String,
        pub currency: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct SpendLimit {
        pub amount_cents: u64,
        pub currency: String,
        pub enforcement: Enforcement,
        pub interval: String,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum Enforcement {
        Enforcing,
        Inactive,
        Unknown,
    }
}

/// Anthropic Usage and Cost Analytics and spend-limit reads (HS2-1JGQBW).
pub mod anthropic {
    use serde::{Deserialize, Serialize};

    use super::BillingReading;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum BillingScope {
        Organization,
        Workspace,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct BillingSnapshot {
        pub provider: String,
        pub mode: String,
        pub binding: String,
        pub scope: BillingScope,
        pub observed_at_ms: u64,
        pub start_time: u64,
        pub end_time: u64,
        pub usage: BillingReading<Report<ApiUsage>>,
        pub costs: BillingReading<Report<ApiCost>>,
        pub spend_limits: BillingReading<Vec<SpendCap>>,
        pub throughput: BillingReading<()>,
        pub prepaid_balance: BillingReading<()>,
    }

    /// One analytics report. Days without usage have no row, so a missing day proves
    /// zero only when it ends at or before `data_refreshed_at`.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Report<T> {
        /// Unix seconds of the provider's data export watermark.
        pub data_refreshed_at: u64,
        pub rows: Vec<DailyRow<T>>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct DailyRow<T> {
        pub start_time: u64,
        pub end_time: u64,
        pub product: String,
        /// The day ends at or before the watermark; later days are missing or partial.
        pub refreshed: bool,
        #[serde(flatten)]
        pub value: T,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct ApiUsage {
        pub uncached_input_tokens: u64,
        pub cache_creation_1h_input_tokens: u64,
        pub cache_creation_5m_input_tokens: u64,
        pub cache_read_input_tokens: u64,
        pub output_tokens: u64,
        pub total_tokens: u64,
        pub requests: Option<u64>,
        pub web_search_requests: Option<u64>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct ApiCost {
        /// Post-discount, pre-credit amount in the currency's minor unit, exact decimal text.
        pub amount_minor: String,
        /// List-price amount in the currency's minor unit, exact decimal text.
        pub list_amount_minor: String,
        pub currency: String,
        pub requests: Option<u64>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct SpendCap {
        pub scope: CapScope,
        /// Integer minor units of `currency`; `None` means no numeric cap at this scope.
        pub amount_minor: Option<String>,
        pub currency: String,
        pub period: String,
        /// `false` only when extra usage is switched off for the organization.
        pub enabled: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    pub enum CapScope {
        /// The organization's configured cap.
        Organization,
        /// The read-only cap Anthropic sets from the organization's usage tier.
        UsageTier,
        Workspace,
    }
}

/// One provider's sanitized billing report. The two shapes have disjoint required fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ApiBillingReport {
    OpenAi(openai::BillingSnapshot),
    Anthropic(anthropic::BillingSnapshot),
}

impl ApiBillingReport {
    pub fn observed_at_ms(&self) -> u64 {
        match self {
            Self::OpenAi(report) => report.observed_at_ms,
            Self::Anthropic(report) => report.observed_at_ms,
        }
    }
}

/// Why the host has no report for a configured billing share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingUnavailable {
    /// The share names an Admin credential reference that is not registered on this host.
    CredentialUnresolved,
}

/// HS2-CAJY7Q: billing for one configured share, beside (never inside) API throughput.
/// `provider` and `account` match [`super::api::ApiAccountUsage`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiBillingAccountUsage {
    pub provider: String,
    pub account: String,
    pub availability: UsageAvailability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<BillingUnavailable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ApiBillingReport>,
}

impl ApiBillingAccountUsage {
    /// A report older than [`BILLING_MAX_AGE_MS`] is stale; missing reports stay unavailable.
    pub fn availability_at(&self, now_ms: u64) -> UsageAvailability {
        match &self.report {
            None => UsageAvailability::Unavailable,
            Some(report)
                if now_ms.saturating_sub(report.observed_at_ms()) >= BILLING_MAX_AGE_MS =>
            {
                UsageAvailability::Stale
            }
            Some(_) => UsageAvailability::Available,
        }
    }
}

#[cfg(test)]
#[path = "billing_tests.rs"]
mod tests;
