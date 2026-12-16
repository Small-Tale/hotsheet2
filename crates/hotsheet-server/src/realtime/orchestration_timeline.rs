//! The checkout-bound orchestration timeline on the `tickets` channel (HS2-MA5VQA, docs/40
//! §40.12). It replaces the web client's timeline long poll. The timeline route is machine-local,
//! so only a caller with this machine's secret may follow it, and each retained snapshot and its
//! demand belong to one verified checkout.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hotsheet_ticketing::orchestration::valid_identifier;
use serde_json::{Value, json};

use super::orchestration_target_lines::Scope;
use super::{ChannelName, Topics};
use crate::AppState;

pub(super) const TOPIC: &str = "orchestration_timeline";
// Client topic names cannot contain control characters. No wire wildcard matches this namespace.
pub(super) const PRIVATE_PREFIX: &str = "\0orchestration_timeline:";

/// How long one producer read waits for the timeline to change. A reader whose last follower
/// left ends after at most this wait.
const READ_WAIT_MS: u64 = 15_000;
/// The bounded backoff after a failed read: 1 second doubling to 30 seconds.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The verified checkout's private timeline topic. The scope is HS2-PYP3P1's: a machine-secret
/// caller that names exactly one registered checkout on the `tickets` channel.
fn private_topic(scope: &Scope) -> String {
    format!("{PRIVATE_PREFIX}{}", scope.checkout())
}

pub(super) fn is_private(topic: &str) -> bool {
    topic.starts_with(PRIVATE_PREFIX)
}

/// Whether the wire `topics` follow the timeline under `scope`. Wildcards never match it.
pub(super) fn wanted(topics: &Topics, scope: Option<&Scope>) -> bool {
    scope.is_some() && topics.iter().any(|topic| topic == TOPIC)
}

/// The hub topics for wire `topics`: a followed `orchestration_timeline` becomes its private one.
pub(super) fn hub_topics(authorized: Topics, wire: &Topics, scope: Option<&Scope>) -> Topics {
    match scope {
        Some(scope) if wanted(wire, Some(scope)) => {
            authorized.with_private_topic(TOPIC, &private_topic(scope))
        }
        _ => authorized,
    }
}

/// A client's `seen` version for the timeline, keyed by its private topic. A client cannot name a
/// private topic itself.
pub(super) fn hub_seen(
    mut seen: HashMap<String, u64>,
    scope: Option<&Scope>,
) -> HashMap<String, u64> {
    seen.retain(|topic, _| !is_private(topic));
    if let Some(scope) = scope
        && let Some(version) = seen.remove(TOPIC)
    {
        seen.insert(private_topic(scope), version);
    }
    seen
}

/// Start the demand-driven producer once a connection verified a checkout scope.
pub(super) fn ensure_producer(state: &AppState) {
    if !state.realtime.timeline_started.swap(true, Ordering::AcqRel) {
        tokio::spawn(run(state.clone()));
    }
}

/// Start one reader per wanted owner and cancel a reader whose owner nobody follows any more.
async fn run(state: AppState) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let mut demand = hub.demand().subscribe();
    let mut readers: HashMap<String, Arc<AtomicBool>> = HashMap::new();
    loop {
        let wanted = hub.demand().wanted_private(PRIVATE_PREFIX);
        readers.retain(|topic, cancelled| {
            let retained = wanted.contains(topic);
            if !retained {
                cancelled.store(true, Ordering::Release);
                hub.forget_latest(topic);
            }
            retained
        });
        for topic in wanted {
            if !readers.contains_key(&topic) {
                let cancelled = Arc::new(AtomicBool::new(false));
                readers.insert(topic.clone(), cancelled.clone());
                tokio::spawn(read_loop(state.clone(), topic, cancelled));
            }
        }
        // A long poll's demand lapses without a release, so recheck at the soonest lapse.
        let recheck = !readers.is_empty();
        tokio::select! {
            change = demand.changed() => if change.is_err() { return },
            () = tokio::time::sleep(super::demand::POLL_LINGER), if recheck => {}
            () = state.stopping() => {
                for cancelled in readers.values() {
                    cancelled.store(true, Ordering::Release);
                }
                return;
            }
        }
    }
}

