//! The checkout-bound orchestration run events on the `tickets` channel (HS2-MV2YGD, docs/40
//! §40.13). They replace the web client's run-events cursor long poll. The run-events route is
//! machine-local, so the topic shares the verified checkout scope of the target lines and the
//! timeline: only a caller with this machine's secret that names one registered checkout follows
//! it, and each event, retained head and demand belong to that checkout's private topic.
//!
//! Each journal entry is an ordered must-deliver event, so a reconnecting client gets every one
//! it missed from the resend ring. The same topic's latest value is the journal head the reader
//! has published up to, so a new follower learns of entries recorded before it subscribed and
//! reads them from the HTTP route.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::orchestration_target_lines::Scope;
use super::{ChannelName, Topics};
use crate::AppState;

pub(super) const TOPIC: &str = "orchestration_run_events";
// Client topic names cannot contain control characters. No wire wildcard matches this namespace.
pub(super) const PRIVATE_PREFIX: &str = "\0orchestration_run_events:";

/// How long one producer read waits for the next event. A reader whose last follower left ends
/// after at most this wait.
const READ_WAIT_MS: u64 = 15_000;
/// The journal page the reader asks for; the route caps it at its own maximum.
const PAGE: u64 = 500;
/// The bounded backoff after a failed read: 1 second doubling to 30 seconds.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The verified checkout's private run-events topic.
fn private_topic(scope: &Scope) -> String {
    format!("{PRIVATE_PREFIX}{}", scope.checkout())
}

pub(super) fn is_private(topic: &str) -> bool {
    topic.starts_with(PRIVATE_PREFIX)
}

/// Whether the wire `topics` follow the run events under `scope`. Wildcards never match them.
pub(super) fn wanted(topics: &Topics, scope: Option<&Scope>) -> bool {
    scope.is_some() && topics.iter().any(|topic| topic == TOPIC)
}

/// The hub topics for wire `topics`: a followed `orchestration_run_events` becomes its private one.
pub(super) fn hub_topics(authorized: Topics, wire: &Topics, scope: Option<&Scope>) -> Topics {
    match scope {
        Some(scope) if wanted(wire, Some(scope)) => {
            authorized.with_private_topic(TOPIC, &private_topic(scope))
        }
        _ => authorized,
    }
}

/// A client's `seen` head version, keyed by its private topic. A client cannot name a private
/// topic itself.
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

/// Deliver private events under the wire topic. Only an exact, verified subscription holds the
/// private topic, so the events in a delta are already that follower's own.
pub(super) fn name_events_for_client(events: &mut [super::MustEvent]) {
    for event in events.iter_mut().filter(|event| is_private(&event.topic)) {
        TOPIC.clone_into(&mut event.topic);
    }
}

