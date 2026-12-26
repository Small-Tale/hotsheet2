# 37. Remote-change notifications

Status: partial. The contract, connections, bindings, router, hub and headless workflow ship
with HS2-8X2S08, the Ably adapter with HS2-BWJWWX, and the server lifecycle and health
with HS2-6269XG, waking Git ticket-store sync with HS2-HY8ZPG, and the server configuration
routes and Project Settings › Remote changes with HS2-9DHKTF. The read-only code checkout
freshness check, its state and its Refresh trigger ship with HS2-QFCZFM
([06](06-clients.md)), and a hint or recheck wakes it with HS2-1XZ36Z.

A Hot Sheet server learns that a Git remote advanced by running its own sync. An external event
service (a GitHub webhook fanned through a realtime channel, for example) can say so sooner. This
document defines the optional, inbound path: a _hint_ that a remote may have advanced, which a
consumer answers by checking the authoritative remote. It is separate from AI-tool plugins,
ticket providers and the outbound notifiers of [32-notifier-plugins.md](32-notifier-plugins.md).

## 37.1 Principles

- **Git is authoritative.** A hint is untrusted. It cannot change Git status, ticket data or a
  claim. Its only effect is to ask a consumer to _check_ a source now.
- **Optional.** An unbound project or ticket store behaves exactly as before. A machine with no
  connection runs no thread and opens no socket.
- **No secret leaves its store.** A connection's credential lives in the OS credential store,
  never in the registry, a project file, a browser response, a log or a ticket note. Its `Debug`
  output prints `<redacted>`.
- **No client polling.** A connection is a push stream. The hub's only periodic local wake is an
  adapter checking its stop flag; no request is issued on a timer.

## 37.2 The adapter contract (version 1)

`hotsheet_notify::remote_change::model::ChangeAdapter` is one external event service:

| Member                               | Meaning                                                                                                                                    |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `descriptor()`                       | id, display name, contract version, the plain settings it takes, and whether it needs a credential                                         |
| `run(context, channels, emit, stop)` | open the connection, attach `channels`, report events until `stop` is set (`Ok`) or it fails (an `AdapterError`); never retries on its own |
| `test(context)`                      | one cheap real check of the configuration and credential                                                                                   |

An adapter emits two kinds of event: `Connected { resumed }` once the channels are attached (and
again after a gap the adapter itself resumed over), and `Hint { channel, hint }`. A `ChangeHint`
is the normalized form: the repository identity (`id` and/or `full_name`), the full ref name, the
tip the event advertised, the delivery's event id and a time. A failure is `Auth` (retrying cannot
help), `Config` (it cannot work) or `Transient` (reconnect).

## 37.3 Connections and bindings

`<HOTSHEET_HOME>/remote-change/connections.json` (machine-local, mode 0600, replaced atomically
under a lock, secret-free) holds two lists.

- A **connection** is reusable: `{id, plugin, settings, credential}`. `settings` are plain values
  the plugin's descriptor names (a token pasted as a setting is refused); `credential` names the
  credential-store account `remote-change.<id>`.
