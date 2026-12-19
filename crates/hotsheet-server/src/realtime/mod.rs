//! The shared real-time channel protocol (HS2-78H260, docs/40-realtime-channels.md).
//!
//! Three channels carry live state to clients: `tickets` (ticket and orchestration updates),
//! `host` (stats, permissions and notifications), and `terminal`. Each is one [`ChannelHub`]:
//!
//! - **Must-deliver** messages get a channel sequence number and stay in a bounded resend
//!   ring. A client resumes from the last number it saw; nothing is dropped or coalesced. A
//!   cursor from another server run (epoch) or older than the ring gets an explicit `reset`,
//!   after which the client re-reads its state.
//! - **Latest-value** messages keep only the current value per topic, with a version. A slow
//!   client gets the newest value when it catches up, never the stale ones in between, and
//!   every (re)subscribe sends the current value. Nothing is resent.
//!
//! Clients subscribe to topics, so a surface receives traffic only while it is visible. A
//! WebSocket (`GET /rt/{channel}/ws`) is the transport; `GET /rt/{channel}/poll` is a genuine
//! long poll with the same semantics, used only when a WebSocket cannot connect. Producers
//! publish through [`Realtime`]; each channel's ticket wires its own producers and consumers.

pub(crate) mod checkout_scope;
mod checkout_workers;
pub(crate) mod demand;
mod host_notifications;
mod host_permissions;
pub(crate) mod mirror;
mod orchestration_run_events;
mod orchestration_target_lines;
mod orchestration_timeline;
pub(crate) mod routes;
mod systems_capacity;

use hotsheet_model::Ulid;
use hotsheet_sync::LockExt;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

/// The protocol version a client and server must share. A client on another version is told
/// `incompatible`; how it asks the person to rebuild is HS2-WY8QZX.
pub(crate) const REALTIME_PROTOCOL: u32 = 1;

/// How many must-deliver messages a channel keeps for resend.
pub(crate) const RESEND_RING: usize = 1024;

/// A topic name or a `prefix*` pattern a client subscribes to. Bounded so a client cannot make
/// the server hold arbitrary state.
pub(crate) const MAX_TOPIC_LEN: usize = 256;
pub(crate) const MAX_TOPICS: usize = 256;

/// The live channels (HS2-78H260). The path segment names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelName {
    Tickets,
    Host,
    Terminal,
}

impl ChannelName {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "tickets" => Some(Self::Tickets),
            "host" => Some(Self::Host),
            "terminal" => Some(Self::Terminal),
            _ => None,
        }
    }
}

/// How long a quiet socket waits before a heartbeat. Clients treat two missed heartbeats as a
/// dead connection.
pub(crate) const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(20);

/// Every channel's hub, shared through `AppState`.
#[derive(Debug)]
pub struct Realtime {
    tickets: ChannelHub,
    host: ChannelHub,
    terminal: ChannelHub,
    heartbeat: std::time::Duration,
    capacity_started: AtomicBool,
    target_lines_started: AtomicBool,
    timeline_started: AtomicBool,
    run_events_started: AtomicBool,
    workers_started: AtomicBool,
}

impl Default for Realtime {
    fn default() -> Self {
        Self::with_heartbeat(HEARTBEAT)
    }
}

impl Realtime {
    /// Hubs whose quiet sockets send a heartbeat every `heartbeat` (tests use a short one).
    #[must_use]
    pub fn with_heartbeat(heartbeat: std::time::Duration) -> Self {
        Self {
            tickets: ChannelHub::default(),
            host: ChannelHub::default(),
            terminal: ChannelHub::default(),
            heartbeat,
            capacity_started: AtomicBool::new(false),
            target_lines_started: AtomicBool::new(false),
            timeline_started: AtomicBool::new(false),
            run_events_started: AtomicBool::new(false),
            workers_started: AtomicBool::new(false),
        }
    }

    pub(crate) fn heartbeat(&self) -> std::time::Duration {
        self.heartbeat
    }

    pub(crate) fn hub(&self, channel: ChannelName) -> &ChannelHub {
        match channel {
            ChannelName::Tickets => &self.tickets,
            ChannelName::Host => &self.host,
            ChannelName::Terminal => &self.terminal,
        }
    }

    /// Publish a must-deliver message on `channel`; returns its sequence number.
    pub fn publish_must(&self, channel: ChannelName, topic: &str, data: serde_json::Value) -> u64 {
        self.hub(channel).publish_must(topic, data)
    }

