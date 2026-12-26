//! Account-free conformance for a `notifier` plugin (HS2-4JVJEV): it must describe at
//! least one notifier with an id, a name and a message format, and a delivery to a
//! notifier it does not serve must be refused without sending anything. No provider is
//! contacted and no credential is read.

use std::sync::Arc;

use crate::PluginHost;
use hotsheet_plugin_protocol::notifier::method;
use hotsheet_plugin_protocol::{code, v1};

/// A notifier id no plugin serves: the refusal case of the check.
const UNSERVED: &str = "hotsheet-verify-unserved";

pub(super) fn check(host: &Arc<PluginHost>, plugin: &str) -> Result<(), String> {
    let reply: v1::NotifierDescribeReply = host
        .call(plugin, method::DESCRIBE.name(), &v1::Empty {}, None)
        .map_err(|error| format!("notifier.Describe: {error}"))?;
    if reply.notifiers.is_empty() {
        return Err("notifier.Describe listed no notifiers".to_owned());
    }
    for notifier in &reply.notifiers {
        if notifier.id.trim().is_empty() || notifier.display_name.trim().is_empty() {
            return Err("notifier.Describe listed a notifier without an id or name".to_owned());
        }
        if notifier.id == UNSERVED {
            return Err(format!(
                "notifier.Describe listed the reserved id {UNSERVED}"
            ));
        }
        if notifier
            .capabilities
            .as_ref()
            .is_none_or(|capabilities| capabilities.formats.is_empty())
        {
            return Err(format!(
                "notifier.Describe listed {:?} without a message format",
                notifier.id
            ));
        }
    }

    // A delivery to a notifier the plugin does not serve: refused, and nothing is sent.
    let request = v1::NotifierDeliverRequest {
        notifier_id: UNSERVED.to_owned(),
        channel_id: "hotsheet-verify".to_owned(),
        settings: Default::default(),
        message: Some(v1::NotifierMessage {
            event: "test".to_owned(),
            severity: "info".to_owned(),
            body: "hotsheet verify".to_owned(),
            format: "plain".to_owned(),
            ..Default::default()
        }),
    };
    match host.call::<_, v1::NotifierDeliverReply>(plugin, method::DELIVER.name(), &request, None) {
        Err(error) if error.code == code::NOT_FOUND || error.code == code::INVALID_ARGUMENT => {
            Ok(())
        }
        Ok(v1::NotifierDeliverReply {
            failure: Some(failure),
            ..
        }) if !failure.retryable => Ok(()),
        Ok(v1::NotifierDeliverReply {
            failure: Some(_), ..
        }) => Err("notifier.Deliver called a refusal of an unserved notifier retryable".to_owned()),
        Ok(_) => Err("notifier.Deliver reported delivering to an unserved notifier".to_owned()),
        Err(error) => Err(format!(
            "notifier.Deliver refused an unserved notifier with {}, not not_found: {error}",
            error.code
        )),
    }
}
