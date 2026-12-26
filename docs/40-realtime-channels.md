# 40 — Real-time channels

Status: protocol and framework shipped (HS2-78H260). The server mirrors every change event onto its channel (§40.9, HS2-MA5VQA stage 1), and the open Orchestration view follows its timeline (§40.12) and its selected run's events (§40.13) on the `tickets` channel. A native client can bind a `tickets` subscription to one checkout and hold its presence lease (§40.15, HS2-BR4TFX), and each open project takes its ticket change kinds from that checkout-scoped subscription, applying each change once (§40.16, HS2-44YMZ1). The host latest-value kinds and terminal renames reach each open project the same way, from its `host` channel and Terminal control's `terminal` channel (§40.17, HS2-C47C43). The browser takes turn events, activity and every permission event from the `host` channel (§40.8, HS2-5Z8HY5). Each project's checkout-scoped `tickets` channel owns the stream lifecycle (resync re-reads, health, session recheck and reopen, wake, the reconnect signal and the served client build) (§40.18, HS2-00JF6R). That includes handshake-gap replay: a scoped `welcome` names the change-ring position it was served at, and the channel replays a ticket read's gap itself (§40.19, HS2-X5ARXN). Channel sockets can share one browser socket per web host, across tabs through the change-stream SharedWorker, and channel long polls share the origin's four direct-poll slots (§40.20, HS2-BR87BQ). The legacy stream retirement followed the stages in §40.21 (HS2-AD0BXV): browser specs take their change events from mocked or piped channels, the web client runs on the channels alone (HS2-S17XGB), and the server no longer answers either legacy route (HS2-WFNQKA). Each channel's consumers are moved onto it by its own ticket, which also removes the old endpoints:

| Channel    | Carries                                    | Ticket     |
| ---------- | ------------------------------------------ | ---------- |
| `tickets`  | Ticket and orchestration updates           | HS2-MA5VQA |
| `host`     | Host stats, permissions, and notifications | HS2-5K3XFW |
| `terminal` | Visible terminals                          | HS2-3Z0TNH |

§40.8 records the cross-channel ordering rules (HS2-SX3DDS). The workspace names the
connected server when it needs a rebuild for another protocol version (HS2-WY8QZX).

## 40.1 Why

The web client used to mix one multiplexed change WebSocket (`/ws/sync`, with the `/ws/poll`
fallback) with several bespoke long polls; the channels have replaced all of them (§40.21). Each long poll holds one of the browser's six
HTTP/1.1 connections per origin while it waits. The maintainer's goals are better I/O
parallelism, lower latency, and fewer held resources. Three channels share one protocol, and a
surface receives traffic only while it is visible.

The maintainer chose to restructure without a baseline measurement: their machine is under
sustained heavy load, so numbers would be unreliable (2026-12-09). There is no backwards
compatibility: Hot Sheet has a single user, and each channel ticket removes the endpoints it
replaces.

## 40.2 Transport

- `GET /rt/{channel}/ws` is a WebSocket. It authenticates with the machine secret
  (query `secret` or the `X-Hotsheet-Secret` header) from an allowed local peer, a device
  certificate, or a remote browser session. A remote session is rechecked every second while
  the socket is open, and the socket closes when the session is revoked.
- `GET /rt/{channel}/poll` is a genuine long poll with the same semantics. The client uses it
  only when the WebSocket cannot connect (two consecutive failed opens), and goes back to the
  WebSocket the next time the channel starts. A poll session that resumes a cursor, after a dropped
  socket or a failed poll, sends its first poll with `wait_ms=0`, so the channel knows at once that
  the server answers again; later polls wait as usual (HS2-XJ0KD6).
- An unknown channel is 404. Both routes run on the async workers like other streaming routes.
- **Through the web host.** A page reaches a project's channel at
  `<apiPath>/rt/{channel}/ws` (`/__hotsheet/project-api/<project>/rt/{channel}/ws`). The web host's
  bridge (`clients/web/src/terminal-ws-bridge.ts`) resolves the project's server, adds the server-only credential, and pipes the frames. The long poll rides
  the ordinary project API proxy. A remote browser reaches `/rt/` through the peer gateway
  (HS2-MMEADV). HS2-5K3XFW added the bridge path.

## 40.3 Messages

Every frame is a JSON object with a `type`.

The client opens with
`{"type":"hello","protocol":1,"resume":{"epoch":…,"after":…}|null,"topics":[…],"seen":{topic: version}}`.
It sends `hello` exactly once, first, within 10 seconds. After that it sends
`{"type":"subscribe","topics":[…]}` and `{"type":"unsubscribe","topics":[…]}`. A subscription that changes
after `hello` and before `welcome` is sent as one `subscribe` and one `unsubscribe` once the
`welcome` arrives, so no topic is left out (HS2-4CTS4B).

A topic is a name, or a `prefix*` pattern that covers every topic starting with the prefix. A
topic is 1 to 256 characters with no control characters. A client follows at most 256 topics.

The server answers `hello` with
`{"type":"welcome","protocol":1,"epoch":…,"seq":…,"heartbeat_ms":…}` (a checkout-scoped `tickets`
welcome also names `checkout_scope` and `change_ring`, §40.15 and §40.19), then sends:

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
  version. For a `prefix*` pattern that means every topic it covers; an unsubscribe forgets the
  versions of topics no remaining subscription covers (HS2-JS45WK). Nothing is resent.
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

The reply is `{"protocol","epoch","seq","reset","events","latest"}`. A checkout-scoped `tickets` reply
also names `checkout_scope` and `change_ring`. On that scope, `ring_epoch` and `ring_after` (both, and no
channel cursor) ask for a zero-wait change-ring replay instead (§40.19, HS2-X5ARXN). Another protocol version is
answered with 409 and the code `realtime_protocol_mismatch`.

## 40.6 Liveness and reconnects

- The client treats two missed heartbeats plus five seconds as a dead socket, closes it, and
  reconnects.
- Reconnects use the shared bounded backoff (1 second, doubling to 30 seconds;
  `clients/web/src/bounded-backoff.ts`). The failure count resets once a socket gets its
  `welcome`. A wake (a project tab click or the network coming back) ends a backoff early and starts it over; a connected or idle channel
  ignores it (HS2-00JF6R, §40.18).
- Each ended or failed connection is reported to the channel's failure listeners, with the long
  poll's own error when there is one, so a lost project session is recognisable (HS2-00JF6R).
- Through the web host, each channel socket's first `welcome` names the client build the host
  serves (`client_build`), as the change mux's subscription answers do (HS2-KPJWBK, HS2-00JF6R).
- A version mismatch ends retries on that channel and shows its server's name in the
  workspace update notice with an instruction to rebuild and restart Hot Sheet. The current
  project/API route owns the notice. A reconnect on that project's existing authenticated
  change stream gives its mismatched channel one attempt to negotiate again. If no topics are
  demanded then, the attempt waits until a topic is subscribed again.
  A matching welcome or poll reply clears the notice. A peer on another route cannot change it.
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

## 40.8 Event order across channels (HS2-SX3DDS)

Today every change kind shares one ring per server, so a browser sees them in one total order.
After the split, order holds **only within a channel**. This section records each consumed kind's
channel and delivery class, and the rules the channel tickets must keep. The server's own
consumers (notification router, live state, claim tracker) read the in-process event bus. The
split does not change that bus, so they keep the total order.

| Channel    | Must-deliver                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Latest-value                                                                                                                                                                                                  |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `tickets`  | Ticket kinds (`created`, `updated`, `changed`, `closed`, `deleted`, `moved`, `assigned`, `claimed`, `renewed`, `released`, attachments), `advisory_claim_changed`, `process_claim_changed`, `orchestration_changed`, `orchestration_session`, `automation_changed`, `milestones_changed`, `milestone_registry_sync`, `milestone_risk_changed`, `group_registry_*`, `views_updated`, `command_updated`, `command_schedules_updated`, `drive_updated`, `jobs_changed`, `repository_changed`, `repository_size`, `ticket_store_sync` | (none)                                                                                                                                                                                                        |
| `host`     | `permission_asked`, `permission_resolved`, `permission_rules_changed`, `notification`, `notification_acknowledged`, **`turn_event`**, **`activity`**                                                                                                                                                                                                                                                                                                                                                                              | `live_state`, `host_health`, `provider_usage`, `drive_provider_usage`, `tool_capacity`, `mcp_presence`, `standby_settings`, `feature_settings`, `browser_grants`, `pairing_requests`, CPU and hardware frames |
| `terminal` | `terminal_exited`, `terminal_halted`, `terminal_renamed`, `terminal_question`, `terminal_hook_report`, `terminal_ai_connection`, `terminal_orchestrator`, `terminal_feedback_primary`                                                                                                                                                                                                                                                                                                                                             | (none)                                                                                                                                                                                                        |

