//! The orchestration lines of a checkout's tickets on the `tickets` channel (HS2-PYP3P1, docs/40
//! §40.11). They replace the web client's two target-lines long polls. Both HTTP routes are
//! machine-local, so only a caller with this machine's secret that names one registered checkout
//! may follow them, and each retained value and its demand belong to one private topic:
//!
//! - `orchestration_target_lines` is the verified checkout's own lines
//!   (`GET /checkouts/{checkout}/orchestration/target-lines`).
//! - `orchestration_remote_target_lines:<registration>:<checkout>` is the lines this machine plans
//!   for a checkout on a remote server it binds
//!   (`GET /remotes/{registration}/checkouts/{checkout}/orchestration/target-lines`). That route is
//!   machine-wide, so the topic names its remote checkout.
//!
//! One reader per wanted topic waits on the route's own long poll and publishes each new version.
//! The HTTP routes stay for the CLI, MCP and the client's fallback.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hotsheet_ticketing::orchestration::valid_identifier;
use serde_json::{Value, json};

use super::{ChannelName, MAX_TOPIC_LEN, Topics};
use crate::AppState;

/// The verified checkout's own lines.
pub(super) const TOPIC: &str = "orchestration_target_lines";
/// The family name a host advertises for the remote topics.
pub(super) const REMOTE_TOPIC: &str = "orchestration_remote_target_lines";
const REMOTE_WIRE_PREFIX: &str = "orchestration_remote_target_lines:";
// Client topic names cannot contain control characters. No wire wildcard matches these namespaces.
const PRIVATE_PREFIX: &str = "\0orchestration_target_lines:";
const REMOTE_PRIVATE_PREFIX: &str = "\0orchestration_remote_target_lines:";

/// How long one producer read waits for the lines to change. A reader whose last follower left
/// ends after at most this wait.
const READ_WAIT_MS: u64 = 15_000;
/// The bounded backoff after a failed read: 1 second doubling to 30 seconds.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The verified checkout a `tickets` connection follows target lines for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Scope {
    checkout: String,
}

impl Scope {
    /// The verified checkout id. HS2-MA5VQA's timeline follows the same scope.
    pub(super) fn checkout(&self) -> &str {
        &self.checkout
    }

    #[cfg(test)]
    pub(super) fn for_test(checkout: &str) -> Self {
        Self {
            checkout: checkout.to_owned(),
        }
    }
}

pub(super) fn is_private(topic: &str) -> bool {
    topic.starts_with(PRIVATE_PREFIX) || topic.starts_with(REMOTE_PRIVATE_PREFIX)
}

/// The scope for `params`' single `checkout`, when the caller is this machine (`machine`: the
/// machine secret from an allowed peer, not a device certificate or a remote session) and the
/// checkout is registered under exactly that id. Anything else follows nothing private.
pub(super) async fn scope(
    state: &AppState,
    channel: ChannelName,
    params: &[(String, String)],
    machine: bool,
) -> Option<Scope> {
    if channel != ChannelName::Tickets || !machine {
        return None;
    }
    let mut checkouts = params.iter().filter(|(key, _)| key == "checkout");
    let (_, id) = checkouts.next()?;
    if valid_identifier(id).is_err()
        || id.len() + PRIVATE_PREFIX.len() > MAX_TOPIC_LEN
        || checkouts.next().is_some()
    {
        return None;
    }
    let id = id.clone();
    let registry = state.checkout_registry.clone();
    let checkout = tokio::task::spawn_blocking(move || {
        let checkout = registry.describe(&id).ok()?;
        (checkout.id == id).then_some(id)
    })
    .await
    .ok()??;
    ensure_producer(state);
    Some(Scope { checkout })
}

/// The private topic a wire topic follows under `scope`, if it is one of these topics.
fn private_topic(wire: &str, scope: &Scope) -> Option<String> {
    if wire == TOPIC {
        return Some(format!("{PRIVATE_PREFIX}{}", scope.checkout));
    }
    let (registration, checkout) = wire.strip_prefix(REMOTE_WIRE_PREFIX)?.split_once(':')?;
    (valid_identifier(registration).is_ok() && valid_identifier(checkout).is_ok())
        .then(|| format!("\0{wire}"))
}

/// The wire name a private topic is delivered under.
pub(super) fn public_topic(private: &str) -> Option<String> {
    if private.starts_with(PRIVATE_PREFIX) {
        Some(TOPIC.to_owned())
    } else if private.starts_with(REMOTE_PRIVATE_PREFIX) {
        Some(private[1..].to_owned())
    } else {
        None
    }
}

