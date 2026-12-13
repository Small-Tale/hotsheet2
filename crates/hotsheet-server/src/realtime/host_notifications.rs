//! Inbox updates are ordered with other host events, with their content kept in the inbox API.

use std::collections::HashSet;

use serde_json::json;

use super::{ChannelName, Delta, Realtime};
use crate::{AppState, events::ChangeEvent, notifications::InboxAudience};

pub(super) const TOPIC: &str = "notifications";
pub(super) const PRIVATE_TOPIC: &str = "\0notifications";

pub(super) fn publish(realtime: &Realtime, event: &ChangeEvent) {
    realtime.publish_must(
        ChannelName::Host,
        PRIVATE_TOPIC,
        json!({"kind": event.kind, "id": event.id}),
    );
}

/// Apply the current inbox policy to one delta before reporting it or deciding whether it woke
/// a long poll. The internal topic never appears on the wire.
pub(super) async fn scope_delta(
    state: &AppState,
    checkout: Option<&str>,
    mut delta: Delta,
) -> Delta {
    if !delta
        .events
        .iter()
        .any(|event| event.topic == PRIVATE_TOPIC)
    {
        return delta;
    }
    let Some(checkout) = checkout else {
        delta.events.retain(|event| event.topic != PRIVATE_TOPIC);
        return delta;
    };

    let ids: HashSet<_> = delta
        .events
        .iter()
        .filter(|event| event.topic == PRIVATE_TOPIC)
        .filter_map(|event| event.data["id"].as_str().map(str::to_owned))
        .collect();
    let state = state.clone();
    let checkout = checkout.to_owned();
    let visible = tokio::task::spawn_blocking(move || {
        let Ok(checkout) = state.checkout_registry.describe(&checkout) else {
            return HashSet::new();
        };
        let audience = InboxAudience::for_checkout(&state, checkout);
        state.notifications.visible_ids(&ids, &audience)
    })
    .await
    .unwrap_or_default();
    delta.events.retain_mut(|event| {
        if event.topic != PRIVATE_TOPIC {
            return true;
        }
        if !event.data["id"]
            .as_str()
            .is_some_and(|id| visible.contains(id))
        {
            return false;
        }
        event.topic = TOPIC.to_owned();
        true
    });
    delta
}
