# 08. Distributed Execution & Remote Access

> **Status: Partial.** The headless remote registry (HS2-1Y45MZ), host-approved
> browser sessions and renewal (HS2-7DBJMS, HS2-4B0KSD), and desktop local and
> remote project tabs (HS2-BT4KN6) are shipped. §8.2 describes the shipped
> orchestration slices. The dedicated mobile client remains in design (§8.3).
> The cross-server aggregate view is deferred (O2).

## 8.1 Two axes of "distributed"

Keep two separable concerns apart:

1. **Distributed _execution_** — many AI-tool workers draining one project's Up
   Next pool in parallel. Solved at the data layer by the **claim/lease
   primitive** + git-worktree isolation + "workers never merge, the integrator
   merges." This largely follows the HS1 workflow. For Markdown/Git stores,
   `claim-next` reads ticket files and records the lease in frontmatter
   ([05](05-ai-tool-plugins.md) §5.7). Single-machine first.
2. **Distributed _hosting_** — several servers, each owning some projects,
   surfaced together in one client. This is the "orchestrated through a single UI"
   question and is mostly a **client + transport** concern, not a data one.

## 8.2 One UI over many servers (orchestration)

An orchestration _project_ with its own tickets and explicit target-project
membership is specified separately in [26](26-orchestration-projects.md)
(HS2-4JFP0S). It uses the live-mounted projects described here; it does not
change the hosting decisions below.

The model carried from HS1's shipped remote-client work (§112) already fits:

- A client uses the **machine-global registry of remote servers** at
  `${HOTSHEET_HOME}/remotes.json` (HS2-1Y45MZ). It records reviewed server/CA identity,
  origin, label, revision and opaque credential references; bearer secrets and device
  keys stay in the existing machine-secret store. The headless boundary is below;
  the desktop picker uses this registry for selected remote projects (HS2-BT4KN6).
- Each project tab carries a server `(origin, secret)` — a **local** project's
  origin is this machine's own server (`https?://127.0.0.1:<port>`), a **remote**
  project's is another device's. Every tab is server-backed; there is no
  embedded-core tab kind (§9.1e). The tab machinery is generic over the origin.
- The client shows local and remote projects **side by side**, with per-project
  connectivity state (connected / reconnecting / unreachable) off the WebSocket
  reconnect. A selected remote project whose host is unreachable keeps its tab as a
  reconnecting placeholder and opens when the host answers (HS2-EJ5K09, HS2-WNK73S;
  `docs/06-clients.md`).

**Orchestration is live-mount only** (maintainer decision, 2026-08-19). A client
reaches another machine's project by **attaching to that machine's running server**
over an explicitly selected HTTP, HTTPS, or mTLS listener (real-time). Remote
ticket data shipped first; remote terminals follow (O6 below, HS2-PPHJMZ).

> **Decisions (resolved 2026-08-19).**
>
> - **O1 — orchestration path: live-mount only.** _Automatic cloning is **not** a
>   Hot Sheet feature and never will be._ If a user wants a local copy of a store,
>   they **clone it by hand** and run a local server against it — at which point it
>   is simply a **normal local project** (a `127.0.0.1` origin like any other), not a
>   special "clone-and-serve" mode Hot Sheet manages. This keeps the product's job
>   narrow: Hot Sheet mounts _running servers_; plain git handles copies.
> - **O2 — cross-server aggregate views: deferred past v1.** A single view spanning
>   multiple servers (e.g. "everything Up Next everywhere") is a new client-side
>   query-fan-out surface; ship per-server views first.
> - **O3 — cross-machine work: git-native decentralized self-claim, no central
>   coordinator.** See §8.5 — workers on any machine self-claim over the shared git
>   remote via an atomic-push CAS, so there is no coordinator process to build.

### 8.2.1 Headless remote registry foundation (HS2-1Y45MZ)

`hotsheet-cli remote identity` creates/reads this machine's durable random server
identity in `server-identity.json`. It is independent of PID, store instance,
checkout id, path and build revision. `/remote-identity` returns that identity only
after ordinary server authentication. An id obtained over unauthenticated health
or from a label is never sufficient to pair a server.

The machine-local version-1 `remotes.json` contains immutable registration ULIDs,
labels, normalized origins, reviewed server ids and CA fingerprints, revisions,
bounded review history and last-confirmed checkout observations. It contains no
certificate/key/bearer material. A write-ahead cleanup list records opaque secret
references before credential storage, so an interrupted registration cannot leave
an active binding with incomplete credentials. Corrupt or newer registries fail
without overwriting them. Registry changes use a stable file lock and synced
atomic replacement; concurrent reviews require the exact previous revision and
reviewed identity.

The unpublished version-1 format bounds the total of active credential references
and pending cleanup/write-ahead references to 256. Registration and review must
reserve one free obligation before writing a new secret; an exhausted registry
preserves its active bindings and performs no new secret write. Activation moves
the reserved reference to active and the prior active reference to cleanup.
Revocation only transfers an active reference to cleanup, so it remains possible
at capacity even when secret deletion fails. Later successful cleanup restores
capacity. The same validation applies when reading and before every atomic write.

Each binding also persists a private opaque `observation_generation`. Discovery,
explicit review and an idempotent registration capture that generation, binding
revision and credential reference before probing, then compare them under the
registry lock.
A superseded probe returns a conflict without overwriting newer observations or
returning live checkout authority. Concurrent creation of a previously absent id
likewise conflicts rather than reusing the earlier probe. Committed success or
failure observations, explicit review and revoke replace the generation. A fresh
retry after failure can recover normally; equal or backward wall-clock timestamps
do not determine authority. The generation is absent from public DTOs and does not
change the user-visible review revision contract.
Review still requires the exact expected revision and previous identity. A newer
observation can invalidate an in-flight review without changing that public
revision; the operator must deliberately retry, which captures a fresh internal
generation. A concurrent revocation also requires its new public revision before
an explicit review may restore access.
A repeated revoke keeps that public revision but replaces the private generation,
invalidating a pending reactivation; a fresh review at the same public revision
may then proceed.

The operator supplies the expected server id and an explicit CA/device credential
bundle through a private JSON file or stdin, never secret command arguments:

```sh
hotsheet-cli remote register --label "Remote workstation" --origin https://server.example.test --expected-server-id <paired-server-ulid> --credentials-file <private-bundle.json>
hotsheet-cli remote list
hotsheet-cli remote checkouts <registration-ulid>
hotsheet-cli remote select-project <registration-ulid> <checkout-id>
hotsheet-cli remote selected-projects
hotsheet-cli remote unselect-project <registration-ulid> <checkout-id>
hotsheet-cli remote review <registration-ulid> --expected-revision <revision> --previous-server-id <old-server-ulid> --previous-ca-fingerprint <old-ca-sha256> --label "Remote workstation" --origin https://server.example.test --expected-server-id <reviewed-server-ulid> --credentials-file <private-bundle.json>
hotsheet-cli remote revoke <registration-ulid> --expected-revision <revision>
```

**Headless pairing (HS2-FZXXTG).** The serving machine writes a private pairing
bundle instead of printing PEMs, and the other machine imports it:

