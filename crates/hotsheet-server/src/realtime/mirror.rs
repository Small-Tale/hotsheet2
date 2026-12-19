//! Mirrors every recorded change event onto its real-time channel (HS2-MA5VQA, docs/40 §40.9).
//!
//! The change ring (`events.rs`) stays authoritative for `/ws/sync` and `/ws/poll` until the
//! clients move to the channels. Each event the ring records is published here too, inside the
//! ring's lock, so each channel's order matches the ring's.
//!
//! Must-deliver events use the topic `store:<store id>`. Latest-value events use
//! `<kind>:<store id>`, so each kind keeps its own current value per store. The table in
//! docs/40 §40.8 assigns kinds to channels. A kind it does not name goes to the `tickets` channel
//! as must-deliver, so a new kind is never silently coalesced away.

use super::{ChannelName, Realtime};
use crate::events::ChangeEvent;

/// How a channel delivers a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// Sequenced, resent from a cursor, never dropped.
    Must,
    /// Only the newest value per topic.
    Latest,
}

/// Host-channel kinds that must arrive: permissions, notifications, and the conversation stream
/// (`turn_event` and `activity` share one ordered sequence in a conversation, §40.8 rule 1).
const HOST_MUST: [&str; 8] = [
    "permission_asked",
    "permission_resolved",
    "permission_rules_changed",
    "notification",
    "notification_acknowledged",
    "turn_event",
    "activity",
    "announce",
];

/// Host-channel kinds where only the newest matters: snapshots and re-read nudges.
const HOST_LATEST: [&str; 11] = [
    "live_state",
    "host_health",
    "provider_usage",
    "drive_provider_usage",
    "terminal_provider_usage",
    // HS2-NAR3Y0: a tool capacity reading changed; clients re-read launch availability.
    "tool_capacity",
    "mcp_presence",
    "standby_settings",
    "feature_settings",
    "browser_grants",
    "pairing_requests",
];

/// The channel and delivery class for `kind` (docs/40 §40.8).
pub(crate) fn route(kind: &str) -> (ChannelName, Delivery) {
    if HOST_MUST.contains(&kind) {
        (ChannelName::Host, Delivery::Must)
    } else if HOST_LATEST.contains(&kind) {
        (ChannelName::Host, Delivery::Latest)
    } else if kind.starts_with("terminal_") {
        (ChannelName::Terminal, Delivery::Must)
    } else {
        (ChannelName::Tickets, Delivery::Must)
    }
}

/// The prefix of every store's must-deliver topic.
pub(crate) const STORE_TOPIC_PREFIX: &str = "store:";

/// The topic a store's must-deliver events use; a client follows a project with it.
pub(crate) fn store_topic(store: &str) -> String {
    format!("{STORE_TOPIC_PREFIX}{store}")
}

/// Publish `event` on its channel.
pub(crate) fn publish(realtime: &Realtime, event: &ChangeEvent) {
    publish_from_ring(realtime, event, None);
}

/// Publish a recorded `event`. A must-deliver event also names the change ring's `epoch`
/// (HS2-5Z8HY5 for the conversation kinds, HS2-44YMZ1 for every kind), so a client keys its replay
/// guard and its ring-cursor ledger by the same server run and cursor whichever transport
/// delivered it. Latest-value snapshots carry no cursor guarantee and stay unchanged.
pub(crate) fn publish_from_ring(realtime: &Realtime, event: &ChangeEvent, epoch: Option<&str>) {
    if matches!(
        event.kind.as_str(),
        "notification" | "notification_acknowledged"
    ) {
        super::host_notifications::publish(realtime, event);
        return;
    }
    if super::host_permissions::is_permission(&event.kind) {
        super::host_permissions::publish(realtime, event);
        return;
    }
    let mut data = match serde_json::to_value(event) {
        Ok(data) => data,
        Err(error) => {
            tracing::warn!(%error, kind = %event.kind, "a change event could not be mirrored");
            return;
        }
    };
    match route(&event.kind) {
        (channel, Delivery::Must) => {
            // HS2-44YMZ1: every recorded must-deliver event names the ring's epoch, so a client
            // keys the change ring's cursor by server run on whichever transport delivered it.
            if let Some(epoch) = epoch {
                data["epoch"] = serde_json::Value::String(epoch.to_owned());
            }
            realtime.publish_must(channel, &store_topic(&event.store), data);
        }
        (channel, Delivery::Latest) => {
            realtime.publish_latest(channel, &format!("{}:{}", event.kind, event.store), data);
        }
    }
}