Most consumers re-read server state when an event arrives. The server writes its state before it
publishes, so a re-read sees the effect of every earlier event, on any channel, and either
arrival order converges. The rules below cover the consumers that are not plain re-reads.

1. **`turn_event` and `activity` are must-deliver, on one channel, in publish order.**
   - A conversation numbers its output and activity rows from one shared sequence.
   - It drops turn output that arrives after the turn's `done`.
   - Latest-value delivery would therefore lose transcript text, and two channels would reorder rows.
   - Their host-channel neighbours `live_state` and `mcp_presence` stay latest-value: `live_state` applies only a newer `epoch_ms` and revision.
   - The browser takes both kinds only from its project's host channel (HS2-5Z8HY5, "Host
     conversation and machine permissions" below). The project's change consumer never sees them
     (HS2-H7HB8S).
   - A failed turn's `done` carries its typed `provider_limit` (HS2-E0QB55). A client watching the
     first turn of a new default chat or Drive chat claims a `done` whose limit was
     `refused_before_execution` before it lands as a failure, and moves the turn to the next
     provider. A missed `done` (an outage past the resend window) only loses that move: the
     connection read then shows the failure with the Continue offer.
2. **An `activity` may arrive before the connection read that names its session.** That read runs
   after `drive_updated`, on the `tickets` channel. The activity waits, bounded (32 per project,
   60 seconds), and is retried after each connection read
   (`clients/web/src/pending-activities.ts`). A conversation drops a repeated activity id.
3. **Host-to-terminal triggers stay with their kind.**
   - A `permission_asked` still refreshes the terminal dashboard (HS2-XYSXVT): a visible ask proves the session's hook is live.
   - `mcp_presence` does the same. The ask's call is in the host permissions follower; the
     `mcp_presence` call, a host latest value, is in the project's change consumer.
   - Both are re-reads, so the order against `terminal_question` does not matter.
4. **`permission_asked` and `permission_resolved` share a channel.** The inbox also discards a permission read that was in flight when a resolution landed.
5. **Page-wide host resources take only this host's events.**
   - Standby settings, feature settings, browser grants and pairing requests each keep one cursor watermark for the page.
   - A remote tab's server numbers its events independently, so only local streams feed these resources.
   - Each channel numbers its own sequence. A consumer that keeps a watermark keys it by channel and server, never across them.
   - These watermarks are the change ring's cursor, which the mirrored payload carries on either transport, and the payload names the ring's epoch (§40.9). A host channel `reset` re-reads them and so clears the watermark, as a resync does (HS2-C47C43, §40.17).
6. **Milestone kinds in one batch** run only the broadest handler on purpose. `milestones_changed`
   re-reads the registry under a superset of the conditions the registry-sync and risk handlers
   use.
7. **`awaiting_input`** is a cause inside the server's live state, which the terminal channel's
   badges and the host channel's live agent state both derive from. Each is a snapshot of one
   server state, so they converge.

The pairs above are pinned in both orders by
`clients/web/src/features/runtime-split-controllers.test.ts # HS2-SX3DDS` and
`clients/web/src/pending-activities.test.ts`.

### Host conversation and machine permissions (HS2-5Z8HY5)

The browser applies `turn_event`, `activity` and every permission event from its project's host
channel. Each project's host socket carries all of them in one sequence, in the server's publish
order.

- **Conversation.** The project follows `store:*` on the host channel. Each mirrored `turn_event`
  or `activity` is applied alone, in channel order, through the project's conversation handler.
  A conversation still drops output that arrives after its turn's `done`.
  - _Replay guard._ The mirrored payload also names the change ring's `epoch` (the one the
    removed legacy stream reported). The turn replay guard therefore keys an event by the same server run,
    store and change cursor whichever transport or open project delivered it.
  - _Only transport._ No other channel carries these kinds, so the client has no switch or
    fallback for them (HS2-H7HB8S).
  - _Recovery._ A reconnect resumes from the channel cursor, so the server resends what was missed.
    A `reset` re-reads the project's drive connections.
- **Machine-wide permissions.** A verified checkout's host connection can follow the advertised
  must-deliver topic `machine_permissions`.
  - _Payload._ Every permission event, as `{kind, id, cursor, store, message?}`. `store` is the
    request's permission identity (a machine alias, an ambiguous alias or `checkout:<id>`); the
    `message` carries only a known decision.
  - _Routing._ Machine-scope, ambiguous
    and unowned identities (a checkout that is not open here) go to this machine's scope
    (HS2-VA5MGY). An exact open owner's event applies once, in that owner's project, because the
    owner's exact `permissions` nudge (§40.10) shares its change cursor
    (`followHostPermissions().acceptOwnerCopy`).
  - _Older host._ A server that does not advertise the topic delivers only the exact `permissions`
    nudges; the client has no other source for machine-scope events (HS2-H7HB8S).
  - _Audience._ The scope matches the exact topic: a registered checkout, a remote session rechecked
    before delivery, and a certificate that may read. Unscoped, wildcard and unregistered followers
    get nothing.
  - _Dashboard._ Each ask still refreshes the terminal dashboard (HS2-XYSXVT).
- **Legacy stream removed.** HS2-WFNQKA removed `/ws/sync` and `/ws/poll`, so the channels are the
  only transport for these kinds (§40.21).
- **Tests.** `crates/hotsheet-server/tests/realtime.rs # hs2_5z8hy5_host_orders_conversation_and_machine_permissions_together`
  is the real-stream order witness. Turn output, a machine-scope ask, activity, the answer, `done` and
  late output arrive in native ring order. They are resent in that order after a reconnect and over
  the long poll. Client: `realtime-channel.test.ts # HS2-5Z8HY5` and
  `features/runtime-split-controllers.test.ts # HS2-5Z8HY5`. Browser:
  `clients/web/tests/host-permission-replay.spec.ts # HS2-5Z8HY5`.

The host also publishes remote-change connection health on the latest-value topic
`remote-change-health` (HS2-6269XG). Each event is the full authenticated
`GET /remote-change/health` snapshot. A removed connection disappears from the next
snapshot. This topic carries no adapter error text or credentials.

### Local terminal control (HS2-3Z0TNH)

The local web bridge returns an opaque grouping key for projects opened on the same supervised
server. Open checkouts share one Terminal control subscription to host-wide changes, including
when no drawer viewport is showing. The subscription uses a currently open project's existing
authenticated route. If that representative closes, the client moves to a remaining project's
route and refreshes its dashboard state. Closing the last project ends the subscription.

Terminal exit, halt, question, hook, AI connection, orchestration and feedback-primary changes
use the existing scoped dashboard read. The native ring's shared event epoch and cursor coalesce
duplicate invalidations a Terminal channel resends, so a replacement server's lower cursors
never match an older run's stamps (HS2-C47C43). A Terminal reset reconciles the state and discards
the earlier stamps; a project's tickets channel reconnect only retries an incompatible Terminal channel.
Terminal renames arrive the same way (§40.17). The key follows the
bridge's supervised server across process replacement. It carries no address or credential and
confers no access.

### Reviewed desktop remote terminal control (HS2-3Z0TNH)

On the desktop, two approved checkouts on the same remote binding and credential revision share
one Terminal control subscription. The bridge supplies an opaque grouping key after the
authenticated open. A separate binding always uses its own subscription even if it names the
same peer. A new credential revision gets a fresh key and cursor. Each representative uses the
existing project authentication. Terminal WebSocket and fallback poll requests also present
their opaque scope, which the bridge checks against the open tab. The bridge also discards a
pending poll reply after a close or approval change. Checkout-scoped Host topics continue to
use their own routes. The paired browser host, terminal rename, and older bridge responses use
the existing legacy path. PTY output and input still use their own visible viewport sockets.