```sh
# On the serving machine (after `cert init --host <name>`; serve with mTLS):
hotsheet-cli cert issue home-orchestrator -C <store> --bundle <file> --origin https://<name>:8787 --role read-write
# On the other machine:
hotsheet-cli remote register --label "Second Mac" --bundle <file>
```

The bundle (`format: "hotsheet-pairing-bundle/v1"`) carries the serving machine's
`server_id`, the device name, an optional suggested `origin` and the CA, device
certificate and key; it is created with mode 0600 and never overwrites a file.
`remote register` and `remote review` read it through the same reader as a plain
credential file (`--bundle` is an alias of `--credentials-file`), as do the desktop's
private CLI call and the `hotsheet_remotes` MCP tool. The bundle's server id is
verified, and an explicit `--expected-server-id` must equal it; an explicit
`--origin` overrides the suggestion, since the importer may reach the server by
another name. Re-importing with the same origin keeps the same registration.

**Desktop pairing bundle import (HS2-P8N4H0).** In Remote Project, choose Import
Pairing Bundle and select the private file on the desktop host. The form fills
the suggested address when the bundle has one and shows the server ID. The
address remains editable. The host keeps the credentials private and verifies
the peer's server ID when connecting. A review also refuses a bundle for a
different server. Closing the form discards its pending UI response. If a
registration finishes on the host, it appears on a subsequent server refresh.

**Desktop session pairing (HS2-TY4B90).** The local bridge holds at most 64
pending or starting pairings per process. It drops expired handles when starting
another pairing or when a person tries to redeem an expired handle. A failed
start frees its slot. If all slots are occupied, the bridge asks the person to
try again after one finishes or expires and keeps all existing approvals and
handles. A pending approval remains retryable until its peer's challenge expires.

**Headless session pairing (HS2-GQNA1G).** With a host serving a paired
session listener over HTTP or HTTPS, run:

```sh
hotsheet-cli remote pair --origin https://server.example.test --label "Second Mac"
```

For private HTTPS, supply its PEM authority with `--ca-file <file>`. The CLI
prints the pending request ID and the exact `remote sessions approve` command
to run on the serving machine. The host chooses read-only or read-write. The
client waits on the existing redeem endpoint using the valid challenge and
bound Origin. The host wakes the wait on approval or rejection. An unchanged
wait may return after up to eight seconds, and the 15-minute challenge limits
the whole operation. Omitted or zero wait retains immediate redemption.
Once approved, the CLI confirms the authenticated server identity and stores
the session through the reviewed registry. Repeating the command discovers an
existing binding for the same origin. Expired or changed existing bindings
retain their ordinary renewal or review path. The CLI keeps the challenge and
cookies private.

The input bundle keeps `bearer_secret` for stored-format compatibility. It may be
empty or absent only for an HTTPS device identity (certificate and key, no paired
session), which never sends it (HS2-FZXXTG). A
paired session uses `session:<opaque-session-token>` in that field. The
machine's server-to-server calls send it as an `Authorization: Bearer` header,
which the peer accepts for writes without browser Origin and CSRF proof, and
also as the session cookie so a peer that predates bearer sessions still reads;
for such a peer's writes they add the stored Origin and CSRF proof
(HS2-AW2AKF). A paired session keeps its approved
`session_origin` and `session_csrf` in the private secret record for writes and
WebSocket upgrades; neither appears in `remotes.json` or a browser response.
HTTPS requires `ca_pem` to verify the reviewed server;
`client_certificate_pem` and `client_key_pem` optionally select mTLS
together. Legacy mTLS bundles remain readable, but the verified client
certificate, not their old bearer, authorizes off-box requests.
`--credentials-file -` reads bounded stdin. A repeated
registration with the same origin/configuration/credentials preserves its id and
revision; `--id` permits an explicit idempotent operation. Changed credentials,
origin or identity require review. Registration probes before activating a binding;
failed verification preserves an existing reviewed binding. Secret values are stored
through the existing native-master/encrypted-envelope adapter rooted at the selected
machine home. The registry, returned DTOs, diagnostics and shared checkout files
never contain them.

Off-box HTTP origins require a paired session and an explicit HTTP URL. HTTPS
verifies the hostname and chain against the reviewed CA, with either a paired
session or a verified mTLS device certificate. Without a reviewed CA, HTTPS
verifies against the public web roots instead (a Tailscale Serve name or another
publicly trusted certificate) and pins no fingerprint; a reviewed CA is never mixed
with public roots (HS2-H4REBS). There is no redirect, insecure TLS fallback or
trust-on-first-use. A powerful machine bearer is sent only to
a literal loopback HTTP origin. Remote URL normalization uses the URL parser's
canonical origin, including normal default-port canonicalization; it does not alter
the separate GitHub provider configuration identity contract. Probes bound time,
response size and checkout count. They read authenticated `/remote-identity`,
`/remote-checkouts`, then confirm the identity again. Unsupported legacy peers and
partial/truncated responses cannot become usable targets.

**Peer gateway (HS2-H4REBS).** A remote-mode browser host is often reachable only
through an HTTPS proxy that exposes the browser host, not its machine server. That
host therefore passes the machine server's native top-level routes
(`clients/web/src/peer-gateway.ts`, pinned to the router by a policy test), and
their WebSocket upgrades, straight through to its own machine server. It strips
`X-Hotsheet-Secret`, `Authorization` and a `secret` query parameter and never adds
its own bearer, so the machine server authenticates the peer's paired session,
Origin and CSRF exactly as on a direct connection. This grants nothing beyond
`/__hotsheet/project-api/*`, which already forwards any machine path for a browser
session. A pairing peer learns the server id from the `/remote-auth/pair` answer;
`/remote-identity` stays authenticated, and registration refuses a peer whose
authenticated identity differs.

**Machine reads without a tab (HS2-CMXKK2).** The local bridge also answers
`GET /__hotsheet/remotes/{binding}/machine/{route}` for the Systems screen
(docs/06 §6.13), so a paired remote's machine is read without an open project tab.
It is no new auth path:

- It rides the binding's private connection, as a remote tab does: the session
  cookie and TLS material stay in the Node host. It re-checks the binding on every
  read (`requireCurrentRemoteBinding`) and needs the same local grant on a
  remote-mode host.
- It allows three read-only routes, each with only its own query parameters:
  `host-health`, `host-health/cpu` (`after`, `timeout_ms`), and
  `checkouts/machine/target-capacity` (`after`, `wait_ms`, `claim_namespaces`).
  Every other path or method is refused before the remote is reached.
- Capacity is read through the first checkout the binding's discovery reports as
  available. When it reports none, the bridge answers 409 and says so; host health
  still answers.
- The connection and checkout are found once. They are found again after a
  refused session, a failure, a re-review or a removal.
- Only the content type of the answer comes back.

