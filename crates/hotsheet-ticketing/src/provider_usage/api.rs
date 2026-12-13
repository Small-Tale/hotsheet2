//! API throughput observations are separate from subscription allowance windows.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{MAX_OBSERVATION_AGE_MS, UsageAvailability};

/// How the provider stated a bucket's reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetBasis {
    /// An absolute time from the provider (Anthropic's RFC 3339 reset headers).
    ProviderTimestamp,
    /// A duration from the provider, added to the observation time (OpenAI's reset headers).
    ObservedDuration,
}

/// One provider rate-limit bucket. The key is the provider's bucket name (`requests`,
/// `tokens`, `input_tokens`, `output_tokens`, `priority_input_tokens`, ...). Numbers are
/// exactly as reported; the provider may already have rounded them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThroughputBucket {
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    pub resets_at_ms: Option<u64>,
    pub reset_basis: Option<ResetBasis>,
}

/// Rate-limit headers from one already authorized inference response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiThroughput {
    pub availability: UsageAvailability,
    pub observed_at_ms: u64,
    pub buckets: BTreeMap<String, ThroughputBucket>,
    /// When the provider said a refused request may be retried (`retry-after`).
    pub retry_at_ms: Option<u64>,
}

impl ApiThroughput {
    /// Stale after the general observation age, or once any reported reset has passed,
    /// because the remaining figures no longer describe the provider's window.
    pub fn availability_at(&self, now_ms: u64) -> UsageAvailability {
        if self.availability != UsageAvailability::Available {
            return self.availability;
        }
        let reset_passed = self
            .buckets
            .values()
            .filter_map(|bucket| bucket.resets_at_ms)
            .any(|reset| now_ms >= reset);
        if reset_passed || now_ms.saturating_sub(self.observed_at_ms) >= MAX_OBSERVATION_AGE_MS {
            UsageAvailability::Stale
        } else {
            UsageAvailability::Available
        }
    }
}

/// A host-local label for one API credential context. No provider identifier is required.
pub fn valid_api_binding(binding: &str) -> bool {
    !binding.is_empty()
        && binding.len() <= 64
        && binding
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiAccountUsage {
    pub provider: String,
    pub account: String,
    pub throughput: ApiThroughput,
}

/// A bounded batch forwarded from an already received response.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiThroughputReport {
    pub provider: String,
    pub binding: String,
    pub headers: Vec<(String, String)>,
}
