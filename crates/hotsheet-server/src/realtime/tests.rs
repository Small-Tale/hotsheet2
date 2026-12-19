//! The channel hub's resend and latest-value rules (HS2-78H260).

use super::*;
use serde_json::json;

fn topics(names: &[&str]) -> Topics {
    Topics::new(names.iter().map(|name| (*name).to_owned())).unwrap()
}

fn seqs(delta: &Delta) -> Vec<u64> {
    delta.events.iter().map(|event| event.seq).collect()
}

#[test]
fn hs2_78h260_a_first_connection_starts_at_the_end_with_current_latest_values() {
    let hub = ChannelHub::default();
    hub.publish_must("tickets", json!(1));
    hub.publish_latest("cpu", json!({"load": 1}));
    hub.publish_latest("cpu", json!({"load": 2}));
    hub.publish_latest("memory", json!(3));
    let delta = hub.delta(None, &topics(&["tickets", "cpu"]), &HashMap::new());
    assert_eq!(delta.seq, 1);
    assert!(!delta.reset);
    assert!(delta.events.is_empty(), "no backlog without a cursor");
    assert_eq!(
        delta.latest,
        vec![LatestEvent {
            topic: "cpu".into(),
            version: 2,
            data: json!({"load": 2}),
        }]
    );
}

#[test]
fn hs2_78h260_must_deliver_messages_resend_from_the_cursor_in_order_for_subscribed_topics() {
    let hub = ChannelHub::default();
    let start = hub.cursor();
    for n in 0..5 {
        hub.publish_must(if n % 2 == 0 { "a" } else { "b" }, json!(n));
    }
    let delta = hub.delta(Some(start), &topics(&["a"]), &HashMap::new());
    assert_eq!(seqs(&delta), [1, 3, 5]);
    assert_eq!(delta.seq, 5);
    // The cursor advances past topics the client does not follow; a repeat read is empty.
    let caught_up = Cursor {
        epoch: hub.epoch(),
        after: delta.seq,
    };
    assert!(
        hub.delta(Some(caught_up), &topics(&["a", "b"]), &HashMap::new())
            .is_empty()
    );
    // Resuming from the middle resends exactly what follows, never coalesced.
    let middle = Cursor {
        epoch: hub.epoch(),
        after: 2,
    };
    assert_eq!(
        seqs(&hub.delta(Some(middle), &topics(&["a", "b"]), &HashMap::new())),
        [3, 4, 5]
    );
}

#[test]
fn hs2_78h260_a_cursor_the_ring_cannot_serve_gets_a_reset_with_every_latest_value() {
    let hub = ChannelHub::default();
    hub.publish_latest("cpu", json!(1));
    let seen = HashMap::from([("cpu".to_owned(), 1)]);
    let subscribed = topics(&["*"]);
    for n in 0..(RESEND_RING + 3) {
        hub.publish_must("t", json!(n));
    }
    let stale = Cursor {
        epoch: hub.epoch(),
        after: 1,
    };
    let foreign = Cursor {
        epoch: Ulid::new(),
        after: 5,
    };
    let ahead = Cursor {
        epoch: hub.epoch(),
        after: u64::MAX,
    };
    for cursor in [stale, foreign, ahead] {
        let delta = hub.delta(Some(cursor), &subscribed, &seen);
        assert!(delta.reset, "{cursor:?}");
        assert!(delta.events.is_empty());
        assert_eq!(delta.seq, (RESEND_RING + 3) as u64);
        // A reset re-sends latest values even when the client held them.
        assert_eq!(delta.latest.len(), 1);
    }
    // The oldest message still in the ring resumes normally.
    let oldest = Cursor {
        epoch: hub.epoch(),
        after: 3,
    };
    let delta = hub.delta(Some(oldest), &subscribed, &seen);
    assert!(!delta.reset);
    assert_eq!(delta.events.len(), RESEND_RING);
}

