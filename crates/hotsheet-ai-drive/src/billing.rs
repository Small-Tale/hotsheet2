//! The provider billing clients this crate registers with the host's
//! [`hotsheet_aitools::billing_share`] registry (HS2-RR7J5R): the OpenAI and Anthropic
//! Admin billing reads. A host binary that links this crate reads them in process (the
//! HS2-FDNC72 native fallback).

use hotsheet_aitools::api_throughput::ApiProvider;
use hotsheet_aitools::billing_share::{self, BillingClient, BillingRequest};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::provider_usage::billing::ApiBillingReport;

use crate::{anthropic_billing, openai_billing};

/// Register both providers' billing clients. Idempotent.
pub(crate) fn register_clients() {
    billing_share::register_client(&OpenAiBilling);
    billing_share::register_client(&AnthropicBilling);
}

/// OpenAI Admin billing (HS2-GBRC9J): `scope_id` is the project.
struct OpenAiBilling;

impl OpenAiBilling {
    fn query(
        request: &BillingRequest,
    ) -> Result<openai_billing::BillingQuery, openai_billing::QueryError> {
        openai_billing::BillingQuery::new(
            request.binding.clone(),
            request.scope_id.clone(),
            request.start_time,
            request.end_time,
        )
    }
}

impl BillingClient for OpenAiBilling {
    fn provider(&self) -> ApiProvider {
        ApiProvider::OpenAi
    }

    fn check(&self, request: &BillingRequest) -> Result<(), String> {
        Self::query(request)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    fn collect(&self, request: &BillingRequest, key: &SecretString) -> Option<ApiBillingReport> {
        let query = Self::query(request).ok()?;
        Some(ApiBillingReport::OpenAi(openai_billing::collect(
            &query, key,
        )))
    }
}

/// Anthropic Admin billing (HS2-1JGQBW): `scope_id` is the Claude Console workspace, and
/// `now` bounds the analytics lookback.
struct AnthropicBilling;

impl AnthropicBilling {
    fn query(
        request: &BillingRequest,
    ) -> Result<anthropic_billing::BillingQuery, anthropic_billing::QueryError> {
        anthropic_billing::BillingQuery::new(
            request.binding.clone(),
            request.scope_id.clone(),
            request.start_time,
            request.end_time,
            request.now,
        )
    }
}

impl BillingClient for AnthropicBilling {
    fn provider(&self) -> ApiProvider {
        ApiProvider::Anthropic
    }

    fn check(&self, request: &BillingRequest) -> Result<(), String> {
        Self::query(request)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    fn collect(&self, request: &BillingRequest, key: &SecretString) -> Option<ApiBillingReport> {
        let query = Self::query(request).ok()?;
        Some(ApiBillingReport::Anthropic(anthropic_billing::collect(
            &query, key,
        )))
    }
}

#[cfg(test)]
mod tests {
    use hotsheet_aitools::billing_share::{BillingError, BillingShare, collect_share};

    use super::*;

    fn share(provider: &str) -> BillingShare {
        BillingShare {
            provider: provider.into(),
            binding: "one".into(),
            key_ref: "synthetic.ref-1".into(),
            scope_id: None,
        }
    }

    fn request(provider: ApiProvider, scope_id: Option<&str>) -> BillingRequest {
        let day = 86_400;
        BillingRequest {
            provider,
            binding: "one".into(),
            scope_id: scope_id.map(Into::into),
            start_time: 20_500 * day,
            end_time: 20_507 * day,
            now: 20_510 * day,
        }
    }

    #[test]
    fn hs2_rr7j5r_install_registers_both_billing_clients() {
        crate::install();
        for provider in [ApiProvider::OpenAi, ApiProvider::Anthropic] {
            assert_eq!(
                billing_share::client(provider).map(|client| client.provider()),
                Some(provider)
            );
        }
        // Each client keeps its provider's own query rules and messages.
        billing_share::check(&request(ApiProvider::OpenAi, Some("proj_synthetic"))).unwrap();
        billing_share::check(&request(ApiProvider::Anthropic, Some("wrkspc_synthetic"))).unwrap();
        assert_eq!(
            billing_share::check(&request(ApiProvider::OpenAi, Some("wrkspc_synthetic"))),
            Err(BillingError::Query(
                openai_billing::QueryError::Project.to_string()
            ))
        );
        assert_eq!(
            billing_share::check(&request(ApiProvider::Anthropic, Some("proj_synthetic"))),
            Err(BillingError::Query(
                anthropic_billing::QueryError::Workspace.to_string()
            ))
        );
        let mut early = request(ApiProvider::Anthropic, None);
        early.now = early.start_time;
        assert_eq!(
            billing_share::check(&early),
            Err(BillingError::Query(
                anthropic_billing::QueryError::Range.to_string()
            ))
        );
    }

    #[test]
    fn hs2_cajy7q_a_share_that_no_longer_forms_a_query_is_not_read() {
        crate::install();
        // Each case fails before any transport exists, so no provider can be contacted.
        let key = SecretString::from("synthetic-admin-key");
        let mut unknown = share("openai");
        unknown.provider = "github".into();
        assert!(collect_share(&unknown, &key, 20_000 * 86_400).is_none());
        // Too early for any complete seven-day range.
        assert!(collect_share(&share("openai"), &key, 86_400).is_none());
        // Anthropic analytics serve nothing before 2026-01-01.
        assert!(collect_share(&share("anthropic"), &key, 1_700_000_000).is_none());
    }
}