## 40.9 Mirroring the change ring (HS2-MA5VQA, stage 1)

The server publishes every change event the ring records on its real-time channel. This began
while clients still read `/ws/sync` and `/ws/poll`, so each client moved without the server running
two event sources; since HS2-WFNQKA the channels are the only change transport (§40.21).

- **Where:** `EventLog::push` (`crates/hotsheet-server/src/events.rs`) publishes each recorded
  event inside the ring's lock (`crates/hotsheet-server/src/realtime/mirror.rs`). Every channel's
  order therefore matches the ring's. The ephemeral `announce` broadcast, which skips the ring,
  is published on the `host` channel directly. Its resend ring now reaches a client that
  reconnects soon after.
- **Routing** follows the table in §40.8.
  - A must-deliver event generally uses the topic `store:<store id>`. A client follows a project
    with that topic, or follows every store with `store:*`. Inbox arrivals, acknowledgements and
    exact-checkout permission events use the private topics described below.
  - A latest-value event uses `<kind>:<store id>`, so each kind keeps one current value per store.
  - A kind the table does not name goes to the `tickets` channel as must-deliver, so a new kind is
    never coalesced by accident.
- **Payload:** the change event's JSON (`change-event.schema.json`), including the ring's `cursor`.
  Every recorded event also names the ring's `epoch` (HS2-5Z8HY5 for the conversation kinds, HS2-44YMZ1 for every
  must-deliver kind, HS2-C47C43 for the latest-value kinds), so a client keys a change by server run
  and cursor on the socket and the long poll alike.
- **Remote callers** lose the gated kinds on every connection, scoped or
  not, as must-deliver events and latest values alike: pairing requests unless the session manages
  devices, and code-plugin status unless it is local (HS2-C47C43). The cursor still passes a withheld
  event; a socket records a withheld latest value as seen, and a long poll treats it as nothing new.

The client switch and the removal of `/ws/sync`, `/ws/poll` and the replaced long polls followed.
The orchestration timeline was the first long poll replaced (§40.12), and the run events followed
(§40.13); §40.21 records the legacy stream's retirement.

HS2-5FSJYB's store verification hint already rides the checkout-scoped ticket channel's open and
reconnect (§40.15, HS2-BR4TFX). It is requested only for the checkout's linked Git stores, with the
existing coalescing and verified window, and idle socket traffic and later long polls request none.

Preserve the source-qualified reconnect signal for HS2-WY8QZX when retiring the legacy change
socket. A server restart can then recheck an incompatible demanded channel through the
existing authenticated connection lifecycle.

## 40.10 Demand-driven producers (HS2-5K3XFW, stage 1)

A producer that costs something to run, such as a sampler or a file watch, runs only while some
client wants its topic.

- **Demand.** Each channel's hub tracks which topic patterns clients want
  (`crates/hotsheet-server/src/realtime/demand.rs`).
  - An open socket holds its subscriptions until it unsubscribes or closes.
  - A long poll keeps its topics wanted for its wait plus a five-second linger, which covers the
    gap until its next request.
  - Producers call `AppState::realtime().wanted(channel, topic)`, and wait on
    `subscribe_demand(channel)` for demand to appear. Nothing polls.
- **Live CPU.** The `host` channel's `host_cpu` topic carries the newest live CPU frame as its
  latest value, with the same shape as `GET /host-health/cpu`. The fast sampler runs while a
  long poll asked within its idle window or a client follows `host_cpu`, and a new follower
  starts it. A slow client gets the newest frame and never the stale ones.

- A host without a per-core reader never samples, so a new follower gets the `unsupported` frame the
  long poll answers with, once. Enabled serving startup registers the demand handler even when
  the reader is absent (HS2-1W362D). The fixture setting `HOTSHEET_HOST_HEALTH_SAMPLER=off`
  skips those startup registrations.
- **Hardware.** The `host_hardware` topic carries the newest disk, network, GPU and memory-bandwidth
  frame, with the same shape as `GET /host-health/hardware`
  (`crates/hotsheet-server/src/host_health/live_hardware.rs`). A follower starts the sampler and keeps
  it running past the long poll's idle window. The sampler stops at its next tick after the last
  follower leaves. A host without a supported reader gives a follower the
  `unsupported` frame once. The follow check runs under the sampler's interest lock, so a follower
  that arrives while the sampler stops either keeps it running or starts a new one.
- **Client.** `createRealtimeChannels` (`clients/web/src/realtime-channels.ts`) keeps one
  `RealtimeChannel` per server and channel, opened through `Api.realtimeWebSocketUrl` and
  `Api.realtimePoll`; a 409 `realtime_protocol_mismatch` becomes `RealtimeIncompatibleError`.
  `createChannelHostCpuFeed` (`clients/web/src/host-channel-feed.ts`) follows `host_cpu` while started,
  with the same shape as the long-poll feed, and falls back to the long poll on an incompatible server.
  `createChannelHostHardwareFeed` uses the same lifecycle for `host_hardware` and validates its
  frames with the hardware parser shared by the HTTP route. The visible Project sidebar and the
  Workspace Grid's Gauges and Host Stats pages follow only their selected host. Hiding the sidebar
  or switching hosts releases its current hardware subscription.

The Stats page, project and Grid sidebars, and Systems follow `host_cpu` whenever their CPU surface
is visible and has a project API path (HS2-A6AYZ7). Stats uses its local host path even when a remote
project is in scope. A paired machine without an open project and a Stats view with only its direct
host API use the CPU HTTP read.

### Systems machine capacity (HS2-5K3XFW)

The visible Systems screen follows `systems_capacity` through each machine's first open project
tab. The bridge binds the socket and any capacity poll to that project's authorized native
checkout. A client-supplied checkout cannot change this binding. A scoped `welcome` or poll reply
explicitly advertises the topic in `available_topics`. A protocol-1 peer may omit the field.
Only exact subscriptions receive capacity. Unscoped follows and wildcard subscriptions give no
access to private checkout readings, and another checkout's changes cannot wake a capacity poll.
The server rechecks remote authorization after `hello` and before delivering a capacity frame.