- A **binding** ties a **source** to a connection: `{source, connection, channel, repository,
refs}`. Source, connection and channel together are its identity. A source is
  `checkout:<checkout id>` for a project's code checkout or `store:<instance id>` for a Git ticket
  store (every clone of the store answers to it). `repository` is the identity the source expects
  events about (`owner/name` and/or the service's numeric id); a binding without one is refused.
  `refs` are exact names or prefixes ending in `*` (default `refs/heads/*`, so tags are not
  followed unless asked).

A project code repository and several Git ticket stores may bind to one connection, each with its
own channel, repository and refs. A newer-schema or damaged file is refused and left as it is.

## 37.4 Trust and replay

The `Router` decides, for each hint, whether it is for a bound source:

1. **Channel.** No binding on this connection and channel: ignored (`unknown_channel`).
2. **Identity.** The hint's repository must agree with the binding's: a field both sides state may
   not differ (names compare case-insensitively; a differing id wins over a matching name), and at
   least one field must be stated by both, so a hint that names nothing never matches
   (`wrong_repository`).
3. **Ref.** The ref must be one the binding follows (`unfollowed_ref`).
4. **Duplicates.** A delivery is a duplicate, per source, if its event id or its (ref, tip) was
   already handled. Both keys are recorded, so a delivery repeated under a new id still collapses,
   and a source reached through two bindings or channels is told once. Memory is bounded (2048
   keys, oldest forgotten first).
5. **Coalescing.** The first hint for a (source, ref) after a quiet window is delivered at once; hints
   inside the window are held, and one trailing delivery with the latest hint goes out when the window
   ends. A dispatcher thread sleeps to that deadline; nothing polls.

Delivered hints are `RemoteChange { source, ref_name, advertised_tip, event_id }`. The advertised
tip is something to compare against, never a fact to store. Out-of-order delivery is harmless:
a late older hint is, at worst, one more idempotent check. Ignored hints are counted by reason and
never logged with their content.

## 37.5 The hub

`Hub` shares one subscription per (connection, channel) however many sources are bound, runs one
supervised thread per connection, and reports a typed `Health` per connection: `idle`,
`connecting`, `connected`, `reconnecting {error, retry_in_ms}`, `auth_failed`, `misconfigured`.

- **Connect and reconnect.** After the first connect, and after any later connect that cannot vouch
  for the gap (`resumed: false`), the hub asks the listener to **recheck** every source bound to the
  connection, because a stream may have missed events. A reconnect that resumed over the gap does not.
- **Bounded backoff.** A transient failure waits 500 ms, 1 s, 2 s, … up to 60 s before reconnecting;
  a stop wakes it at once.
- **Terminal failures.** A refused credential, a bad configuration, a missing credential or a
  plugin this build lacks stops the connection until it changes; it does not loop. Storing or
  replacing its credential (`connection secret`) wakes the server to reload and retry the stopped
  connection. If the wake arrives while an attempt is finishing, that attempt can retry with the
  replacement. An already healthy connection stays attached (HS2-01JYGJ, HS2-N16R1M).
- **Reload.** `reload()` re-reads the registry: an unchanged connection is left alone, one whose
  definition or channel set changed restarts, one nothing is bound to stops and reads `idle`, and a
  source that lost its bindings has its held hints forgotten.

The server owns the hub (HS2-6269XG). It reads the registry at startup and after a
native file notification, including atomic replacement and removal. The existing
machine watcher also covers credential-only CLI changes through an empty `credential-wake`
file in the remote-change directory. The credential command leaves `connections.json` alone.
A valid registry with at least
one binding creates the hub. Unbinding the last source or stopping the server shuts
it down and joins its workers. Server shutdown waits within its configured drain
limit when an adapter is still connecting. An unreadable or malformed registry leaves
the last loaded configuration active. An unbound server runs no hub or adapter thread.

Authenticated `GET /remote-change/health` returns a `connections` map keyed by
connection id. The host realtime topic `remote-change-health` publishes the same
latest snapshot. Each value contains the state and, where applicable, `since_ms` or
`retry_in_ms`. Adapter error text and credentials stay on the machine. A configured
unbound connection reports `idle`. Deleting a connection removes it from the snapshot.

The consumer implements `ChangeListener` (`changed`, `recheck`, `health`). The server
publishes health and wakes bound Git ticket stores.

**Waking a Git ticket store (HS2-HY8ZPG).** A hint, or a recheck after a connect or a gap, for a
`store:<instance id>` source asks the host's sync loop for a prompt pass over every local clone
of that store. A clone is a hosted store or a Git store linked to a registered checkout whose
`hotsheet-store.json` carries the instance id. Routing is by that identity, never by a shared
channel, so two stores in one project bound to one channel each sync only on their own hints.

- The request is the same one a CLI write makes (`POST /sync/kick`, HS2-D9ZGAE). The sync
  loop's fetch, semantic integration, indexing and change stream stay authoritative, and the
  hint's advertised tip is never used.
- The loop coalesces the request with other kicks and runs one sync at a time. While an
  unreachable remote holds it in backoff, the request waits for the backed-off pass instead of
  adding one. The 30 s healthy cadence is unchanged, so a missed or absent hint costs at most
  that cadence.
- A clone with no remote, or a designated root whose enclosing code repository owns its Git
  (HS2-V6JEBR), is skipped: a hint never starts ticket-store Git work there.
- The lookup reads store metadata and asks Git whether a clone publishes, off the hub's threads.
  Nothing runs on a timer.
- `checkout:` sources are code freshness, below.

**Waking a code checkout's freshness check (HS2-1XZ36Z).** A hint, or a recheck after a connect
or a gap, for a `checkout:<checkout id>` source runs that registered checkout's read-only remote
check (HS2-QFCZFM, [06](06-clients.md)): one `git ls-remote` of the current branch's configured
upstream, compared with its last-fetched tracking ref.

- Routing is by the exact checkout id. An unregistered id wakes nothing.
- A hint must name the ref the checkout's branch follows (`branch.<name>.merge`), read locally.
  A hint for another branch, a detached HEAD or a branch without a remote upstream contacts
  nothing. A recheck has no ref and checks the followed branch.
- The advertised tip is never used, and nothing is fetched, pulled or written.
- The check is the one `POST /checkouts/{reference}/repository/freshness` runs. It is coalesced
  per checkout with the open check and explicit Refreshes, and `repository_changed` goes out
  only when the result changes. A wake also covers the project-open check.
- Missed events are covered by the hub, not a timer: its recheck after a first or unresumed
  connect, behind the bounded reconnect backoff above. A resumed reconnect rechecks nothing.
  An idle connected hub issues no remote request.

## 37.6 Headless workflow

`hotsheet_notify::remote_change::workflow::Workflow` is the one implementation behind
`hotsheet-cli remote-change` and the server's settings. Every operation is idempotent and returns
the registry's change (`created`, `updated`, `unchanged`, `removed`, `absent`).

| Command                                                                                  | What it does                                                                                                                                                                                         |
| ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `plugins`                                                                                | the adapters this build supports, with settings and credential                                                                                                                                       |
| `connection add <id> --plugin <p> [--setting k=v]`                                       | add or change; an unknown plugin is `unsupported_plugin` naming the available ones; settings are checked against the descriptor; the answer names `connection secret` when the credential is missing |
| `connection secret <id> [--delete]`                                                      | store (value on standard input), replace or delete the credential; the value is never printed                                                                                                        |
| `connection test <id>`                                                                   | one real call through the plugin; a missing credential is a failed test that names the command                                                                                                       |
| `connection show <id>`; `list` or its alias `connection list` (HS2-DZ6YRW)               | one connection, or every connection and binding (the same JSON); a credential reads `stored` or `missing`                                                                                            |
| `connection remove <id>`                                                                 | refused while bound; deletes the credential with the connection                                                                                                                                      |
| `bind <source> --connection --channel --repository [--repository-id] [--ref]` / `unbind` | add or remove a binding; `--store <path>` binds a Git store's shared identity                                                                                                                        |

If the credential operation succeeds and the wake cannot be delivered, the command reports
that result and asks for the same command again. A repeated command can deliver the wake
without another credential change (HS2-N16R1M).

### 37.6.1 Server routes and Project Settings › Remote changes (HS2-9DHKTF)

The server exposes the same workflow under `/checkouts/{reference}/remote-change`
(`crates/hotsheet-server/src/routes/remote_change.rs`; schemas in
`docs/contracts/v1/openapi.yaml`). Every route needs the server secret.

| Route                                        | Workflow operation                                                                                                                                           |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `GET`                                        | `list`, plus `sources_available` (this checkout's code source and each linked Git store with its suggested repository and last sync) and the health snapshot |
| `PUT/DELETE .../connections/{id}`            | `connection add` / `connection remove`                                                                                                                       |
| `PUT/DELETE .../connections/{id}/credential` | `connection secret` (the value in a 16 KiB JSON body, never returned) / `--delete`                                                                           |
| `POST .../connections/{id}/test`             | `connection test`                                                                                                                                            |
| `PUT/DELETE .../bindings`                    | `bind` / `unbind`; a source this checkout does not offer is `invalid`                                                                                        |

Errors keep the workflow's code: `not_found` 404, `conflict` and `corrupt` 409, `invalid` and
`unsupported_plugin` 400, `backend_unreachable` 503, others 500.

Connections belong to the machine and are shared by every project on it; bindings name one
project's sources. Project Settings › Remote changes lists this machine's connections with their
health, and this project's bindings with when each source last heard a hint and when a store last
synced. The health snapshot also carries `sources.<source>.last_event_ms`, the host time of the last
matching hint (never its tip or event id), and the page follows the host's `remote-change-health`
topic while it is open. Each connection's menu tests it, stores or replaces its credential, or
removes it after confirmation (refused while bound). Each binding's menu unbinds it. The dialogs
write only on submit. A typed credential leaves the browser once, in that write, and is never kept
in page state.

## 37.7 Limits and failure semantics

At most 256 bindings and 16 refs per binding; a setting value is at most 1024 printable characters;
a credential at most 4096. A damaged registry stops every command that would write it. A service
outage never affects Git sync, which keeps its own schedule.

## 37.8 Status

| Piece                                                         | Status                                                     |
| ------------------------------------------------------------- | ---------------------------------------------------------- |
| Contract, registry, router, hub, workflow, CLI                | shipped (HS2-8X2S08)                                       |
| Ably adapter and the GitHub push mapping                      | shipped (HS2-BWJWWX); the live service check is HS2-EZHM94 |
| Start and reload the server hub and publish connection health | shipped (HS2-6269XG)                                       |
| Wake Git ticket-store sync from a hint or recheck             | shipped (HS2-HY8ZPG)                                       |
| Wake code checkout freshness from a hint or recheck           | shipped (HS2-1XZ36Z)                                       |
| Server configuration routes and client settings               | shipped (HS2-9DHKTF)                                       |

## 37.9 The Ably adapter (HS2-BWJWWX)

`--plugin ably` subscribes to [Ably Realtime](https://ably.com/docs/protocols) channels and turns
a GitHub `push` webhook delivered through an Ably incoming webhook into a hint. One connection can
serve a project's code repository and several Git ticket stores: each binds its own channel (or
shares one), expected repository and refs, and one WebSocket attaches every channel the bindings
name. Ably is optional: no other part of Hot Sheet needs an account.

**Setup.** Create an Ably app and an API key whose capability is _subscribe only_ on the bound
channels; then

```sh
hotsheet-cli remote-change connection add shared --plugin ably
hotsheet-cli remote-change connection secret shared      # the key, on standard input
hotsheet-cli remote-change connection test shared        # connects, expects CONNECTED, closes
hotsheet-cli remote-change bind checkout:<checkout id> --connection shared \
  --channel repo-events --repository owner/name
```

The optional `endpoint` setting (`wss://host[:port]`, or `ws://` in development only when the host
is exactly `localhost`, `127.0.0.1` or `[::1]`, so `ws://localhost.example.net` is refused,
HS2-69T19N) overrides `wss://main.realtime.ably.net`. The webhook's _publish_ URL and key belong
to GitHub and Ably only: Hot Sheet never stores them, and the subscribe key never reaches a browser.

**The connection.** Blocking `tungstenite` over `wss` uses the shared `aws-lc-rs` TLS provider
from `hotsheet_http::crypto_provider()` (HS2-C51KNF) and the bundled web PKI roots.
The connection uses JSON protocol version 2 with heartbeats.

**Token authentication (HS2-3FY66R).** The API key never travels in a URL, where a proxy or
service log could keep it. Before each connection the adapter asks Ably's REST API for a token:
`POST /keys/<key name>/requestToken` on the endpoint's own domain (`https://` beside `wss://`, or
`http://` beside a loopback `ws://` in development). The key goes only in that request's
`Authorization: Basic` header, and redirects are refused. The request asks for subscribe on
exactly the bound channels (a `connection test`, which binds none, inherits the key's own
capability) and a 30-minute `ttl`. The connect URL carries `accessToken`. A reconnect inside
the token's life reuses it; a changed key, endpoint or channel set asks for a new one.

- **Renewal.** At three quarters of the lifetime the service granted (measured from the token's
  `issued` to its `expires`, so clock skew does not matter), the adapter asks for a new token and
  sends it in an `AUTH` message on the open connection. It sends nothing else on a schedule. When the service
  sends `AUTH` itself, the adapter renews at once. A `CONNECTED` that follows updates the
  connection details. A renewal that fails transiently keeps the current token and tries again
  halfway to its expiry, never sooner than the 15 s handshake bound.
- **A lapsed or refused token.** A token error (codes 40140–40149, 40142 when the token
  expired) on `ERROR` or `DISCONNECTED` is transient. The token is dropped, and the hub's
  reconnect asks for a new one and resumes. A refused token request (HTTP 401 or 403, or an
  authorization code) is an auth failure. A server error, an unreachable REST API or an answer
  without a usable token is transient.
- **Scrubbing.** Every error message has the key, its secret half, each token and the resume key
  stripped, in plain and percent-encoded form.

The adapter waits for
`CONNECTED`, sends `ATTACH` for each channel, announces the connection once every channel is
`ATTACHED`, then reads `MESSAGE` frames.

**Resuming a dropped connection.** The adapter keeps, per connection and only in memory, the
`connectionKey`, `connectionStateTtl` and `maxIdleInterval` from `CONNECTED`'s
`connectionDetails`, and each channel's last `channelSerial` (from `MESSAGE`, `PRESENCE` and
`ATTACHED` frames; a `DETACHED` or failed channel forgets its serial). A reconnect within
`connectionStateTtl + maxIdleInterval` of the last traffic adds `resume=<connectionKey>` to the
connect URL and sends each channel's serial in its `ATTACH`, so the service replays what was
published during the gap. The connection is announced `resumed: true`, and the hub skips the
recheck, only when there was saved state, every channel went back with a serial and every
`ATTACHED` carries the `RESUMED` flag; anything else (a refused resume, a lost channel, a new
channel, expired state) is announced `resumed: false` and every bound source is rechecked. Saved
state belongs to one endpoint and credential digest, so a changed key or endpoint starts afresh;
a stop, an auth or configuration failure, and a connection-level `ERROR` or `CLOSED` discard it.
An unsolicited `ATTACHED` without `RESUMED` on an attached channel (the service lost its
continuity) is announced as a gap too. The resume key is scrubbed from errors like the API key.

