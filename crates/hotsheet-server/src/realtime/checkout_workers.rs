//! A checkout's worker views on the `tickets` channel (HS2-RK9DY5, docs/40 §40.14). They replace
//! the web client's per-source `GET /checkouts/{checkout}/workers` cursor long poll.
//!
//! Unlike the orchestration topics, the worker view is ordinary authenticated project data: the
//! HTTP route admits this machine's secret, a device certificate and a remote browser session. So
//! the scope is any caller `/rt` authenticated that names one `checkout` registered under exactly
//! that id, and the route's own read decides the rest: each read resolves the linked Git source
//! and revalidates it (`routes::checkout_workers::read_view`). The connection rechecks a remote
//! session and a certificate's read grant before it delivers a worker value.
//!
//! - `checkout_workers:<connection_id>` is the default view of one linked Git source.
//! - `checkout_workers_past:<connection_id>` also lists past workers (HS2-CPBSG9's
//!   `include_past`).
//!
//! A value is `{"state":"ready","view":…}` with the route's shape, or `{"state":"unavailable"}`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hotsheet_ticketing::orchestration::valid_identifier;
use serde_json::json;

use super::{ChannelName, Topics};
use crate::AppState;

/// The family a host advertises in `available_topics`.
pub(super) const TOPIC: &str = "checkout_workers";
const WIRE_PREFIX: &str = "checkout_workers:";
const PAST_WIRE_PREFIX: &str = "checkout_workers_past:";
// Client topic names cannot contain control characters. No wire wildcard matches these namespaces.
const PRIVATE_PREFIX: &str = "\0checkout_workers:";
const PAST_PRIVATE_PREFIX: &str = "\0checkout_workers_past:";

/// How long one producer read waits for the view to change. A cancelled reader ends at once.
const READ_WAIT: Duration = Duration::from_secs(15);
/// The bounded backoff after a failed read: 1 second doubling to 30 seconds.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The registered checkout a `tickets` connection follows worker views for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scope {
    checkout: String,
}

impl Scope {
    #[cfg(test)]
    pub(super) fn for_test(checkout: &str) -> Self {
        Self {
            checkout: checkout.to_owned(),
        }
    }
}

/// The checkout `params` names once, when it is a plain identifier registered under exactly that
/// id. HS2-PYP3P1's machine-local scope verifies its checkout the same way.
pub(super) async fn registered_checkout(
    state: &AppState,
    params: &[(String, String)],
) -> Option<String> {
    let mut checkouts = params.iter().filter(|(key, _)| key == "checkout");
    let (_, id) = checkouts.next()?;
    if valid_identifier(id).is_err() || checkouts.next().is_some() {
        return None;
    }
    let id = id.clone();
    let registry = state.checkout_registry.clone();
    tokio::task::spawn_blocking(move || {
        let checkout = registry.describe(&id).ok()?;
        (checkout.id == id).then_some(id)
    })
    .await
    .ok()?
}

/// The worker scope of a `tickets` connection from any authenticated caller. The caller's own
/// authorization is the `/rt` route's, rechecked before each delivery.
pub(super) async fn scope(
    state: &AppState,
    channel: ChannelName,
    params: &[(String, String)],
) -> Option<Scope> {
    if channel != ChannelName::Tickets {
        return None;
    }
    let checkout = registered_checkout(state, params).await?;
    ensure_producer(state);
    Some(Scope { checkout })
}

/// The private topic a wire topic follows under `scope`, if it is a worker topic.
fn private_topic(wire: &str, scope: &Scope) -> Option<String> {
    let (prefix, connection) = if let Some(connection) = wire.strip_prefix(PAST_WIRE_PREFIX) {
        (PAST_PRIVATE_PREFIX, connection)
    } else {
        (PRIVATE_PREFIX, wire.strip_prefix(WIRE_PREFIX)?)
    };
    valid_identifier(connection)
        .is_ok()
        .then(|| format!("{prefix}{}:{connection}", scope.checkout))
}

pub(super) fn is_private(topic: &str) -> bool {
    topic.starts_with(PRIVATE_PREFIX) || topic.starts_with(PAST_PRIVATE_PREFIX)
}