The latest value is `{"state":"ready","capacity":…}` or `{"state":"unavailable"}`. The
projection carries the memory, processor, disk, tool, session status, capabilities and limits
displayed in Systems, and the version used to refresh admission. It leaves orchestration claims,
process details and coordination data in the existing checkout HTTP API. Sampling starts on demand,
deduplicates on capacity version and stops after the last scoped follower leaves and any existing
poll linger expires. A hidden page releases its subscriptions. See [Systems live data](06-clients.md#live-data-no-fixed-interval-polling)
for the opening sign-in recheck and older or tabless peer fallback.

### Published notification inbox (HS2-5K3XFW)

The authorized project host channel explicitly advertises `notifications`. A literal
subscription receives ordered must-deliver nudges for inbox arrivals and acknowledgements.
Each nudge carries just its kind and notification id. The server applies the same checkout,
linked-store and Git-recipient selection as the inbox read before delivering it. A wildcard
or a connection without a verified checkout receives no inbox nudges. Both the socket and
the long poll use the existing host resend sequence. A reset refreshes the inbox from the
authoritative HTTP resource.

Open projects follow notifications while the document is hidden. Closing or replacing a
project ends its subscription. An older peer without this capability, or an interrupted
host connection, uses the existing change stream. The client keeps announcement ids across
bursts and presents each current unacknowledged id only once. The inbox, Mark as read, and
history continue to use the existing HTTP API.

### Checkout-owned permissions (HS2-5K3XFW)

An authorized registered checkout can follow the explicitly advertised `permissions` topic while
its project is open, even if the browser is hidden. The exact topic carries ordered
`permission_asked`, `permission_resolved` and `permission_rules_changed` nudges for that checkout's
`checkout:<id>` permission identity. The bridge supplies its own native checkout, and the host
rechecks authorization before socket and poll delivery. An unscoped connection, a wildcard or
another checkout cannot receive these nudges, including when replaying a retained frame.

A nudge carries its kind, the request id if any, the existing change cursor, and the decision and
scope when a known answer resolves the request. Tool actions, terminal data and remembered rule
contents remain in the existing permission, rule and terminal APIs. A resolution applies before
the inbox read begins and the ask still refreshes the terminal dashboard. A rules change
invalidates the remembered answers for that checkout.

Older peers and interruptions keep the existing change stream. When both transports deliver the
same scoped event, the owning project applies it once using the shared change cursor. On a channel
reset it refreshes the permission, rules and terminal projections. Machine-scope, ambiguous and
unowned identities arrive on the host channel's `machine_permissions` topic (HS2-5Z8HY5, §40.8).
Retiring the older endpoints is HS2-44YMZ1.

### Visible local Stats live state (HS2-5K3XFW)

Local Stats follows the host latest-value topic `live_state:<store-id>` for each known open store
in the selected scope, with one interest for a shared store. Hiding the page, leaving Stats or
changing its scope releases the affected topics. Reopening receives current retained snapshots.
The existing live-state cache validates server epoch and revision across both transports, and
older peers keep the project change stream and its existing resync read. Stats adds no timed reads.
The sidebar and standby still use their existing projection. Remote Stats scope remains a separate
migration stage; the ordered `turn_event` and `activity` consumers moved to the host channel in
HS2-5Z8HY5 (§40.8).

### Visible local Stats host health (HS2-5K3XFW)

While the document shows Stats, This Mac follows the exact `host_health_snapshot` latest-value
topic on the local host channel. The host publishes the same complete `HostHealthSnapshot` as
`GET /host-health` when the sampler emits a change or an explicit disk choice changes the snapshot.
The sampler keeps its existing cadence. One retained value covers any updates missed before a
subscription.

Both host transports advertise the topic only for an authenticated, registered checkout. Exact
subscriptions recheck that checkout before delivery, and wildcard or unscoped subscribers receive
no snapshot. The local project bridge supplies the actual checkout for socket and poll requests.

A valid snapshot replaces an older HTTP read in flight. Until the channel confirms support and
delivers a valid snapshot, the existing `host_health` invalidations and resync still read the
snapshot. Hidden Stats, leaving the surface, or changing local scope releases its previous interest.

### Visible remote sidebar host health (HS2-5K3XFW)

The visible Project or Workspace Grid sidebar follows the same topic for its selected remote
project. It uses that project's authenticated host channel and health resource, which also reads
the remote snapshot on legacy invalidation or resync. Switching project, closing the sidebar, or
hiding the document ends the subscription. When the sidebar reopens, it receives the retained
snapshot from that host. The compact resource summary and Host Stats page use the same full snapshot.

## 40.11 Orchestration target lines (HS2-PYP3P1)

A shown, orchestrated project's List and Columns follow its target lines (HS2-S3FKJ7) as latest
values on the `tickets` channel instead of holding the target-lines long polls.

- **Topics.**
  - `orchestration_target_lines` carries the lines of the checkout the connection names, with the
    shape of `GET /checkouts/{checkout}/orchestration/target-lines`.
  - `orchestration_remote_target_lines:<registration>:<checkout>` carries the lines this machine
    plans for a checkout on a remote server it binds, with the shape of
    `GET /remotes/{registration}/checkouts/{checkout}/orchestration/target-lines` (HS2-3D8D6V).
    That route is machine-wide, so the topic names the remote checkout. Both ids must be plain
    identifiers.
  - A value is `{"state":"ready","lines":…}` or `{"state":"unavailable"}`.
- **Scope.** Both routes are machine-local. Only a caller with this machine's secret from an
  allowed peer gets the topics; a device certificate or a remote browser session does not. The
  socket or long poll names one `checkout`, which must be registered under exactly that id. The
  `welcome` or poll reply then advertises `orchestration_target_lines` and
  `orchestration_remote_target_lines` in `available_topics`. Unscoped, wildcard, repeated-checkout
  and unknown-checkout followers get nothing. Each followed topic maps to a private hub topic, so
  one checkout's value never reaches another's follower.
- **Bridges.** The web host bridge keeps its session's checkout for the `tickets` channel socket
  (`terminal-ws-bridge.ts`). The project bridge binds `/rt/tickets/poll` to its own checkout only
  when a target-lines topic is asked for (`project-bridge.ts`).
- **Producer** (`crates/hotsheet-server/src/realtime/orchestration_target_lines.rs`). While a
  socket holds a private topic, or a long poll asked for it within its wait and linger, one reader
  per topic runs the HTTP route's own read (`routes::orchestration::read_value`). It reads the
  lines, then waits up to 15 seconds for the next version with the route's file watch. A version
  is published once. A failed read publishes `unavailable` once and retries with the bounded
  backoff (1 second doubling to 30 seconds). The reader ends, and the retained value is dropped,
  once nobody follows the topic.
- **Client** (`clients/web/src/orchestration-target-lines-feed.ts`,
  `clients/web/src/features/orchestration-target-lines.ts`). The opening HTTP read of every half
  still decides: a project nothing orchestrates subscribes and holds nothing. While it is
  orchestrated, this machine's half follows its topic on the `tickets` channel of the project (or,
  for a remote tab, of the open local project) and no long poll runs. The remote server's own half
  is machine-local there, so it keeps the versioned long poll. A host that does not advertise the
  topic, an `unavailable` value or a malformed one switches that half to the long poll from its
  last version; a later ready value switches back. Each half reports a version once, and a half
  that fails keeps its last lines while the other follows.
- **Kept.** Both HTTP routes keep their `after` and `wait_ms` long poll for the CLI, MCP and the
  client's fallback.

## 40.12 Orchestration timeline (HS2-MA5VQA, stage 3)

The open Orchestration view follows its project's timeline as a latest value on the `tickets`
channel instead of holding the timeline's versioned long poll.

- **Scope.** The timeline route is machine-local, so the topic shares the verified checkout scope of
  §40.11: only a caller with this machine's secret from an allowed peer, naming one `checkout`
  registered under exactly that id, gets it. A device certificate or remote browser session does
  not. The `welcome` or poll reply then advertises `orchestration_timeline` beside the target-lines
  topics in `available_topics`. An unscoped, wildcard, forged (repeated `checkout`) or
  unknown-checkout follower gets nothing.
- **Bridges.** The web host bridge keeps its session's checkout for the `tickets` channel socket
  (`terminal-ws-bridge.ts`). The project bridge binds `/rt/tickets/poll` to its own checkout only
  when the exact `orchestration_timeline` topic or a target-lines topic is asked for
  (`project-bridge.ts`), so one poll for both keeps the one checkout.
- **Producer** (`crates/hotsheet-server/src/realtime/orchestration_timeline.rs`). While any socket
  holds the checkout's private topic, or a long poll asked for it within its wait and linger, one
  reader per owner runs the route's own read (`routes::orchestration::read_value`). It reads the timeline, then waits up
  to 15 seconds for its next version with the route's file watch and safety recheck. Each new
  version is published as `{"state":"ready","timeline":…}`, the same shape as
  `GET /checkouts/{owner}/orchestration/timeline`. A failed read publishes
  `{"state":"unavailable"}` once and retries with the bounded backoff (1 second doubling to 30
  seconds). The reader ends, and the retained value is dropped, once nobody follows the owner.
- **Client** (`clients/web/src/orchestration-timeline-feed.ts`). The view makes one opening HTTP
  read, which covers the wait for `welcome`. When the host advertises the topic, each pushed
  version replaces the timeline and no long poll runs. A host that does not advertise it (an older
  server, a remote route, a tab without a channel) keeps the versioned long poll. An
  `unavailable` value or a malformed snapshot also switches to the long poll, whose HTTP errors carry
  the plan-health codes the view shows (HS2-F1BKQ0). A later ready value switches back. Each version
  is reported once across both paths.
- **Kept.** `GET /checkouts/{owner}/orchestration/timeline?after=…&wait_ms=…` stays: the CLI
  `timeline --after --wait-seconds` and MCP `timeline` with `version` and `wait_ms` use it, and
  so does the client's fallback.

## 40.13 Orchestration run events (HS2-MV2YGD)

While a card with a run is selected, the Orchestration view follows that run's events on the
`tickets` channel instead of holding the run-events cursor long poll. Each new event reads the
card's details again (HS2-9XJEZC).

