//! The plugin side of `notifier` (HS2-MSZSQ8): serve `Describe` and `Deliver` with the same
//! notifier code the host runs in process.

use hotsheet_plugin_protocol::notifier::{self, method};
use hotsheet_plugin_protocol::serve::{CallContext, Handler};
use hotsheet_plugin_protocol::{Payload, PluginError, code, v1};

use super::wire;
use crate::registry::Registry;

/// Answers `notifier.Describe` and `notifier.Deliver` for the notifiers of a [`Registry`].
pub struct NotifierHandler {
    registry: Registry,
}

impl NotifierHandler {
    /// Serves the given notifiers. The first-party `hs-notifier` passes the live built-ins.
    pub fn new(registry: Registry) -> NotifierHandler {
        NotifierHandler { registry }
    }

    fn describe(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let _: v1::Empty = notifier::decode(request)?;
        Ok(ctx.reply(&v1::NotifierDescribeReply {
            notifiers: self
                .registry
                .descriptors()
                .iter()
                .map(wire::description)
                .collect(),
        }))
    }

    fn deliver(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::NotifierDeliverRequest = notifier::decode(request)?;
        let notifier = self.registry.get(&request.notifier_id).ok_or_else(|| {
            PluginError::new(
                code::NOT_FOUND,
                format!("this plugin serves no notifier {:?}", request.notifier_id),
            )
        })?;
        let message = request
            .message
            .as_ref()
            .ok_or_else(|| PluginError::invalid_argument("missing message"))?;
        let rendered = wire::rendered(message).map_err(PluginError::invalid_argument)?;
        let resolved = wire::resolved(&request.settings).map_err(PluginError::invalid_argument)?;
        let reply = match notifier.deliver(&request.channel_id, &rendered, &resolved) {
            Ok(message_id) => v1::NotifierDeliverReply {
                message_id,
                failure: None,
            },
            Err(error) => v1::NotifierDeliverReply {
                message_id: None,
                failure: Some(v1::NotifierDeliveryFailure {
                    message: error.message,
                    retryable: error.retryable,
                }),
            },
        };
        Ok(ctx.reply(&reply))
    }
}

impl Handler for NotifierHandler {
    fn call(
        &self,
        name: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::DESCRIBE.name() {
            self.describe(&request, ctx)
        } else if name == method::DELIVER.name() {
            self.deliver(&request, ctx)
        } else {
            Err(PluginError::unsupported(name))
        }
    }
}
