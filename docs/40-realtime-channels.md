# 40 — Real-time channels

Status: protocol and framework shipped (HS2-78H260). Each channel is moved onto it by its
own ticket, which also removes the old endpoints:

| Channel    | Carries                                    | Ticket     |
| ---------- | ------------------------------------------ | ---------- |
| `tickets`  | Ticket and orchestration updates           | HS2-MA5VQA |
| `host`     | Host stats, permissions, and notifications | HS2-5K3XFW |
| `terminal` | Visible terminals                          | HS2-3Z0TNH |

HS2-SX3DDS audits cross-channel event ordering before the split. HS2-WY8QZX asks the
person to rebuild a server that speaks another protocol version.

## 40.1 Why

Today the web client mixes one multiplexed change WebSocket (`/ws/sync`, with the `/ws/poll`
fallback) with several bespoke long polls. Each long poll holds one of the browser's six
HTTP/1.1 connections per origin while it waits. The maintainer's goals are better I/O
parallelism, lower latency, and fewer held resources. Three channels share one protocol, and a
surface receives traffic only while it is visible.

The maintainer chose to restructure without a baseline measurement: their machine is under
sustained heavy load, so numbers would be unreliable (2026-12-09). There is no backwards
compatibility: Hot Sheet has a single user, and each channel ticket removes the endpoints it
replaces.

## 40.2 Transport

- `GET /rt/{channel}/ws` is a WebSocket. It authenticates like `/ws/sync`: the machine secret
  (query `secret` or the `X-Hotsheet-Secret` header) from an allowed local peer, a device
  certificate, or a remote browser session. A remote session is rechecked every second while
  the socket is open, and the socket closes when the session is revoked.
- `GET /rt/{channel}/poll` is a genuine long poll with the same semantics. The client uses it
  only when the WebSocket cannot connect (two consecutive failed opens), and goes back to the
  WebSocket the next time the channel starts.
- An unknown channel is 404. Both routes run on the async workers like other streaming routes.

## 40.3 Messages

Every frame is a JSON object with a `type`.

The client opens with
`{"type":"hello","protocol":1,"resume":{"epoch":…,"after":…}|null,"topics":[…],"seen":{topic: version}}`.
It sends `hello` exactly once, first, within 10 seconds. After that it sends
`{"type":"subscribe","topics":[…]}` and `{"type":"unsubscribe","topics":[…]}`.

A topic is a name, or a `prefix*` pattern that covers every topic starting with the prefix. A
topic is 1 to 256 characters with no control characters. A client follows at most 256 topics.

The server answers `hello` with
`{"type":"welcome","protocol":1,"epoch":…,"seq":…,"heartbeat_ms":…}`, then sends:

- `{"type":"event","seq":…,"topic":…,"data":…}`: a **must-deliver** message.
- `{"type":"latest","topic":…,"version":…,"data":…}`: a **latest-value** message.
- `{"type":"reset","epoch":…,"seq":…}`: the cursor could not be resumed.
- `{"type":"heartbeat","seq":…}`: sent after `heartbeat_ms` (20 seconds) without other traffic.
- `{"type":"incompatible","protocol":…}` or `{"type":"error","message":…}`. The socket closes
  after either.

## 40.4 Delivery

- **Must-deliver** messages get the channel's next sequence number. The server keeps the last
  1,024 in a resend ring. A client resumes with the epoch and the last sequence number it saw,
  and the server resends every later message for its topics, in order. Nothing is dropped or
  coalesced.
- A cursor from another server run (another epoch), ahead of the server, or older than the
  ring gets a `reset`. The client then re-reads its state from the ordinary REST reads, and
  every subscribed latest value is sent again.
- **Latest-value** messages keep only each topic's current value and version. A slow client
  gets the newest value when it catches up, never the stale ones in between. Every subscribe
  and resubscribe sends the current value, unless the `hello`'s `seen` already holds that
  version. Nothing is resent.
- The client drops a repeated or older sequence number and an older latest version, so a
  repeat after a reconnect is harmless.

## 40.5 Long poll

`GET /rt/{channel}/poll` takes these query parameters:

- `protocol=1`
- `epoch` and `after` (the cursor, both or neither)
- `topic` (repeated)
- `seen=<version>:<topic>` (repeated)
- `wait_ms` (default 25,000, at most 55,000)

Without a cursor it is the handshake: it returns at once with the end of the sequence and the
current latest values. With a cursor it returns at once if anything is unseen, and otherwise
waits for the next publish or the end of `wait_ms`. A stopping server ends the wait with an empty
reply.

The reply is `{"protocol","epoch","seq","reset","events","latest"}`. Another protocol version is
answered with 409 and the code `realtime_protocol_mismatch`.

## 40.6 Liveness and reconnects

- The client treats two missed heartbeats plus five seconds as a dead socket, closes it, and
  reconnects.
- Reconnects use the shared bounded backoff (1 second, doubling to 30 seconds;
  `clients/web/src/bounded-backoff.ts`). The failure count resets once a socket gets its
  `welcome`.
- While nothing is subscribed the channel holds no socket, timer, or request. A connected but
  quiet channel exchanges only the server's heartbeats.

## 40.7 Code

- **Server:** `crates/hotsheet-server/src/realtime/`. `mod.rs` holds the hub (sequence, ring,
  latest values, topics) and the message types. `routes.rs` holds the WebSocket and long-poll
  handlers. Producers publish with
  `AppState::realtime().publish_must(channel, topic, data)` or `publish_latest(…)`.
- **Client:**
  - `clients/web/src/realtime-protocol.ts` holds the messages, their validators, and the resume
    cursor.
  - `clients/web/src/realtime-channel.ts` holds `RealtimeChannel`: reference-counted topic
    subscriptions, the WebSocket session, the long-poll fallback, liveness, and backoff. A
    consumer passes `openSocket` and `poll` functions that add its authentication.
- **Tests:**
  - `crates/hotsheet-server/src/realtime/tests.rs` covers the hub rules.
  - `crates/hotsheet-server/tests/realtime.rs` runs the protocol over a real TCP server.
  - `clients/web/src/realtime-channel.test.ts` covers the client state machine.
