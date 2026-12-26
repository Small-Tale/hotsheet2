//! The `notifier` capability (docs/38 §38.10, HS2-MSZSQ8): method names and the
//! credential-safe handling of a delivery request.

use std::fmt;

use serde::de::DeserializeOwned;

use crate::{Payload, PluginError, v1};

/// Capability name in the plugin manifest and handshake.
pub const CAPABILITY: &str = "notifier";

pub use crate::v1::notifier_methods as method;

/// Decodes a `notifier` payload. The error never repeats payload contents, which carry
/// resolved credentials and message text.
pub fn decode<T>(payload: &Payload) -> Result<T, PluginError>
where
    T: prost::Message + Default + DeserializeOwned,
{
    payload
        .decode()
        .map_err(|_| PluginError::invalid_argument("malformed notifier payload"))
}

impl fmt::Debug for v1::NotifierDeliverRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut keys: Vec<&str> = self.settings.keys().map(String::as_str).collect();
        keys.sort_unstable();
        formatter
            .debug_struct("NotifierDeliverRequest")
            .field("notifier_id", &self.notifier_id)
            .field("channel_id", &self.channel_id)
            .field("setting_keys", &keys)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for v1::NotifierMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NotifierMessage")
            .field("event", &self.event)
            .field("format", &self.format)
            .field("attachments", &self.attachments.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-MSZSQ8: neither a resolved credential nor message text reaches debug output.
    #[test]
    fn hs2_mszsq8_delivery_debug_omits_settings_and_text() {
        let request = v1::NotifierDeliverRequest {
            notifier_id: "webhook".into(),
            channel_id: "team".into(),
            settings: [(
                "url".to_string(),
                "\"https://hooks.invalid/s3cr3t\"".to_string(),
            )]
            .into_iter()
            .collect(),
            message: Some(v1::NotifierMessage {
                event: "test".into(),
                title: Some("Private title".into()),
                body: "Private body".into(),
                format: "plain".into(),
                ..Default::default()
            }),
        };
        let text = format!("{request:?} {:?}", request.message);
        assert!(text.contains("webhook") && text.contains("url"), "{text}");
        for secret in ["s3cr3t", "Private title", "Private body"] {
            assert!(!text.contains(secret), "{text}");
        }
    }

    #[test]
    fn malformed_payload_errors_omit_input() {
        let payload = Payload::Json(serde_json::json!({"settings": "s3cr3t"}));
        let error = decode::<v1::NotifierDeliverRequest>(&payload).unwrap_err();
        assert_eq!(error.code, crate::code::INVALID_ARGUMENT);
        assert!(!error.message.contains("s3cr3t"));
    }
}
