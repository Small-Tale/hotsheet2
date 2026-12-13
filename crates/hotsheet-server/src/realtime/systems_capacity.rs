//! Checkout-bound Systems telemetry (HS2-5K3XFW). The ordinary host channel carries
//! it, but each retained snapshot and its demand belong to one verified checkout.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use hotsheet_orchestration::CAPACITY_RESAMPLE_MS;
use hotsheet_ticketing::orchestration::CapacitySnapshot;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::demand::Demand;
use super::{ChannelName, MAX_TOPIC_LEN};
use crate::AppState;

pub(super) const TOPIC: &str = "systems_capacity";
// Client topic names cannot contain control characters. No wire wildcard matches this namespace.
pub(super) const PRIVATE_PREFIX: &str = "\0systems_capacity:";

/// A capacity poll holds demand only for its actual lifetime, plus the normal inter-request
/// linger. An immediately-answered or canceled request does not leave sampling for its full wait.
pub(super) struct PollDemand<'a> {
    demand: &'a Demand,
    topic: &'a String,
}

impl<'a> PollDemand<'a> {
    pub(super) fn hold(demand: &'a Demand, topic: &'a String) -> Self {
        demand.hold([topic]);
        Self { demand, topic }
    }
}

impl Drop for PollDemand<'_> {
    fn drop(&mut self) {
        self.demand.touch([self.topic], Duration::ZERO);
        self.demand.release([self.topic]);
    }
}

pub(super) async fn scope(
    state: &AppState,
    channel: ChannelName,
    params: &[(String, String)],
) -> Option<String> {
    if channel != ChannelName::Host {
        return None;
    }
    let mut checkouts = params.iter().filter(|(key, _)| key == "checkout");
    let (_, id) = checkouts.next()?;
    if id.is_empty()
        || id.len() + PRIVATE_PREFIX.len() > MAX_TOPIC_LEN
        || checkouts.next().is_some()
    {
        return None;
    }
    let id = id.clone();
    let registry = state.checkout_registry.clone();
    let private_topic = tokio::task::spawn_blocking(move || {
        let checkout = registry.describe(&id).ok()?;
        (checkout.id == id).then(|| format!("{PRIVATE_PREFIX}{id}"))
    })
    .await
    .ok()??;
    ensure_producer(state);
    Some(private_topic)
}

fn ensure_producer(state: &AppState) {
    if !state.realtime.capacity_started.swap(true, Ordering::AcqRel) {
        tokio::spawn(run(state.clone()));
    }
}

async fn run(state: AppState) {
    let hub = state.realtime.hub(ChannelName::Host);
    let mut demand = hub.demand().subscribe();
    let mut published: HashMap<String, Option<String>> = HashMap::new();
    let interval = Duration::from_millis(CAPACITY_RESAMPLE_MS);
    let mut next_sample = Instant::now();
    loop {
        let wanted = hub.demand().wanted_systems_capacity();
        published.retain(|topic, _| {
            let retained = wanted.contains(topic);
            if !retained {
                hub.forget_latest(topic);
            }
            retained
        });
        let due = Instant::now() >= next_sample;
        let requested: Vec<_> = wanted
            .iter()
            .filter(|topic| due || !published.contains_key(*topic))
            .cloned()
            .collect();
        if !requested.is_empty() {
            let state_for_sample = state.clone();
            let runtime = tokio::runtime::Handle::current();
            let Ok(readings) = tokio::task::spawn_blocking(move || {
                let runtime =
                    crate::routes::orchestration::server_runtime(&state_for_sample, runtime);
                requested
                    .into_iter()
                    .map(|topic| {
                        let checkout = topic.strip_prefix(PRIVATE_PREFIX).expect("private topic");
                        let reading = runtime
                            .as_ref()
                            .ok()
                            .and_then(|runtime| runtime.hosted_capacity(checkout, &[]).ok());
                        (topic, reading)
                    })
                    .collect::<Vec<_>>()
            })
            .await
            else {
                return;
            };
            if due {
                next_sample = Instant::now() + interval;
            }
            for (topic, reading) in readings {
                if !hub.demand().wanted(&topic) {
                    continue;
                }
                let version = reading.as_ref().and_then(|reading| reading.version.clone());
                if published.get(&topic) == Some(&version) {
                    continue;
                }
                published.insert(topic.clone(), version);
                let value = reading.map_or_else(|| json!({"state": "unavailable"}), projection);
                hub.publish_latest(&topic, value);
            }
        }
        tokio::select! {
            change = demand.changed() => if change.is_err() { return },
            () = tokio::time::sleep_until(next_sample), if !wanted.is_empty() => {}
            () = state.stopping() => return,
        }
    }
}

fn projection(reading: CapacitySnapshot) -> Value {
    let mut fields = json!({
        "sampled_at_ms": reading.sampled_at_ms,
        "memory": reading.memory,
        "cpu": reading.cpu,
        "disk": reading.disk,
        "tools": reading.tools.map(|tools| tools.into_iter().map(|tool| json!({
            "tool": tool.tool,
            "installed": tool.installed,
            "configured": tool.configured,
        })).collect::<Vec<_>>()),
        "sessions": reading.sessions.map(|sessions| sessions.into_iter().map(|session| json!({
            "session_id": session.session_id,
            "tool": session.tool,
            "busy": session.busy,
        })).collect::<Vec<_>>()),
    });
    if let Some(capabilities) = reading.capabilities {
        fields["capabilities"] = json!(capabilities);
    }
    if let Some(limits) = reading.owner_limits {
        fields["owner_limits"] = json!(limits);
    }
    if let Some(version) = reading.version {
        fields["version"] = json!(version);
    }
    json!({"state": "ready", "capacity": fields})
}