#[test]
fn hs2_78h260_latest_values_skip_stale_versions_and_send_only_newer_ones() {
    let hub = ChannelHub::default();
    let cursor = hub.cursor();
    for load in 0..10 {
        hub.publish_latest("cpu", json!(load));
    }
    // A slow client that held version 2 gets the current value only, not the eight between.
    let seen = HashMap::from([("cpu".to_owned(), 2)]);
    let delta = hub.delta(Some(cursor), &topics(&["cpu"]), &seen);
    assert_eq!(delta.latest.len(), 1);
    assert_eq!(delta.latest[0].version, 10);
    assert_eq!(delta.latest[0].data, json!(9));
    assert!(
        delta.events.is_empty(),
        "latest values are not resent as events"
    );
    let current = HashMap::from([("cpu".to_owned(), 10)]);
    assert!(
        hub.delta(Some(cursor), &topics(&["cpu"]), &current)
            .is_empty()
    );
}

#[test]
fn hs2_78h260_topics_match_exact_names_and_trailing_prefix_patterns() {
    let subscribed = topics(&["cpu", "checkout:a/*"]);
    assert!(subscribed.matches("cpu"));
    assert!(!subscribed.matches("cpu2"));
    assert!(subscribed.matches("checkout:a/tickets"));
    assert!(!subscribed.matches("checkout:b/tickets"));
    let mut changing = Topics::default();
    changing.add(["x".to_owned()]).unwrap();
    changing.remove(["x".to_owned()]);
    assert!(!changing.matches("x"));
    for bad in ["", "a*b", "*x", "tab\tname"] {
        assert!(Topics::new([bad.to_owned()]).is_err(), "{bad:?}");
    }
    assert!(Topics::new(["é*".to_owned()]).is_ok());
    assert!(Topics::new(["a".repeat(MAX_TOPIC_LEN + 1)]).is_err());
    assert!(Topics::new((0..=MAX_TOPICS).map(|n| n.to_string())).is_err());
}

#[test]
fn hs2_78h260_every_publish_wakes_waiting_readers() {
    let hub = ChannelHub::default();
    let mut wake = hub.subscribe_wake();
    wake.mark_unchanged();
    hub.publish_latest("cpu", json!(1));
    assert!(wake.has_changed().unwrap());
    wake.mark_unchanged();
    hub.publish_must("t", json!(1));
    assert!(wake.has_changed().unwrap());
}

#[test]
fn hs2_78h260_channel_names_parse_from_the_path() {
    assert_eq!(ChannelName::parse("tickets"), Some(ChannelName::Tickets));
    assert_eq!(ChannelName::parse("host"), Some(ChannelName::Host));
    assert_eq!(ChannelName::parse("terminal"), Some(ChannelName::Terminal));
    assert_eq!(ChannelName::parse("sync"), None);
    let realtime = Realtime::default();
    assert_ne!(
        realtime.hub(ChannelName::Tickets).epoch(),
        realtime.hub(ChannelName::Host).epoch()
    );
    assert_eq!(realtime.publish_must(ChannelName::Host, "t", json!(1)), 1);
    assert_eq!(
        realtime.publish_latest(ChannelName::Host, "cpu", json!(1)),
        1
    );
}

#[test]
fn hs2_ma5vqa_change_kinds_route_to_the_channels_docs_40_assigns() {
    use super::mirror::{Delivery, route};
    for kind in [
        "permission_asked",
        "permission_resolved",
        "notification",
        "turn_event",
        "activity",
        "announce",
    ] {
        assert_eq!(route(kind), (ChannelName::Host, Delivery::Must), "{kind}");
    }
    for kind in [
        "live_state",
        "host_health",
        "mcp_presence",
        "terminal_provider_usage",
        "tool_capacity",
        "pairing_requests",
    ] {
        assert_eq!(route(kind), (ChannelName::Host, Delivery::Latest), "{kind}");
    }
    for kind in ["terminal_question", "terminal_exited", "terminal_renamed"] {
        assert_eq!(
            route(kind),
            (ChannelName::Terminal, Delivery::Must),
            "{kind}"
        );
    }
    // Ticket and orchestration kinds, and any kind the table does not name, are never coalesced.
    for kind in [
        "created",
        "advisory_claim_changed",
        "orchestration_session",
        "a_future_kind",
    ] {
        assert_eq!(
            route(kind),
            (ChannelName::Tickets, Delivery::Must),
            "{kind}"
        );
    }
}