The headless equivalent is `hotsheet-cli remote machine <binding> [--health]
[--cpu] [--capacity [--claims <namespace>]] [--after <seq|version> --wait-seconds <n>]`
(HS2-VQ92XZ). It rides the CLI's own private connection for the binding (the one
`remote checkouts` and orchestration targets use, a paired session or a device
certificate), re-checks the binding with fresh authenticated discovery on every run
and refuses one whose revision or server id changed, and reads only the same three
routes with only their own query parameters. Waits are capped at 8 seconds.
Capacity goes through the first checkout discovery reports available. With no
reading named it prints health, CPU and capacity; capacity is then left out with
`capacity_unavailable: no_available_checkout` when the remote has no available
project, while a named `--capacity` fails with that code. It prints the binding id,
label, server id, host name and the readings only, never a session or credential,
and a refusal keeps only the status and the peer's stable code. `hotsheet-cli
orchestration capacity show --project <owner> --target <target>` still reads a
bound target's machine through the orchestration gate.

The `hotsheet_remotes` MCP tool offers the same read as its `machine` action, with
`health`, `cpu`, `capacity`, `claim_namespaces`, `after` and `wait_ms` (at most 8000)
in place of the flags, and the paired session as `session` and `renew` (HS2-SW03MK).
Serverless MCP runs them through the same machine-local workflow the CLI uses; a served
MCP reaches them through `POST /remotes/{id}/machine`, `GET /remotes/{id}/session` and
`POST /remotes/{id}/renew`, which are loopback-only like every `/remotes` route. Only the
reading selection is forwarded, the same combinations are refused before any request,
and the answers are the readings and the device lifetime, never a session, cookie,
certificate or key.

Listing performs no network requests and marks cached checkout observations stale.
Explicit discovery returns live checkouts only on successful authenticated identity
verification. Unreachable, unauthorized, missing-credential, unsupported, changed-id
and trust-failure observations retain last-confirmed identifiers/timestamps but return
no live checkout authority. A changed, untrusted CA is a failed trust check rather
than an authenticated claim about a new peer; accepting it requires explicit review.
Same-CA server-leaf renewal and restart with the same durable identity reconnect
without rebinding. Each discovered checkout carries an available, inaccessible or
identity-changed state and source connection/provider ids, without remote filesystem
paths or credentials.

Concurrent desktop tab opens for the same binding share one in-flight discovery
in their machine bridge (HS2-XYNRBG). Success and failure both remove that shared
request; a later open discovers again. Different bindings and replacement registry
server contexts stay separate. Each open still reads its current private connection
and compares the binding revision and server identity before using the discovery.
The registry's observation-generation fence remains authoritative for overlapping
independent operations, re-review, credential replacement and revocation.

An authenticated read of `/remote-identity/credential-access` observes this Mac's startup
Keychain operations through a bounded revision long poll (HS2-286111). It reports only the
phase and revision. The desktop bridge uses its own machine connection for local status and
the ordinary open's already-acquired private connection for peer status. A peer can report
readiness once its paired connection exists. The native operation remains the source of the
wait, refusal and recovery, and a pending operation does not determine whether macOS painted
a prompt. The endpoint keeps the identity used in discovery independent from startup status.

Local revoke disables a binding before credential cleanup and is safe to repeat.
Failed cleanup remains explicit/retryable, and reactivation requires review. This
does not revoke the remote-issued device certificate: use `hotsheet-cli cert revoke`
on the issuing machine for that operation. Failed/interrupted credential creation is
recovered by repeating the registration/review; cleanup intent is persisted before
writing the secret and never deletes an active reference.

Authenticated `/remotes`, `/remotes/{id}`, `/remotes/{id}/checkouts` and (HS2-SW03MK)
`/remotes/{id}/machine`, `/remotes/{id}/session` and `/remotes/{id}/renew` expose the
same registry workflow. Administration is loopback-only; an off-box mTLS client,
including a write-capable one, cannot administer this machine's other bindings.
Every listener applies the same fence to paired sessions (HS2-35J75Q). These sessions
reach the server over a plain HTTP or HTTPS direct listener, or through the
remote-mode browser bridge on the loopback listener. A paired browser session without
the local grant, or a paired machine's bearer, gets 403 `host_access_required` for
every `/remotes` route and every orchestration machine path, before the handler runs.
The machine bearer and a local-grant session keep them.
Read-only/denied certificate roles retain their normal restrictions. The serverless,
local-HTTP and generated `--project` MCP `hotsheet_remotes` tool supports identity/
list/register/review/revoke/checkouts/machine/session/renew. Machine-wide enrollment does not inherit the
project shim's checkout selector. The shim checks its cached literal-loopback origin
without launching a server, and the HTTP adapter rechecks the actual origin before
sending. It imports a local `credentials_file` rather than placing values
in model arguments, and refuses nonlocal backends before reading the file. MCP's
new registry requests refuse redirects; HS2-0BTSX8 separately owns the pre-existing
generic MCP HTTP redirect guard gap.

HS2-4J6V46 adds a separately versioned, path-free checkout resolution projection
and read-confirm-bind target workflow ([26](26-orchestration-projects.md) §26.4).
Its optional discovery advertisement lets old peers report unsupported metadata
explicitly. Inspect/bind/resolve use existing paired trust and credentials without
exporting them; cached discovery and technical capabilities confer no target grant.
The target adapters are authored source pending verification at this checkpoint.

This foundation supplies reviewed, authenticated identities for HS2-4J6V46 target
bindings and HS2-42B2FD aggregate views. It adds no automatic clone, UI picker,
orchestration manifest, queue fan-out or second claim coordinator.

### 8.2.2 Host-approved browser sessions (HS2-7DBJMS)

The reviewed remote-server registry above belongs to a native client connecting
to another server. Browser device pairing is a separate machine-server
authorization path. A remote browser requests a random 15-minute challenge
under a device name proposed from its user agent and low-entropy client hints
(for example "Safari on iPhone"; HS2-DXM0YN). The host owner verifies its server
id, origin, label and request id, then approves read-only or read-write access
from the trusted local CLI or from App Settings → Devices on the host or an
admin device. A session approves devices only with the **admin** grant; the
separate **local** grant marks the host owner's own browser, which may use
host-only actions such as the folder chooser (HS2-85W6BE). The server enforces
the same grant on its own host-acting routes (difftool, file and attachment
open/reveal/path, and routes that name an arbitrary host path), because the
bridge forwards every project API path (HS2-S8R3PD). An mTLS device
certificate gets no host access either; it may only register a checkout
(`POST /checkouts`), which starts no host program (HS2-QGDQRV). Trust never comes
from the hostname, peer address or forwarded headers, because Tailscale Serve
reaches the host through the same loopback port the owner opens locally. See
[04](04-core-server-cli.md) §4.6.1 for the grant rules. A grant changed
elsewhere reaches an open page through the change channel without a reload
(HS2-A3TDNH). A revoked or expired session reloads the page once into its
pairing or renewal screen (HS2-4B0KSD). An admin or host page learns about a new pairing request
the same way, and only device managers receive that event (HS2-BZHMEV). The
server issues a revocable,
server-side session and checks it on REST, polling and WebSocket routes;
the browser-facing bridge authenticates before proxying and never passes its
loopback secret for a remote request. The session catalog is machine-scoped,
`${HOTSHEET_HOME}/remote-auth/machine.json`, and bound to the machine's durable server
identity (see "Machine-scoped session catalog" below).
An approved session opens only projects the host has already registered,
through a separate remote open route (HS2-3HC9HT, [06](06-clients.md) §6.2). Its multiplexed
change long-poll (`/__hotsheet/change-mux/poll`) forwards only the browser's session
cookie to each project's upstream poll, so the server applies the session's role and
revocation as for any other project request (HS2-ZVSMTZ).

The browser host must opt in with `HOTSHEET_BROWSER_AUTH_MODE=remote` even when
a proxy reaches it through loopback. Its HTTPS session cookie is Secure,
HttpOnly, host-only and SameSite=Strict; the separate CSRF cookie is readable
by the browser on that same host. Direct HTTP is an explicit
`--remote-transport http` choice; HTTPS uses a server certificate without
requiring a device certificate, and mTLS retains certificate roles. Origin and
CSRF checks protect writes and upgrades. Both the server and the browser bridge
compare a write's `Origin` with the origin the device paired from, never with the
request URL, which a TLS-terminating proxy such as Tailscale Serve rewrites to plain
HTTP (HS2-CD8YNK). Host revocation ends live streams
promptly. A device certificate's change, real-time and terminal sockets are rechecked every
second against the revocation list and its role, so a revoke, retirement or `deny` closes
them and a read-only role ends a terminal attach (HS2-KY2BV7). The off-loopback default remains mTLS for existing deployments;
HTTP never becomes the default. The browser host offers Tailscale Serve
(`hotsheet-cli remote serve`), direct TLS (`--tls-cert`/`--tls-key`) and explicit direct HTTP
launch (HS2-747RTD; [06](06-clients.md) §6). One real-socket suite accepts sign-in, Origin,
cookie scheme and revocation on all three (HS2-WSGZZY).

#### Session lifetime, renewal and reminders (HS2-4B0KSD)

The maintainer set this policy: "30-day idle and 90 days total", with "a very easy way to renew
without having to re-setup connected remotes". One paired session serves both a browser device
and a desktop's remote server binding: the binding stores the session token as `session:<token>`.

- **Idle limit: 30 days.** Any authenticated request, long poll or open stream counts as use.
  Real-time channel sockets and terminal attach recheck the session every second through `RemoteAuth::authorize`,
  so a device whose only activity is an open stream stays active. Use is persisted at most once a
  minute per session, which bounds catalog writes.
- **Absolute limit: 90 days** from approval or the last renewal (`renewed_at`). Use never moves it.
  `expires_at` is stored as `renewed_at` plus 90 days, so an older server enforces the same end.
- **Renewal in place.** The trusted host or an admin session renews a device from App Settings →
  Devices (row menu → Renew), with `hotsheet-cli remote sessions renew <device-id>`, or through
  `POST /remote-auth/owner/devices/{id}/renew`. Renewal works before or after expiry.
  - Only `renewed_at`, `expires_at` and the idle clock restart. The device id, token, CSRF proof,
    role, grants, desktop binding and selected projects stay.
  - A device can ask for renewal, even after it expired: `POST /remote-auth/renewal` with its
    paired Origin and CSRF proof. This is the browser's Renew button, the desktop's
    `hotsheet-cli remote renew <binding-id>`, or the remote tab's Renew button. Managers see the
    request as a Renewal Requested row, a Settings badge and a notice.
  - Approval stays with the host, so a device cannot extend its own lifetime.
- **Reminders** fall on days 45, 50, 55 and 60, then every day from 65 to 89, counted from
  `renewed_at`. Day 90 is the expiry itself, where the expired state, with its Renew action,
  replaces the reminder.
  - The host's device list marks a device as Renew Soon, Renewal Requested or Expired.
  - A remote-mode browser, and a desktop tab on a remote server, show a banner naming the browser
    or the server, with Renew and Dismiss. Dismissing a reminder hides it until the next reminder
    day.
  - Reminders are computed from timestamps the client already received: `/remote-auth/me`, or one
    `hotsheet-cli remote session <binding-id>` read when a remote tab opens. A local display timer
    that makes no request re-renders on each reminder day. Nothing polls.
- **Distinct failures.** A session refusal is a 401 with a `code`:
  - `session_expired`: renew it.
  - `session_revoked`: the host revoked it. A revoked session keeps a tombstone digest for one
    lifetime, so it fails as revoked rather than as unknown.
  - `session_invalid`: an unknown credential.

  The browser bridge forwards these codes, and answers 503 `host_unavailable` when the machine
  server does not answer. A restarting host therefore never looks like a lost approval.

- **How each client shows them.** A browser shows a renewal, revocation, pairing or "not
  answering" screen. An open page reaches that screen without a reload by the user. A revocation
  arrives as a `browser_grants` event. An approval that expires while the page is open sends no
  event, so when a live change stream drops, the page re-reads its own `/remote-auth/me` once
  (HS2-HFEZ96). A session that ends before a newly opened project's stream completes its first
  handshake gets no event either: the first failure of each failing streak re-reads it, and
  retries in that streak read nothing more (HS2-F7FARH). A desktop remote tab shows:
  - Renew for an expired approval, which is never retried in a loop;
  - Pair Again for a revoked one;
  - the reconnecting backoff for an unreachable host;
  - the error text for any other failure, still retrying.

  The registry stores expired and revoked as `unauthorized`, so an older client can still read
  it. The live discovery's `failure` carries the distinction.

- **Cookie lifetime.** The browser keeps the session cookies for 400 days, the longest lifetime
  browsers honor. The server decides validity, and `/remote-auth/me` refreshes the cookies while
  the device is in use.

What a rebuild, reboot or server restart keeps:

| Credential                                                         | Lifetime                                           | Regenerated on rebuild, reboot or restart?                                                                                                                                  |
| ------------------------------------------------------------------ | -------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Paired session (browser device, or desktop binding via `session:`) | 30 days idle, 90 days absolute, renewable in place | No. The catalog `${HOTSHEET_HOME}/remote-auth/machine.json` is durable and machine-scoped, so a server started on any primary store keeps every paired device (HS2-YDDPN4). |
| Machine server id (`server-identity.json`)                         | Permanent                                          | No                                                                                                                                                                          |
| Instance secret (`X-Hotsheet-Secret` bearer)                       | One server process                                 | Yes, unless `--secret` is passed. It is used only from loopback, never by an off-box binding.                                                                               |
| mTLS project CA                                                    | 10 years                                           | No (`cert init` refuses to replace it)                                                                                                                                      |
| mTLS server leaf                                                   | 397 days                                           | No; Renew Certificate or `cert renew-host` re-signs it in place (HS2-MSXYJN)                                                                                                |
| mTLS device certificate                                            | 90 days                                            | No; the device asks, the host approves, and the device collects the renewal itself (HS2-MSXYJN)                                                                             |
| Desktop binding (`remotes.json` plus the private secret store)     | Until removed                                      | No                                                                                                                                                                          |

#### Certificate expiry and renewal (HS2-MSXYJN)

mTLS device certificates last 90 days and the host's own certificate 397 days. The maintainer
chose device-pulled renewal, so a renewed certificate reaches the device without setting it up
again.

- **Expiry and reminders.** Each certificate's lifetime is read from its recorded PEM, never
  from a key. A certificate is Renew Soon 45, 40, 35 and 30 days before it expires, then every
  day from 25 days before. For a 90-day device certificate these are the paired session's days
  45, 50, 55, 60 and 65 to 89. The host's certificate uses the same days, counted back from its
  own expiry.
- **Where the host sees them.** App Settings → Devices shows a Certificates section after
  Paired Devices on a host with mTLS material. It lists the Host Certificate first, then each
  device certificate, revoked ones excluded. A row gives the expiry, then the role, and a badge:
  Renew Soon, Renewal Requested, Waiting for Device, Export Needed or Expired. Its menu has
  Renew Certificate, Make Read-Only / Allow Changes, and Revoke, and an Export Needed row also
  has Download Renewal first (HS2-6GZ1XX); the host row has Renew Certificate only. `/remote-auth/owner` carries the rows as `certificates` and
  `host_certificate`. A device's request also counts in the Settings and Devices badges and
  raises a notice, as a session's request does. `hotsheet-cli cert list [--json]` prints the
  same expiry and status.
- **A device asks.** Over its own mTLS connection, `POST /cert-renewal` records a request and
  `GET /cert-renewal` reports the device's own certificate. The verified handshake fingerprint
  is the only identity, and a read-only certificate may ask too. A desktop certificate binding
  asks with `hotsheet-cli remote renew <binding>` or the remote tab's Renew button.
  `remote session <binding>` reports the certificate in the paired session's lifetime shape
  (`renewed_at` is the expiry less 90 days, with no idle clock), so the remote tab's reminder
  banner serves both.
- **The host approves.** Renew Certificate, `hotsheet-cli cert renew <name>` or
  `POST /remote-auth/owner/certificates/{name}/renew` issues a fresh 90-day certificate under
  the same name and role. Approval needs no request and works after expiry. The certificate the
  device uses keeps working. The new key waits in a private file (`devices/<name>.renewal.key`,
  mode 0600). Requests and approvals are kept in `renewals.json`: names, fingerprints and times,
  no secret. Approving again before the device collects replaces the unused certificate, which
  is revoked.
- **The device collects.** `POST /cert-renewal/fetch` answers only to the older certificate the
  approval replaces, with `Cache-Control: no-store`. A desktop binding collects it on its next
  `remote session` read, which also runs when its remote tab opens. The binding checks the new
  pair against its reviewed CA and stores it through the registry's private secret store. The
  binding keeps its origin and identity, and its revision advances with a same-identity review
  entry. The next connection uses the new certificate.
- **A browser collects a `.p12` once (HS2-9RNVS5).** A browser using an OS-installed client
  certificate cannot store PEM itself. `POST /cert-renewal/fetch-p12` answers it with the same
  identity rule as `/fetch` (only the older certificate the approval replaces, by its verified
  handshake fingerprint; `no_renewal` before approval). The answer has the `.p12` export's shape
  (HS2-KQ8NEP): the archive in base64, `<name>-renewal.p12`, and a passphrase the server generates
  for this answer alone, with `Cache-Control: no-store`, `Pragma: no-cache` and `nosniff`. Neither
  is stored or logged.
  - **One-time.** The collection is recorded with the approval (`collected_at` in `renewals.json`,
    a time only, absent in older records) under the TLS lock, so two requests can never both
    receive the key. The key leaves an approval by one path only: a repeat `.p12`, or a `.p12`
    after a desktop binding's PEM fetch or the host's export, is refused with 409
    `already_collected`. A PEM fetch or host export after a `.p12` collection is refused the same
    way. A PEM fetch alone still retries until the first handshake, as above. The host's Renew
    Certificate issues a fresh certificate, revokes the unused one, and allows one more
    collection; a download whose answer is lost is recovered the same way.
  - **What the device sees.** `GET /cert-renewal` carries `collected_at`, and `ready` turns false
    once the `.p12` is collected, so a desktop binding never tries a PEM fetch that would be
    refused. A read-only certificate may collect.
  - **The browser's banner.** A page whose requests reach the server over its own client
    certificate reads `GET /cert-renewal` once when it loads over HTTPS. Any refusal, such as a
    paired session through the browser host, hides the banner; nothing polls. In the certificate's
    reminder days a banner names the certificate and its expiry, with Request Renewal. After a
    request it says the host approves it in App Settings → Devices. After approval it offers
    Download Renewed Certificate…, which opens a dialog that says what downloads, with Cancel
    leading and Download trailing. The page saves the file through a one-off object URL. The
    dialog then shows the passphrase once in a read-only field with Copy Passphrase and Done, and
    says to import the file into the computer's or browser's certificate store and restart the
    browser. The passphrase is shown only there: it never reaches a toast, and the page drops it
    when the dialog closes. A refusal (already downloaded) shows in the dialog and asks the host
    to renew again. Afterwards the banner reads Import the renewed certificate. The dialog shares
    its component (`CertificatePackageDialog`) with Download Renewal….
  - **Where the page comes from.** No Hot Sheet listener serves the web client over the mTLS
    listener today. The browser host serves it over HTTPS without a client certificate (§8.2.2),
    so on that page the banner stays hidden. The route serves any mTLS client, such as `curl