- **Topic.** `orchestration_run_events` carries the owning checkout's run event journal
  (`GET /checkouts/{owner}/orchestration/run-events`). Unlike the latest-value topics above, each
  journal entry is a **must-deliver** event, so a reconnect resends every entry it missed from the
  channel's resend ring, in order. An event is
  `{"after":<previous cursor>,"cursor":<entry seq>,"event":<entry>}`, where the entry has the route's
  shape. The same topic's latest value is the journal head the reader has published up to,
  `{"state":"ready","cursor":…}`, or `{"state":"unavailable"}`.
- **Scope.** The run-events route is machine-local, so the topic shares the verified checkout scope
  of §40.11: only a caller with this machine's secret from an allowed peer, naming one `checkout`
  registered under exactly that id, gets it. The `welcome` or poll reply then advertises
  `orchestration_run_events` beside the target-lines and timeline topics. An unscoped, wildcard,
  forged or unknown-checkout follower gets nothing. Each event is delivered under the wire topic
  only to followers of that checkout's private topic.
- **Bridges.** The web host bridge keeps its session's checkout for the `tickets` channel socket.
  The project bridge's one `/rt/tickets/poll` checkout condition also covers the exact
  `orchestration_run_events` topic (`project-bridge.ts`).
- **Producer** (`crates/hotsheet-server/src/realtime/orchestration_run_events.rs`). While any socket
  holds the checkout's private topic, or a long poll asked for it within its wait and linger, one
  reader per owner runs the route's own read (`routes::orchestration::read_value`). It first finds
  the journal head without a wait and publishes it; entries recorded before that are history the
  client reads over HTTP. It then waits up to 15 seconds for each next page with the route's file
  watch, publishes every entry in journal order, then the new head. A failed read publishes
  `unavailable` once and retries from the same cursor with the bounded backoff (1 second doubling to
  30 seconds). The reader ends, and its head is dropped, once nobody follows the owner; a later
  reader starts from the head again.
- **Client** (`clients/web/src/orchestration-run-events-feed.ts`). The view's opening read of the
  run's events answers at once and gives the cursor the details were read at. An event of the
  selected run (or plan step) just past that cursor reads the details again; another run's event
  only moves the cursor. A head past the cursor (an entry recorded before the subscription or while
  no reader ran), an event whose `after` is past it, or a channel `reset` reads the run's events
  from the route at once (`wait_ms=0`) from the cursor, and reads the details again once if any were
  found. A host that does not advertise the topic, an `unavailable` head, or a failed catch-up read
  keeps the cursor long poll; a later ready head switches back.
- **Kept.** `GET /checkouts/{owner}/orchestration/run-events?after=…&wait_ms=…` stays for the CLI,
  MCP, the client's catch-up read and its fallback.

## 40.14 Checkout worker views (HS2-RK9DY5)

The Workers view (and Settings › Development Strategy, which reads the same views) follows each linked
Git source's worker view on the project's `tickets` channel instead of holding one `checkoutWorkers`
cursor long poll per source.

- **Topics.** `checkout_workers:<connection_id>` carries one linked Git source's view, with the shape of
  `GET /checkouts/{checkout}/workers?connection_id=<connection_id>`.
  `checkout_workers_past:<connection_id>` also lists past workers, as `include_past=true` does
  (HS2-CPBSG9). The connection id must be a plain identifier. A value is `{"state":"ready","view":…}` or
  `{"state":"unavailable"}`. The host advertises the family as `checkout_workers`.
- **Scope.** Unlike §40.11–§40.13, the worker view is ordinary authenticated project data: the HTTP
  route admits this machine's secret, a device certificate and a remote browser session. So any caller
  the `/rt` route authenticates that names one `checkout` registered under exactly that id gets the
  topics. The machine secret's `available_topics` lists `checkout_workers` beside the orchestration
  topics; a device certificate or remote session gets `["checkout_workers"]` only. Unscoped, wildcard,
  repeated-checkout and unknown-checkout followers get nothing. Each followed topic maps to a private
  hub topic per checkout and source, so one checkout's views never reach another's follower.
- **Authorization before delivery.** The socket rechecks a remote session before the handshake
  completes, before every worker value and every second, and closes once the session is revoked or
  expired. A device certificate's socket closes once the certificate may no longer read, checked
  before every worker value and every second (HS2-KY2BV7). A long poll naming the checkout is refused
  before its reply when the session was revoked or the certificate denied meanwhile.
- **Bridges.** The web host bridge keeps its session's checkout for the `tickets` channel socket; a
  remote tab's socket reaches its remote server with the remote checkout and that server's session.
  The project bridge's one `/rt/tickets/poll` checkout condition also covers the exact worker topics
  (`project-bridge.ts`).
- **Producer** (`crates/hotsheet-server/src/realtime/checkout_workers.rs`). While a socket holds a
  private topic, or a long poll asked for it within its wait and linger, one reader per checkout,
  source and variant runs the route's own read (`routes::checkout_workers::read_view`). Every read
  resolves the checkout's linked Git source (`resolve_source`) and revalidates the link before it
  answers. The reader reads the view, then waits up to 15 seconds on its cursor; each new cursor is
  published once. A source that is not linked as Git, a changed link or another failed read publishes
  `unavailable` once and retries with the bounded backoff (1 second doubling to 30 seconds). The reader
  stops at once, and the retained value is dropped, once nobody follows the topic.
- **Client** (`clients/web/src/worker-view-stream.ts`). Each source makes one opening HTTP read
  (`wait_ms=0`), which covers the wait for `welcome`. When the host advertises the family, each pushed
  view replaces the source's view and no long poll runs. A host that does not advertise it, or an
  `unavailable` or malformed value, switches that source to the cursor long poll from its last cursor,
  whose errors say why (HS2-KX87JC); a later ready value switches back. Each cursor is reported once per
  source, and a reported error clears that so a same-cursor recovery clears the warning. Turning Show
  Past on or off restarts the stream on the other topic.
- **Kept.** `GET /checkouts/{checkout}/workers?after=…&wait_ms=…` stays for the CLI, MCP and the
  client's fallback.

## 40.15 Checkout-scoped ticket subscriptions (HS2-BR4TFX)

A native client can bind a `tickets` channel socket or long poll to one open checkout. The browser
bridges use it for every open project whose tab names itself (§40.16, HS2-44YMZ1); without it the
channel keeps its unscoped behavior.

