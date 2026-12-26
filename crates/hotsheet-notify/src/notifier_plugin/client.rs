//! The host side of `notifier` (HS2-MSZSQ8): a [`Notifier`] whose delivery runs in a
//! plugin process under the plugin host's supervisor. Rendering, settings resolution,
//! retries and the delivery log stay with the caller (the dispatcher), unchanged.

use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::PluginHost;
use hotsheet_plugin_protocol::notifier::method;
use hotsheet_plugin_protocol::{PluginError, code, v1};

use super::wire;
use crate::capability::{NotifierDescriptor, NotifierSource};
use crate::notifier::{DeliveryError, Notifier};
use crate::render::Rendered;
use crate::settings::Resolved;

/// How long a delivery may take by default: the longest legacy external notifier timeout
/// (300 s) plus a grace, since a plugin notifier enforces its own provider timeouts.
pub const DELIVER_DEADLINE: Duration = Duration::from_secs(330);
/// Added to a channel's own `timeout_seconds` setting when that is longer.
const DEADLINE_GRACE: Duration = Duration::from_secs(30);

/// One notifier served by a registered `notifier` plugin.
pub struct PluginNotifier {
    host: Arc<PluginHost>,
    plugin: String,
    descriptor: NotifierDescriptor,
}

/// The notifiers `plugin` (a registered, approved `notifier` plugin) serves, as host
/// notifiers listed under `source`. Starting the plugin is the supervisor's: an
/// unapproved or changed package is refused before it runs.
pub fn describe(
    host: &Arc<PluginHost>,
    plugin: &str,
    source: &NotifierSource,
) -> Result<Vec<PluginNotifier>, PluginError> {
    let reply: v1::NotifierDescribeReply =
        host.call(plugin, method::DESCRIBE.name(), &v1::Empty {}, None)?;
    reply
        .notifiers
        .iter()
        .map(|description| {
            wire::descriptor(description, source.clone())
                .map(|descriptor| PluginNotifier {
                    host: Arc::clone(host),
                    plugin: plugin.to_string(),
                    descriptor,
                })
                .map_err(|error| {
                    PluginError::invalid_argument(format!(
                        "notifier plugin {plugin} described {error}"
                    ))
                })
        })
        .collect()
}

impl PluginNotifier {
    /// The plugin that delivers for this notifier.
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    fn deadline(settings: &Resolved) -> Duration {
        settings
            .number("timeout_seconds")
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(|seconds| Duration::from_secs_f64(seconds.min(86_400.0)) + DEADLINE_GRACE)
            .map_or(DELIVER_DEADLINE, |own| own.max(DELIVER_DEADLINE))
    }
}

/// A protocol failure as a delivery error. A process that is down, slow or restarting may
/// work on the next attempt; a refused or malformed request will not.
fn protocol_failure(plugin: &str, error: &PluginError) -> DeliveryError {
    let message = format!("notifier plugin {plugin}: {}", error.message);
    match error.code.as_str() {
        code::UNAVAILABLE
        | code::DEADLINE_EXCEEDED
        | code::RATE_LIMITED
        | code::INTERNAL
        | code::CANCELLED => DeliveryError::retryable(message),
        _ => DeliveryError::permanent(message),
    }
}

impl Notifier for PluginNotifier {
    fn descriptor(&self) -> &NotifierDescriptor {
        &self.descriptor
    }

    fn deliver(
        &self,
        channel: &str,
        rendered: &Rendered,
        settings: &Resolved,
    ) -> Result<Option<String>, DeliveryError> {
        let request = v1::NotifierDeliverRequest {
            notifier_id: self.descriptor.id.clone(),
            channel_id: channel.to_string(),
            settings: wire::settings(settings),
            message: Some(wire::message(rendered)),
        };
        let secrets = wire::secret_values(&self.descriptor.settings, settings);
        let reply: v1::NotifierDeliverReply = self
            .host
            .call_with_secrets(
                &self.plugin,
                method::DELIVER.name(),
                &request,
                &secrets,
                Some(Self::deadline(settings)),
            )
            .map_err(|error| protocol_failure(&self.plugin, &error))?;
        match reply.failure {
            None => Ok(reply.message_id),
            Some(failure) if failure.retryable => Err(DeliveryError::retryable(failure.message)),
            Some(failure) => Err(DeliveryError::permanent(failure.message)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn protocol_failures_retry_only_transient_codes() {
        for transient in [
            code::UNAVAILABLE,
            code::DEADLINE_EXCEEDED,
            code::RATE_LIMITED,
            code::INTERNAL,
            code::CANCELLED,
        ] {
            let error = protocol_failure("p", &PluginError::new(transient, "x"));
            assert!(error.retryable, "{transient}");
            assert_eq!(error.message, "notifier plugin p: x");
        }
        for permanent in [
            code::NOT_FOUND,
            code::UNSUPPORTED,
            code::INVALID_ARGUMENT,
            code::AUTHENTICATION,
        ] {
            assert!(!protocol_failure("p", &PluginError::new(permanent, "x")).retryable);
        }
    }

    #[test]
    fn deadline_covers_a_longer_channel_timeout() {
        let mut settings = Resolved::default();
        assert_eq!(PluginNotifier::deadline(&settings), DELIVER_DEADLINE);
        settings.0.insert("timeout_seconds".into(), json!(60));
        assert_eq!(PluginNotifier::deadline(&settings), DELIVER_DEADLINE);
        settings.0.insert("timeout_seconds".into(), json!(600));
        assert_eq!(
            PluginNotifier::deadline(&settings),
            Duration::from_secs(630)
        );
        settings.0.insert("timeout_seconds".into(), json!(-1));
        assert_eq!(PluginNotifier::deadline(&settings), DELIVER_DEADLINE);
    }
}