#[test]
fn hs2_ma5vqa_a_latest_kind_keeps_one_value_per_kind_and_store() {
    let realtime = Realtime::default();
    let event = |kind: &str, store: &str, id: &str| crate::events::ChangeEvent {
        live: None,
        cursor: None,
        store: store.into(),
        kind: kind.into(),
        id: id.into(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        milestone: None,
    };
    for (kind, store, id) in [
        ("host_health", "a", "1"),
        ("host_health", "a", "2"),
        ("host_health", "b", "3"),
        ("created", "a", "t"),
    ] {
        super::mirror::publish(&realtime, &event(kind, store, id));
    }
    let host = realtime.hub(ChannelName::Host).delta(
        None,
        &Topics::new(["host_health:*".to_owned()]).unwrap(),
        &Default::default(),
    );
    let latest: Vec<_> = host
        .latest
        .iter()
        .map(|item| (item.topic.as_str(), item.data["id"].clone()))
        .collect();
    assert_eq!(
        latest,
        [
            ("host_health:a", serde_json::json!("2")),
            ("host_health:b", serde_json::json!("3"))
        ]
    );
    let tickets = realtime.hub(ChannelName::Tickets).cursor();
    assert_eq!(
        tickets.after, 1,
        "only the ticket change is on the tickets channel"
    );
}

/// HS2-C47C43: a recorded host latest value names the change ring's epoch and cursor, like a
/// must-deliver event, so a client keys it by server run on either transport.
#[test]
fn hs2_c47c43_recorded_latest_values_name_the_ring_epoch() {
    let realtime = Realtime::default();
    for (kind, cursor) in [("standby_settings", 7), ("terminal_renamed", 8)] {
        let event = crate::events::ChangeEvent {
            live: None,
            cursor: Some(cursor),
            store: String::new(),
            kind: kind.into(),
            id: "synthetic".into(),
            slug: String::new(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        };
        super::mirror::publish_from_ring(&realtime, &event, Some("ring-epoch"));
    }
    let host = realtime.hub(ChannelName::Host).delta(
        None,
        &Topics::new(["standby_settings:*".to_owned()]).unwrap(),
        &Default::default(),
    );
    assert_eq!(host.latest.len(), 1);
    assert_eq!(host.latest[0].topic, "standby_settings:");
    assert_eq!(host.latest[0].data["epoch"], "ring-epoch");
    assert_eq!(host.latest[0].data["cursor"], 7);
    let terminal = realtime.hub(ChannelName::Terminal).delta(
        Some(Cursor {
            epoch: realtime.hub(ChannelName::Terminal).epoch(),
            after: 0,
        }),
        &Topics::new(["store:".to_owned()]).unwrap(),
        &Default::default(),
    );
    assert_eq!(terminal.events.len(), 1);
    assert_eq!(terminal.events[0].data["kind"], "terminal_renamed");
    assert_eq!(terminal.events[0].data["epoch"], "ring-epoch");
}

/// HS2-5Z8HY5: every permission event reaches the private machine topic with its identity, in
/// publish order; an exact checkout identity also keeps its own topic. Wildcards see neither.
#[test]
fn hs2_5z8hy5_every_permission_event_reaches_the_private_machine_topic() {
    let realtime = Realtime::default();
    let event = |kind: &str, store: &str, id: &str, message: Option<&str>, cursor: u64| {
        crate::events::ChangeEvent {
            live: None,
            cursor: Some(cursor),
            store: store.into(),
            kind: kind.into(),
            id: id.into(),
            slug: "Bash".into(),
            message: message.map(str::to_owned),
            activity: None,
            assignment: None,
            turn: None,
            milestone: None,
        }
    };
    for (cursor, (kind, store, id, message)) in [
        ("permission_asked", "synthetic-alias", "7", None),
        ("permission_asked", "checkout:abc", "8", None),
        (
            "permission_resolved",
            "checkout:abc",
            "8",
            Some("allow:once"),
        ),
        (
            "permission_resolved",
            "synthetic-alias",
            "7",
            Some("not a decision"),
        ),
        ("permission_rules_changed", "checkout:abc", "", None),
        // Malformed ids are never mirrored.
        ("permission_asked", "synthetic-alias", "not-a-number", None),
        ("permission_rules_changed", "checkout:abc", "9", None),
    ]
    .into_iter()
    .enumerate()
    {
        super::mirror::publish(
            &realtime,
            &event(kind, store, id, message, cursor as u64 + 1),
        );
    }
    let hub = realtime.hub(ChannelName::Host);
    let replay = |topics: &Topics| {
        hub.delta(
            Some(Cursor {
                epoch: hub.epoch(),
                after: 0,
            }),
            topics,
            &Default::default(),
        )
    };
    let machine = replay(
        &Topics::default().with_private_topic("unused", host_permissions::MACHINE_PRIVATE_TOPIC),
    );
    let nudges: Vec<_> = machine
        .events
        .iter()
        .map(|event| {
            (
                event.data["kind"].as_str().unwrap(),
                event.data["store"].as_str().unwrap(),
                event.data["id"].as_str().unwrap(),
                event.data["cursor"].as_u64().unwrap(),
                event.data.get("message").cloned(),
            )
        })
        .collect();
    assert_eq!(
        nudges,
        [
            ("permission_asked", "synthetic-alias", "7", 1, None),
            ("permission_asked", "checkout:abc", "8", 2, None),
            (
                "permission_resolved",
                "checkout:abc",
                "8",
                3,
                Some(json!("allow:once"))
            ),
            ("permission_resolved", "synthetic-alias", "7", 4, None),
            ("permission_rules_changed", "checkout:abc", "", 5, None),
        ]
    );
    assert!(
        machine
            .events
            .windows(2)
            .all(|pair| pair[0].seq < pair[1].seq)
    );
    let exact =
        replay(&Topics::default().with_private_topic("unused", &host_permissions::topic("abc")));
    assert_eq!(exact.events.len(), 3);
    assert!(
        exact
            .events
            .iter()
            .all(|event| event.data.get("store").is_none())
    );
    assert!(replay(&topics(&["*"])).events.is_empty());
}

/// A mirrored store event at change-ring `cursor`, as `mirror::publish_from_ring` records it.
fn ring_event(cursor: u64) -> serde_json::Value {
    json!({"kind": "created", "store": "s", "id": "i", "slug": "S-1", "cursor": cursor, "epoch": "ring"})
}

#[test]
fn hs2_x5arxn_a_ring_replay_returns_the_mirrored_span_and_resets_what_it_cannot_serve() {
    let hub = ChannelHub::default();
    let store = topics(&["store:*"]);
    for cursor in [3, 5, 8] {
        hub.publish_must("store:s", ring_event(cursor));
    }
    // A run event's own `cursor` is not a ring position, and a store event without the ring's
    // epoch was not recorded by the ring.
    hub.publish_must(
        "\u{1}run:x",
        json!({"cursor": 9, "event": {}, "epoch": "ring"}),
    );
    hub.publish_must("store:s", json!({"kind": "created", "cursor": 10}));
    let cursors = |delta: &Delta| {
        delta
            .events
            .iter()
            .map(|event| event.data["cursor"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    let span = hub.ring_replay("ring", "ring", 4, &store);
    assert!(!span.reset);
    assert_eq!(cursors(&span), [5, 8], "only the span after the read");
    assert_eq!(span.seq, 5);
    assert!(span.latest.is_empty());
    assert!(hub.ring_replay("ring", "ring", 8, &store).events.is_empty());
    assert!(
        hub.ring_replay("ring", "ring", 0, &topics(&["other:*"]))
            .events
            .is_empty()
    );
    // Another server run's position cannot be replayed.
    let other = hub.ring_replay("ring", "earlier-run", 4, &store);
    assert!(other.reset && other.events.is_empty());

    // Once the resend ring evicts a mirrored event, a span from below it resets; a span the ring
    // still holds whole is served.
    let hub = ChannelHub::default();
    for cursor in 1..=(RESEND_RING as u64 + 2) {
        hub.publish_must("store:s", ring_event(cursor));
    }
    assert!(hub.ring_replay("ring", "ring", 0, &store).reset);
    assert!(hub.ring_replay("ring", "ring", 1, &store).reset);
    let served = hub.ring_replay("ring", "ring", 2, &store);
    assert!(!served.reset);
    assert_eq!(served.events.len(), RESEND_RING);
    assert_eq!(cursors(&served).first(), Some(&3));
}
