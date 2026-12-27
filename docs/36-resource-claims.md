# 36. Resource Claims

A resource claim leases one named resource to one holder for a duration. The holder
renews the claim while work continues and releases it early when done. A claim that is
not renewed lapses by itself, so a stuck or crashed holder never blocks a resource
forever.

Two uses drive the design (decided 2026-11-03, HS2-H3WPPY):

1. **Ticket claims** that show who or what holds a ticket, for any ticket data source.
2. **Non-ticket resources**, for example a local macOS VM that allows one automation
   process at a time.

Local (§36.6), Git-ref (§36.14) and Upstash Redis REST (§36.17) are built-in
resource backends. Hot Sheet also serves resource namespaces through external
claim-backend plugins (§36.16). The CLI, MCP and server use the shared
`hotsheet-resource-claims` contract. Configuration and bindings are in §36.13.
For [Git-backed ticket claims](10-assignment-and-collaboration.md), a store
bound to `git_ref` uses that backend. Other Git stores use the usual ticket-claim
path.

## 36.1 Model

- A **namespace** groups resources and is bound to one backend configuration (§36.13);
  an unbound namespace is served by the machine's local backend. A machine-scoped
  namespace is shared by every project on the machine; a project-scoped one belongs to
  one project.
  A namespace name is 1 to 64 characters of `a-z`, `0-9`, `.`, `_`, and `-`, starts with
  a letter or digit, and never contains `..`.
- A **resource** is written `<namespace>/<resource>`. A resource name is 1 to 128
  characters of letters, digits, `.`, `_`, and `-`, and starts with a letter or digit.
- A resource has **at most one live claim**. A pool is several named resources.
- A grant returns:

  | Field           | Meaning                                                                                            |
  | --------------- | -------------------------------------------------------------------------------------------------- |
  | `claim_id`      | A ULID naming this claim.                                                                          |
  | `fencing_token` | An integer greater than every earlier grant of the same resource. It survives restarts.            |
  | `renewal_token` | A bearer capability for this one claim (§36.4). Returned once, at acquire.                         |
  | `expires_at_ms` | Expiry on the backend's clock, as Unix milliseconds; `expires_at` is the same instant in RFC 3339. |
  | `guarantee`     | `exclusive_with_fencing` or `advisory_only` (§36.5).                                               |
  | `metadata`      | A bounded map of encoded strings (§36.3).                                                          |

- **Expiry uses the backend's clock, never the client's.** A claim is live while the
  backend's clock is before `expires_at_ms`, and is over at that instant.
- A lease lasts at most 24 hours per acquire or renew, and one wait lasts at most 24
  hours. Longer work renews; a longer wait waits again.
- **Hot Sheet never renews on behalf of a child process.** The pattern is: acquire, hand
  the renewal token to the task, and let the task renew itself. A stuck task must let
  its lease lapse.

## 36.2 States and transitions

A resource is in one of four states. _Lapsed_ means the lease expired and nobody has
taken or released the resource since; readers already see it as free.

| From          | Event                                             | To       | Result                                                                 |
| ------------- | ------------------------------------------------- | -------- | ---------------------------------------------------------------------- |
| never claimed | acquire                                           | held     | Grant with the backend's first fencing token, above 0                  |
| held          | acquire (try-now)                                 | held     | `held_by`, naming the holder and its metadata; nothing changes         |
| held          | acquire with a wait                               | held     | Blocks until released or lapsed, then grants; `wait_timeout` otherwise |
| held          | renew with its token                              | held     | Expiry becomes backend now plus the duration; fencing token unchanged  |
| held          | release with its token                            | released | Claim ends, the token is revoked, waiters wake                         |
| held          | backend clock reaches expiry                      | lapsed   | Nothing is written; waiters wake by their own timer                    |
| lapsed        | renew with its token                              | lapsed   | `expired`; a lapsed lease is never revived                             |
| lapsed        | release with its token                            | released | `expired`; the slot is cleared and the token revoked                   |
| lapsed        | acquire                                           | held     | Grant with the next fencing token                                      |
| released      | acquire                                           | held     | Grant with the next fencing token                                      |
| released      | renew or release with old token                   | released | `token_invalid`                                                        |
| held (new)    | renew or release with a token of an earlier claim | held     | `not_holder`; the live claim is untouched                              |

A protected resource checks the fencing token it was handed (`verify_fencing`): the live
claim's token passes, an older token is `not_holder`, the latest token after its claim
lapsed or was released is `expired`, and a token never issued is `invalid`. Every
backend answers `invalid` for 0, which no backend issues, and for a resource never claimed;
the conformance suite pins it (HS2-NPBDJV).

The first fencing token is 1 for the local and Upstash backends, the acquire time in
milliseconds for `git_ref` (§36.14), and any value above 0 for an external plugin. A
`git_ref` release deletes the claim's marker, so afterwards the released claim's latest
token cannot be told from one never issued and answers `invalid`; a lapsed but
unreleased claim's token still answers `expired` (HS2-K9ZRKQ).

## 36.3 Metadata

Each claim carries up to 16 entries and 4096 bytes of metadata (keys plus stored
values). A key is 1 to 64 characters of `a-z`, `0-9`, `.`, `_`, and `-`. Backends store
values opaquely. Every stored value starts with a codec prefix, applied by Hot Sheet
before the value reaches the backend:

| Prefix         | Stored form                                                    | Use                                                                                         |
| -------------- | -------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| `plain:`       | The text as written                                            | Values that anyone who can list the namespace may read                                      |
| `hmac-sha256:` | Hex HMAC-SHA-256 of the text under the configuration key       | Ids that must be comparable but not readable; a plain hash of a low-entropy id is guessable |
| `enc:v1:`      | Base64url of a 12-byte nonce plus ChaCha20-Poly1305 ciphertext | Labels that a holder of the key reads back                                                  |

A value typed with no prefix is stored `plain:`. A value typed with a prefix is encoded
by that codec: `--meta worker=hmac-sha256:w-1` stores the digest of `w-1`. Ticket-claim
holder fields use `enc:v1:` for the display label and `hmac-sha256:` for worker,
session, and operation ids. Metadata never carries customer-derived content.

The `KeyProvider` trait supplies a 32-byte key for the metadata codecs. The
local backend also derives a separate key for its renewal-token digest (§36.4).
The local machine backend creates its key file at
`<HOTSHEET_HOME>/resource-claims/key` with mode `0600` on first use and
requires that only its owner can read it. When a remote configuration uses a
metadata key, it keeps it in the OS credential store under the configured
account (`resource-claims.<id>`). Sharing the key between machines requires an
explicit export and import (§36.13, HS2-JJWESD).

## 36.4 Renewal tokens

Acquire returns a renewal token: a bearer capability scoped to one claim. It permits
**renew and release of that claim only**. It cannot acquire, and it cannot read or
change any other claim.

- The token names its own claim (`hsrc1.<target>.<claim id>.<secret>`), so a task that
  holds nothing else, such as one inside a VM, can renew or release with the token
  alone.
- The local backend stores a keyed HMAC-SHA-256 digest of the entire token.
  Git-ref and Upstash store an unkeyed SHA-256 digest of the entire token.
  The external plugin protocol supplies that SHA-256 digest (§36.16).
  A mismatched digest for the addressed claim returns `token_invalid`.
- Release revokes the token. A token whose claim was replaced by a later grant is
  `not_holder`.
- The token is shown once. Hot Sheet cannot recover a lost token; the lease lapses.

## 36.5 Backend contract

`ClaimBackend` is a blocking Rust trait: `capabilities`, `codecs`, `acquire` (try-now),
`acquire_wait` (with a timeout), `renew`, `release`, `get`, `list` (one namespace),
`wait_free` (wait without acquiring), and `verify_fencing`. `get` and `list` return live
claims only and never include a renewal token.

A backend advertises its **capabilities** before use:

- `guarantee`: `exclusive_with_fencing` when acquire is an atomic compare-and-swap and
  the fencing token is monotonic; otherwise `advisory_only`. An advisory or provisional
  claim is never reported as exclusive.
- `wait`: `push_signal`, `long_poll`, or `none`.
- `max_metadata_entries`, `max_metadata_bytes`, and `max_lease_ms`.

**Waiting.** Acquire fails immediately by default. A wait blocks until a release or an
expiry, through a backend push signal or genuine long polling. No backend or surface
polls on a fixed interval.

**Errors.** Every surface reports the same stable codes:

| Code                  | Meaning                                                                   |
| --------------------- | ------------------------------------------------------------------------- |
| `held_by`             | Another claim holds the resource; the error carries the holder's claim    |
| `wait_timeout`        | The wait ended while another claim still held it; carries the holder      |
| `expired`             | The claim's lease had lapsed                                              |
| `not_holder`          | A later claim has replaced the one the token or fencing token names       |
| `token_invalid`       | The renewal token is malformed, unknown, revoked, or for another claim    |
| `backend_unreachable` | The backend was unavailable or remote publication could not be confirmed  |
| `unsupported`         | The backend does not offer the operation                                  |
| `invalid`             | The request is malformed (a name, a duration, metadata)                   |
| `capacity`            | A bounded store is full                                                   |
| `corrupt`             | Stored state is unreadable or of an unknown schema; it is not overwritten |
| `interrupted`         | A signal or cancellation ended the wait and its registration was removed  |
| `storage`             | A local file operation failed                                             |

**Recovering from an acquire with no confirmed answer (HS2-Q9HWQC).** Hot Sheet
mints the renewal token before it asks a remote backend, so an acquire whose answer is
lost (a timeout, a cut connection, an unreadable reply, a stopped plugin) may have been
granted anyway, and an exclusive grant whose token nobody received would hold the resource
for its whole lease. Hot Sheet tries to release with the token it minted before reporting
the failure, as the server does for a parked grant whose client disconnected (§36.10).
The same applies when Hot Sheet rejects a grant it received, such as a plugin's invalid claim. The code stays the failure's own
(`backend_unreachable`, `invalid` or `storage`), and the message adds that the claim it took
anyway was released; when that release cannot be confirmed either, it says a claim may
remain until its lease ends instead of implying nothing changed. A failure the backend
answered without granting (`held_by`, a plugin's own error such as `capacity`, an Upstash
401, 429 or refused command, an unapproved plugin) took nothing and releases nothing. The
Upstash backend releases through its release script, an external plugin with `release` and
the digest it was sent, and the Git-ref backend deletes only a marker of this acquire's own
claim id under the lease check and then reads the ref back (§36.14).

## 36.6 Local machine backend

`LocalBackend` serves machine-scoped namespaces. It is exclusive with fencing, and its
clock is the machine's clock (injectable in tests).

- **Storage.** `<HOTSHEET_HOME>/resource-claims/namespaces/<namespace>/state.json` holds
  the namespace's resources. Each change runs under the namespace's OS file lock
  (`state.lock`), re-reads the state, and publishes a complete replacement by atomic
  rename, so a crash mid-write leaves the previous state. Directories are `0700` and
  files `0600`. Reads take no lock and never create a namespace.
- **Fencing.** Each retained resource keeps the token of its latest grant. If a new
  resource would exceed 4096 records, or a state write would exceed 4 MiB, the
  backend discards released and expired records under the namespace lock
  (HS2-FYXHA6). It persists the highest discarded token as a namespace floor. A
  resource without a retained record starts above that floor. Live grants keep their
  exact tokens and leases. If live grants alone still fill the namespace, the
  operation returns `capacity` and leaves the published state intact. Verification
  returns `invalid` for a forgotten token and `not_holder` for an older token after
  the resource is acquired again. The first compaction upgrades the state file from
  version 1 to version 2, which records the floor. An older executable refuses a
  version 2 file. Use a version 2-capable executable for each process sharing a
  compacted namespace.