- **Request.** `scope=checkout`, exactly one `checkout` (a plain id registered under exactly that
  id, including long registered checkout identities, HS2-V9JF3Z) and exactly one `client`
  (the tab's plain id, at most 128 characters), with the channel's
  usual authentication: the machine secret, a device certificate, a paired bearer or a browser
  session. A `scope` on another channel, another `scope` value, a missing or repeated `checkout`,
  `client` or `scope`, or a malformed value is refused with 400 `invalid_checkout_scope`; a checkout
  that is not registered gets 404 `unknown_checkout_scope`. Both refusals come before the upgrade or
  the reply. The `welcome` and every poll reply name the scope in `checkout_scope`.
- **Topics.** A scoped follower receives the mirrored change events (§40.9) of the checkout's own id
  (`store:<checkout>`, for example jobs and advisory claims), of each linked Git store whose recorded
  identity verifies, and of the machine-wide `store:` topic. Every other store's events are withheld,
  including under `store:*` and on replay, and the cursor still moves past them. A remote caller also
  loses the gated kinds (pairing requests unless it manages devices, and
  code-plugin status unless it is local). Credentials and grants keep their meaning: the scope narrows
  what a caller already reads and grants nothing.
- **Revalidation.** Before it delivers or replays any store event, the connection rereads the
  checkout's links and store identities, so a relink applies to the next event, and rechecks the
  remote session or device certificate. A checkout that is no longer registered closes the socket
  with the reason `checkout scope is stale`; a poll answers 404. A revoked session closes the socket
  and its poll is refused (401).
- **Presence.** An accepted `hello`, or a validated poll, holds the checkout's presence lease
  (HS2-ARJ9J1) under its checkout and client key, so it reuses the linked
  store rehosting, the repository monitor and its catch-up. The socket holds its lease until it
  closes; a poll holds it for its request, and the reconnect gap covers the pause to the next one.
  Only opening or reopening the socket asks a stale watcher to verify its stream (HS2-5FSJYB); an
  idle socket and later polls never do. `POST /checkouts/{checkout}/close?client=…` ends the lease
  at once, and a late teardown of an older socket or poll cannot reduce a reopened lease (HS2-ZRC3VS).
- **Legacy watermark.** The mirrored payload keeps the change ring's `cursor` and `epoch`, distinct
  from the channel's epoch and sequence. The browser pairs the two transports by that ring position
  (§40.16). The `welcome` and every poll reply also name the ring position they were served at
  (`change_ring`), which bounds the handshake gap of a ticket read (§40.19, HS2-X5ARXN). The tickets
  channel can carry the source-qualified reconnect signal (HS2-WY8QZX), the rest of the stream lifecycle
  (§40.18, HS2-00JF6R) and handshake-gap replay (§40.19). The SharedWorker and bridge-mux sharing
  moved to the channels with HS2-BR87BQ (§40.20).
- **Code and tests.** `crates/hotsheet-server/src/realtime/checkout_scope.rs`; the route wiring is in
  `realtime/routes.rs`. Real TCP: `crates/hotsheet-server/tests/realtime_checkout_scope.rs`. Presence
  lease: `realtime/checkout_scope_tests.rs`. Watcher witness: `watcher.rs #
hs2_br4tfx_scoped_tickets_reconnect_recovers_a_write_held_by_the_native_stream`.

## 40.16 Project ticket changes on the tickets channel (HS2-44YMZ1)

Each open project follows its ticket change kinds on its checkout-scoped `tickets` channel (§40.15).
Since HS2-S17XGB the channels are the web client's only change transport (§40.21).

- **Binding.** The page names its tab (`client`, the change stream's tab id) on the tickets channel's
  socket and long poll. The web host bridge then asks for `scope=checkout` with the project's own
  checkout (`terminal-ws-bridge.ts`), and the project bridge does the same for `/rt/tickets/poll`
  (`project-bridge.ts`). A page-supplied `checkout` or `scope` never passes, and a repeated or
  malformed tab id keeps the unscoped protocol. A remote tab binds its remote checkout the same way.
- **Kinds.** Every kind the server mirrors onto the `tickets` channel (§40.8): every kind that is not
  a host kind or a `terminal_*` kind, including kinds the client does not know yet.
- **One application per change.** Every channel event names the change ring's `epoch` and `cursor`
  (§40.9). A bounded per-project ledger of those positions (the latest 4,096) lets the first copy
  through and drops a repeat (a replayed gap, §40.19, or another channel). The channel's events run
  through the project's change consumer (`project-change-poll.ts`), one at a time in channel order,
  so the same ticket refresh, local-write barrier and per-kind handlers run. Ticket kinds are
  re-read nudges, so a copy the ledger has forgotten costs one more read, never a wrong state.
- **Unscoped connections.** A `welcome` or poll reply without `checkout_scope` (an older bridge or
  server, or a connection made without the bridge) would carry every store's events. The project
  applies nothing from it and lets go of `store:*`.
- **Recovery.** A reconnect resumes from the channel cursor, so the server resends what was missed.
  A channel `reset` reconciles like a legacy overflow: the project's tickets and the state its
  resync covers are read again.
- **Idle cost.** The project's tickets channel socket is the one the orchestration and worker topics
  share. It adds no timer or poll, and a quiet socket exchanges only heartbeats.
- **Related moves.** The host latest-value kinds and `terminal_renamed` moved with HS2-C47C43
  (§40.17), the stream lifecycle with HS2-00JF6R (§40.18), handshake-gap replay with HS2-X5ARXN
  (§40.19) and cross-tab sharing with HS2-BR87BQ (§40.20). HS2-S17XGB removed the legacy client
  (§40.21).
- **Tests.** Real TCP: `crates/hotsheet-server/tests/realtime_checkout_scope.rs #
hs2_44ymz1_scoped_ticket_events_name_the_legacy_ring_cursor_live_and_on_replay`. Client:
  `clients/web/src/tickets-channel-changes.test.ts`, `realtime-channel.test.ts # HS2-44YMZ1`,
  `features/runtime-split-controllers.test.ts # HS2-44YMZ1`, and the bridge cases in
  `project-bridge.test.ts` and `terminal-ws-bridge.test.ts`. Browser:
  `clients/web/tests/tickets-channel-changes.spec.ts`.

## 40.17 Host latest kinds and terminal renames on their channels (HS2-C47C43)

Each open project also takes the host latest-value kinds from its `host` channel, and terminal
renames from Terminal control's `terminal` channel. They share the project's ledger of change-ring
positions with the tickets channel (§40.16), so a repeated copy is dropped.

- **Host kinds.** The project follows `<kind>:*` on its host channel for every host latest-value
  kind the browser reads: `live_state`, `host_health`, `provider_usage`, `drive_provider_usage`,
  `tool_capacity`, `mcp_presence`, `standby_settings`, `feature_settings`, `browser_grants` and
  `pairing_requests` (`clients/web/src/host-channel-changes.ts`). `terminal_provider_usage` is
  mirrored too, but no browser surface reads it, so it is not followed.
  - _Payload._ The latest value is the mirrored change event, which names the ring's `epoch` and
    `cursor` (§40.9). A value without the epoch (an older server) is not applied.
  - _Application._ Each value runs through the project's change consumer, so the same resources
    read again, through the same coalescing and cursor watermarks. Every kind is a re-read nudge or
    a snapshot (`live_state` applies only a newer `epoch_ms` and revision), so a coalesced value or a
    copy the ledger has forgotten costs at most one more read.
  - _Audience._ The host channel is not checkout-scoped: it carries every store's host kinds. The server withholds the gated kinds from a remote caller
    (§40.9), so a read-only session never sees `pairing_requests`.
  - _Recovery._ A subscribe and a reconnect send each topic's current value unless `seen` holds it.
    A `reset` re-reads the host resources (live state, host health, provider usage, standby and
    feature settings, browser grants, pairing requests, drive context, launch availability and the
    terminal dashboard) and rechecks a remote tab's session, as a stream resync does.
- **Terminal renames.** Terminal control's subscription to `store:` on the terminal channel hands
  each `terminal_renamed` to every member project, which claims its ring position in its own ledger
  and retitles the tab (`clients/web/src/terminal-control.ts`). Terminal control's dashboard stamps
  name the ring's epoch, so a resync no longer clears them; the project stream's reconnect
  only retries an incompatible terminal channel (HS2-WY8QZX's reconnect signal, §40.18).
- **Idle cost.** The subscriptions ride the project's host socket and the shared Terminal control
  socket, which are already open. They add no timer or poll.
- **Tests.** Server: `realtime/tests.rs # hs2_c47c43_recorded_latest_values_name_the_ring_epoch` and
  real TCP `tests/remote_auth.rs #
hs2_c47c43_host_latest_values_name_the_ring_and_withhold_pairing_requests`. Client:
  `clients/web/src/host-channel-changes.test.ts`, `terminal-control.test.ts # HS2-C47C43` and
  `features/runtime-split-controllers.test.ts # HS2-C47C43`. Browser:
  `clients/web/tests/host-terminal-channel-changes.spec.ts`.

## 40.18 Stream lifecycle on the tickets channel (HS2-00JF6R)

A project hangs its stream lifecycle off two reports besides events: that its stream (re)established
continuity (`initial`, `reconnect`, or an `overflow` it could not replay) and that it failed. The
legacy change stream used to make them; the checkout-scoped `tickets` channel (§40.15) makes them
now.

- **Owner.** The tickets channel owns the lifecycle. HS2-S17XGB removed the legacy stream and the
  development switch `hotsheet.legacy-change-stream` that once chose between them (§40.21).
- **Reports** (`clients/web/src/project-channel-lifecycle.ts`):
  - The first `welcome` or poll reply that names the checkout scope is `initial`. One that arrives
    after a failure is `reconnect`. A channel already open for another surface counts as `initial`
    when the project starts following it.
  - Each ended or failed connection is a failure, carrying the long poll's error when there is one.
    A protocol mismatch is reported once.
  - A channel `reset` is the tickets follower's overflow, as before (§40.16).
  - An unscoped connection is not the project's stream and reports nothing.
- **What hangs off them.** The same handling the legacy reports had
  (`features/project-change-streams.ts`):
  - Every resync re-reads the event-driven state (HS2-NKCXW4); a reconnect also re-reads drive
    connections and rechecks a remote tab's session.
  - Stream health for Standby's freshness line (HS2-EQVZTZ).
  - A remote session recheck once per failing streak (HS2-F7FARH, HS2-X8E1M2).
  - A lost project session reopens the project (HS2-6DPA11). The bridge refuses the socket of a
    project it holds no session for, so the channel falls back to its long poll, whose 404 names
    the loss.
- **Reconnect signal (HS2-WY8QZX).** A `reconnect` of the project's own stream gives the project's
  incompatible channels and Terminal control's terminal channel one more attempt. A wake does the
  same, so a user or the network coming back can clear a mismatch after a rebuild.
- **Wake (HS2-ZTAJ1R).** A wake also wakes every channel of the project's server. It only ends a
  backoff early. A channel on its long poll reports the reconnect from that first zero-wait poll
  (§40.2), not after a held poll's whole wait (HS2-XJ0KD6).
- **Client build (HS2-KPJWBK).** The web host's bridge adds `client_build` to each channel socket's
  first `welcome`, and the page notes it. The channel long poll carries none; a page on the long poll
  learns the build from its next socket.
- **Not moved here.** Handshake-gap replay (HS2-SQKJYG) moved with HS2-X5ARXN (§40.19). Cross-tab
  sharing of the channel sockets moved with HS2-BR87BQ (§40.20).
- **Idle cost.** No timer, poll or frame is added. The reports come from the channel's own status
  and failures.
- **Tests.** Client: `project-channel-lifecycle.test.ts`, `realtime-channel.test.ts # HS2-00JF6R`,
  `realtime-channels.test.ts # HS2-00JF6R`, `features/runtime-split-controllers.test.ts #
HS2-00JF6R` and `terminal-ws-bridge.test.ts # HS2-00JF6R`. Browser, against the real server:
  `clients/web/tests/stream-lifecycle-channel.spec.ts`: the page follows another writer's changes and
  resyncs after a dropped channel socket.

## 40.19 Handshake-gap replay on the tickets channel (HS2-X5ARXN)

A project reads its tickets over HTTP while its stream handshakes separately, in either order. Each
ticket read is stamped with the change cursor it was served at (`X-Hotsheet-Change-Cursor`,
HS2-SQKJYG). A change between that stamp and the stream's first handshake is in neither: the read
missed it and the stream starts after it. The checkout-scoped tickets channel now names where it
starts, and replays the span itself.

- **Watermark.** A scoped `welcome`, and every scoped poll reply, carry
  `change_ring: {"epoch": …, "cursor": …}`: the change ring's run and last recorded cursor. The server
  reads it under the change ring's lock together with the channel's sequence. Mirroring publishes
  inside that lock (§40.9), so every change up to the cursor sits at or below the reply's `seq`, and
  the channel delivers every later one. An unscoped connection names none.
- **Covered topics.** The watermark holds for the topics that handshake followed: the `hello`'s, or
  the poll's. A subscription added later is sent only what is published after it. So the client
  (`RealtimeChannel.changeRing(topic)`) trusts the watermark only for a topic its handshake covered.
- **Replay.** `GET /rt/tickets/poll` with the checkout scope, `ring_epoch` and `ring_after` (both, and
  no channel `epoch`/`after`) answers at once with the checkout's mirrored `store:` events whose ring
  cursor is above `ring_after`, filtered like any scoped delivery, plus a fresh `change_ring`.
  - It answers `reset` when the span cannot be served: another server run, or a span whose events the
    channel's resend ring has already evicted. The hub keeps the highest evicted ring cursor for this.
  - Any other combination of the two parameters, or an unscoped request, is refused with 400
    (`ring_replay_needs_checkout_scope` for an unscoped one).
- **Client** (`features/project-change-streams.ts`, `change-read-gap.ts`). The tickets channel owns
  the check (§40.18):
  - The channel's first scoped resync hands its watermark to the
    HS2-SQKJYG reconciler. A read stamped below it replays the span over the channel
    (`Api.ticketsRingReplay`). A ticket change in that span schedules the ordinary ticket refresh,
    once. Every other change in the span (a group rename, a registry publication state, a repository
    change) reaches its handler as if the stream had delivered it, since no later delivery carries
    it (HS2-TRRA7H).
  - A missing watermark (an older server, or a channel that handshook before the project followed it)
    and a `reset` reconcile once, as an overflow.
  - The replayed span passes through the shared ring ledger (§40.16), so a change a channel already
    applied is not reconciled again.
- **Idle cost.** An idle start, where the read was stamped at the watermark, makes no request. A
  replay is one zero-wait request per gap. No timer, poll or socket frame is added.
- **Tests.** Server: `realtime/tests.rs #
hs2_x5arxn_a_ring_replay_returns_the_mirrored_span_and_resets_what_it_cannot_serve` and real TCP
  `tests/realtime_checkout_scope.rs # hs2_x5arxn_a_scoped_welcome_names_its_ring_position_and_replays_a_read_gap`.
  Client: `change-read-gap.test.ts`, `realtime-channel.test.ts`, `tickets-channel-changes.test.ts` and
  `features/runtime-split-controllers.test.ts`, each `# HS2-X5ARXN`. Browser, against the real server:
  `clients/web/tests/handshake-gap-channel.spec.ts`. A write between the ticket read and the channel
  `welcome` appears once, after one collection read. HS2-TRRA7H: real TCP `tests/realtime_checkout_scope.rs #
hs2_trra7h_a_group_registry_write_reaches_the_scoped_long_poll_on_replay_and_live`, client
  `features/runtime-split-controllers.test.ts # HS2-TRRA7H`, and browser `ticket-groups.spec.ts #
HS2-TRRA7H`: a group rename held inside the handshake gap appears after one group read.

## 40.20 Sharing channel sockets and long polls (HS2-BR87BQ)

A tab follows a `tickets` and a `host` channel per open project and Terminal control's `terminal`
channel per server. Each was its own browser socket, and each fell back to its own long poll. The
legacy change stream shared one bridge socket per tab (HS2-QJR1K6), one long poll per tab
(HS2-6W1NNF), and with the opt-in worker setting one socket across tabs (HS2-NP7R42). The channels
share the same way, which let HS2-S17XGB remove the legacy stream without losing any of it.

- **What stays per tab.** Each channel keeps its own `RealtimeChannel`: its cursor, the project's
  change-ring ledger (§40.16), the lifecycle reports (§40.18) and the handshake-gap check (§40.19).
  Each virtual socket names the tab's own path, so the bridge gives it the tab's own upstream: the
  checkout scope and the presence lease stay keyed by the tab id (§40.15), and closing one tab ends
  only its own leases. Only the browser connection is shared.
- **Channel mux.** `GET /__hotsheet/channel-mux/ws` on the web host carries virtual channel sockets
  (`clients/web/src/realtime-channel-mux.ts`). Version 1 frames:
  - browser to bridge: `{"version":1,"type":"open","id":…,"path":…}`, `send` with `data`, and `close`;
  - bridge to browser: `opened`, `message` with `data`, and `closed` with an application close code
    (4000 to 4999) and reason when the upstream sent one.

  `path` is the path and query a direct channel socket would use
  (`/__hotsheet/project-api/<project>/[terminal-control/<id>/]rt/{channel}/ws`). The bridge resolves
  and pipes it with the same code as a direct upgrade (`terminal-ws-bridge.ts`): project resolution,
  checkout-scope binding, remote options and revocation, the Terminal-control scope check, and the
  `client_build` welcome annotation (§40.18). What a direct upgrade refuses is answered `closed`. A
  malformed command closes the mux socket (1008). One mux socket carries at most 256 virtual sockets.

- **Browser side.** The mux socket opens with the first virtual socket and closes with the last.
  Nothing is sent for a virtual socket that is not open, nor on a mux socket that is not open. A mux
  socket that drops ends every virtual socket, so each channel backs off and resumes from its own
  cursor. A web host that does not answer the upgrade within 1.5 s, refuses it, or breaks the frame
  contract before its first answer does not carry the mux: every channel then uses its own socket. A
  channel of a server reached without the web host's bridge always uses its own socket.
- **Across tabs.** The change-stream SharedWorker (`change-stream-shared-hub.ts`) relays channel
  sockets (`realtime-channel-relay.ts`); since HS2-S17XGB that is all it hosts: each tab's port opens its sockets on one mux socket per web
  host, shared by every port. The page holds a port, a heartbeat (20 s ping and 90 s limit,
  HS2-0WJ4W6) and a `pagehide` listener only while a relayed socket is open. A tab that
  closes tells the worker at once; a port that stops pinging is swept. A worker that stops answering
  ends the tab's relayed sockets, and the channels reconnect through a new worker connection. After
  three failed worker sessions in a row, or without SharedWorker, the tab shares its own mux socket.
- **WebKit.** WebKit can lose a SharedWorker's sockets, without a close event, when the tab that
  started the worker closes. The other tabs' channels then recover through their liveness check (two
  missed heartbeats plus five seconds) and resume from their cursors, so nothing is lost; the delay is
  tracked in HS2-G08TRC.
- **Adoption gate.** The cross-tab gate the legacy stream used now gates only channel sharing
  (`realtime-channel-sharing.ts`): `hotsheet.change-stream-worker` = `true` shares across tabs, and
  `hotsheet.change-stream-shared-worker` = `false` (or no SharedWorker) keeps the sharing to the tab.
  Off by default; flipping the default is HS2-W9MCJM.
- **Long polls.** Every channel long poll takes one of the origin's four direct-poll slots
  (`realtime-poll-slots.ts` over `change-poll-slots.ts` and `change-poll-slot-leases.ts`,
  HS2-GDF4ZJ), on by default.
  With no other poll waiting, a poll holds its slot for its whole `wait_ms`. A poll that had to wait,
  or one granted while others wait, gets at most one second, and a held poll yields after a
  one-second turn when another poll waits here or in another tab (HS2-EZN3NY). A yielded poll is
  reissued with the same query, so the channel's cursor is unchanged and the server resends what it
  missed; the channel never sees the yield. Waiting sends no request.
- **Idle cost.** No timer, socket or request while nothing is subscribed. A connected channel still
  exchanges only the server's heartbeats; the page's worker heartbeat runs only while a relayed socket
  is open, and a poll's slot wait sets one short timer that is cleared when the slot is granted.
- **Tests.** Client: `realtime-channel-mux.test.ts`, `realtime-channel-relay.test.ts` (including two
  hub ports on one mux socket, a tab leaving and the sweep) and `realtime-poll-slots.test.ts`. Bridge
  against real sockets: `terminal-ws-bridge.test.ts # HS2-BR87BQ`. Browser, against the real server
  and the real bridge code, in Chromium and WebKit: `clients/web/tests/channel-socket-sharing.spec.ts`.
  Two tabs share one channel socket through the SharedWorker, the other tab stays live when one
  closes, and a dropped socket reconnects; and the app runs every channel of a tab on one socket
  without SharedWorker, through a reconnect.

## 40.21 Retiring the legacy change stream (HS2-AD0BXV)

Every kind the legacy change stream (`/ws/sync`, `/ws/poll`) delivered has a channel replacement
(§40.16 to §40.20). The removal happens in stages, so the browser suite never depends on a stream
that is gone:

1. **Test fixtures (shipped).**
   - A mocked project takes its change events from `mockProjectChannels`
     (`clients/web/tests/project-channels-fixture.ts`). The fixture serves the project's
     checkout-scoped tickets channel and its host channel over the socket and the genuine long poll.
     Its `publish` routes a recorded change event by kind as `realtime/mirror.rs` does.
     `openDemoProject` installs it. A spec can also serve Terminal control's `terminal` channel
     for the terminal kinds, and every mocked project's channels at once (HS2-KDMHCQ).
   - A real-server spec's `routeProjectChangeSocket` also pipes the tickets and host channel
     sockets, with the bridge's checkout scope, and the `terminal` channel socket (HS2-KDMHCQ).
   - `clients/web/src/legacy-change-stream-policy.test.ts` holds the browser test files that still
     name the legacy routes to a list that only shrinks; after stage 3 it lists only
     `contracts.spec.ts`, which exercises the server routes.
2. **Spec migration (shipped).** HS2-SEZK6F (mocked and real-server specs) and HS2-KDMHCQ
   (`providers.spec.ts`) moved the remaining specs. `providers.spec.ts` takes every change event
   from its mocked or piped channels. A migrated mocked spec installs `mockProjectChannels` after
   its catch-all route. A real-server spec pipes its channel sockets with `routeProjectChangeSocket`
   instead of closing every socket (HS2-SEZK6F). A real-server spec that proxies or rewrites a channel's long poll scopes it with
   the bridge's `projectScopedServerPath`, and one that reads the change ring itself reads a channel
   poll, merging channels by each payload's ring cursor. The fixture's `restart` starts another
   server run (a new channel epoch), as a restarted host does.
   - A Playwright socket route that closes a socket still lets it open first, so a channel behind
     one counts no failed open and seldom falls back to its long poll. A real-server spec therefore
     pipes its tickets channel (`routeProjectChangeSocket`) rather than closing it, and
     `mockHostChannel` can pipe the host channel to the server while it keeps the sampler topics
     synthetic. A page-wide fake `WebSocket` (the terminal fixture) refuses channel sockets and the
     channel mux, so the channels poll the mocked project (HS2-XJ0KD6).
3. **Channel-only client (shipped, HS2-S17XGB).** The web client runs on the channels alone.
   - _Removed:_ the legacy stream in `features/project-change-streams.ts` and the
     `hotsheet.legacy-change-stream` switch; `change-ws-mux`, `change-poll-mux` and
     `change-mux-bridge`; the legacy worker host, runtime, protocol and dedicated worker entry; the
     transport half of `project-change-poll.ts` (now only the change consumer); the bridge's
     `/ws/sync` resolution and `/__hotsheet/change-mux/{ws,poll}` (`projectChannelWebSocketUrl`
     replaces `projectChangeWebSocketUrl`); the interim fixtures `idleLegacyChangePoll` and
     `answerLegacyChangePoll`; and the legacy-only specs `change-poll-mux.spec.ts`,
     `change-stream-worker.spec.ts` and `change-stream-shared-worker.spec.ts`, with the legacy-on
     variants of the channel specs.
   - _Kept:_ the four direct-poll slots (`change-poll-slots.ts`, `change-poll-slot-leases.ts`), the
     SharedWorker hub and entry (channel relay only), and the channel mux, relay and sharing
     modules. The `hotsheet.change-stream-worker` and `hotsheet.change-stream-shared-worker`
     settings now gate only channel sharing (§40.20).
   - _Policy:_ `legacy-change-stream-policy.test.ts # HS2-S17XGB` fails when client source names a
     legacy route, the legacy mux endpoint or the switch.
   - _Consumer branches (HS2-H7HB8S):_ the change consumer is fed only by the tickets channel, the
     host latest-value topics and the ring replay, and none of them carries a permission,
     notification, conversation or terminal kind (`parseTicketsChannelEvent`,
     `HOST_LATEST_KINDS`, `realtime/mirror.rs` `route`). Its conversation fallback
     (`followHostConversation().owns()`), consumer-side permission routing
     (`machineSupported()`), notification fallback, `terminal_renamed` branch and
     `terminalControl.legacyNeedsRefresh` were removed; only the `mcp_presence` dashboard refresh
     stays. The resync-time inbox refresh for a host without the notifications topic stays.
4. **Server (shipped, HS2-WFNQKA).** The server no longer answers `/ws/sync` or `/ws/poll`.
   - _Removed:_ both routes and their handlers (`ws_sync`, `poll_events` in
     `routes/store_scoped.rs`), the remote-visibility helpers only they used, the `/ws/poll` wait
     limits in `change_contract.rs`, their `request_timing`/`blocking_offload` entries, their
     OpenAPI paths and the poll envelope, and the Rust tests of the routes themselves.
   - _Kept:_ the change ring (cursors, `epoch`, the ring replay the scoped tickets channel serves),
     the presence lease a scoped tickets socket or poll holds, and the mirror onto the channels.
   - _Tests:_ integration tests that read the ring through `/ws/poll` read the channels instead,
     through `crates/hotsheet-server/tests/support/change_feed.rs`: it marks the `tickets`, `host`
     and `terminal` channels' positions and returns the mirrored change events since the mark in
     ring order.
   - _Policy:_ `legacy-change-stream-policy.test.ts` fails when a browser test names a legacy route.

There is no compatibility period (§40.1).
