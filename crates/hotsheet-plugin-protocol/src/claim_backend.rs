//! The `claim_backend` capability (docs/38 §38.10.1, docs/36 §36.16, HS2-DRMG92): method
//! names and the credential-safe handling of a request's configuration context.

use std::fmt;

use serde::de::DeserializeOwned;

use crate::{Payload, PluginError, v1};

/// Capability name in the plugin manifest and handshake.
pub const CAPABILITY: &str = "claim_backend";

pub use crate::v1::claim_backend_methods as method;

/// Decodes a `claim_backend` payload. The error never repeats payload contents, which
/// carry resolved credentials.
pub fn decode<T>(payload: &Payload) -> Result<T, PluginError>
where
    T: prost::Message + Default + DeserializeOwned,
{
    payload
        .decode()
        .map_err(|_| PluginError::invalid_argument("malformed claim_backend payload"))
}

impl fmt::Debug for v1::ClaimBackendContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut keys: Vec<&str> = self.settings.keys().map(String::as_str).collect();
        keys.sort_unstable();
        formatter
            .debug_struct("ClaimBackendContext")
            .field("backend", &self.backend)
            .field("configuration_id", &self.configuration_id)
            .field("setting_keys", &keys)
            .field("legacy", &self.legacy.is_some())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-DRMG92: a resolved credential never reaches debug output of any request.
    #[test]
    fn hs2_drmg92_request_debug_omits_setting_values() {
        let request = v1::ClaimBackendAcquireRequest {
            context: Some(v1::ClaimBackendContext {
                backend: "vault".into(),
                configuration_id: "team".into(),
                settings: [("api_token".to_string(), "s3cr3t-value".to_string())]
                    .into_iter()
                    .collect(),
                legacy: None,
            }),
            target: "vms/mac-1".into(),
            claim_id: "01ABC".into(),
            ..Default::default()
        };
        let text = format!("{request:?}");
        assert!(
            text.contains("vault") && text.contains("api_token"),
            "{text}"
        );
        assert!(!text.contains("s3cr3t-value"), "{text}");
    }

    #[test]
    fn hs2_drmg92_malformed_payload_errors_omit_input() {
        let payload = Payload::Json(serde_json::json!({"context": {"settings": "s3cr3t"}}));
        let error = decode::<v1::ClaimBackendAcquireRequest>(&payload).unwrap_err();
        assert_eq!(error.code, crate::code::INVALID_ARGUMENT);
        assert!(!error.message.contains("s3cr3t"));
    }

    /// The method names follow `<capability>.<Method>` (docs/38 §38.4).
    #[test]
    fn hs2_drmg92_methods_are_named_for_the_capability() {
        for name in [
            method::ACQUIRE.name(),
            method::RENEW.name(),
            method::RELEASE.name(),
            method::GET.name(),
            method::LIST.name(),
            method::NAMESPACES.name(),
            method::WAIT.name(),
            method::VERIFY_FENCING.name(),
        ] {
            assert!(name.starts_with("claim_backend."), "{name}");
        }
    }
}