--cert` or a page served from the mTLS origin.
- **Retirement.** The first handshake with the new certificate revokes the older one, drops its
  ACL entry and deletes the waiting key. Until then a lost answer can be fetched again, unless a
  browser collected it as a `.p12`. Revoking a device mid-renewal revokes both certificates.
- **An expired device** cannot authenticate, so it cannot collect its renewal. Its row shows
  Export Needed after approval. The host hands the renewal over as the private pairing bundle
  (`hotsheet-pairing-bundle/v1`, the device certificate, its key and the CA) and copies it to the
  device. The device imports it with `remote review ... --credentials-file <file>` or the
  desktop's Import Pairing Bundle, and its first connection retires the old certificate. A device
  that imports a client identity itself (a phone, Keychain Access, a browser) takes the same export
  as a password-protected `.p12` instead (HS2-KQ8NEP, below). A browser whose certificate still
  works collects its renewal as a one-time `.p12` itself (HS2-9RNVS5, above).
- **Download Renewal (HS2-6GZ1XX)** is the same export from App Settings → Devices, in a browser
  or the desktop app, and `hotsheet-cli cert export <name> --bundle <file>` (or `cert renew <name>
--bundle <file>`) is its headless path. Both run one workflow:
  - **Format (HS2-KQ8NEP).** Download Renewal… opens a dialog with a Format choice: Pairing Bundle
    (.json), the default, for Hot Sheet on the other computer, or Certificate Package (.p12) for an
    iPhone or iPad, Keychain Access or a browser. Cancel leads and Download trails. The bundle
    downloads and the dialog closes. The `.p12` comes from `POST