- **Waiting.** A waiter binds a loopback datagram socket and publishes its port in the
  namespace's `waiters` directory before it inspects state. A release, or a renewal
  that shortens a lease, publishes the new state and then sends one datagram to each
  registered waiter. Either the waiter's inspection sees the freed state or the
  releaser sees the waiter, so no wake-up is lost. Between signals a waiter sleeps once,
  until the earlier of the holder's known expiry and its own deadline. An OS timer
  that returns before that instant (Windows ARM64's socket timeout did) waits out the
  remainder instead of re-reading state, so only a datagram or the planned instant
  costs a read (HS2-H9DNG6). A datagram carries no information: a woken waiter re-reads the state, so a stray datagram costs
  one read. A namespace accepts at most 256 waiters at a time, and a registration left
  by a crashed waiter is removed a minute after that waiter's own deadline: each new
  registration removes such entries before it counts, so crashed waiters never fill the
  namespace even when no release follows. A full namespace refuses only a waiting acquire
  that would have to wait; one whose resource is free takes it at once (HS2-TG1ZPK).
- **Crash with a held lease.** The lease stays until its expiry and then lapses. If the
  crashed task returns with its old token after someone else acquired, it is
  `not_holder`.

**A stopped wait cleans up (HS2-QGY1NN).** On unix, `hotsheet-cli resource acquire --wait` and `resource
wait` hold an `InterruptGuard` while they wait: SIGINT, SIGTERM and SIGHUP write a byte to a self-pipe
that the waiter's `park` polls beside its socket, so a signal ends the wait at once and without a race
(a signal that lands before the poll leaves its byte waiting). The wait fails `interrupted` (HTTP 503 if
a surface ever served it), the waiter drops and removes its registration, and the guard then restores
the default disposition and re-raises the signal, so the process still dies by the signal it was sent. A
stopped wait therefore no longer counts against the namespace's 256 registrations until its deadline
and the 60 s grace. A SIGKILL cannot be caught and still leaves its registration until then. Outside a
guard signals keep their default action. Windows has no guard yet (HS2-995FNQ covers Windows evidence).

**A wait another thread can end (HS2-2W2PTX).** `ClaimBackend::wait_free_cancellable` (and
`ClaimService::wait_free_cancellable`) take a `WaitCancel`. Its `cancel` ends that wait, and only that
wait, with `interrupted`: the local backend registers a waker that sends one datagram to its own waiter
socket, reads the flag after registering it and after every wake-up, so a cancel is never lost, and
removes its registration as it returns. A cancel made before the wait starts reads nothing and registers
nothing. The orchestration runtime's claim follow passes one tied to its stop token, so a stopping server
joins that thread at once (§26). The Upstash and external-plugin backends end their waits on the same
cancel (HS2-P234BH): Upstash reads its stream on a helper thread and the wait returns at once, and
the cancel closes that stream at once without a read or a resubscribe (HS2-VDF7VS, §36.17); a
plugin's `wait` process is stopped the way a timed-out operation is (§36.16). Neither adds a request
or a timer.

## 36.7 Offline behavior

What happens when a remote backend is unreachable is a per-configuration choice: fail
closed (the default, `backend_unreachable`) or provisional advisory local claims that
are reconciled and conflict-flagged on reconnect. A provisional claim is never reported
as exclusive. Git-ref (§36.14) and external plugins (§36.16, HS2-NYXQ3Y) offer
`provisional`; their advisory claims live under
`<HOTSHEET_HOME>/resource-claims/provisional/<configuration>`. The local machine backend has no
remote and is never offline, so a local configuration refuses `provisional`; Upstash Redis
fails closed (HS2-5PF3VF). The choice is recorded in the configuration
(§36.13, HS2-JJWESD) and read through `hotsheet_resource_claims::offline_policy(home,
project, namespace)`, or the `offline` field of `resolve`. The orchestration
scheduler acts on either choice, per namespace, as the machine's capacity read
reports it (§26.20 of [26-orchestration-projects.md](26-orchestration-projects.md),
HS2-KCEHVR), with the hosted checkout's project bindings winning over the machine's
as they do for the sessions there (HS2-AP8KPT).

## 36.8 Plugin form

Backends are implementations of the Rust trait. The built-ins are the local machine
file backend, the Git-ref compare-and-swap (§36.14, HS2-WJF0D8) and Upstash Redis REST
(§36.17, HS2-K9J1RK). External backends use the subprocess protocol of §36.16
(HS2-322ZSZ), modeled on notifier plugins ([32-notifier-plugins.md](32-notifier-plugins.md)
§32.6). Every setup and recovery path has an idempotent `hotsheet-cli` path shared with the
graphical client.

## 36.9 Status

| Part                                                                                             | Status                                                                                                    | Ticket     |
| ------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------- | ---------- |
| Backend contract, error model, codecs, local machine backend                                     | Shipped                                                                                                   | HS2-H3WPPY |
| CLI, MCP, and server surfaces with token-only renew and release (§36.10 to §36.12)               | Shipped for machine-scoped namespaces on the local backend                                                | HS2-FMHH9Y |
| Project-scoped namespaces on the server and MCP surfaces (§36.10)                                | Shipped; renewal-token routes stay machine-scoped (HS2-8HGAR9)                                            | HS2-DJY6D4 |
| Backend configurations, namespace and data-source binding, offline policy, credential-store keys | Shipped in the CLI and library (§36.13); server routes and Project Settings › Claim backends (HS2-VXGJTD) | HS2-JJWESD |
| Git-ref backend; exact ticket claims of a bound Git store through it                             | Shipped (§36.14)                                                                                          | HS2-WJF0D8 |
| Provisional and lost ticket claims on the wire and in the web client                             | Shipped (§36.14)                                                                                          | HS2-ZR8B4N |
| AI guidance for the acquire-and-hand-off pattern                                                 | Shipped in the bundled skills (§36.11).                                                                   | HS2-SHDW2Q |
| Holder fields and per-configuration keys                                                         | Shipped (§36.15).                                                                                         | HS2-EWGPTZ |
| External claim-backend plugins                                                                   | Shipped (§36.16).                                                                                         | HS2-322ZSZ |
| Upstash Redis REST backend                                                                       | Shipped (§36.17). Live database verification remains open.                                                | HS2-K9J1RK |
| Provider ticket process claims in the CLI, server, MCP and web ticket views                      | Shipped (§36.18); server and MCP provider claim-next pending (HS2-NQF2X6)                                 | HS2-T0ENZG |

The first consumer outside tickets is the machine-wide `browser-engines` pool that caps local
Playwright WebKit browsers (HS2-M6TZB5,
[12](12-code-organization-and-testing.md)): one resource per slot, acquired with a wait,
renewed by the browser's own process, and released when the browser closes.

`hotsheet_resource_claims::resolve_backend(home, namespace)` is the machine-scoped
lookup; `resolve(home, project, namespace)` also consults a project's registry. The CLI
does that with `--project`, the server with its `/checkouts/{reference}/resource-claims`
routes, and the MCP tool with its `checkout` argument (HS2-DJY6D4, §36.10).

## 36.10 Surfaces

The CLI, the MCP tool, and the server routes are thin adapters over one workflow,
`hotsheet_resource_claims::ClaimService`, so they return the same JSON. The CLI and the
serverless MCP shim need no running server.

**Project-scoped namespaces (HS2-DJY6D4).** Every operation below except the renewal-token
routes also has a project form. It resolves a namespace through a project's registry
(§36.13) before the machine's, so a namespace the project binds reaches the project's
backend on every surface:

| Surface | Project form                                                                                                                   |
| ------- | ------------------------------------------------------------------------------------------------------------------------------ |
| CLI     | `--project <dir>` on `acquire`, `renew`, `release`, `show` and `list`                                                          |
| MCP     | `checkout`: a checkout id, alias or path, on every action                                                                      |
| Server  | `/checkouts/{reference}/resource-claims/...`: the routes below under a checkout id, alias or percent-encoded root, same bodies |

The checkout root is the project. `hotsheet_resource_claims::checkout_path` splits a checkout
route into its reference and the claim route, which the server and the serverless MCP shim both
serve with `ClaimService::with_project(root)`. An unknown checkout answers 404. These routes have
the same server authentication and long-poll limits as the machine routes. A claim belongs to the
backend that granted it, so renew and release it through the same project form. The
renewal-token routes (§36.11) and `--server` stay machine-scoped and refuse a project-scoped
token; HS2-8HGAR9 tracks a token-only path for project-scoped claims.

| Operation                 | CLI                                                                                   | MCP `hotsheet_resource_claim`                                 | Server route                                                   |
| ------------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------- | -------------------------------------------------------------- |
| Acquire                   | `hotsheet-cli resource acquire <ns>/<res> --duration 30m [--wait 5m] [--meta k=v]...` | `action: "acquire"`, `target`, `duration`, `wait`, `metadata` | `POST /resource-claims/{namespace}/{resource}/acquire`         |
| Renew                     | `hotsheet-cli resource renew [<ns>/<res>] --token <token> --duration 30m`             | `action: "renew"`, `renewal_token`, `duration`                | `POST /resource-claims/{namespace}/{resource}/renew`           |
| Release                   | `hotsheet-cli resource release [<ns>/<res>] --token <token>`                          | `action: "release"`, `renewal_token`                          | `POST /resource-claims/{namespace}/{resource}/release`         |
| Show                      | `hotsheet-cli resource show <ns>/<res> [--wait 5m]`                                   | `action: "show"`, `target`, `wait`                            | `GET /resource-claims/{namespace}/{resource}`; `POST .../wait` |
| List a namespace          | `hotsheet-cli resource list <namespace>`                                              | `action: "list"`, `namespace`                                 | `GET /resource-claims/{namespace}`                             |
| Renew or release by token | The renew and release commands above with no target                                   | The renew and release actions above                           | `POST /resource-claim-token/renew` and `/release` (§36.11)     |

- **Durations** are written `500ms`, `90s`, `30m`, `1h30m`, or `2d` in the CLI and MCP
  tool, and as `duration_ms` and `wait_ms` in a request body.
- **Acquire** answers with the claim fields of §36.1 plus `acquired: true`. When the
  resource is held, the answer is `{ "acquired": false, "code": "held_by", "error",
"holder" }`, or `code: "wait_timeout"` after a wait. This is an ordinary answer (HTTP
  200 and a successful MCP result). The CLI prints it on standard output and exits
  non-zero, so a script can read the holder and a shell can branch.
- **Renew and release** need only the renewal token. The CLI reads it from `--token`
  or, when that is absent, from `HOTSHEET_RESOURCE_CLAIM_TOKEN`, so a task need not put
  it on a command line. An optional target is a cross-check: a token for any other claim
  is `token_invalid`. Renew answers `{ "claim" }`; release answers `{ "released": true,
"claim" }`.
- **Show** answers `{ "target", "held", "claim", "capabilities" }` and **list** answers
  `{ "namespace", "capabilities", "claims" }`. Neither ever includes a renewal token.
  `show --wait` waits for the resource to become free without claiming it.
- **Metadata** values are encoded as §36.3 describes before they are stored.
- **Errors** carry the codes of §36.5. HTTP statuses: `invalid` 400, `token_invalid` 403,
  `not_holder` 409, `expired` 410, `unsupported` 501, `backend_unreachable` and
  `interrupted` 503, `capacity` 507, `corrupt` and `storage` 500. The error text
  starts with the code.
- **Actors.** The MCP tool accepts `actor_role` and `actor_id` like every mutating tool,
  but a claim records its holder only through metadata.

**Waiting over the server.** `acquire` with `wait_ms` and the `wait` route are genuine
long polls: one request parks on the backend's release signal and answers when the
resource changes hands, when the holder's lease lapses, or when the wait ends. The
server parks one request for at most 55 seconds; a client with a later deadline asks
again as soon as the previous answer arrives, and sends nothing in between. The MCP tool
does this for a `wait` of up to 10 minutes per call. Only a request the server held for
its whole capped wait is followed by another; the answer to the request that carried the
rest of the wait is final, even when the server's clock ends it a millisecond before the
caller's own deadline (HS2-MP402X). At most 64 requests park at a time;
another is refused with 503 `capacity`. A parked request does not hold an API request
slot. If the client disconnects while parked and the request then wins the resource,
the server releases that grant at once, because nobody received its token. A parked
`acquire` or `wait` is an in-flight mutation, so a safe server restart waits for it, for
at most those 55 seconds.

## 36.11 The renewal-token route and guest VMs

`POST /resource-claim-token/renew` and `POST /resource-claim-token/release` accept
`Authorization: Bearer <renewal token>` as the **only** credential. Renew takes
`{ "duration_ms" }`; release takes no body. This is how a task that has no server secret,
for example one inside a guest VM, keeps or ends its own lease.

- The token is read only from the header. The route renews or releases that token's own
  claim and does nothing else: any other action is 501, and it cannot acquire, list, or
  read another claim.
- A renewal token is not a credential anywhere else. Every other route, including the
  `/resource-claims/...` routes, still requires the server's ordinary authentication,
  and the server secret is not accepted in place of a token here.
- A missing or malformed header is 401; a well-formed token that does not match is 403.

**Bind and exposure.** The token route is served by the same listener as every other
route; there is no second port. By default the server binds `127.0.0.1`, which a guest
cannot reach, so the route is loopback-only until the operator chooses otherwise:

| Server start                                                 | Guest reaches the token route? | Notes                                                                                         |
| ------------------------------------------------------------ | ------------------------------ | --------------------------------------------------------------------------------------------- |
| Default (`--bind 127.0.0.1:<port>`)                          | No                             | Use the CLI on the host instead.                                                              |
| `--bind <host-only address>:<port> --remote-transport https` | Yes, with the token alone      | Recommended. The guest trusts the server certificate from `hotsheet-cli cert init`.           |
| `--bind <host-only address>:<port> --remote-transport http`  | Yes, with the token alone      | Only on a host-only network that no other machine can reach; the token crosses in clear text. |
| `--bind <address>:<port>` with the default `mtls` transport  | Only with a client certificate | The TLS handshake requires an enrolled client certificate before any route is reached.        |

Bind the address of the hypervisor's host-only or shared network interface, not a
wildcard, so the listener is not exposed on other networks. An off-loopback listener
already refuses the server secret from a non-loopback peer, so exposing the listener
for the token route does not let a guest use the secret-authenticated routes. Inside
the guest, a task needs only an HTTP client:

```sh
curl -fsS -X POST "https://<host-address>:<port>/resource-claim-token/renew" \
  -H "Authorization: Bearer $HOTSHEET_RESOURCE_CLAIM_TOKEN" \
  -H "Content-Type: application/json" -d '{"duration_ms": 600000}'
```

**Failed attempts are throttled per peer (HS2-JFEMAR).** The token route is outside server
authentication, and each attempt took the namespace lock and read a state file on the async
runtime. Measured on loopback in a debug build, a wrong token cost 3.4 ms; one flooding peer slowed a
valid renewal from 9 ms to 15 ms (p99 43 ms), and eight parallel flooders held the route to about 80
attempts a second and slowed it to 110 ms at the median, so a flood also held up unrelated requests.
The server now keeps a failure budget per peer address: 30 failed attempts per 10-second window. A
peer over budget is answered `429 rate_limited` with `Retry-After` and `retry_after_seconds` before
its token is even read, so the work one peer can cause is bounded, and checking a token runs on the
blocking pool. A valid token never counts against the budget and a peer that has not been failing is
never delayed, so a guest keeping its lease is unaffected by another peer's flood; a peer that spent
its own budget waits out the window (its valid token included), which is short next to a lease.
A token that matched but whose lease lapsed (`expired`) proved itself and does not count; a missing
or malformed bearer, a token naming no claim and one naming another claim do. Up to 1024 peers are
remembered, the oldest window dropped first. `AppState::with_token_failure_budget` changes it.

**From the CLI (HS2-7H1Y4E).** A guest with `hotsheet-cli` need not hand-write the request:

```sh
hotsheet-cli resource renew   --server https://<host-address>:<port> --duration 10m
hotsheet-cli resource release --server https://<host-address>:<port>
```

The token comes from `--token` or `$HOTSHEET_RESOURCE_CLAIM_TOKEN`, and an optional
`<namespace>/<resource>` argument must name the claim the token is for (checked before any
request). `--server` calls the token route with the token as the bearer and nothing else: no
`HOTSHEET_HOME`, no server secret, which is never read or sent on this path. The URL is
`https://host[:port]` with no credentials, path, query or fragment. A certificate is checked against
the public web PKI, or against exactly the authority given with `--ca-cert <PEM>` (the CA that
`hotsheet-cli cert init` writes; any other issuer is refused and the error names `--ca-cert`).
Plain `http://` is accepted only to a loopback address; `--allow-insecure-http` allows it to another
host for a host-only network no other machine can reach, since the token then crosses in clear text.
The reply is printed as JSON, a refusal prints its code (`token_invalid`, `expired`, `not_holder`) and
fails the command, and the token never appears in output or an error.

**AI guidance (HS2-SHDW2Q).** The shared Hot Sheet skill (version 75, installed by `hotsheet-cli setup`
for every tool that has one) has a "Resource claims" section that teaches the pattern of this document:
acquire for a duration sized to the work, wait with `--wait` instead of a retry loop, hand the renewal
token to the task through its environment only, have the task renew itself (through `--server` from a
guest with no shared home), use the fencing token and read `guarantee`, release early, and never renew
on a stuck task's behalf. It also says how ticket claims behave when a store is bound to a Git-ref
configuration (a refusal names the holder, `claim_backend_unreachable` means nothing was claimed, a
provisional claim is advisory, a missing configuration key is imported with `resource backend key`).

## 36.12 Rust API for other crates

A crate that schedules work, such as orchestration, treats a held resource as
unavailable capacity through `hotsheet_resource_claims`:

- `held(home, &ResourceRef) -> Result<Option<Claim>, ClaimError>` reports the live claim,
  with its `expires_at_ms`, without acquiring.
- `wait_until_free(home, &ResourceRef, timeout) -> Result<WaitOutcome, ClaimError>` blocks
  until the resource is free or the timeout passes, woken by the backend signal.
- `ClaimService` offers typed `acquire`, `renew`, `release`, `show`, `wait_free`, and
  `list`, and `resolve_backend` returns the `ClaimBackend` for a namespace.

All of these block; an async caller runs them on a blocking thread.

Orchestration uses them this way
([26-orchestration-projects.md](26-orchestration-projects.md) §26.20, HS2-2FG91X): a
plan step or a target declares the resources its work must hold, the scheduler
lists a namespace's live claims and defers work whose resource is held, and it waits
for a release with `ClaimService::wait_free`. HS2-AP8KPT: for a hosted target checkout
both go through `ClaimService::new(home).with_project(checkout root)`, so a namespace
the project binds itself is read, waited on and given its offline policy from the
project's backend. It never acquires, renews or releases; the session that does the
work does, as §36.1 prescribes.

## 36.13 Backend configurations and bindings (HS2-JJWESD)

A **configuration** names one claim backend. Namespaces and ticket data sources are
**bound** to configurations; several may share one, and none has to.

| Field        | Meaning                                                                                                                                                                                                                                 |
| ------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `id`         | 1 to 64 characters of `a-z`, `0-9`, `.`, `_`, `-`                                                                                                                                                                                       |
| `kind`       | `local` (§36.6), `git_ref` (§36.14), `external` (§36.16), or `upstash_redis` (§36.17)                                                                                                                                                   |
| `settings`   | Non-secret settings: none for `local`; `remote` (default `origin`) and `repository` for `git_ref`; `plugin` and manifest-declared non-secret settings for `external`; `url` and optional `prefix` (default `hs2rc`) for `upstash_redis` |
| `credential` | Optional OS credential-store account for the configuration's 32-byte metadata key (`resource-claims.<id>`)                                                                                                                              |
| `offline`    | `fail_closed` (default); `provisional` is available for `git_ref` and `external` (§36.7)                                                                                                                                                |

A setting outside the allow-list is refused, so a token typed as a setting never reaches
a file. Output never contains key material except `backend key --export`, which prints
the key only when asked.

**Scopes.** Each scope is one version-guarded file (`$hotsheetSchema` 1). A newer or
unreadable file is refused and left untouched.

| Scope   | File                                                           | Shared with                                                                                                                |
| ------- | -------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| Machine | `<HOTSHEET_HOME>/resource-claims/configurations.json` (`0600`) | Every project on this machine                                                                                              |
| Project | `<project>/.hotsheet2/resource-claims.json`, checked in        | Everyone with the project. A Git ticket store is a project, and the CLI commits the file there, so every clone receives it |

A project binding wins over a machine binding and may name a configuration from either
scope. A binding to a configuration defined in neither is an error, not "unbound".

**Namespaces.** A namespace bound in a project is **project-scoped**: a `local`
configuration keeps its state under
`<HOTSHEET_HOME>/resource-claims/projects/<project hash>/`, so the same namespace name
in two projects, or in a project and on the machine, never shares a claim.

**Ticket data sources.** A source is a connection id, or `store:<instanceId>` for a Git
ticket store. A Git store's connection id is derived from its local path and differs
between clones, so bind the store identity (`--store <path>`) to cover every clone.
A Git store bound to a `git_ref` configuration routes its ticket claims through it
(§36.14). A store bound to an `external` or `upstash_redis` configuration routes them through
the `ClaimBackend` trait (§36.19). A `local` binding changes nothing for ticket claims.

**Commands.** All are idempotent, print JSON (`change` is `created`, `updated`,
`unchanged`, `removed` or `absent`), and take `--project <dir>` to use the project
scope.

| Command                                                                                                                                                        | Effect                                                                                                                                             |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `hotsheet-cli resource backend add <id> --kind local\|git-ref\|external\|upstash-redis [--setting k=v]... [--credential] [--offline fail-closed\|provisional]` | Add or update a configuration. With `--credential`, set up the metadata key (§36.15).                                                              |
| `hotsheet-cli resource backend list` / `show <id>`                                                                                                             | Configurations and what is bound to each                                                                                                           |
| `hotsheet-cli resource backend test <id>`                                                                                                                      | One real cheap call (a namespace listing, or `git ls-remote` of the claim refs) and a key check; exits non-zero with the next steps when not ready |
| `hotsheet-cli resource backend remove <id>`                                                                                                                    | Remove; refused (`in_use`) while anything in that scope is bound to it                                                                             |
| `hotsheet-cli resource backend key <id> --generate\|--import\|--export`                                                                                        | Create the key, store one exported from another machine (standard input), or print it                                                              |
| `hotsheet-cli resource namespace bind <ns> --backend <id>` / `unbind <ns>`                                                                                     | Serve a namespace through a configuration, or return it to the machine's local backend                                                             |
| `hotsheet-cli resource source bind <source>\|--store <path> --backend <id>\|--like <source>` / `unbind`                                                        | Bind a ticket data source; `--like` reuses another source's configuration                                                                          |

`acquire`, `renew`, `release`, `show` and `list` take `--project <dir>` too, and `show`
and `list` report the namespace's `configuration` and `offline` policy.

**Rust API.** `hotsheet_ticketing::claim_backends` holds the registry (`Scope`,
`ClaimRegistry`, `Registries::namespace` and `::source`, `git_store_sources`).
`hotsheet_resource_claims` adds `resolve(home, project, namespace) -> ResolvedBackend`
(`backend`, `configuration`, `binding_scope`, `offline`), `offline_policy(home,
project, namespace)`, `CredentialKeyProvider` over any `SecretStore`, `generate_key`,
`import_key`, `export_key`, and `test_configuration`. `hotsheet_resource_claims::admin::BackendAdmin`
is the one workflow behind every command above (list, add, remove, test, keys, secrets, and
namespace and source bindings, with the project registry's store commit); the CLI and the server
routes below both call it (HS2-VXGJTD). Tests inject an in-memory `SecretStore` and run with
`HOTSHEET_NATIVE_SECRETS=deny`.

**Server routes and web settings (HS2-VXGJTD).** `/resource-claim-backends/...` serves the
machine scope and `/checkouts/{reference}/resource-claim-backends/...` adds the checkout's project
registry (the checkout root is the project). Both sit behind the server's ordinary
authentication, like every other settings route.

| Route                                     | Effect                                                                               |
| ----------------------------------------- | ------------------------------------------------------------------------------------ |
| `GET …`                                   | `backend list` (both scopes on a checkout route, plus the checkout's sources)        |
| `PUT` / `DELETE …/configurations/{id}`    | `backend add` / `backend remove`                                                     |
| `POST …/configurations/{id}/test`         | `backend test` (the report, `ok` false with next steps rather than an error)         |
| `POST …/configurations/{id}/key`          | `backend key --generate` (`{"action":"generate"}`) or `--import` (`"import"`, `key`) |
| `PUT` / `DELETE …/namespaces/{namespace}` | `namespace bind` / `unbind`                                                          |
| `PUT` / `DELETE …/sources/{source}`       | `source bind --backend` (`configuration`) or `--like` (`like`) / `unbind`            |

A checkout route's write goes to the project unless `?scope=machine`; the machine route
accepts only the machine scope. No route returns key material: export answers `unsupported` and
names the CLI command, an imported key is never echoed, and the test reports only whether a key
is present. A request never approves an external plugin's code: adding an `external`
configuration over HTTP requires `hotsheet-cli resource plugin trust <id>` first and otherwise
answers `plugin_not_approved` (409). Upstash and plugin secrets stay on the CLI's
`backend secret`. HS2-SFJXRE holds the decision on moving export, secret entry, or plugin trust to
the web. Project-scoped namespaces on the `/resource-claims` and MCP claim surfaces shipped with
HS2-DJY6D4 (§36.10).

**Project Settings › Claim backends** shows this project's and this machine's backends, each
with its kind, settings, offline policy, key account and bindings, and every namespace and source
binding. A backend's "…" menu has Test Backend, Generate Key and Import Key… (for a configuration
with a key), and Remove Backend… (confirmed). A binding's menu has Unbind. Add Backend… in the
settings heading, and Bind Namespace… and Bind Source… under the bindings, open a dialog that
writes only on submit; Bind Source offers the checkout's sources (a Git store's shared
`store:<instanceId>` first) and "Same Backend As" another bound source.

## 36.14 The Git-ref backend and ticket claims across machines (HS2-WJF0D8)

The `git_ref` backend keeps each claim as a marker ref on a Git remote that every
machine shares, and lets the remote serialize every change. It is how one ticket store
cloned on several paired machines guarantees that two machines never hold one ticket
(HS2-ZKJX16).

**Markers.** A marker is a ref pointing at an orphan commit whose message is the claim
as JSON: `worker`, `expires_at`, `claimed_at` (the fields of the `distclaim` markers of
[08](08-distributed-and-remote.md) §8.5, so the distributed work loop and exact claims
exclude each other), plus `claim_id`, `fencing`, `acquired_at_ms`, `expires_at_ms`,
`host`, and for a resource claim the SHA-256 of its renewal token and its metadata.
The distributed work loop's marker also carries `claim_id`, the Claim event id of the
local claim it records, so on a bound store the loop's renewals pass the exact-claim
gate as that attempt's own (HS2-JPW9DZ).

| Claim                | Ref                                                    |
| -------------------- | ------------------------------------------------------ |
| A ticket             | `refs/hotsheet/claims/<ticket ULID>`                   |
| A namespace resource | `refs/hotsheet/resource-claims/<namespace>/<resource>` |

**Operations** (`hotsheet_ticketing::gitref_cas`):

- **Acquire.** With no marker, a plain push creates the ref and only the first push
  wins. A lapsed marker is replaced by a push with `--force-with-lease=<ref>:<seen>`,
  so of two takers one wins. A live marker of another claim refuses. A live marker of
  the same claim is an idempotent retry that keeps its fencing token. Once a push has
  been attempted, a failure can follow a publication the remote applied, so the backend
  deletes its own marker if the remote holds it and reads the ref back before reporting,
  and it never falls back to a local `provisional` grant then: only a failure before any
  push (the remote could not even be read) takes the offline path (HS2-Q9HWQC).
- **Read** lists the ref, then fetches the listed commit when it is not local. Another
  worker can release, renew or rewrite the ref between those two steps, so after a failed
  fetch or read of the listed commit the ref is listed again: a deleted ref reads as absent,
  a moved ref is read at its new commit (a bounded number of times), and only a ref still
  at the listed commit reports the failure. A concurrent release therefore never reads as
  an unreachable remote that would take the offline path. Paired attempt records
  (§36.14 release) are read the same way (HS2-3M2CQN).
- **List** reads every marker under a prefix through the same read: a marker released
  after the listing is left out and a rewritten one is read at its new commit. Any other
  failure, such as a remote that stops answering partway, fails the whole list as
  unreachable (`backend_unreachable`, or the provisional fallback), so a partial list is
  never presented as complete. Only a commit that is not a marker is skipped (HS2-PW4JZJ).
- **Renew** rewrites the claim's own marker under the same lease check.
- **Release** deletes the marker under the same lease check, so it never removes a
  claim that replaced the one being released. Releasing a lapsed claim still deletes its
  marker and answers `expired` (§36.2). With the marker gone, `verify_fencing` answers
  `invalid` for the released claim's token (HS2-K9ZRKQ).
- **Fencing** is `max(previous + 1, acquire time in ms)`, which keeps increasing across
  a deleted marker while clocks move forward.
- **Clock.** Git has no clock of its own, so expiry uses the claimer's clock. Machines
  sharing a remote need roughly synchronized clocks.
- **Waiting.** The remote cannot signal a release, so the backend advertises
  `wait: none`: a try-now acquire works and a wait answers `unsupported` (a genuine wait is HS2-CR4STA).

**Configuration.** `remote` (default `origin`) and `repository`. For a ticket store the
repository is the store itself. For a project-scoped namespace it is the project
directory; a machine-scoped namespace needs `repository`. No secret is involved beyond
the remote's own Git authentication. `resource backend test` lists both
`refs/hotsheet/resource-claims/*` and `refs/hotsheet/claims/*` (HS2-K9ZRKQ). A
configuration with `--credential` keys `hmac` and `enc` metadata from the OS credential
store; without one only `plain:` metadata is accepted.

**Ticket claims of a bound store.** When a Git ticket store's source (normally
`store:<instanceId>`, committed in the store's `.hotsheet2/resource-claims.json`) is
bound to a `git_ref` configuration, every claim path in `ops` goes through the backend
before the ticket's frontmatter changes: `hotsheet-cli claim`, the MCP claim tools, the
hosted `/checkouts/{checkout}/target-claims` route and orchestration runs, coordination
assignments, workers, and claim-next (which skips a ticket another machine holds and
takes the next one).

| Event                                   | Effect                                                                                                                                                                                                                                                                          |
| --------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Claim, marker free or lapsed            | The marker is pushed for the new claim attempt (the claim event's id), then the frontmatter is written                                                                                                                                                                          |
| Claim, another machine holds it         | Refused as `WrongWorker` naming the holder; the local ticket is repaired to name the holder with the marker's claim id                                                                                                                                                          |
| Renew                                   | The attempt's marker is extended; a missing marker can be acquired by a recorded provisional attempt that has never been admitted                                                                                                                                               |
| Renew after losing the ticket           | Refused naming the holder, and the local ticket is repaired. A worker whose own claim a merge overwrote in the frontmatter is restored from the marker                                                                                                                          |
| Release, completion, any terminal state | The write that ends the claim deletes the attempt's marker (best effort; a marker left behind lapses at its lease)                                                                                                                                                              |
| Move to another store                   | Ends the claim like a terminal state: the source marker is deleted and the destination copy starts unclaimed (HS2-0JG1S0)                                                                                                                                                       |
| Claim, push not confirmed               | A store with an instance id reads its paired attempt refs back: an applied push is the claim, and anything else claims nothing. A store without one deletes its own marker and reads the ref back. Neither takes a provisional claim (HS2-32EZ8T)                               |
| Claim, refused by an update in flight   | A paired update that left both refs as they were met another update still in progress (a second clone claiming the same ticket). The claim observes again after a short doubling pause, up to the attempt limit, and then refuses or claims as the remote now says (HS2-24GVA4) |
| Sync that pulled                        | Every live claim this host holds is checked against its marker; one another machine holds is repaired and recorded as a conflict                                                                                                                                                |

**Automatic cleanup (HS2-XKAMKG).** The store operation accepts the exact claim
attempt. It requires an identified Git store, one resolved URL for both reads
and writes, and a receiver that supports atomic push. On that authority it
atomically deletes the observed unreserved claim marker and records the release
under `refs/hotsheet/ticket-claim-attempts/<store>/<ticket>/<attempt>`. Such an
admission registers the attempt in the same ref transaction as the claim.
Ordinary claims on split fetch and push routes or receivers without atomic push
continue through the single-ref flow. Git's capability refusal may include the
local receive process's EOF diagnostic. Both refs are checked again before an
ordinary admission after that refusal. Automatic cleanup on those routes
returns an unverified outcome and preserves the claim. An attempted paired
admission with an unconfirmed outcome refuses local admission, including
provisional admission. Actual offline acquisition before attempting a remote update can
still use the configured provisional policy. The retained
attempt ref fences a stale renewal even if the mutable claim ref is absent again
after a successor. Only a matching release record can resolve uncertain cleanup;
an active reservation, replacement, or unknown result stops fallback. A previously
bound attempt with a missing marker and no trace of local provisional admission
requires inspection and a new claim. The local release event uses the durable
receipt's identity so a second clone can recover the same projection without
sending a second claim mutation. Advisory cleanup is limited to the exact
projected attempt. Keep those attempt refs at the claim authority. Compatible writers use the same reviewed
remote for reads and pushes. The receiving restriction for raw and older writers
and wiring of scheduler and process-exit callers remain separate.

An unbound store, or one bound to a `local` configuration, behaves exactly as before,
except that a lost claim is still recorded after a pull (below).

**Opting an existing store in (HS2-ATVEY9).** Two machine homes sharing an unbound store
can both hold one ticket until a pull (below); that duplicated required verification more
than once. Binding the store to a `git_ref` configuration removes the window. The switch is
an explicit, headless, idempotent opt-in; nothing binds a store by default (that default is
the open decision HS2-71820Y), and switching a live project's store is the maintainer's call
(this project's is HS2-RRGFES).

1. On one clone: `hotsheet-cli resource backend add shared --kind git-ref --project <store>`
   (add `--offline provisional` to claim locally while the remote is unreachable, and
   `--credential` to key holder fields, §36.15), then
   `hotsheet-cli resource source bind --store <store> --backend shared --project <store>`.
   Both commit `.hotsheet2/resource-claims.json` in the store and answer `unchanged` when
   repeated.
2. `hotsheet-cli resource backend test shared --project <store>` lists the claim refs.
3. `hotsheet-cli sync` on that clone, then on every other active home. The binding takes
   effect on a home once it has pulled it; until then that home still claims unbound.

No secret is involved beyond each home's Git access to the remote; with `--credential`
each home needs the key (`resource backend key shared --export|--import`, through the OS
credential store). A home that loses access to the remote claims nothing under the default
`fail_closed` policy, or claims provisionally under `provisional` and is settled when it
next reaches the remote.

**Claims live at the switch.** A claim taken while the store was unbound has no marker.
Other clones that pulled it are still refused by its frontmatter, but the holder's renew
cannot tell it from a shared claim whose marker went missing and refuses ("inspect the
unverified shared claim", HS2-XKAMKG). Switch when no claims are live, or have each such
holder `release` and `claim` again after the binding arrives; that new claim is on the
remote. Migrating such a claim at its renew is HS2-CDRK45.

**Validation.** `crates/hotsheet-cli/tests/clone_claim_rollout.rs` runs the procedure on
two machine homes over a real bare remote, starting unbound: the opt-in is idempotent and
reaches the existing clone by sync; a clone that has not pulled the holder's claim is
refused and its ticket repaired to name the holder; a release hands over at once; a lapsed
lease hands over and the old holder's renew is refused naming the new one; a claim from
before the switch is re-taken through the backend; a provisional offline claim settles
against the remote holder. Fail-closed offline claims are pinned by `ticket_claim_backend.rs`.

**Lost claims on an unbound store (HS2-JKMV7Q).** Without a backend, two machines can
both claim a ticket; a pull keeps the newer `claimed_by` and unions `claim_history`. After
every sync pass that pulls, `reconcile` checks each ticket's newest Claim event written by
this host (`host` = this machine home's host id): when its worker has no later Release,
its lease (or this host's later renewal) is still live, and the frontmatter now names
another worker or the same worker on another host, the losing attempt gets a Release
event (committed, so a later pull never reports it again) and a conflict is recorded
exactly as for a bound store, with the ticket's `worker_label` (else `claimed_by`) as the
holder. The renew refusal, session push, and `claim_standing: lost` below then apply
unchanged. Two clones on the same machine home share a host id, so contention between
them is not reported; that is not two-machine contention.

**The lost claim's Release says so (HS2-0M383C).** The Release event Hot Sheet appends for
a lost attempt, here and when a bound store's repair names the backend's holder
(`adopt_holder`), carries `reason: lost_after_sync` and `holder: <readable holder>`.
`hotsheet-cli show` prints both in `claim_history`, so the event never reads as a release
the worker issued. A deliberate release has neither field. Both are optional and omitted
when absent, so files written before them, and older readers, are unchanged; a reason a
newer version writes reads as `unknown` rather than failing the ticket.

**Offline.** With `fail_closed`, a claim, claim-next or renew while the remote cannot be
reached answers `claim_backend_unreachable` (HTTP 503) and nothing is written. With
`provisional`, the claim is written locally and recorded as provisional in the clone's
Git directory (`hotsheet-provisional-claims.json`); `hotsheet-cli claim` says it is
advisory, and `claim_gate::provisional_claims` lists such claims. The next renew or sync
that reaches the remote confirms it, or, when another machine took the ticket meanwhile,
refuses it naming that holder. Recreating an absent marker requires a stable store
identity and a record that the exact attempt began as a new offline claim. Old
provisional records and offline renewals of previously observed claims carry no
such evidence. Inspect any missing shared claim or completion receipt before
deliberately releasing its local projection and acquiring a new attempt.

**Conflicts.** A claim this host lost is appended to the clone's
`hotsheet-claim-conflicts.json` (at most 256 entries: ticket, slug, the local worker,
the holder and the time), which `claim_gate::take_conflicts` returns once. The losing
session's next renew is refused naming the holder. Pushing a conflict to the session as
a notification is HS2-1639Q0. While the losing worker's newest claim event is a
lost-after-sync Release, its refused claim, renew or release (`WrongWorker`) adds "your
claim was lost to '<holder>' on another machine after a sync (<time>), not released by
you" (HS2-0M383C). That clause comes from the ticket's history, so it holds after the
notice below was read, and a fresh claim by the worker clears it.

**Record location.** Both records live in the Git directory Git uses for the store (a
linked worktree's own directory), found through the store-owner discovery cache
(HS2-CBZV9W), so a list reads them without starting `git`. A store that gains, loses or
re-creates its `.git` while the server runs reads and writes its records at the next
lookup; a store outside any repository has none. A record that cannot be saved is
reported as a warning and the claim stands (HS2-68JAY3).

**Namespace resources.** A namespace bound to a `git_ref` configuration is served by
`GitRefBackend`: exclusive with fencing; renew and release by token alone from any
machine sharing the remote; `provisional` grants come from a local fallback under
`<HOTSHEET_HOME>/resource-claims/provisional/<configuration>/` and report
`advisory_only`. When the holder next renews with its token and the Git remote is
reachable, the backend reconciles the grant (HS2-1SXBK9). It preserves the claim id,
acquisition time, token and metadata, assigns the remote’s fencing token and returns
`exclusive_with_fencing`. A live competing marker returns `held_by` naming its claim
and ends the provisional grant. An unreachable initial read still renews a live local
grant as advisory. An expired or invalid token cannot be promoted.

A reachable handoff retires the local grant before the remote write. If publication
cannot be confirmed, retry renew with the same token when the remote is reachable.
That retry can confirm and extend a marker the first write published. If no marker
was published, the old token is revoked and the caller must explicitly acquire a
new claim. A released remote claim cannot resume from the retired fallback. There is
no background reconnect watcher. HS2-RNRK7X tracks unattended reconciliation.

**Waiting is not offered by the Git-ref backend (HS2-CR4STA).** A Git remote cannot signal a release, and
a wait must not poll on a timer, so a namespace served by a `git_ref` configuration answers a wait
with a non-zero timeout `unsupported`, naming the way out: bind the namespace to a backend whose wait is
a push signal (the local backend for machine-scoped resources, Upstash Redis §36.17, or an external
plugin with a blocking wait §36.16). A zero-timeout wait is an ordinary try-now and still names the
holder. The designs considered and rejected for now: a wake from the sync loop would still depend on
the remote advancing a branch (claims live in `refs/hotsheet/claims/*`, which no push hint announces);
long-polling a Hot Sheet server that hosts the remote would make that server a required claim service
for a backend whose point is that Git alone suffices.

**Telling the losing session (HS2-1639Q0).** After every sync pass that reaches the remote, the
server reads the conflicts `reconcile` recorded (`claim_gate::pending_conflicts`) and pushes each into
the live terminal whose claim worker id is the loser, through the session-push path every
server-initiated prompt uses: "your claim on `<slug>` was lost; another machine holds it now
(`<holder>`); stop work on it". The holder is the readable label (or the unreadable marker of §36.15),
never a worker id or a key. A delivered conflict is acknowledged, so a session is told once; one whose
session is not reachable, whose push failed, or whose receipt is unconfirmed (HS2-NMZX5D),
stays pending (the record keeps its last 256) and is
tried again after the next pass.

**Telling CLI and MCP workers (HS2-0M383C).** A worker that only runs `hotsheet-cli` or MCP tools
has no terminal to push to. Every ticket or claim command of `hotsheet-cli` on a store first reads
the pending conflicts of the workers it names: its `--worker` (claim, claim-next without
`--checkout`, renew, release, claim-run), else `HOTSHEET_WORKER_ID`, plus an AI actor's id
(`--actor-role ai --actor-id`, or `HOTSHEET_ACTOR_ROLE`/`HOTSHEET_ACTOR_ID`; agents use their
worker id). Each prints once to stderr as `warning: <the session message>` before the command
runs, and is acknowledged (`claim_gate::take_worker_conflicts`). The MCP shim does the same after
each ticket or claim tool call (claim, claim-next, renew, release, get, query, update, batch,
create, close, restore, assign, follow-up, note and attachment tools) that names a worker (its `worker` argument, the shim's `HOTSHEET_WORKER_ID`, or an
AI actor id): it calls `POST /claim-conflicts` (the default store) or
`POST /checkouts/{reference}/claim-conflicts` (the project's hosted local sources) with
`{workers: [...]}`; the answer `{claim_conflicts: [{ticket, slug, worker, holder,
holder_confirmed?, detected_at, message}]}` is acknowledged as it is returned. The serverless
backend answers both paths from its stores. Each notice is appended to the tool result as an extra
text item after the result itself, and an object result also gains `claim_conflicts`. A call
naming another worker, a provider connection, or any other tool (orchestration, jobs, resources,
remotes, machine-wide settings) never consumes a notice, and
an older server without the route (404) adds nothing. The terminal push, CLI and MCP share one
message text (`claim_gate::conflict_message`). CLI and MCP acknowledge the returned notice.

**Telling a busy session at its next tool call (HS2-23G0Z8).** A queued prompt reaches the model
of a busy session only when its turn ends: Codex acknowledges the queue at once and reads it after
the turn (HS2-ACPYJW; see the measured Codex behavior in
[the drive transport interface](13-drive-transport-interface.md#codex-codex-queue-a-reported-mechanism)).
Both supported tools instead run a `PreToolUse` hook before every tool call and accept hook
context for the model there, so a session in a Hot Sheet terminal reads its loss before its next
tool runs, in the same turn. Hot Sheet does not interrupt the turn: neither the Codex TUI nor
Claude offers a turn interrupt correlated with one worker, and terminal control keys would cut
unrelated work.

- **The read.** A Claude session's main tool call already reports to
  `POST /terminals/{id}/claude-activity`; it now sends `claim_notices: true` and a `200` reply
  carries `{claim_conflicts: [...]}` (the CLI/MCP shape). Codex's `PreToolUse` hook calls
  `POST /terminals/{id}/claim-notices` with `{agent, session_id}`. Either way the server answers
  only the session connected to that terminal (another or an earlier session gets `409`), takes the
  pending losses of the terminal's worker (`HOTSHEET_WORKER_ID` of its PTY) from the stores the
  terminal's checkout claims from, and acknowledges them. With nothing pending it answers `204`, the
  answer older hooks expect. The hook prints
  `{"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":"<messages>"}}` and no
  decision, so the tool call and the tool's own permission flow continue unchanged. A subagent's
  tool call (`agent_id`), a question tool and a hook under a shared Codex app-server read nothing.
- **Turn-aware transport.** For each pending loss the sync pass looks at the losing terminal's
  reported turn (§13 hook turns: Claude's prompt/stop hooks, Codex's rollout). A busy turn whose
  session's hook has asked for notices holds the loss for that hook instead of queueing it; when
  the turn ends with the loss still unread, the now-idle session is pushed it at once. Any other
  session is pushed through its transport once per session, not again on every pass. A confirmed
  receipt into an idle session is the delivery and is acknowledged. A confirmed receipt into a
  busy turn is acceptance only: the loss stays pending (so the web **Claim lost** banner and the
  CLI/MCP fallback stay accurate) and is acknowledged when that turn ends. An unconfirmed receipt
  (Claude's inbox socket) stays pending for the hook, CLI or MCP.
- **Sessions.** The record of what each terminal session was pushed or holds is in memory. A new
  session id in the terminal, or a session that ended, starts over, so a restarted session is told
  again and unread losses stay pending in the store. A server restart repeats at most one push per
  session. An idle Claude session woken by its inbox can read the same loss again at its first tool
  call, because the inbox cannot confirm delivery; the text is identical and the read acknowledges
  it.
- **Without the hook.** A Codex session that has not trusted the new hook in `/hooks`, or a session
  with no hook, keeps the queued delivery above. The durable progress guard below applies in every
  case.

**Work progress after loss (HS2-NMZX5D).** The durable Release in claim history remains the
authority after a pending notice has been consumed. A ticket update naming the losing AI actor
refuses a Started phase change, transition to Started, or completion/verification until that
worker takes a fresh claim. The error identifies the recorded holder and loss and the HTTP
route responds with `claim_lost_after_sync` (HTTP 409). Ordinary metadata and handoff notes, human administration, and
progress by another worker remain available.

**Missing holder after a merge (HS2-92BV6R).** A live, unreleased local Claim can
remain in merged history after a peer's release clears the projected holder. Both
bound and unbound stores detect this independently of the holder-field filters.
The worker is told that its claim is no longer confirmed and to stop work; the
notification does not assert that another machine currently holds the ticket.
It never changes history, releases an attempt, or repairs/acquires a backend marker.
The provenance fence continues to govern claim, renewal, and release.

A machine-local `hotsheet-unprojected-claim-notices.json` journal in the store's Git
directory records each exact attempt. Repeated syncs and server restarts do not
re-enqueue it. Acknowledgment matches the delivered record, preserving any newer
notice for the same ticket; a delivered receipt stays until the observed lease
expires. An unreachable or failed delivery stays pending even after expiry.
Journal writes are atomic under the store transaction; a corrupt journal is
reported and preserved rather than overwritten.

**Provisional and lost claims on the wire and in the web client (HS2-ZR8B4N).** Ticket and row
responses (`/tickets`, `/stores/{store}/tickets`, `/checkouts/{checkout}/tickets` and their details)
carry an optional `claim_standing` beside the claim fields, read once per page from this machine's local
records (`claim_gate::ClaimStandings`):

- `{"kind": "provisional"}` while the ticket's live claim is a provisional claim this clone took offline
  and has not confirmed. A provisional record whose claim lapsed or was replaced marks nothing.
- `{"kind": "lost", "worker", "holder", "detected_at"}` while a conflict for the ticket is pending:
  the local worker that lost it and the readable holder. A loss wins over a provisional record. It
  stops showing once the losing session has been told and the conflict is acknowledged; the holder's
  claim then reads as theirs. Acknowledging touches no ticket file, so the server announces each
  acknowledged loss as the ticket's `changed` event on the tickets channel, and an open list or
  reader drops its Claim lost badge without a refresh (HS2-1C77H7). The server announces a loss it
  acknowledges itself (a session push, a `PreToolUse` hook read, a turn-end read, or a CLI or MCP
  read through `POST [/checkouts/{reference}]/claim-conflicts`) at once. A loss another process
  acknowledged (a serverless `hotsheet-cli` or MCP read) is announced by the next sync pass, which
  compares the store's pending records with the previous pass's; `hotsheet-cli` asks the running
  host for that pass (`POST /sync/kick`) when it read a loss. With `holder_confirmed: false`, the holder is empty
  and the live local attempt has no confirmed projection; older records omit the flag.

A store with no records (no Git directory, no bound backend, nothing recorded) carries no member.
The web client never shows a provisional claim as exclusive work. A row adds a **Provisional** or
**Claim lost** badge, and its activity indicator says "under a provisional claim". The inspector and
reader header show a warning banner, _<worker> is working on this provisionally. Not confirmed yet;
another machine may hold it._, or a danger banner, _<worker> lost this claim. Another machine holds it
now (<holder>)._ For unconfirmed ownership the same danger banner says
_<worker> no longer has a confirmed claim. Stop work on this ticket. Ownership
could not be confirmed after sync._

## 36.15 Holder fields and per-configuration keys (HS2-EWGPTZ)

The codecs of §36.3 live in `hotsheet_ticketing::claim_codec` (re-exported by
`hotsheet-resource-claims`), because ticket claims on a Git-ref backend use them too.

A configuration that names a credential keeps a 32-byte key in the OS credential store.
`hotsheet-cli resource backend add <id> --credential` generates it when the configuration
is created on this machine (`key.status: ready`), keeps an existing key when the same add
repeats (`kept`), and skips it with `--no-key` for a machine that will import the key
another machine exported (`skipped`). An unavailable credential store never fails the add:
the answer says `unavailable` and names the commands that finish it. `resource backend key
<id> --export` and `--import` move the key between machines headlessly.

A ticket claim taken through a keyed `git_ref` configuration never writes a plain id to
the backend:

| Marker field     | Value                                                                                         |
| ---------------- | --------------------------------------------------------------------------------------------- |
| `worker`         | `hmac-sha256:` digest of the worker id: comparable by anyone with the key, readable by no one |
| `metadata.label` | `enc:v1:` ciphertext of the claim's display label (the worker label, else the worker id)      |

- **Ownership** compares by digest (`TicketGate::owns`), so the holder's retries, renewals
  and releases keep matching its own marker. A plain `worker` (a claim taken before the key
  existed, or by the distributed work loop) still compares plain.
- **Own claim named by digest (HS2-KKPWYQ).** A losing clone repairs the ticket to name the
  holder by its digest. When that repair merges back to the holder, the holder's own Claim
  event is kept over the digest-named copy of the same attempt, and the holder's next renew
  or the reconcile after the pull names its worker id again; nothing is recorded as
  released. A digest no recorded worker matches stays foreign.
- **Display** decrypts the label with the key. A machine without the key, or with another
  key, shows `(holder unreadable: configuration key not available)`, and cannot tell its own
  claim from another's until the key is imported.
- **Missing key.** A configuration that names a credential whose key is absent refuses every
  claim before anything reaches the backend, naming `--generate` on the first machine and
  `--export` / `--import` on the others. A configuration with no credential keeps plain
  holder fields exactly as before.
- **Rotation shape.** The `enc:v1:` prefix versions the ciphertext, and the key is not
  stored with the claim. Replacing the key (`--import` of a new key everywhere) makes
  existing markers unreadable and foreign; they keep excluding other claimants until their
  lease lapses, and the next claim is written under the new key. There is no in-place
  re-encryption of live claims.

## 36.16 External claim-backend plugins (HS2-322ZSZ)

A code-bearing plugin package can also be the backend itself. It declares
`claim_backend`, answers `claim_backend.Describe` in place of this manifest, and is
selected with `--setting package=<id>` under the machine approval (HS2-SC7B2V,
[38](38-plugin-protocol.md) §38.10.1). The v1 directory format below is deprecated
(docs/38 §38.3).

A third party adds a claim backend without changing Hot Sheet. The plugin is a directory
`<HOTSHEET_HOME>/claim-backends/<id>/` whose name equals its manifest `id`:

```toml
id = "vault"
display_name = "Vault claims"
command = ["claim.sh"]        # no shell; a relative file in this directory runs from here
timeout_seconds = 30          # per operation, at most 300

[capabilities]
guarantee = "exclusive_with_fencing"   # or "advisory_only"
wait = "blocking"                      # or "none" (the default)
max_metadata_entries = 8               # optional; Hot Sheet's own bounds cap these
max_lease_seconds = 3600

[[settings]]
key = "endpoint"
label = "Endpoint"
type = "string"                        # string | secret | choice
required = true

[[settings]]
key = "api_token"
label = "API token"
type = "secret"
```

**The plugin is the backend.** It owns atomic acquire (compare-and-swap), the fencing
counter and the backend clock, exactly as §36.5 requires of any backend. A plugin that
cannot guarantee that declares `advisory_only`. Hot Sheet owns what a plugin must never see:
the renewal token, the metadata key, and the approval of the plugin's own code.

**One process per operation.** Hot Sheet runs the command, writes one JSON envelope to stdin
and reads the last stdout line that is a JSON result; earlier lines are ignored, so logging is
safe. A plugin that outlives its timeout is killed together with every process it started
(HS2-CYDK9Z): it runs in its own process group on Unix and in a kill-on-close job object on
Windows, and the whole tree is stopped. A plugin that exits normally ends its tree too
(HS2-BR14FM): its output is read for at most one second after it exits, then whatever it
left running is stopped the same way and its answer is used. If a leftover process still held
the plugin's output, Hot Sheet logs a warning that names the plugin, configuration and
operation (never settings or output); the server's log shows it. Exiting without a result line, or
reporting `ok` and then exiting non-zero, is `backend_unreachable` with the stderr tail.

```json
{
  "protocol": 1,
  "backend": "vault",
  "configuration": { "id": "team" },
  "op": "acquire",
  "settings": { "endpoint": "…", "api_token": "<resolved>" },
  "request": {
    "target": "vms/mac-1",
    "claim_id": "<ulid>",
    "token_digest": "<sha256 hex>",
    "duration_ms": 60000,
    "metadata": { "owner": "plain:build" }
  }
}
```

| `op`             | `request`                                                       | `result` on `ok: true`                       |
| ---------------- | --------------------------------------------------------------- | -------------------------------------------- |
| `acquire`        | `target`, `claim_id`, `token_digest`, `duration_ms`, `metadata` | `claim`                                      |
| `renew`          | `target`, `claim_id`, `token_digest`, `duration_ms`             | `claim`                                      |
| `release`        | `target`, `claim_id`, `token_digest`                            | `claim` (the ended one)                      |
| `get`            | `target`                                                        | `claim` or `null`                            |
| `list`           | `namespace`                                                     | `claims`: each a claim plus `resource`       |
| `namespaces`     | none                                                            | `namespaces`                                 |
| `wait`           | `target`, `timeout_ms`                                          | `free: true`, or `free: false` with `holder` |
| `verify_fencing` | `target`, `fencing_token`                                       | empty                                        |

A `claim` is `{claim_id, fencing_token, acquired_at_ms, expires_at_ms, metadata}`. The plugin
returns it from the claim's own clock; `get` and `list` return live claims only. A failure is
`{"ok": false, "error": {"code", "message", "holder"?}}` with `code` one of `held_by` (with
`holder`), `expired`, `not_holder`, `token_invalid`, `backend_unreachable`, `unsupported`,
`invalid`, `capacity`; any other code is a storage error. Hot Sheet validates what comes back:
the claim id must be the one requested, an exclusive plugin's fencing token must be above 0,
expiry cannot precede acquisition, and metadata keeps its codec prefixes and bounds.
A grant that fails these checks, or an acquire that ran without a result read, is released
with the requested claim id (and any other id the plugin reported) and the token digest
before the failure is reported (HS2-Q9HWQC, §36.5).

- **Tokens.** Hot Sheet mints the renewal token (§36.4) and sends only its SHA-256 digest. The
  plugin stores the digest with the claim and compares it on `renew` and `release`; the token
  itself never crosses.
- **Waiting.** The host first makes a try-now acquire. A held reply with a zero timeout returns
  `wait_timeout` with the holder. A held reply with a positive timeout and `wait = "none"` is
  `unsupported`, including when the initial acquire consumed that timeout (HS2-4P3RH8).
  `wait = "blocking"` means the plugin implements `wait`: one invocation parks on
  the plugin's own push signal until the resource is free or `timeout_ms` passes, and Hot Sheet
  allows that process the wait plus one operation's timeout. Hot Sheet never loops on a timer.
  A wait another thread cancels (HS2-P234BH, §36.6) stops the `wait` process exactly as a timeout
  does (killed and reaped, its output never read) and fails `interrupted`; nothing runs for that wait
  afterwards. The protocol has no abort message and none is added: a plugin must already survive
  being stopped, and a `wait` only reads. A process the plugin started itself is stopped with it
  (HS2-CYDK9Z), so nothing it left behind keeps running or holds its output open.
- **Credentials only on stdin.** A `secret` setting is stored in the OS credential store under
  `resource-claims.<configuration>.<key>` (`hotsheet-cli resource backend secret <id> <key>`,
  value on standard input) and appears in the envelope's `settings` and nowhere else: not in
  argv, not in the environment, not in a configuration file, not in output. A secret-typed key
  given as a `--setting` is refused. The configuration's metadata key (§36.15) is separate.
- **Approval by directory digest.** The first `backend add` that names a plugin approves it as
  it then is, recording a SHA-256 over every file in the directory in
  `<HOTSHEET_HOME>/claim-backends/approvals.json` (a machine decision, never checked in).
  Before every run Hot Sheet recomputes the digest; an unapproved plugin, or one with any file
  added, removed, renamed or edited, is refused without running and the error names
  `hotsheet-cli resource plugin trust <id>`. A repeated `add` never re-trusts changed code.
- **Collisions and load errors.** Reserved IDs are `local`, `git-ref`, `git_ref`,
  `upstash`, `upstash-redis`, `upstash_redis`, and `external`. A plugin using any of
  these IDs fails to load. `resource plugin list` lists failed directories in
  `load_errors` alongside the plugins that loaded.
- **Offline (HS2-NYXQ3Y).** By default an unreachable plugin refuses the claim
  (`fail_closed`). With `--offline provisional`, a plugin that **answers** `backend_unreachable`
  (it took nothing) gets an advisory local grant, reported `advisory_only`, and `get`, `renew` and
  `release` of that claim are served locally while the plugin keeps answering so. A run with no
  answer (a crash, a timeout, no result line) may have granted, so it keeps the HS2-Q9HWQC
  withdrawal and fails closed even then; a plugin whose own store is down should answer
  `backend_unreachable` within its timeout. On the first `renew` the plugin answers again
  (`token_invalid` or `not_holder` for that claim), Hot Sheet drops the local grant and asks the
  plugin to `acquire` the same claim id with the same token digest, so the same renewal token
  carries on as an exclusive claim; another holder answers `held_by`, which a ticket claim
  records as its conflict. An unconfirmed promotion asks the caller to renew again. A
  `release` the plugin does not know ends the local claim. `list`, `namespaces` and
  `verify_fencing` stay fail closed. Provider connections (HS2-3SJ8JX, §36.18) and Git ticket
  stores (HS2-VPZGJK, §36.19) claim tickets through an external backend.

**Through the shared plugin protocol (HS2-DRMG92).** The same operations can travel as
`claim_backend` calls ([38](38-plugin-protocol.md) §38.10.1) to the first-party bridge
`hs-claim-backend` under the shared plugin supervisor. The bridge runs this directory's
approved command once per operation, with the same envelope. Every Hot Sheet rule above
stays in the host: approval, tokens, validation, withdrawal and the provisional fallback.
A bridge that stops mid-operation is an operation with no answer.

**Packaged route (HS2-EPAEFN).** The bridge ships as the first-party package
`claim-backends`. Once its exact bytes are approved (`hotsheet-cli plugin install
<prefix>/share/hotsheet2/claim-backends/claim-backends --yes`, or trusting it in the
server), each operation of a `kind = external` configuration runs through it; before
approval, after a change, without its executable or while it will not start, the same
command runs in process with the same answers. The v1 command sees the host's environment
either way, and on Unix a v1 run never outlives the bridge that started it. Loading a v1
directory warns that the format is deprecated ([38](38-plugin-protocol.md) §38.3,
§38.10.1).

**Host boundary (HS2-4B8S1X).** `hotsheet-resource-claims` starts no plugin process. The v1
runner, the bridge executable and its package live in the first-party crate
`hotsheet-claim-backends`. The CLI, server and MCP install its runner at startup
(`hotsheet_claim_backends::install()`) for the in-process run above, so behaviour is unchanged.

`hotsheet-cli resource backend add <id> --kind external --setting plugin=<id> [--setting
key=value]` configures one; `resource plugin list` shows each plugin's capabilities, settings
and approval state; `resource plugin trust <id>` approves the current content; `resource
backend test <id>` approves nothing and makes one read-only `namespaces` call.

**Conformance.** `hotsheet_resource_claims::conformance::run` is the suite every backend must
pass, built-in or external: capabilities within Hot Sheet's bounds; a grant with a fencing token
and a token that names its own claim; a held resource refusing a second acquire with `held_by`
naming the holder; readers (`get`, `list`, `namespaces`) seeing the claim without its token;
metadata round trip; renew extending the lease and keeping the fencing token; a garbage, revoked
or earlier claim's token refused; release freeing the resource; fencing tokens strictly growing
across release and expiry; a lapsed claim reading as free and refusing renew with `expired`;
`verify_fencing` following the live claim; zero, oversized and unprefixed requests refused with
`invalid`; six concurrent acquirers with exactly one winner; and waiting that matches the
advertised mechanism. The local backend, the Git-ref backend and a fake external plugin run it.

## 36.17 The Upstash Redis REST backend (HS2-K9J1RK)

`kind = upstash_redis` serves a namespace from an Upstash Redis database over its REST API. It
is exclusive with fencing and waits by push signal. `hotsheet-cli resource backend add <id>
--kind upstash-redis --setting url=<REST URL> [--setting prefix=<key prefix>]` configures it;
`resource backend secret <id> token` stores the REST token in the OS credential store (value on
standard input); `resource backend test <id>` reads the namespace set, a real read-only call that
also proves the token. The URL must be `https://` (plain `http://` only to a loopback address, for
development), without credentials, query or fragment: the token travels in an `Authorization`
header and nowhere else. A secret never goes in a setting, and `provisional` offline is not offered
(fail closed; HS2-5PF3VF).

**Atomic steps on the Redis clock.** Acquire, renew and release are Lua scripts
(`upstash::scripts`), so each is one atomic step and expiry uses `TIME` on the Redis server, never
the client's clock. Each script's first line names it (`-- hs2rc:acquire:v1`).

| Key                                     | Holds                                                                                                            |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `<prefix>:v1:<namespace>:c:<resource>`  | the claim: a hash of claim id, token digest, fencing token, acquired and expiry (Redis ms) and the metadata JSON |
| `<prefix>:v1:<namespace>:f:<resource>`  | the fencing counter, `INCR`ed on every grant and never expired                                                   |
| `<prefix>:v1:<namespace>:r`             | the set of resource names Hot Sheet has claimed in the namespace (what `list` reads)                             |
| `<prefix>:v1:namespaces`                | the set of namespaces (what `namespaces` reads)                                                                  |
| `<prefix>:v1:<namespace>:ch:<resource>` | the pub/sub channel a release publishes on                                                                       |

Keys hold only the prefix and the namespace and resource names the caller chose; values hold ids, a
SHA-256 of the renewal token (the token itself is never sent), numbers and the bounded metadata
(§36.3), so no customer content reaches Redis unless a caller puts it in a name or a `plain:` value.
The counter and the two sets are small and never expire; a very large, churning namespace should be
pruned with HS2-FYXHA6.

- **Expiry and `expired`.** Liveness is the stored expiry against `TIME`. The claim hash is kept
  for a one hour grace past its expiry (`PEXPIRE lease+grace`), so a late `renew` answers `expired`
  as the other backends do; after the grace the hash is gone and the token is simply unknown
  (`token_invalid`). A grant after any gap still carries a larger fencing token.
- **Waiting.** Blocking list pops (`BLPOP`, `BRPOP`) are not available over Upstash REST, so a wait
  holds one `POST /subscribe/<channel>` server-sent-event stream open. The wait reads the holder and
  its time left, opens a stream that lives that long (or the wait's timeout, if sooner), re-reads the
  state once the service confirms the subscription (so a release in the gap is found, not waited
  for), and then reads until a message, the end of the stream (expiry) or the deadline. A read
  timeout that ends before the stream's lifetime (a Windows ARM64 socket timer returns early) sleeps
  the rest instead of reading and subscribing again (HS2-QX9QQE). A release
  publishes `released`; a renewal that shortens a lease publishes `shortened`. Nothing polls on a
  timer: a parked wait sends no request, and a stream that fails backs off 250 ms, 500 ms … up to
  5 s, at most six times, then fails with `backend_unreachable`.
- **A cancelled wait (HS2-P234BH).** A cancellable wait reads each stream on a helper thread and
  blocks on a channel that the `WaitCancel` waker also feeds. A cancel ends the wait at once with
  `interrupted`, also during a backoff. The abandoned stream reads no state and subscribes to nothing
  after the cancel. A wait without a cancel reads its stream on its own thread as before.
- **The cancel closes the abandoned stream (HS2-VDF7VS).** Each `subscribe` stream has its own
  `ureq` agent, and `Subscription::closer` shuts that agent down, which closes exactly that stream's
  connection and ends the helper thread's blocked read. The helper registers the closer with the
  `WaitCancel` right after subscribing and reads the flag after registering, so a cancel that lands
  while the subscribe is in flight drops (and so closes) the stream unread. Before this, the stream
  stayed open until its next event or its lifetime (up to the holder's lease left).
  The close works the same on every platform, Windows included (HS2-4XC2Y3): the agent shuts its
  connection down with the standard library's socket shutdown, with no platform-specific lookup.
  A transport-level test pins that the closer ends a blocked read on its own stream only.
  Windows sends the FIN but does not wake a read already blocked on the socket, which kept the
  helper thread, its stream and its closer registration until the service wrote again
  (HS2-PA6DKE, HS2-SMPYAD). The stream's agent therefore comes from
  `hotsheet_http::build_interruptible`: it waits for input in 250 ms slices and the closer also
  sets its interrupt flag, so the blocked read ends within one slice on every platform. Slices are
  local socket timeouts only; nothing is sent.
- **Rate limits and errors.** A REST command receiving 429 makes at most three
  attempts total, including the first request. The two possible retries wait for
  `Retry-After` (capped at 2 s), or 250 ms when the service gives no usable delay.
  A 429 on the final attempt returns `backend_unreachable` and names the configuration.
  A 401 returns `unsupported` and names `resource backend secret <id> token`.
  A refused command is a storage error. An unreachable service fails closed.
- **Ticket claims.** Provider connections (§36.18) and Git ticket stores (§36.19) can bind to
  this backend.

**Verification.** `tests/upstash.rs` runs the conformance suite and the cases above against a fake
that speaks the service's real HTTP shapes (401, 429 with `Retry-After`, 400 `{"error"}`, a JSON
command array, `/pipeline`, SSE) and applies each script's documented contract; it refuses a script
whose text differs from the library's. The fake has no Lua interpreter, so the scripts run against
real Redis only in `tests/upstash_live.rs`, which needs a dedicated database
(`HOTSHEET_TEST_UPSTASH_URL`, `HOTSHEET_TEST_UPSTASH_TOKEN`) and returns at once without one. Run it
after any script change ([manual-test-plan.md](manual-test-plan.md), "Upstash claim backend").

## 36.18 Provider ticket process claims (HS2-3SJ8JX)

A GitHub, GitLab or Jira connection bound to a configuration with
`resource source bind <connection> --backend <id>` gets process claims through that backend.
Any kind works: `local`, `git_ref`, `upstash_redis` or `external`. All three surfaces share
`hotsheet_resource_claims::ticket_claims`. Claims never write to the provider, and provider
user assignment stays separate.

- **Key.** The qualified `(connection_id, native_id)`. The resource is
  `tickets.<connection>/<native-id>`. A connection id that is not a valid namespace becomes
  `tickets-h.<digest>`, and a native id outside the resource grammar (or starting with `x.`)
  becomes `x.<digest>`. The same native id under two connections is therefore always two
  resources.
- **Holder fields.** These are the metadata `worker` and `label`:
  - With a key (any configuration that names a credential, and `local`), the worker is stored
    as `hmac-sha256:` and the label as `enc:v1:`.
  - A configuration that names no credential stores both as `plain:`.
  - A configuration that names a key this machine lacks fails closed and names the key
    commands. A plain worker id never reaches it.
- **Reading the holder.** A reader with the key sees the decrypted label and whether the claim
  is its own. Without the key it sees the unreadable-holder marker.
- **Renewal tokens.** A token stays on the claiming machine under
  `<HOTSHEET_HOME>/resource-claims/ticket-claims/` (owner-only) and is never printed.
  `renew` and `release` find it by worker id. A repeated `claim` by the holder renews.
  Releasing nothing is not an error, and a lapsed or replaced claim's record is cleaned up.
  There is no forced release of another holder's claim: it ends when its lease lapses on the
  backend's clock.
- **Provisional and conflicts.** An advisory grant from an exclusive backend is _provisional_,
  for example Git-ref with the `provisional` offline policy while its remote is unreachable.
  Status reports `provisional: true` and `automatic_handoff_safe: false`. The next renew
  reconciles it with the backend (§36.14). If another holder won meanwhile, the claim becomes a
  recorded `conflict` that names that holder. Renew and claim then refuse it until the worker
  releases it.
- **Unbound connections** are refused with `unsupported`, and the message names the bind command.
  Jira's provider-native advisory markers (HS2-BPKM76) are unaffected.
- **Surfaces.**
  - CLI: `claim <native-id> --connection <id>`, `renew` and `release` with the same flag, each
    taking `--claim-project <dir>` for a project binding; `resource source status <connection>
<native-id> [--worker] [--project]` prints `TicketClaimStatus` JSON.
  - Server (HS2-JZ7RG9): `GET /checkouts/{checkout}/providers/{connection}/tickets/{native}/process-claim[?worker=]`
    answers the status. `POST .../process-claim/{claim|renew|release}` takes
    `{ worker, label?, lease_minutes? }` (default 30, at most 1440). Claim and renew answer the
    status, release answers `{ connection_id, native_id, released }`, and an error carries its
    code (`unsupported` 501, `held_by`/`conflict`/`not_held` 409, `lost` 410). The checkout's
    project registry binds over the machine's. Each write that changes what readers see emits
    `process_claim_changed`, which names the checkout, connection and native id only. The shared
    adapter is `hotsheet_resource_claims::ticket_claim_routes`, and the serverless MCP backend
    serves the same routes through it.
  - MCP: `hotsheet_claim`, `hotsheet_renew` and `hotsheet_release` with `connection` (with `id`
    as the native id) call those routes for the launched or given checkout. Without a checkout,
    or with `force`, they are refused before any request.
  - **Lost claims (HS2-JZ7RG9).** After each route call, this machine's claim records on the
    ticket are compared with its live holder (`TicketClaims::reconcile`). A record whose claim
    another holder now has is marked lost, and a provisional one also becomes the recorded
    conflict. The server pushes each pending loss to the live terminal whose claim worker lost
    it, the way lost Git claims are pushed (HS2-1639Q0), and acknowledges it. An MCP worker
    without a terminal reads it once as `process_claim_conflicts` in the `/claim-conflicts`
    answer, which the MCP shim attaches to its next ticket tool result. A loss is found when a
    surface on this machine touches the ticket. Nothing polls the backend.
  - **Web holder display (HS2-T0ENZG).** The checkout ticket list and the checkout ticket
    detail fill a provider ticket's claim fields from its process claim, through
    `TicketClaims::display`: `claimed_by` and `worker_label` name the readable holder (the
    decrypted label, or the unreadable-holder marker), `claim_lease_expires_at` is the
    backend's expiry, and `claim_standing` is `provisional` for a provisional claim or `lost`
    (naming this machine's losing worker and the holder) for a recorded conflict or a loss its
    session has not been told yet. The web list, column and detail views therefore show it
    with the same indicator, badges and notice as a Markdown ticket's claim (HS2-ZR8B4N), and
    name the unreadable marker "Unreadable holder". A list page reads each bound connection's
    claims once (`ClaimBackend::list` on its namespace) and this machine's claim records once.
    When the backend cannot list (an offline Git-ref remote), only tickets this machine holds
    records for are read one by one, so a provisional claim still shows. A backend that cannot
    be read leaves the rows without a claim and never fails the read. Nothing is written: losses
    are still found by the claim routes. `process_claim_changed` is a ticket-change kind in the
    web client, so the list and the selected ticket follow a claim, renew or release without
    polling.
  - **Provider `claim-next` and `claim-run` (HS2-GSAA65), CLI.** The shared module is
    `hotsheet_resource_claims::ticket_claim_next`.
    - `claim-next --connection <id> [--claim-project <dir>]` checks the binding first, so an
      unbound connection is refused as `unsupported` before the provider is read. A provider
      whose descriptor does not report `up_next` (GitLab) is refused as `unsupported` too,
      never treated as an empty queue. Otherwise it reads the connection's open Up Next
      tickets: GitHub's `up-next` label, or a Jira source's per-source label (HS2-W95F5Z).
    - Candidates are Not Started or Started, not in `final_testing`, and name no
      `blocked_by` (a provider dependency's state is not read, so any one keeps the ticket
      out). They are ordered by priority, then the provider's own order.
    - Each candidate is claimed through `TicketClaims::claim`. A ticket another holder has, or
      that this worker already holds from this machine (or keeps a conflict on), is skipped. A
      backend error stops the selection. A claim taken while the backend is unreachable is
      provisional, exactly as with `claim`.
    - `claim-run <native-id> --connection <id> [--claim-project <dir>] --worker <id> -- <cmd>`
      needs this worker's claim from this machine. Preflight and every renewal go through
      `TicketClaims::renew_exclusive`, which refuses (`not_exclusive`) a provisional,
      advisory or conflicted claim, so a provisional claim never guards a process. The
      deadline is this machine's monotonic clock from each renew's start plus the lease, which
      ends no later than the backend's own expiry. A renewal that fails, loses the claim or
      comes back provisional stops the process tree, and a successful exit is followed by a
      final authority renew, as in the Git guard (HS2-MFYYJ9).
    - Server and MCP `claim-next` for a provider connection: HS2-NQF2X6.

**Verification.** `ticket_claims_tests.rs` covers GitHub-, GitLab- and Jira-shaped connections
over a `local` backend on a manual backend clock. That backend clock is decades away from the
client's. The cases are:

- two contending sessions;
- expiry;
- a repeated claim;
- release cleanup;
- keyed holder fields absent from the backend;
- reading with another key.

The same file covers a Git-ref backend over a real bare remote that the test takes offline and
back:

- fail-closed;
- provisional then reconciled;
- provisional then a conflict until release;
- plain holders without a key;
- a missing configured key failing closed.

`hotsheet-cli/tests/provider_ticket_claims.rs` runs the headless CLI path end to end.

`ticket_claim_next_tests.rs` (HS2-GSAA65) covers the following:

- candidate eligibility and order;
- an unbound source refused before the provider is read;
- a source without Up Next refused;
- two sessions over GitHub- and Jira-shaped connections never taking the same ticket;
- other connections' candidates ignored;
- every non-exclusive standing refused by the guard;
- over a Git-ref remote taken offline, an offline `claim-next` is provisional and refused by
  the guard until reconnect, and a lost provisional claim is a conflict the guard and
  `claim-next` refuse.

`hotsheet-cli/tests/provider_claim_next.rs` runs `claim-next` and `claim-run` headlessly
against a synthetic GitHub API: unbound refusal, two workers contending, `claim-run` refused
without the claim, a guarded command completing, and a claim released mid-run stopping the
tree.

## 36.19 Git store ticket claims through any backend (HS2-VPZGJK)

A Git ticket store whose source is bound to an `external` or `upstash_redis` configuration
claims its tickets through that backend, with the provider workflow of §36.18
(`hotsheet_resource_claims::store_claims` over `ticket_claims`). `resource source bind` accepts
every kind for a store. Stores that are unbound, bound to `local`, or bound to `git_ref` keep
their earlier behavior, refs and files unchanged (§36.14).

- **Key.** The connection is the store's first source key: `store:<instanceId>`, which every
  clone shares, or its connection id for a store without an instance id. The native id is the
  ticket's ULID. The binding resolves through all of the store's source keys, the same way the
  Git-ref gate resolves it.
- **Holder fields, renewal tokens and the unreadable-holder marker** are as in §36.18. A token
  stays on the claiming machine under `<HOTSHEET_HOME>/resource-claims/ticket-claims/`.
- **Who may hold a ticket.** The backend decides; the frontmatter stays the shared projection.

| Operation                                   | Effect                                                                                                                                          |
| ------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Claim, claim-next, claim-next across stores | Acquired in the backend before the frontmatter write. A ticket another holder has is refused (`WrongWorker` naming it) or skipped by claim-next |
| Claim whose write fails                     | The claim just granted is released in the backend                                                                                               |
| Renew                                       | Renewed in the backend. A claim the backend lapsed or never had (for example, taken before the store was bound) is taken again when free        |
| Renew after another holder took it          | Refused naming that holder; the frontmatter keeps its last lease                                                                                |
| Release, completion, any terminal state     | The write that ends the claim releases this machine's backend claim of the releasing worker (best effort)                                       |
| Forced release by another worker            | The holder's backend claim cannot be released from here, so it lapses at its lease on the backend's clock                                       |
| Backend unreachable                         | `claim_backend_unreachable`; nothing is claimed or renewed. These kinds offer no `provisional` policy                                           |

- **Everything else** follows the unbound store's rules: claim provenance, lost claims after a
  pull (HS2-JKMV7Q) and automatic release.
- **The distributed work loop** ([08](08-distributed-and-remote.md) §8.5) claims through Git
  refs, so it refuses a store bound this way rather than bypass the backend. Use claim-next.
- **The port.** `hotsheet-resource-claims` depends on `hotsheet-ticketing`, so ticketing defines
  the port (`hotsheet_ticketing::claim_port`) and the CLI, server and MCP shim install the
  implementation at startup (`store_claims::install`). A program without it refuses every claim
  of such a store and names the reason. Nothing is written.
- **Rebinding.** Binding moves nothing by itself: this machine's live claims move into the new
  backend at their next renew, unless another holder has taken the ticket there first. What
  unbinding or rebinding should do with claims held at that moment, and whether a Git store with
  a remote should default to a `git_ref` binding, are open decisions (HS2-5NY33M,
  HS2-71820Y).
- **Not yet built (HS2-S5GX54).** A holder that took a ticket in the backend shows only after
  its frontmatter syncs, a claim lost in the backend is found at its worker's next renew rather
  than pushed to the session, and an advisory plugin's grant carries no `claim_standing` mark.

**Verification.** The following tests cover this section:

- `hotsheet-ticketing/src/claim_port_tests.rs` drives the real ticket operations through an
  in-memory backend shared by two copies of one store. It covers:
  - contention for each kind;
  - the lease sent;
  - a failed ticket write giving the fresh grant back;
  - claim-next, single and across stores;
  - renew, including a lapsed claim, a lost claim and a claim taken before binding;
  - release, completion and forced release;
  - fail-closed;
  - the missing port;
  - the distributed work loop refused;
  - unbound and `local` stores never reaching the port.
- `hotsheet-resource-claims/src/store_claims_tests.rs` runs the same operations over the real
  workflow on a local backend with a manual clock decades from this machine's. Two machine homes
  share it, and the tests cover:
  - keyed holders;
  - expiry on the backend clock;
  - renew and release;
  - claim-next;
  - rebinding.
- `tests/external_plugin.rs` (`hs2_vpzgjk_…`) does the same through the real subprocess plugin
  resolved from the registry.
- `hotsheet-cli/tests/store_claim_backend.rs` runs bind, claim, renew and release headlessly
  through an external shell plugin, and covers a changed plugin failing closed.
