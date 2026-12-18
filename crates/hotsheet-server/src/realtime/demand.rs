//! Which topics some client wants right now (HS2-5K3XFW, docs/40 §40.10).
//!
//! A producer that costs something to run, such as the live CPU sampler, runs only while a client
//! wants its topic. An open socket holds its subscription patterns until it changes them or
//! closes. A long poll has no connection between requests, so each poll keeps its patterns wanted
//! for its wait plus a short linger. Producers check [`Demand::wanted`] and wait on
//! [`Demand::subscribe`] for demand to appear; nothing polls.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hotsheet_sync::LockExt;

/// How long a long poll's topics stay wanted after its wait, so the client's next poll finds
/// the producer still running.
pub(crate) const POLL_LINGER: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
struct State {
    /// Patterns held by open sockets, with how many hold each.
    held: HashMap<String, usize>,
    /// Patterns long polls asked for, wanted until the instant given.
    until: HashMap<String, Instant>,
}

#[derive(Debug)]
pub(crate) struct Demand {
    state: Mutex<State>,
    /// Bumped whenever a pattern becomes wanted, so a stopped producer can start again.
    changed: tokio::sync::watch::Sender<u64>,
}

impl Default for Demand {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            changed: tokio::sync::watch::channel(0).0,
        }
    }
}

/// Whether a subscription `pattern` (a name, or `prefix*`) covers `topic`.
pub(crate) fn pattern_matches(pattern: &str, topic: &str) -> bool {
    if topic.starts_with('\0') {
        return pattern == topic;
    }
    match pattern.strip_suffix('*') {
        Some(prefix) => topic.starts_with(prefix),
        None => pattern == topic,
    }
}

impl Demand {
    /// An open socket started wanting `patterns`.
    pub(crate) fn hold<'a>(&self, patterns: impl IntoIterator<Item = &'a String>) {
        self.state.with_lock(|state| {
            for pattern in patterns {
                *state.held.entry(pattern.clone()).or_default() += 1;
            }
        });
        self.changed.send_modify(|generation| *generation += 1);
    }

    /// An open socket stopped wanting `patterns`.
    pub(crate) fn release<'a>(&self, patterns: impl IntoIterator<Item = &'a String>) {
        self.state.with_lock(|state| {
            for pattern in patterns {
                if let Some(count) = state.held.get_mut(pattern) {
                    *count -= 1;
                    if *count == 0 {
                        state.held.remove(pattern);
                    }
                }
            }
        });
    }

    /// A long poll wants `patterns` for `wait` plus [`POLL_LINGER`].
    pub(crate) fn touch<'a>(&self, patterns: impl IntoIterator<Item = &'a String>, wait: Duration) {
        let until = Instant::now() + wait + POLL_LINGER;
        self.state.with_lock(|state| {
            let now = Instant::now();
            state.until.retain(|_, deadline| *deadline > now);
            for pattern in patterns {
                let deadline = state.until.entry(pattern.clone()).or_insert(until);
                *deadline = (*deadline).max(until);
            }
        });
        self.changed.send_modify(|generation| *generation += 1);
    }

    /// Whether any open socket or recent long poll wants `topic`.
    pub(crate) fn wanted(&self, topic: &str) -> bool {
        self.state.with_lock(|state| {
            let now = Instant::now();
            state
                .held
                .keys()
                .any(|pattern| pattern_matches(pattern, topic))
                || state
                    .until
                    .iter()
                    .any(|(pattern, deadline)| *deadline > now && pattern_matches(pattern, topic))
        })
    }

    /// Wakes when some pattern becomes wanted.
    pub(crate) fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changed.subscribe()
    }

    pub(super) fn wanted_systems_capacity(&self) -> std::collections::BTreeSet<String> {
        self.wanted_private(super::systems_capacity::PRIVATE_PREFIX)
    }

    /// The private topics with `prefix` that an open socket holds or a recent long poll asked for.
    pub(super) fn wanted_private(&self, prefix: &str) -> std::collections::BTreeSet<String> {
        self.state.with_lock(|state| {
            let now = Instant::now();
            state
                .held
                .keys()
                .chain(
                    state
                        .until
                        .iter()
                        .filter_map(|(key, deadline)| (*deadline > now).then_some(key)),
                )
                .filter(|topic| topic.starts_with(prefix))
                .cloned()
                .collect()
        })
    }
}