/// Whether the wire `topics` follow any target lines under `scope`.
pub(super) fn wanted(topics: &Topics, scope: Option<&Scope>) -> bool {
    scope.is_some_and(|scope| {
        topics
            .iter()
            .any(|wire| private_topic(wire, scope).is_some())
    })
}

/// The hub topics for wire `topics`: each followed target-lines topic becomes its private one.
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

/// The private topics among `topics`, for a long poll's demand.
pub(super) fn private_topics(topics: &Topics) -> Vec<String> {
    topics
        .iter()
        .filter(|topic| is_private(topic))
        .cloned()
        .collect()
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
    if !state
        .realtime
        .target_lines_started
        .swap(true, Ordering::AcqRel)
    {
        tokio::spawn(run(state.clone()));
    }
}

/// Start one reader per wanted topic and cancel a reader whose topic nobody follows any more.
async fn run(state: AppState) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let mut demand = hub.demand().subscribe();
    let mut readers: HashMap<String, Arc<AtomicBool>> = HashMap::new();
    loop {
        let mut wanted = hub.demand().wanted_private(PRIVATE_PREFIX);
        wanted.extend(hub.demand().wanted_private(REMOTE_PRIVATE_PREFIX));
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

/// The route path a private topic reads, without its query.
fn route_path(topic: &str) -> Option<String> {
    if let Some(checkout) = topic.strip_prefix(PRIVATE_PREFIX) {
        return Some(format!("/checkouts/{checkout}/orchestration/target-lines"));
    }
    let (registration, checkout) = topic.strip_prefix(REMOTE_PRIVATE_PREFIX)?.split_once(':')?;
    Some(format!(
        "/remotes/{registration}/checkouts/{checkout}/orchestration/target-lines"
    ))
}

/// Read the topic's lines, then wait for their next version, publishing each new one.
async fn read_loop(state: AppState, topic: String, cancelled: Arc<AtomicBool>) {
    let hub = state.realtime.hub(ChannelName::Tickets);
    let Some(path) = route_path(&topic) else {
        return;
    };
    let mut version: Option<String> = None;
    let mut unavailable = false;
    let mut retry = FIRST_RETRY;
    while !cancelled.load(Ordering::Acquire) {
        let query = version.as_deref().map_or_else(String::new, |after| {
            format!("?after={after}&wait_ms={READ_WAIT_MS}")
        });
        let read = crate::routes::orchestration::read_value(&state, format!("{path}{query}"));
        let outcome = tokio::select! {
            outcome = read => outcome,
            () = state.stopping() => return,
        };
        if cancelled.load(Ordering::Acquire) {
            return;
        }
        match outcome {
            Ok(lines) => {
                retry = FIRST_RETRY;
                unavailable = false;
                let next = lines
                    .get("version")
                    .and_then(Value::as_str)
                    .filter(|next| valid_identifier(next).is_ok())
                    .map(str::to_owned);
                if next.is_some() && next == version {
                    continue;
                }
                hub.publish_latest(&topic, json!({"state": "ready", "lines": lines}));
                if next.is_none() {
                    // A version this reader cannot pass back would answer at once forever.
                    version = None;
                    backoff(&state, &mut retry).await;
                } else {
                    version = next;
                }
            }
            Err(_) => {
                // The client reads the lines over HTTP, which reports why it cannot.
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
        Scope {
            checkout: "launch-0123456789ab".into(),
        }
    }

    fn topics(names: &[&str]) -> Topics {
        Topics::new(names.iter().map(|name| (*name).to_owned())).unwrap()
    }

    #[test]
    fn hs2_pyp3p1_wire_topics_follow_only_the_verified_checkout_and_plain_remote_ids() {
        let scope = launch();
        assert_eq!(
            private_topic(TOPIC, &scope).as_deref(),
            Some("\0orchestration_target_lines:launch-0123456789ab")
        );
        assert_eq!(
            private_topic("orchestration_remote_target_lines:01ARZ:peer-1", &scope).as_deref(),
            Some("\0orchestration_remote_target_lines:01ARZ:peer-1")
        );
        for refused in [
            "orchestration_target_lines:other-checkout",
            "orchestration_remote_target_lines:01ARZ",
            "orchestration_remote_target_lines::peer",
            "orchestration_remote_target_lines:01ARZ:a/b",
            "orchestration_remote_target_lines:01ARZ:peer:extra",
            "orchestration_remote_target_lines:*",
            "orchestration_*",
            "*",
        ] {
            assert_eq!(private_topic(refused, &scope), None, "{refused}");
        }
        for private in [
            private_topic(TOPIC, &scope).unwrap(),
            private_topic("orchestration_remote_target_lines:01ARZ:peer-1", &scope).unwrap(),
        ] {
            assert!(is_private(&private));
            assert_eq!(
                private_topic(&public_topic(&private).unwrap(), &scope),
                Some(private.clone())
            );
            assert!(route_path(&private).is_some());
        }
    }

    #[test]
    fn hs2_pyp3p1_unscoped_and_wildcard_follows_get_no_private_topic() {
        let wire = topics(&[TOPIC, "orchestration_remote_target_lines:01ARZ:peer-1", "*"]);
        assert_eq!(hub_topics(wire.clone(), &wire, None), wire);
        assert!(!wanted(&wire, None));
        let scoped = hub_topics(wire.clone(), &wire, Some(&launch()));
        assert!(wanted(&wire, Some(&launch())));
        assert_eq!(private_topics(&scoped).len(), 2);
        assert!(scoped.iter().any(|topic| topic == "*"));
        assert!(!scoped.iter().any(|topic| topic == TOPIC));
        let only_wildcard = topics(&["*", "orchestration_*"]);
        assert!(!wanted(&only_wildcard, Some(&launch())));
        assert!(
            private_topics(&hub_topics(
                only_wildcard.clone(),
                &only_wildcard,
                Some(&launch())
            ))
            .is_empty()
        );
    }

    #[tokio::test]
    async fn hs2_pyp3p1_only_this_machine_on_the_tickets_channel_gets_a_scope() {
        let root = tempfile::tempdir().unwrap();
        let store = hotsheet_ticketing::FsStore::init_git(
            root.path().join("synthetic-store"),
            &hotsheet_ticketing::StoreMetadata::new("SYN"),
        )
        .unwrap();
        let state = AppState::new(store, "synthetic-token".into())
            .unwrap()
            .with_machine_home(root.path().join("synthetic-home"));
        let project = root.path().join("synthetic-project");
        std::fs::create_dir(&project).unwrap();
        let id = state
            .checkout_registry
            .register(
                &project,
                None,
                None,
                vec![root.path().join("synthetic-store")],
            )
            .unwrap()
            .id;
        let params = |values: &[&str]| -> Vec<(String, String)> {
            values
                .iter()
                .map(|value| ("checkout".to_owned(), (*value).to_owned()))
                .collect()
        };
        // A device certificate or a remote browser session is not this machine.
        assert_eq!(
            scope(&state, ChannelName::Tickets, &params(&[&id]), false).await,
            None
        );
        for channel in [ChannelName::Host, ChannelName::Terminal] {
            assert_eq!(scope(&state, channel, &params(&[&id]), true).await, None);
        }
        for refused in [&[][..], &["unregistered-0123"], &[&id, &id], &["a/b"]] {
            assert_eq!(
                scope(&state, ChannelName::Tickets, &params(refused), true).await,
                None,
                "{refused:?}"
            );
        }
        assert_eq!(
            scope(&state, ChannelName::Tickets, &params(&[&id]), true).await,
            Some(Scope { checkout: id })
        );
        state.begin_stopping();
    }

    #[test]
    fn hs2_pyp3p1_seen_versions_map_to_private_topics_and_forged_ones_are_dropped() {
        let seen = HashMap::from([
            (TOPIC.to_owned(), 4),
            (
                "orchestration_remote_target_lines:01ARZ:peer-1".to_owned(),
                6,
            ),
            ("\0orchestration_target_lines:other".to_owned(), 9),
            ("summary".to_owned(), 2),
        ]);
        let mapped = hub_seen(seen.clone(), Some(&launch()));
        assert_eq!(
            mapped,
            HashMap::from([
                (
                    "\0orchestration_target_lines:launch-0123456789ab".to_owned(),
                    4
                ),
                (
                    "\0orchestration_remote_target_lines:01ARZ:peer-1".to_owned(),
                    6
                ),
                ("summary".to_owned(), 2),
            ])
        );
        let unscoped = hub_seen(seen, None);
        assert!(!unscoped.keys().any(|topic| is_private(topic)));
        assert_eq!(unscoped.len(), 3);
    }
}
