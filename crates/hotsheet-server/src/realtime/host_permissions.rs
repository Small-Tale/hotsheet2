//! Checkout-owned invalidations for the existing permission and remembered-rule projections, and
//! (HS2-5Z8HY5) the machine-wide permission nudges the browser routes to machine scopes.

use serde_json::json;

use super::{ChannelName, Delta, MAX_TOPIC_LEN, Realtime};
use crate::{AppState, events::ChangeEvent};

pub(super) const TOPIC: &str = "permissions";
pub(super) const PRIVATE_PREFIX: &str = "\0permissions:";
/// HS2-5Z8HY5: every permission event, with its identity, for a verified checkout's browser. The
/// browser knows which checkouts are open, so it assigns machine-scope, ambiguous and unowned
/// identities to their machine scope (HS2-VA5MGY), as the legacy change stream did.
pub(super) const MACHINE_TOPIC: &str = "machine_permissions";
pub(super) const MACHINE_PRIVATE_TOPIC: &str = "\0machine_permissions";

pub(super) fn is_permission(kind: &str) -> bool {
    matches!(
        kind,
        "permission_asked" | "permission_resolved" | "permission_rules_changed"
    )
}

pub(super) fn topic(checkout: &str) -> String {
    format!("{PRIVATE_PREFIX}{checkout}")
}

pub(super) fn publish(realtime: &Realtime, event: &ChangeEvent) {
    if (event.kind == "permission_rules_changed" && !event.id.is_empty())
        || (event.kind != "permission_rules_changed" && event.id.parse::<u64>().is_err())
    {
        return;
    }
    let data = nudge(event);
    // An exact checkout identity also reaches that checkout's own topic.
    if let Some(checkout) = event.store.strip_prefix("checkout:").filter(|id| {
        !id.is_empty() && !id.contains('\0') && id.len() + PRIVATE_PREFIX.len() <= MAX_TOPIC_LEN
    }) {
        realtime.publish_must(ChannelName::Host, &topic(checkout), data.clone());
    }
    let mut machine = data;
    machine["store"] = json!(event.store);
    realtime.publish_must(ChannelName::Host, MACHINE_PRIVATE_TOPIC, machine);
}

/// The nudge both topics carry: the kind, the request id, the change cursor and a known decision.
fn nudge(event: &ChangeEvent) -> serde_json::Value {
    let mut data = json!({"kind": event.kind, "id": event.id, "cursor": event.cursor});
    if event.kind == "permission_resolved"
        && let Some(message) = event.message.as_deref()
        && matches!(
            message,
            "allow"
                | "allow:once"
                | "allow:chat"
                | "allow:session"
                | "allow:always"
                | "deny"
                | "deny:once"
                | "deny:chat"
                | "deny:session"
                | "deny:always"
        )
    {
        data["message"] = json!(message);
    }
    data
}

/// Even an exact subscription may outlive a removed checkout. Reapply the current registered
/// identity when a retained or live frame is available, then replace its private name on the wire.
pub(super) async fn scope_delta(
    state: &AppState,
    checkout: Option<&str>,
    mut delta: Delta,
) -> Delta {
    if !delta.events.iter().any(|event| is_private(&event.topic)) {
        return delta;
    }
    let mut allowed = None;
    if let Some(checkout) = checkout {
        let registry = state.checkout_registry.clone();
        let checkout = checkout.to_owned();
        allowed = tokio::task::spawn_blocking(move || {
            let registered = registry.describe(&checkout).ok()?;
            (registered.id == checkout).then(|| topic(&checkout))
        })
        .await
        .ok()
        .flatten();
    }
    delta.events.retain_mut(|event| {
        if event.topic == MACHINE_PRIVATE_TOPIC {
            // HS2-5Z8HY5: only a connection whose checkout is still registered.
            if allowed.is_none() {
                return false;
            }
            event.topic = MACHINE_TOPIC.into();
            return true;
        }
        if !event.topic.starts_with(PRIVATE_PREFIX) {
            return true;
        }
        if Some(event.topic.as_str()) != allowed.as_deref() {
            return false;
        }
        event.topic = TOPIC.into();
        true
    });
    delta
}

/// Whether `topic` is one of this module's private hub topics.
pub(super) fn is_private(topic: &str) -> bool {
    topic == MACHINE_PRIVATE_TOPIC || topic.starts_with(PRIVATE_PREFIX)
}
