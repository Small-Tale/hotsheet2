//! HS2-WFNQKA: read the change events the real-time channels mirror from the change ring.
//!
//! The legacy `/ws/poll` replay is gone (docs/40 §40.21). A test that watched it marks the
//! channels' positions, acts, then reads what the `tickets`, `host` and `terminal` channels
//! published since the mark, each as the change event it mirrors (`kind`, `cursor`, `epoch`, …),
//! merged in change-ring order. A latest-value kind appears once, at its newest value, as on the
//! channel.
//!
//! The caller supplies `get`, which answers a `GET` of a channel poll URI with its JSON body
//! using the test's own transport and credentials.
#![allow(dead_code)] // HS2-WFNQKA: each test target uses a subset of these helpers.

use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;

/// The channels the change ring mirrors onto (`realtime/mirror.rs`).
pub const CHANNELS: [&str; 3] = ["tickets", "host", "terminal"];

/// One channel's position: its epoch, sequence and the latest-value versions already seen.
#[derive(Clone, Debug)]
struct Position {
    channel: &'static str,
    epoch: String,
    seq: u64,
    seen: HashMap<String, u64>,
}

/// Every mirrored channel's position at one moment.
#[derive(Clone, Debug)]
pub struct Mark {
    positions: Vec<Position>,
}

impl Mark {
    /// Poll one marked channel directly, keeping its latest-value versions.
    pub fn channel_replay_uri(&self, channel: &str, wait_ms: u64) -> String {
        self.positions
            .iter()
            .find(|position| position.channel == channel)
            .expect("marked channel")
            .replay_uri(wait_ms)
    }
}

impl Position {
    fn replay_uri(&self, wait_ms: u64) -> String {
        let mut uri = replay_uri(self.channel, &self.epoch, self.seq, wait_ms);
        // A caught-up poll must send the versions it has already seen. Otherwise
        // the server can answer immediately with an old latest value instead of waiting.
        for (topic, version) in &self.seen {
            let topic =
                percent_encoding::utf8_percent_encode(topic, percent_encoding::NON_ALPHANUMERIC);
            uri.push_str(&format!("&seen={version}:{topic}"));
        }
        uri
    }
}

/// The handshake URI of `channel`'s long poll for every public topic.
pub fn handshake_uri(channel: &str) -> String {
    format!("/rt/{channel}/poll?protocol=1&topic=*&wait_ms=0")
}

/// The URI replaying `channel` after `seq` in `epoch`, waiting up to `wait_ms` for news.
pub fn replay_uri(channel: &str, epoch: &str, seq: u64, wait_ms: u64) -> String {
    format!("/rt/{channel}/poll?protocol=1&topic=*&epoch={epoch}&after={seq}&wait_ms={wait_ms}")
}

/// Mark every mirrored channel's current position.
pub async fn mark<F, Fut>(mut get: F) -> Mark
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Value>,
{
    let mut positions = Vec::new();
    for channel in CHANNELS {
        let reply = get(handshake_uri(channel)).await;
        assert_eq!(reply["reset"], false, "{channel} handshake: {reply}");
        let mut seen = HashMap::new();
        for latest in reply["latest"].as_array().expect("latest values") {
            seen.insert(
                latest["topic"].as_str().expect("latest topic").to_owned(),
                latest["version"].as_u64().expect("latest version"),
            );
        }
        positions.push(Position {
            channel,
            epoch: reply["epoch"]
                .as_str()
                .unwrap_or_else(|| panic!("{channel} handshake has no epoch: {reply}"))
                .to_owned(),
            seq: reply["seq"]
                .as_u64()
                .unwrap_or_else(|| panic!("{channel} handshake has no seq: {reply}")),
            seen,
        });
    }
    Mark { positions }
}

/// The change events published since `mark`, in change-ring order, and the new mark.
pub async fn since<F, Fut>(get: F, mark: &Mark) -> (Vec<Value>, Mark)
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Value>,
{
    since_waiting(get, mark, None, 0).await
}

/// Like [`since`], but `wait_channel`'s poll waits up to `wait_ms` for its next publish when it
/// has nothing new (the other channels answer at once, first).
pub async fn since_waiting<F, Fut>(
    mut get: F,
    mark: &Mark,
    wait_channel: Option<&str>,
    wait_ms: u64,
) -> (Vec<Value>, Mark)
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Value>,
{
    let mut events = Vec::new();
    let mut positions = Vec::new();
    let mut ordered: Vec<&Position> = mark.positions.iter().collect();
    // The waiting channel polls last, so the others' news is never held behind its wait.
    ordered.sort_by_key(|position| Some(position.channel) == wait_channel);
    for position in ordered {
        let wait = if Some(position.channel) == wait_channel {
            wait_ms
        } else {
            0
        };
        let reply = get(position.replay_uri(wait)).await;
        assert_eq!(
            reply["reset"], false,
            "{} replay: {reply}",
            position.channel
        );
        assert_eq!(
            reply["epoch"],
            position.epoch.as_str(),
            "{} replay: {reply}",
            position.channel
        );
        let seq = reply["seq"].as_u64().expect("replay sequence");
        assert!(seq >= position.seq, "{} replay: {reply}", position.channel);
        let mut seen = position.seen.clone();
        for event in reply["events"].as_array().expect("replayed events") {
            events.push(event["data"].clone());
        }
        for latest in reply["latest"].as_array().expect("latest values") {
            let topic = latest["topic"].as_str().expect("latest topic").to_owned();
            let version = latest["version"].as_u64().expect("latest version");
            if seen.get(&topic).is_none_or(|held| version > *held) {
                events.push(latest["data"].clone());
                seen.insert(topic, version);
            }
        }
        positions.push(Position {
            channel: position.channel,
            epoch: position.epoch.clone(),
            seq,
            seen,
        });
    }
    events.sort_by_key(|event| event["cursor"].as_u64().unwrap_or(u64::MAX));
    (events, Mark { positions })
}

/// Every change event the channels still hold, in change-ring order.
pub async fn all<F, Fut>(mut get: F) -> Vec<Value>
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = Value>,
{
    let mut start = mark(&mut get).await;
    for position in &mut start.positions {
        position.seq = 0;
        position.seen.clear();
    }
    since(get, &start).await.0
}