/remote-auth/owner/certificates/{name}/export-p12`, which answers JSON with the archive in
    base64, its file name (`<name>-renewal.p12`) and a passphrase the host generates for this
    answer alone; the page saves the archive and the dialog then shows the passphrase in a
    read-only field with Copy Passphrase and Done. It is shown only there: it never reaches a
    toast, the page drops it when the dialog closes or Devices is left, and neither the page, the
    bridge nor the server stores or logs it. The headless path is `cert export <name> --p12 <file>`
    (docs/04 §4.6) with a generated or supplied passphrase. A refusal (already downloaded) shows in
    the dialog.
  - **Packaging.** The `.p12` holds the renewed certificate, its key and the project CA, with the
    device name as the key's friendly name, encrypted with `pbeWithSHAAnd3-KeyTripleDES-CBC` and
    authenticated with an HMAC-SHA1 MAC for the widest import support (docs/04 §4.6).
  - **One-time.** The export is recorded with the approval (`exported_at` in `renewals.json`, a
    time only) under the TLS lock, so two requests can never both receive the key. A second export,
    from either path and in either format, is refused (`already_exported`; the CLI says to renew
    again). Renew
    Certificate issues a fresh certificate, revokes the exported, unused one, and allows one more
    export. A download whose answer is lost is recovered the same way.
  - **Afterwards** the row reads Waiting for Device, "Renewal downloaded <time> · import it on the
    device", and the menu no longer offers Download Renewal. `cert list --json` and
    `/remote-auth/owner` carry `renewal_exported_at`. The device's first handshake with the new
    certificate retires the old one and clears the record, as for a collected renewal.
  - **Who may download.** `POST /remote-auth/owner/certificates/{name}/export` (and `/export-p12`)
    answers only the
    trusted host (the machine secret from loopback, which the local bridge and the desktop app
    send) or an administrator session that also holds the local (Host Access) grant, with its
    paired Origin and CSRF proof. Any other administrator gets 403 `host_access_required`: on its
    rows the entry is disabled and the row says to download it on the host or run `cert export`
    there. Rows in other states never offer it, because the device collects those itself.
  - **The answer** is `application/json` with `Content-Disposition: attachment;