A refused handshake (401, 403), an `ERROR` with an authorization code
(40100–40199, 40300–40399) or a channel the key may not attach is an **auth failure**, which stops the
hub retrying until the connection changes; a drop, a `DISCONNECTED`, `CLOSED` or `DETACHED`, a
connection that is not confirmed within 15 s, or silence longer than the service's
`maxIdleInterval` plus 15 s (at most 60 s; Ably heartbeats every 15 s) is
**transient** and the hub reconnects with its bounded backoff. A read timeout of one second only
lets the thread notice a stop request; nothing is requested on a timer.

**The mapping** (`github::map_push`) reads only `ref`, `after` and `repository.{id,full_name}`, takes
the Ably message id as the event id (the GitHub delivery id is not in the body), and never keeps or
forwards the payload. Outcomes are counted, not logged: a push becomes a hint (a tag push too; a
binding decides whether it follows tags); `ping` (`zen`, `hook_id`), a delivery for another event
(no `ref`), a deleted branch or tag (`deleted`, or an all-zero `after`), a payload over 256 KiB, one
that is not JSON or not an object, and one missing a usable `ref`, `after` or repository are skipped.
A GitHub retry arrives as a new Ably message and collapses on (ref, tip) in the router.

**Limits of the direct GitHub to Ably path.** A raw push payload can exceed Ably's message size on
the free plan, and Ably does not verify GitHub's `X-Hub-Signature-256` on a direct incoming webhook:
anyone who learns the webhook URL can publish. The hint model keeps that harmless (a hint can only
cause a check of the real remote, and a bound repository identity and ref are required), but it can
still be used to cause extra checks. A relay that verifies the signature and publishes a small
message is the stronger setup; the adapter accepts such a message as long as it carries `ref`,
`after` and `repository`.

**Verification.** `crates/hotsheet-notify/tests/ably.rs` runs the adapter and the hub against a
scripted fake Ably service on loopback. It answers `requestToken` with TTL-bound tokens or a
scripted refusal, refuses a connect whose token it never issued, answers `AUTH` and ends a
connection whose token lapsed with `DISCONNECTED` 40142 (HS2-3FY66R). Its WebSocket side speaks
CONNECTED with `connectionDetails`, ATTACH and ATTACHED with `channelSerial` and the `RESUMED` flag, MESSAGE,
HEARTBEAT, ERROR, DISCONNECTED and DETACHED, honours `resume`, replays a channel from a serial,
refuses handshakes, and drops sockets). It pins resumption with replay, every gap case, and that an
idle connection sends no frame on a timer. The live service, the real TLS handshake and the
protocol constants (taken from Ably's protocol v2 as documented by its client libraries) are
checked by hand: [manual-test-plan.md](manual-test-plan.md), "Ably remote-change connection"
(HS2-EZHM94).
