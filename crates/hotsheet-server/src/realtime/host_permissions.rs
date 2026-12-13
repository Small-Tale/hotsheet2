//! Checkout-owned invalidations for the existing permission and remembered-rule projections.

use serde_json::json;

use super::{ChannelName, Delta, MAX_TOPIC_LEN, Realtime};
use crate::{AppState, events::ChangeEvent};

pub(super) const TOPIC: &str = "permissions";
pub(super) const PRIVATE_PREFIX: &str = "\0permissions:";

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
    // Ambiguous legacy aliases stay on the change stream, where the browser knows which
    // checkouts are open and can assign unowned requests to the machine (HS2-VA5MGY).
    let Some(checkout) = event.store.strip_prefix("checkout:").filter(|id| {
        !id.is_empty() && !id.contains('\0') && id.len() + PRIVATE_PREFIX.len() <= MAX_TOPIC_LEN
    }) else {
        return;
    };
    if (event.kind == "permission_rules_changed" && !event.id.is_empty())
        || (event.kind != "permission_rules_changed" && event.id.parse::<u64>().is_err())
    {
        return;
    }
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
    realtime.publish_must(ChannelName::Host, &topic(checkout), data);
}

/// Even an exact subscription may outlive a removed checkout. Reapply the current registered
/// identity when a retained or live frame is available, then replace its private name on the wire.
pub(super) async fn scope_delta(
    state: &AppState,
    checkout: Option<&str>,
    mut delta: Delta,
) -> Delta {
    if !delta
        .events
        .iter()
        .any(|event| event.topic.starts_with(PRIVATE_PREFIX))
    {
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