    /// Whether a client wants `topic` on `channel` now: an open socket subscribes to it, or a long
    /// poll asked for it recently. A costly producer runs only while this holds.
    #[must_use]
    pub fn wanted(&self, channel: ChannelName, topic: &str) -> bool {
        self.hub(channel).demand.wanted(topic)
    }

    /// Wakes whenever a topic on `channel` becomes wanted.
    #[must_use]
    pub fn subscribe_demand(&self, channel: ChannelName) -> tokio::sync::watch::Receiver<u64> {
        self.hub(channel).demand.subscribe()
    }

    /// `topic`'s current latest version on `channel`, or `None` when it holds no value. A
    /// demand-driven producer forgets a private topic's value in the same step that cancels its
    /// reader (HS2-A63F2P), so tests wait on this state instead of sleeping past the recheck.
    #[must_use]
    pub fn latest_version(&self, channel: ChannelName, topic: &str) -> Option<u64> {
        self.hub(channel).latest_version(topic)
    }

    /// Replace `topic`'s latest value on `channel`; returns its version.
    pub fn publish_latest(
        &self,
        channel: ChannelName,
        topic: &str,
        data: serde_json::Value,
    ) -> u64 {
        self.hub(channel).publish_latest(topic, data)
    }
}

/// A client's place in a channel's must-deliver sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Cursor {
    pub(crate) epoch: Ulid,
    pub(crate) after: u64,
}

/// One must-deliver message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct MustEvent {
    pub(crate) seq: u64,
    pub(crate) topic: String,
    pub(crate) data: serde_json::Value,
}

/// One topic's current latest value.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct LatestEvent {
    pub(crate) topic: String,
    pub(crate) version: u64,
    pub(crate) data: serde_json::Value,
}

/// What a client has not seen yet: the must-deliver messages after its cursor and the latest
/// values newer than the versions it holds, for its subscribed topics.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Delta {
    /// The cursor's sequence after this delta.
    pub(crate) seq: u64,
    /// The cursor was from another epoch or older than the ring: the client re-reads its state.
    pub(crate) reset: bool,
    pub(crate) events: Vec<MustEvent>,
    pub(crate) latest: Vec<LatestEvent>,
}

impl Delta {
    pub(crate) fn is_empty(&self) -> bool {
        !self.reset && self.events.is_empty() && self.latest.is_empty()
    }
}

/// The topics a client subscribes to: exact names, or `prefix*` patterns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Topics(BTreeSet<String>);

impl Topics {
    /// Validated topics; `Err` names the first one refused.
    pub(crate) fn new<I: IntoIterator<Item = String>>(topics: I) -> Result<Self, String> {
        let mut set = Self::default();
        set.add(topics)?;
        Ok(set)
    }

    pub(crate) fn add<I: IntoIterator<Item = String>>(&mut self, topics: I) -> Result<(), String> {
        for topic in topics {
            if topic.is_empty()
                || topic.len() > MAX_TOPIC_LEN
                || topic.chars().any(char::is_control)
                || topic.find('*').is_some_and(|at| at + 1 != topic.len())
            {
                return Err(format!("invalid topic '{topic}'"));
            }
            self.0.insert(topic);
            if self.0.len() > MAX_TOPICS {
                return Err(format!("more than {MAX_TOPICS} topics"));
            }
        }
        Ok(())
    }

    pub(crate) fn remove<I: IntoIterator<Item = String>>(&mut self, topics: I) {
        for topic in topics {
            self.0.remove(&topic);
        }
    }