/// Read the owner's timeline, then wait for its next version, publishing each new one.
async fn read_loop(state: AppState, topic: String, cancelled: Arc<AtomicBool>) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let owner = topic.strip_prefix(PRIVATE_PREFIX).expect("private topic");
    let mut version: Option<String> = None;
    let mut unavailable = false;
    let mut retry = FIRST_RETRY;
    while !cancelled.load(Ordering::Acquire) {
        let query = version.as_deref().map_or_else(String::new, |after| {
            format!("?after={after}&wait_ms={READ_WAIT_MS}")
        });
        let read = crate::routes::orchestration::read_value(
            &state,
            format!("/checkouts/{owner}/orchestration/timeline{query}"),
        );
        let outcome = tokio::select! {
            outcome = read => outcome,
            () = state.stopping() => return,
        };
        if cancelled.load(Ordering::Acquire) {
            return;
        }
        match outcome {
            Ok(timeline) => {
                retry = FIRST_RETRY;
                unavailable = false;
                let next = timeline
                    .get("version")
                    .and_then(Value::as_str)
                    .filter(|next| valid_identifier(next).is_ok())
                    .map(str::to_owned);
                if next.is_some() && next == version {
                    continue;
                }
                hub.publish_latest(&topic, json!({"state": "ready", "timeline": timeline}));
                if next.is_none() {
                    // A version this reader cannot pass back would answer at once forever.
                    version = None;
                    backoff(&state, &mut retry).await;
                } else {
                    version = next;
                }
            }
            Err(_) => {
                // The client reads the timeline over HTTP, which reports why it cannot.
                if !unavailable {
                    hub.publish_latest(&topic, json!({"state": "unavailable"}));
                    unavailable = true;
                }
                version = None;
                backoff(&state, &mut retry).await;
            }
        }
    }
}

async fn backoff(state: &AppState, retry: &mut Duration) {
    tokio::select! {
        () = tokio::time::sleep(*retry) => {}
        () = state.stopping() => {}
    }
    *retry = (*retry * 2).min(LAST_RETRY);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> Scope {
        Scope::for_test("launch-0123456789ab")
    }

    fn topics(names: &[&str]) -> Topics {
        Topics::new(names.iter().map(|name| (*name).to_owned())).unwrap()
    }

    #[test]
    fn hs2_ma5vqa_only_a_verified_scope_follows_the_private_timeline() {
        let wire = topics(&[TOPIC, "*", "orchestration_*"]);
        assert!(!wanted(&wire, None));
        assert_eq!(hub_topics(wire.clone(), &wire, None), wire);
        let scoped = hub_topics(wire.clone(), &wire, Some(&launch()));
        assert!(
            scoped
                .iter()
                .any(|topic| topic == "\0orchestration_timeline:launch-0123456789ab")
        );
        assert!(!scoped.iter().any(|topic| topic == TOPIC));
        let only_wildcards = topics(&["*", "orchestration_*", "orchestration_timeline:other"]);
        assert!(!wanted(&only_wildcards, Some(&launch())));
        assert_eq!(
            hub_topics(only_wildcards.clone(), &only_wildcards, Some(&launch())),
            only_wildcards
        );
    }

    #[test]
    fn hs2_ma5vqa_seen_maps_to_the_private_topic_and_forged_ones_are_dropped() {
        let seen = HashMap::from([
            (TOPIC.to_owned(), 3),
            ("\0orchestration_timeline:other".to_owned(), 9),
            ("summary".to_owned(), 2),
        ]);
        assert_eq!(
            hub_seen(seen.clone(), Some(&launch())),
            HashMap::from([
                ("\0orchestration_timeline:launch-0123456789ab".to_owned(), 3),
                ("summary".to_owned(), 2),
            ])
        );
        let unscoped = hub_seen(seen, None);
        assert!(!unscoped.keys().any(|topic| is_private(topic)));
        assert_eq!(unscoped.len(), 2);
    }
}