filename="<name>-renewal.json"`, `Cache-Control: no-store` and `X-Content-Type-Options:
nosniff`; the `.p12` answer carries the same `Cache-Control`, `Pragma: no-cache` and `nosniff`
    headers. The page saves it through a one-off object URL it revokes at once, and neither the
    page, the bridge nor the server logs, caches or stores it. The desktop app saves the app's own
    downloads into Downloads (its webview otherwise cancels every download).
- **Roles from App Settings.** Make Read-Only and Allow Changes set the role by fingerprint. If
  the store had no ACL yet, every other unrevoked certificate is first listed as read-write, the
  access CA membership gave it, so one change locks no other device out. `cert role` keeps its
  explicit switch to ACL mode.
- **Concurrent writers.** Every change to the material (issue, role, revoke, request, approve,
  collect, retire, host renewal, and initialization) holds an exclusive lock on
  `<tls dir>/.lock`, and each file is replaced atomically, so the CLI and the server never lose
  each other's update. Readers of a certificate with its key take the same lock: the listener
  loads and reloads the host leaf and key together, and `cert export` reads a waiting key with
  its leaf, so neither pairs one renewal's certificate with another's key (HS2-0BK2SB).
- **The host certificate.** Renew Certificate on the Host Certificate row,
  `hotsheet-cli cert renew-host` or `POST /remote-auth/owner/host-certificate/renew` re-signs the
  leaf with the same CA and names. Devices trust the CA, so they keep working. The mTLS listener
  re-reads the leaf when its file changes, from the next handshake, with no restart. A pair that
  fails to load keeps the last good one.

#### Machine-scoped session catalog (HS2-YDDPN4)

A paired device authorizes this machine's server, not one primary store. The server keeps
every pairing, device and revocation in one catalog, `${HOTSHEET_HOME}/remote-auth/machine.json`,
whichever primary store it was started on.

**When the primary store differs.** The desktop host, `hotsheet-mcp`, `hotsheet-cli` setup and
external launch, and the `server:rebuild*` and `prod:rebuild` scripts all start the machine server
on `${HOTSHEET_HOME}/server-bootstrap.hs2`. Its store id is the hash of the canonical path, so it
stays the same across rebuilds and reboots. The primary store differs only when someone runs
`hotsheet-cli serve` or `hotsheet-server` with `-C` naming another store, for example a
checkout's ticket store or a test store. Before HS2-YDDPN4 the catalog was
`remote-auth/<store-id>.json`, so such a server knew none of the devices the bootstrap server had
approved, and answered `session_invalid`.

**Migration.** The first open of the machine catalog merges every per-store catalog in
`remote-auth/`, under the catalog's lock:

- Devices merge by id. When two catalogs disagree about one device, a revocation on either side
  wins. Otherwise the newest renewal wins and keeps the later idle activity of the two. Each such
  conflict is logged and recorded with the merged source in the machine catalog.
- Unexpired pending pairings carry over. Nothing is pruned, so no valid session is dropped.
- Each merged source is recorded with its SHA-256 digest. Reopening never merges an unchanged
  source again; a source an older server rewrote merges again under the same rules.
- A source that cannot be read or parsed is skipped with a warning and retried at the next
  start. A source bound to another server identity is skipped once, with a warning.
- The per-store files stay in place. An older server still reads its own file, but it does not
  know devices paired after the upgrade.

**Several servers at once.** The writer lock is per store, so servers on different primary
stores may run together and share the catalog. Every write takes `machine.json.lock` and applies
its change to the file's latest content, so neither server loses the other's change. Every read
reloads the file when another process replaced it, so a revocation through one server holds in
the other at its next request.

**Waking device-list waiters (HS2-Q5FFWN).** Each server also follows the catalog through the
platform's file-event service, so a long poll on the device list (`/remote-auth/owner/changes`),
or a redeem waiting for approval, wakes as soon as another server changes what the list shows,
without any request reaching this server:

- The server watches the catalog's directory, not recursively, with the shared background watcher.
  Every catalog write renames a temporary file over `machine.json`, so the watch reacts to events
  naming the catalog file and ignores the lock, temporary files, the per-store catalogs and its
  own stream probes.
- The watch reads the catalog once whenever its stream goes live, and re-reads local files at the
  shared watcher's re-check until the stream has proven that it delivers, so a change made before
  the stream was live is not missed. A missing directory is a refused start, which the shared
  watcher retries with its bounded backoff; a removed or recreated directory is registered again.
  Nothing polls on a timer.
- A burst of events is drained and read once.
- A read wakes waiters only when what the device list shows changed: devices, roles, grants,
  revocations, renewals and pending pairings. Another server's idle-activity writes, credential
  rotations, failed proof attempts and pairing rate bookkeeping wake nothing, matching the rule
  for this server's own writes. The request-time reload follows the same rule.
- A device-list answer carries the cursor for exactly the devices and pending pairings it shows:
  the request-time reload runs first, and the cursor and rows are read together. A poll from that
  cursor then waits for the next change rather than waking at once for one the answer already
  showed.

### 8.2.3 Desktop local and remote projects (HS2-BT4KN6)

The trusted desktop `+` menu asks Local project or Remote project. Local keeps
the folder chooser and auto-start. A phone viewing one remote host keeps its
existing one-host project picker. The desktop remote form takes an explicit
scheme, DNS name or IP, and port. Direct HTTP is used only when entered as HTTP;
HTTPS uses the selected host CA and optionally a client certificate/key. Pairing
asks the host owner for one-time approval, then the Node host redeems the challenge
and saves the session, Origin, CSRF proof and optional TLS material in the
machine-secret store through the same headless registry workflow. The browser
receives only a temporary pairing handle and public server/project metadata.

The machine registry remembers selected `(binding_id, checkout_id)` pairs.
Each tab uses a composite browser id, so equal checkout ids on two servers
remain separate. The trusted bridge translates that id to the reviewed server's
native checkout, applies only that server's private session to REST and change
WebSocket requests, and rechecks the local binding revision before dispatch.
The picker shows server labels and schemes. A remote project tab reads
`<remote host name> · <project name>` (HS2-HGG426): `/remote-identity` adds the
peer machine's optional short `host_name` (the hostname with `.local` removed),
and a live discovery passes it on as `RemoteDiscovery.host_name`. It is display
metadata only: it never enters `remotes.json` or `server-identity.json` and is not
part of trust. When the peer predates the field or does not report a name, the tab
falls back to the binding origin's host (the DNS name or IP the user entered),
never to the label this device gave itself while pairing. Tabs also show
connection failures. Editing a binding requires fresh host approval and explicit registry review;
removing one disables its selected projects and closes that host's active desktop
streams without disturbing another server. A failed discovery has a deliberate
retry path. Remote ticket data is in this scope.

**Remote terminals (HS2-PPHJMZ, HS2-JJKVJJ).** A remote tab's terminals are that
server's PTYs. The bridge rechecks the binding, then upgrades
`/terminals/{id}/attach` on the reviewed server with the same private session,
Origin, CSRF proof and TLS material it uses for the change WebSocket; removing or
changing the binding closes the tab's terminal streams. The remote server applies
its own rules: listing needs any approved session, while creating, writing to,
renaming, killing or attaching a terminal needs a **read-write** session with its
paired Origin and CSRF proof. A read-only approval therefore shows terminals but
cannot open them, and no new grant is added: a terminal is a shell on the remote
host, so the host owner decides by approving read-write access. Revocation ends a
live attach within the server's one-second recheck and releases that viewer's size
claim, so the PTY size recomputes for the viewers that remain (HS2-3EDFG2). A viewer that
reconnected under the same viewer id before the old attach ended keeps its claim (HS2-CCNRVW). The bridge launches a
terminal in the remote checkout's root, never at the composite browser id, and
gives each tab only the terminals launched in its checkout (the most specific open
checkout on that server), so tabs on one server and equal checkout ids on two
servers stay separate. See [06](06-clients.md) §6.2.

**Read-only access in the drawer (HS2-NHB2XF).** `GET /remotes/{id}/session` passes the
peer's `/remote-auth/me` device record through, including this computer's public `role`.
The desktop reads it once when a server's first tab opens, as it does for the approval
lifetime. With a read-only role, the remote tab's drawer disables Terminal, AI shell and
AI Chat with the reason as their tooltip. In place of terminal viewports it shows a
Read-Only Access notice, so an existing terminal keeps its tab but is never attached
only to be refused. An expired, revoked or no longer accepted approval shows a No Access
notice with the failure's sentence. A drawer item that fails to start on a remote tab
re-reads that server's session once, so a later downgrade or revocation is picked up from
that event, without polling. The server stays the authority: an unknown role (an older
peer, a certificate binding or an unreachable host) leaves the actions enabled.

**Following role changes live (HS2-X8E1M2).** The remote server pushes its anonymous
`browser_grants` change event (HS2-A3TDNH) to every subscriber when any session's role,
renewal or validity changes, and a remote tab's change stream passes it through the bridge
unchanged. On that event, on each resync after the first (which may have missed one), and
on the first failure of each failing streak, including a stream that never completed its
first handshake (HS2-F7FARH), the desktop re-reads that server's
`GET /remotes/{id}/session`. Reads coalesce per server: every tab on one server and a burst
of events share one read, and one more follows a change during a read. Nothing reads on a
timer. So an upgrade attaches existing terminals and re-enables the drawer while the tab
stays open, and a downgrade locks it before anything is refused. While the drawer shows a
Read-Only or No Access notice, its terminal tabs keep their close button in place but
unavailable, with the notice's reason as its tooltip and description (Kerf
`closeDisabledReason`, KF-M6YVD5, HS2-JQASYR), so a role change never resizes the tab; Delete
and Backspace do not close it. Every command in a terminal tab's context menu (Rename, the
Close commands, takeover and feedback) is disabled with the same reason, and closing tabs from
an AI chat tab closes only chats.

**Remote AI prompts (HS2-HSFVHC).** A question or permission prompt raised by an AI
session in a remote tab's terminal is answered through that tab's project API on the
hosting server, so the waiting hook there receives it exactly as it would from a local
tab. The bridge relabels the host's pending permission requests with the open tab that
owns their checkout, so a request appears only in its own project. A real-server parity
suite runs every prompt step for a local and a remote tab of the same server
(`clients/web/src/remote-project-parity.test.ts`).

## 8.3 Mobile (iOS) configuration & connection

The ticket asks how mobile devices connect to one or more servers. Directions:

- **Transport:** the shipped mTLS model (§94/§97/§112). The phone holds a
  per-device client cert; it presents it natively on the TLS handshake (browser/
  WKWebView) or via the app. For the **native SwiftUI** client, the cert lives in
  the iOS keychain and the app makes mTLS calls directly (no WebView cert-handling
  problem that the Tauri desktop has).
- **Pairing (HS2-KQ8NEP, maintainer choice 2026-12-21):** App Settings → Devices → Add Device,
  or `cert enroll <name> --role read-only|read-write --ttl 10m [--host <name-or-IP>]`, opens a separate
  server-only HTTPS listener on an ephemeral port using the existing host leaf. Choose a reachable concrete
  SAN from that leaf (configure the LAN IP or name at `cert init --host` for a new CA). The QR contains an
  unpredictable one-time URL and the CA SHA-256 fingerprint in its fragment. The manager sees the independent
  generated `.p12` passphrase once, to type privately on the phone after it downloads. Establish trust in
  the host CA through a trusted separate channel before opening the HTTPS link. A URL fragment cannot itself
  establish browser trust. The main mTLS listener stays unchanged.
  - The temporary listener accepts only the matching GET, with no main API routes or client certificate required.
    Wrong paths, methods, expired links and repeats cannot issue another certificate. The listener closes at
    redemption, cancellation, host shutdown or the monotonic deadline (1–600 seconds). It bounds open connections,
    handshakes and response drain. A cancelled or expired unused enrollment leaves no new certificate.
  - The redemption packages the signed leaf, private key and CA in memory and records the explicit device role
    under the existing TLS material lock before any package is returned. Existing legacy device grants are
    preserved when first creating the ACL. If the connection drops after redemption, the link cannot be reused.
    The host can revoke or renew the recorded certificate with the existing workflows.
  - The start and cancellation routes require the trusted host or an administrator with Host Access. The
    owner device list's cursor-backed enrollment status contains identifiers, times and phase only. The running
    host retains the eight most recent terminal statuses in memory so delayed list reads can identify an earlier
    enrollment by its exact id. A restart discards this history. The link and
    passphrase are returned only to the starting manager with no-store. Cancellation is available through
    `cert cancel-enrollment <id>`. The host dialog retains the passphrase after redemption until Done, so the
    device can import the file. The physical-device import and trust prompts remain manual validation (HS2-TBEP3N).
- **Multiple servers:** the phone's remote registry (§8.2) holds several servers;
  each is added by its own pairing. A project picker spans all paired servers.
- **What mobile does:** view/triage tickets, search, answer permission prompts,
  watch busy/progress. Driving AI tools and hosting terminals stay desktop/server
  side ([06](06-clients.md) §6.4).

> **Open decisions.**
>
> - **O4 — local stores on a phone.** Since clients don't embed the core and iOS
>   can't run an independent background server (§9.1e, §6.4), **iOS is a remote
>   client** — it does not host a local store. (A phone-local store would require an
>   on-device server iOS won't allow.) Recommend **remote-only on iOS**; revisit
>   only if Apple's background-execution story changes. Android, which _can_ run a
>   background service, could host a local server later — a separate question.
> - **O5 — push notifications: deferred past v1** (resolved 2026-08-19). A
>   backgrounded-iPhone push (permission waiting / worker finished) needs APNs — new
>   infrastructure (a push relay). In-app + on-sync notifications first; **design the
>   event bus so a push relay can attach later** without rework.
> - **O6 — remote terminals over `wss://`: shipped for the desktop bridge**
>   (originally deferred past v1 on 2026-08-19; reversed by the maintainer's UX
>   review, HS2-PPHJMZ). Remote ticket data landed first. A desktop remote tab now
>   attaches to its server's PTYs through the paired session (§8.2.3); a phone
>   still drives no terminals of its own (§6.4).