    pub(crate) fn matches(&self, topic: &str) -> bool {
        self.0
            .iter()
            .any(|pattern| demand::pattern_matches(pattern, topic))
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &String> {
        self.0.iter()
    }

    /// Add a private topic after the route has verified the owning checkout. Wire
    /// topics cannot contain its control-character prefix or match it by wildcard.
    fn with_private_topic(mut self, wire: &str, topic: &str) -> Self {
        self.0.remove(wire);
        self.0.insert(topic.to_owned());
        self
    }
}

/// One channel's sequence, resend ring and latest values.
#[derive(Debug)]
pub(crate) struct ChannelHub {
    epoch: Ulid,
    state: Mutex<HubState>,
    /// Bumped on public publishes, so waiting connections and long polls wake.
    wake: tokio::sync::watch::Sender<u64>,
    scoped_latest_wake: tokio::sync::watch::Sender<u64>,
    /// The topics clients want now (HS2-5K3XFW).
    demand: demand::Demand,
}

#[derive(Debug, Default)]
struct HubState {
    /// The last must-deliver sequence number assigned (0 before the first).
    seq: u64,
    ring: VecDeque<MustEvent>,
    latest: BTreeMap<String, (u64, serde_json::Value)>,
    /// The last latest-value version assigned, across topics.
    version: u64,
    /// Bumped on every publish.
    generation: u64,
    /// The highest change-ring cursor among the mirrored store events this hub's resend ring has
    /// evicted (0 before any): a ring replay from below it would miss events (HS2-X5ARXN).
    evicted_ring: u64,
}

impl Default for ChannelHub {
    fn default() -> Self {
        Self {
            epoch: Ulid::new(),
            state: Mutex::default(),
            wake: tokio::sync::watch::channel(0).0,
            scoped_latest_wake: tokio::sync::watch::channel(0).0,
            demand: demand::Demand::default(),
        }
    }
}

impl ChannelHub {
    pub(crate) fn demand(&self) -> &demand::Demand {
        &self.demand
    }

    pub(crate) fn epoch(&self) -> Ulid {
        self.epoch
    }

    /// The current end of the must-deliver sequence.
    pub(crate) fn cursor(&self) -> Cursor {
        Cursor {
            epoch: self.epoch,
            after: self.state.with_lock(|state| state.seq),
        }
    }

    /// Wakes after any publish made after this call.
    pub(crate) fn subscribe_wake(&self) -> tokio::sync::watch::Receiver<u64> {
        self.wake.subscribe()
    }

    fn subscribe_scoped_latest_wake(&self) -> tokio::sync::watch::Receiver<u64> {
        self.scoped_latest_wake.subscribe()
    }

    /// Publish a must-deliver message; returns its sequence number.
    pub(crate) fn publish_must(&self, topic: &str, data: serde_json::Value) -> u64 {
        let (seq, generation) = self.state.with_lock(|state| {
            state.seq += 1;
            if state.ring.len() == RESEND_RING
                && let Some(evicted) = state.ring.pop_front()
                && let Some(cursor) = mirrored_ring_cursor(&evicted)
            {
                state.evicted_ring = state.evicted_ring.max(cursor);
            }
            state.ring.push_back(MustEvent {
                seq: state.seq,
                topic: topic.to_owned(),
                data,
            });
            state.generation += 1;
            (state.seq, state.generation)
        });
        self.wake.send_replace(generation);
        seq
    }

    /// Replace a topic's latest value; returns its version.
    pub(crate) fn publish_latest(&self, topic: &str, data: serde_json::Value) -> u64 {
        let (version, generation) = self.state.with_lock(|state| {
            state.version += 1;
            state.latest.insert(topic.to_owned(), (state.version, data));
            state.generation += 1;
            (state.version, state.generation)
        });
        if topic.starts_with(systems_capacity::PRIVATE_PREFIX)
            || topic.starts_with(orchestration_timeline::PRIVATE_PREFIX)
            || orchestration_run_events::is_private(topic)
            || topic == crate::host_health::PRIVATE_SNAPSHOT_TOPIC
            || orchestration_target_lines::is_private(topic)
            || checkout_workers::is_private(topic)
        {
            self.scoped_latest_wake.send_replace(generation);
        } else {
            self.wake.send_replace(generation);
        }
        version
    }

    /// `topic`'s current latest version, if it holds a value.
    fn latest_version(&self, topic: &str) -> Option<u64> {
        self.state
            .with_lock(|state| state.latest.get(topic).map(|(version, _)| *version))
    }

    /// Drop a private snapshot when its checkout has no followers.
    fn forget_latest(&self, topic: &str) {
        self.state.with_lock(|state| state.latest.remove(topic));
    }