/// The wire name a private topic is delivered under.
pub(super) fn public_topic(private: &str) -> Option<String> {
    let (wire, rest) = if let Some(rest) = private.strip_prefix(PAST_PRIVATE_PREFIX) {
        (PAST_WIRE_PREFIX, rest)
    } else {
        (WIRE_PREFIX, private.strip_prefix(PRIVATE_PREFIX)?)
    };
    let (_, connection) = rest.split_once(':')?;
    Some(format!("{wire}{connection}"))
}

/// Whether the wire `topics` follow any worker view under `scope`. Wildcards never match one.
pub(super) fn wanted(topics: &Topics, scope: Option<&Scope>) -> bool {
    scope.is_some_and(|scope| {
        topics
            .iter()
            .any(|wire| private_topic(wire, scope).is_some())
    })
}

/// The hub topics for wire `topics`: each followed worker topic becomes its private one.
pub(super) fn hub_topics(authorized: Topics, wire: &Topics, scope: Option<&Scope>) -> Topics {
    let Some(scope) = scope else {
        return authorized;
    };
    wire.iter().fold(authorized, |topics, topic| {
        match private_topic(topic, scope) {
            Some(private) => topics.with_private_topic(topic, &private),
            None => topics,
        }
    })
}

/// A client's `seen` versions keyed by private topic. A client cannot name a private topic itself.
pub(super) fn hub_seen(
    mut seen: HashMap<String, u64>,
    scope: Option<&Scope>,
) -> HashMap<String, u64> {
    seen.retain(|topic, _| !is_private(topic));
    if let Some(scope) = scope {
        let wire: Vec<String> = seen
            .keys()
            .filter(|topic| private_topic(topic, scope).is_some())
            .cloned()
            .collect();
        for topic in wire {
            if let (Some(version), Some(private)) =
                (seen.remove(&topic), private_topic(&topic, scope))
            {
                seen.insert(private, version);
            }
        }
    }
    seen
}

fn ensure_producer(state: &AppState) {
    if !state.realtime.workers_started.swap(true, Ordering::AcqRel) {
        tokio::spawn(run(state.clone()));
    }
}

/// A reader's stop signal: set, then wake a read in progress.
#[derive(Default)]
struct Cancel {
    stopped: AtomicBool,
    wake: tokio::sync::Notify,
}

impl Cancel {
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake.notify_one();
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

/// Start one reader per wanted topic and stop a reader whose topic nobody follows any more.
async fn run(state: AppState) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let mut demand = hub.demand().subscribe();
    let mut readers: HashMap<String, Arc<Cancel>> = HashMap::new();
    loop {
        let mut wanted = hub.demand().wanted_private(PRIVATE_PREFIX);
        wanted.extend(hub.demand().wanted_private(PAST_PRIVATE_PREFIX));
        readers.retain(|topic, cancel| {
            let retained = wanted.contains(topic);
            if !retained {
                cancel.stop();
                hub.forget_latest(topic);
            }
            retained
        });
        for topic in wanted {
            if !readers.contains_key(&topic) {
                let cancel = Arc::new(Cancel::default());
                readers.insert(topic.clone(), cancel.clone());
                tokio::spawn(read_loop(state.clone(), topic, cancel));
            }
        }
        // A long poll's demand lapses without a release, so recheck at the soonest lapse.
        let recheck = !readers.is_empty();
        tokio::select! {
            change = demand.changed() => if change.is_err() { return },
            () = tokio::time::sleep(super::demand::POLL_LINGER), if recheck => {}
            () = state.stopping() => {
                for cancel in readers.values() {
                    cancel.stop();
                }
                return;
            }
        }
    }
}

/// The checkout, source and variant a private topic names.
fn parse_private(topic: &str) -> Option<(&str, &str, bool)> {
    let (rest, include_past) = match topic.strip_prefix(PAST_PRIVATE_PREFIX) {
        Some(rest) => (rest, true),
        None => (topic.strip_prefix(PRIVATE_PREFIX)?, false),
    };
    let (checkout, connection) = rest.split_once(':')?;
    Some((checkout, connection, include_past))
}