/// Start the demand-driven producer once a connection verified a checkout scope.
pub(super) fn ensure_producer(state: &AppState) {
    if !state
        .realtime
        .run_events_started
        .swap(true, Ordering::AcqRel)
    {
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
                // The head belongs to that reader; a later one publishes its own.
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

/// One page of the run-events route: its entries, the cursor to continue from, and whether more
/// retained entries follow at once.
struct Page {
    entries: Vec<Value>,
    cursor: u64,
    more: bool,
}

fn page(value: &Value) -> Option<Page> {
    Some(Page {
        entries: value.get("entries")?.as_array()?.clone(),
        cursor: value.get("cursor")?.as_u64()?,
        more: value.get("more").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Read the owner's journal head, then wait for each next page, publishing every entry in order.
async fn read_loop(state: AppState, topic: String, cancelled: Arc<AtomicBool>) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let owner = topic.strip_prefix(PRIVATE_PREFIX).expect("private topic");
    // The cursor this reader has published up to; `None` until the head is known.
    let mut cursor: Option<u64> = None;
    // Where the search for the head continues.
    let mut scan = 0;
    let mut published: Option<u64> = None;
    let mut unavailable = false;
    let mut retry = FIRST_RETRY;
    while !cancelled.load(Ordering::Acquire) {
        let (after, scanning) = cursor.map_or((scan, true), |cursor| (cursor, false));
        // Finding the head skips the existing entries without a wait; a follower reads them over HTTP.
        let wait = if scanning { 0 } else { READ_WAIT_MS };
        let read = crate::routes::orchestration::read_value(
            &state,
            format!(
                "/checkouts/{owner}/orchestration/run-events?after={after}&limit={PAGE}&wait_ms={wait}"
            ),
        );
        let outcome = tokio::select! {
            outcome = read => outcome,
            () = state.stopping() => return,
        };
        if cancelled.load(Ordering::Acquire) {
            return;
        }
        let Some(page) = outcome.ok().as_ref().and_then(page) else {
            // The client reads the run events over HTTP, which reports why it cannot.
            if !unavailable {
                hub.publish_latest(&topic, json!({"state": "unavailable"}));
                unavailable = true;
                published = None;
            }
            backoff(&state, &mut retry).await;
            continue;
        };
        retry = FIRST_RETRY;
        let next = page.cursor.max(after);
        if scanning && page.more {
            scan = next;
            continue;
        }
        if !scanning {
            let mut previous = after;
            for entry in page.entries {
                let Some(seq) = entry.get("seq").and_then(Value::as_u64) else {
                    continue;
                };
                hub.publish_must(
                    &topic,
                    json!({"after": previous, "cursor": seq, "event": entry}),
                );
                previous = seq;
            }
        }
        cursor = Some(next);
        if page.more {
            continue;
        }
        if unavailable || published != cursor {
            unavailable = false;
            published = cursor;
            hub.publish_latest(&topic, json!({"state": "ready", "cursor": cursor}));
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
    fn hs2_mv2ygd_only_a_verified_scope_follows_the_private_run_events() {
        let wire = topics(&[TOPIC, "*", "orchestration_*"]);
        assert!(!wanted(&wire, None));
        assert_eq!(hub_topics(wire.clone(), &wire, None), wire);
        let scoped = hub_topics(wire.clone(), &wire, Some(&launch()));
        assert!(
            scoped
                .iter()
                .any(|topic| topic == "\0orchestration_run_events:launch-0123456789ab")
        );
        assert!(!scoped.iter().any(|topic| topic == TOPIC));
        // A wildcard never covers the private namespace.
        assert!(!scoped.matches("\0orchestration_run_events:other-0123456789ab"));
        let only_wildcards = topics(&["*", "orchestration_*", "orchestration_run_events:other"]);
        assert!(!wanted(&only_wildcards, Some(&launch())));
        assert_eq!(
            hub_topics(only_wildcards.clone(), &only_wildcards, Some(&launch())),
            only_wildcards
        );
    }

    #[test]
    fn hs2_mv2ygd_seen_maps_to_the_private_topic_and_forged_ones_are_dropped() {
        let seen = HashMap::from([
            (TOPIC.to_owned(), 3),
            ("\0orchestration_run_events:other".to_owned(), 9),
            ("summary".to_owned(), 2),
        ]);
        assert_eq!(
            hub_seen(seen.clone(), Some(&launch())),
            HashMap::from([
                (
                    "\0orchestration_run_events:launch-0123456789ab".to_owned(),
                    3
                ),
                ("summary".to_owned(), 2),
            ])
        );
        let unscoped = hub_seen(seen, None);
        assert!(!unscoped.keys().any(|topic| is_private(topic)));
        assert_eq!(unscoped.len(), 2);
    }

    #[test]
    fn hs2_mv2ygd_private_events_are_delivered_under_the_wire_topic() {
        let mut events = vec![
            super::super::MustEvent {
                seq: 1,
                topic: "\0orchestration_run_events:launch-0123456789ab".into(),
                data: json!({"cursor": 4}),
            },
            super::super::MustEvent {
                seq: 2,
                topic: "store:SYN".into(),
                data: json!({}),
            },
        ];
        name_events_for_client(&mut events);
        assert_eq!(events[0].topic, TOPIC);
        assert_eq!(events[1].topic, "store:SYN");
    }

    #[test]
    fn hs2_mv2ygd_a_page_needs_entries_and_a_cursor() {
        let read = page(&json!({"entries": [{"seq": 2}], "cursor": 2, "more": true})).unwrap();
        assert_eq!((read.entries.len(), read.cursor, read.more), (1, 2, true));
        let read = page(&json!({"entries": [], "cursor": 0})).unwrap();
        assert!(!read.more);
        assert!(page(&json!({"cursor": 1})).is_none());
        assert!(page(&json!({"entries": []})).is_none());
    }
}