## 8.4 Security posture

- Loopback stays plaintext + shared secret (Tier 0).
- An off-box bind defaults to mTLS with per-device certificates and live
  revocation. An operator may explicitly choose direct HTTP or server-only
  HTTPS with paired-device sessions. The powerful local bearer is refused for
  every accepted off-box peer, even when a forwarded header claims loopback.
  HTTP exposes session cookies to observers of that transport; HTTPS and mTLS
  protect them in transit. A device certificate may travel as a password-protected `.p12`
  (HS2-KQ8NEP): the host generates a 120-bit passphrase or requires a chosen one of at least 12
  characters, answers or prints a generated one once and stores it nowhere, and the file is written
  owner-only and never over another file. The legacy PKCS#12 algorithms it uses for import
  compatibility make the passphrase, not the cipher, the protection, so the file and its passphrase
  travel separately. The short-lived QR enrollment listener in §8.3 preserves this separation and the main mTLS policy.

## 8.5 Git-native distributed claim/lease (no central coordinator)

> **Decision (maintainer, 2026-08-19):** make claim/lease work over **git itself**,
> so multiple machines coordinate with no central coordinator. Build: HS2-11;
> de-risking spike: **HS2-63**.

Two regimes, kept distinct:

- **Single shared server** (the common local/team case — everyone talks to one Hot
  Sheet server): the **server is the arbiter**. Claims live in the index + ticket
  frontmatter and are atomic in-process ([05](05-ai-tool-plugins.md) §5.7). No git
  coordination is involved.