/// Read the source's view, then wait on its cursor for the next one, publishing each new cursor.
async fn read_loop(state: AppState, topic: String, cancel: Arc<Cancel>) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let Some((checkout, connection, include_past)) = parse_private(&topic) else {
        return;
    };
    let mut cursor: Option<String> = None;
    let mut unavailable = false;
    let mut retry = FIRST_RETRY;
    while !cancel.stopped() {
        let wait = if cursor.is_some() {
            READ_WAIT
        } else {
            Duration::ZERO
        };
        let read = crate::routes::checkout_workers::read_view(
            &state,
            checkout,
            connection,
            cursor.clone(),
            wait,
            include_past,
        );
        // Dropping the read on a stop also cancels the route's blocking cursor watch.
        let outcome = tokio::select! {
            outcome = read => outcome,
            () = cancel.wake.notified() => return,
            () = state.stopping() => return,
        };
        if cancel.stopped() {
            return;
        }
        match outcome {
            Ok(view) => {
                retry = FIRST_RETRY;
                unavailable = false;
                if cursor.as_deref() == Some(view.cursor.as_str()) {
                    continue;
                }
                cursor = Some(view.cursor.clone());
                hub.publish_latest(&topic, json!({"state": "ready", "view": view}));
            }
            Err(_) => {
                // The client reads the route over HTTP, which reports why it cannot.
                if !unavailable {
                    hub.publish_latest(&topic, json!({"state": "unavailable"}));
                    unavailable = true;
                }
                cursor = None;
                tokio::select! {
                    () = tokio::time::sleep(retry) => {}
                    () = cancel.wake.notified() => return,
                    () = state.stopping() => return,
                }
                retry = (retry * 2).min(LAST_RETRY);
            }
        }
    }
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
    fn hs2_rk9dy5_only_exact_source_topics_under_a_scope_follow_private_views() {
        let wire = topics(&[
            "checkout_workers:git-1",
            "checkout_workers_past:git-1",
            "checkout_workers:*",
            "checkout_workers*",
            "*",
            "checkout_workers:bad:id",
            "checkout_workers:",
        ]);
        assert!(!wanted(&wire, None));
        assert_eq!(hub_topics(wire.clone(), &wire, None), wire);
        let scoped = hub_topics(wire.clone(), &wire, Some(&launch()));
        assert!(scoped.matches("\0checkout_workers:launch-0123456789ab:git-1"));
        assert!(scoped.matches("\0checkout_workers_past:launch-0123456789ab:git-1"));
        assert!(!scoped.iter().any(|topic| topic == "checkout_workers:git-1"));
        // Wildcards and malformed names stay wire topics that match no private value.
        assert!(!scoped.matches("\0checkout_workers:launch-0123456789ab:git-2"));
        assert!(!scoped.matches("\0checkout_workers:other-checkout:git-1"));
        let only_wildcards = topics(&["checkout_workers*", "*", "checkout_workers:a:b"]);
        assert!(!wanted(&only_wildcards, Some(&launch())));
    }

    #[test]
    fn hs2_rk9dy5_private_topics_round_trip_to_their_wire_names() {
        for (wire, past) in [
            ("checkout_workers:0123abcd", false),
            ("checkout_workers_past:0123abcd", true),
        ] {
            let private = private_topic(wire, &launch()).unwrap();
            assert!(is_private(&private));
            assert_eq!(public_topic(&private).as_deref(), Some(wire));
            assert_eq!(
                parse_private(&private),
                Some(("launch-0123456789ab", "0123abcd", past))
            );
        }
        assert_eq!(public_topic("checkout_workers:git"), None);
        assert_eq!(parse_private("\0orchestration_timeline:x"), None);
    }

    #[test]
    fn hs2_rk9dy5_seen_maps_to_private_topics_and_forged_ones_are_dropped() {
        let seen = HashMap::from([
            ("checkout_workers:git-1".to_owned(), 3),
            ("checkout_workers_past:git-1".to_owned(), 4),
            ("\0checkout_workers:other:git-1".to_owned(), 9),
            ("summary".to_owned(), 2),
        ]);
        assert_eq!(
            hub_seen(seen.clone(), Some(&launch())),
            HashMap::from([
                ("\0checkout_workers:launch-0123456789ab:git-1".to_owned(), 3),
                (
                    "\0checkout_workers_past:launch-0123456789ab:git-1".to_owned(),
                    4
                ),
                ("summary".to_owned(), 2),
            ])
        );
        let unscoped = hub_seen(seen, None);
        assert!(!unscoped.keys().any(|topic| is_private(topic)));
        assert_eq!(unscoped.len(), 3);
    }
}