    /// What a client with `cursor` and `seen` latest versions has not seen yet for `topics`.
    /// Without a cursor (a first connection) the client starts at the current end and gets
    /// every current latest value it subscribes to.
    pub(crate) fn delta(
        &self,
        cursor: Option<Cursor>,
        topics: &Topics,
        seen: &HashMap<String, u64>,
    ) -> Delta {
        self.state.with_lock(|state| {
            let oldest = state.ring.front().map_or(state.seq + 1, |event| event.seq);
            let (reset, events) = match cursor {
                None => (false, Vec::new()),
                Some(cursor)
                    if cursor.epoch != self.epoch
                        || cursor.after > state.seq
                        || cursor.after + 1 < oldest =>
                {
                    (true, Vec::new())
                }
                Some(cursor) => (
                    false,
                    state
                        .ring
                        .iter()
                        .filter(|event| event.seq > cursor.after && topics.matches(&event.topic))
                        .cloned()
                        .collect(),
                ),
            };
            let latest = state
                .latest
                .iter()
                .filter(|(topic, (version, _))| {
                    topics.matches(topic)
                        && (reset || seen.get(*topic).is_none_or(|held| version > held))
                })
                .map(|(topic, (version, data))| LatestEvent {
                    topic: topic.clone(),
                    version: *version,
                    data: data.clone(),
                })
                .collect();
            Delta {
                seq: state.seq,
                reset,
                events,
                latest,
            }
        })
    }
}

impl ChannelHub {
    /// HS2-X5ARXN: the mirrored store events for `topics` whose change-ring cursor is above
    /// `after`, in channel order, for a ring position a client learned from a `welcome` or poll
    /// reply. `ring_epoch` is the change ring's current epoch. A request naming another server run,
    /// or a span whose events this hub already evicted, gets a `reset`. Latest values are not part
    /// of a replay.
    pub(crate) fn ring_replay(
        &self,
        ring_epoch: &str,
        requested_epoch: &str,
        after: u64,
        topics: &Topics,
    ) -> Delta {
        self.state.with_lock(|state| {
            let reset = requested_epoch != ring_epoch || state.evicted_ring > after;
            let events = if reset {
                Vec::new()
            } else {
                state
                    .ring
                    .iter()
                    .filter(|event| {
                        topics.matches(&event.topic)
                            && mirrored_ring_cursor(event).is_some_and(|cursor| cursor > after)
                    })
                    .cloned()
                    .collect()
            };
            Delta {
                seq: state.seq,
                reset,
                events,
                latest: Vec::new(),
            }
        })
    }
}

/// The change-ring cursor a mirrored store event carries (§40.9), or `None` for another
/// must-deliver message, such as an orchestration run event, whose `cursor` means something else.
fn mirrored_ring_cursor(event: &MustEvent) -> Option<u64> {
    if !event.topic.starts_with(mirror::STORE_TOPIC_PREFIX) || event.data.get("epoch").is_none() {
        return None;
    }
    event.data.get("cursor").and_then(serde_json::Value::as_u64)
}

/// Messages a client sends on a channel WebSocket.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ClientMessage {
    /// The opening handshake: the protocol version, the cursor to resume from (absent on a
    /// first connection), the topics, and the latest versions the client already holds.
    Hello {
        protocol: u32,
        #[serde(default)]
        resume: Option<Cursor>,
        #[serde(default)]
        topics: Vec<String>,
        #[serde(default)]
        seen: HashMap<String, u64>,
    },
    Subscribe {
        topics: Vec<String>,
    },
    Unsubscribe {
        topics: Vec<String>,
    },
}

/// Messages the server sends on a channel WebSocket.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ServerMessage<'a> {
    Welcome {
        protocol: u32,
        epoch: Ulid,
        seq: u64,
        heartbeat_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        available_topics: Option<&'static [&'static str]>,
        /// The checkout a `scope=checkout` connection serves (HS2-BR4TFX).
        #[serde(skip_serializing_if = "Option::is_none")]
        checkout_scope: Option<&'a str>,
        /// The change-ring position this checkout-scoped welcome was served at (HS2-X5ARXN).
        #[serde(skip_serializing_if = "Option::is_none")]
        change_ring: Option<&'a crate::events::ChangeRingPosition>,
    },
    /// The client's cursor cannot be resumed; it re-reads its state and continues from `seq`.
    Reset {
        epoch: Ulid,
        seq: u64,
    },
    Event(&'a MustEvent),
    Latest(&'a LatestEvent),
    /// Sent while the socket is otherwise quiet, so the client can tell a live connection
    /// from a dead one; it carries the current sequence.
    Heartbeat {
        seq: u64,
    },
    /// The client speaks another protocol version; the socket closes after this.
    Incompatible {
        protocol: u32,
    },
    /// A malformed or refused client message; the socket closes after this.
    Error {
        message: String,
    },
}

#[cfg(test)]
mod tests;