- **Multiple independent machines over a shared git remote, no single server:**
  coordination happens **through git**, via the mechanism below.

### 8.5.1 The mechanism — a claim marker + atomic-push compare-and-swap

> **Validated (HS2-63 spike, 2026-08-19)** — see §8.5.3 for the proof and the
> remote-support finding.

- **One claim marker per ticket** under a **reserved ref namespace** —
  `refs/hotsheet/claims/<ulid>`. To claim, a worker **pushes to create that ref**.
  The remote serializes pushes, so the **first push wins and the second is rejected**
  (the ref exists / not a fast-forward). That rejection _is_ a distributed
  **compare-and-swap**: the git remote is the arbiter, and no Hot Sheet coordinator
  process exists.
- **Metadata in the marker's payload, not its name.** The ref points at a tiny
  object (an orphan commit / annotated-tag object) whose message carries
  `{ worker, expires_at }`. The name stays stable and CAS-able; encoding
  worker/timestamp in the _name_ (an early sketch) would break that.
- **Renew** = fast-forward the marker with `--force-with-lease` (itself a CAS: it
  only succeeds if the marker is still what you last saw, so two workers can't both
  renew/steal).
- **Reclaim a dead worker** = once `expires_at` has passed, steal via
  `--force-with-lease=<ref>:<seen-oid>` after the expiry check — so of two
  simultaneous stealers, **exactly one wins** (the other's lease is stale).
- **Enumerate** = `git ls-remote origin 'refs/hotsheet/claims/*'` lists live claims
  without fetching objects.
- **Release and cleanup** = delete the marker with
  `--force-with-lease=<ref>:<seen-oid>`, so a release or the periodic sweep of
  expired markers removes only the marker it observed. A marker another worker
  re-took after that observation survives (HS2-0CSJ0Q). Custom refs live **outside
  `main`'s history, the working tree, AND normal git surfaces** (`git tag`/`branch`
  and GitHub's UI don't show `refs/hotsheet/*`), so they never clutter anything.

This makes multi-machine claiming **fully decentralized** — any worker on any box
self-claims against the shared remote — which is why **no central coordinator is
needed** (§8.2 O3).

### 8.5.2 Properties

- **Online by nature.** Claiming requires reaching the remote (a push round-trip).
  Fine for multi-machine; the single-server local case never pays this cost. (Claim
  refs aren't fetched by the default refspec, so the protocol explicitly
  `ls-remote`s / fetches the `refs/hotsheet/claims/*` namespace.)
- **True mutual exclusion.** Unlike a file-based claim (both workers could commit
  locally and only discover the clash on sync), push-CAS rejects the second claimant
  _at claim time_ — so two paid AI workers never both start the same ticket.
- **Same trust boundary as editing.** Anyone with push access can claim; that's the
  same access that edits tickets.

### 8.5.3 Spike results (HS2-63, 2026-08-19)

Empirically validated, so this is no longer a bet:

- **Mechanism (generic remote, bare-repo proof):** custom-ref CAS ✅ (2nd claimant
  rejected "fetch first"), tag CAS ✅ ("already exists"), `--force-with-lease` renew
  ✅, **two-stealer race → exactly one wins** ✅ (the stale stealer rejected "stale
  info"), enumerate + sweep ✅.
- **GitHub support (live test against a real repo):** GitHub **accepts custom ref
  namespaces** — `refs/hotsheet/claims/*` pushed, listed, and deleted cleanly. This
  contradicts the older "GitHub only allows heads/tags" lore; current behavior
  accepts them. Tags also work.
- **Decision: custom ref (`refs/hotsheet/claims/<ulid>`) is the primary marker**
  (invisible to normal git + the GitHub UI, bulk-prunable), with **reserved-prefix
  tags as a documented fallback** for any remote that rejects custom refs. The
  CAS/lease semantics are identical either way — a git server-side guarantee.
- **Exact claims use the same markers (HS2-WJF0D8).** A ticket store bound to a
  `git_ref` claim backend takes every exact claim, renewal and release through
  `refs/hotsheet/claims/<ulid>` before writing the frontmatter
  ([36](36-resource-claims.md) §36.14), so this loop and exact claims exclude each other.
- **Not stress-tested:** a truly concurrent push race _against GitHub specifically_
  (vs. the local proof) — it's a git protocol guarantee, but worth a load test if we
  ever see contention anomalies.

## 8.6 Cross-references

- Client tabs/registry: [06-clients.md](06-clients.md)
- Claim/lease execution primitive (single-server regime): [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.7
- Git-native multi-machine claim/lease: §8.5
- **Automatic sync engine** (hands-off team sharing): [02-ticket-storage.md](02-ticket-storage.md) §2.12
- **Human assignment / in-the-loop** across a team/distributed setting:
  [10-assignment-and-collaboration.md](10-assignment-and-collaboration.md)
- **Remote testing** of built apps from phones and cloud build VMs (streaming tools,
  region/RTT guidance, launch-link integration): [22-remote-testing.md](22-remote-testing.md)
