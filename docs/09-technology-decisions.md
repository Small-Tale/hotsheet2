# 09. Technology Decisions (ADR log)

Consolidated core technology decisions for Hot Sheet 2, each with rationale,
alternatives, and status. This is the doc to read to understand _why_ the stack is
what it is.

> Status legend: **Decided** · **Proposed** (recommendation, wants maintainer
> confirmation) · **Open**.

---

## 9.1 Default provider storage: git repos, file-per-ticket — **Decided**

**Decision.** The default `git` provider stores tickets as
Markdown-with-YAML-frontmatter files in git repositories; git is authoritative for
that provider. One file per ticket; a project references one or more stores with
their own visibility and sync policy. This is not required for external authoritative
providers; see the superseding provider-level decision in §9.15.

**Why.** Inspectable, diffable, selectively shareable with real (GitHub) ACLs,
versioned with the project, distribution-native, and it deletes an entire class of
HS1 fragility (the embedded-Postgres cluster needed a `template1` pin, tiered
snapshots, backups, a repair subsystem, and cluster eviction just to stay alive).

**Alternatives.** Keep PGLite (rejected — the fragility the rewrite exists to
remove); a single SQLite file as source of truth (rejected — not diffable/mergeable
per-ticket, not selectively shareable, reintroduces an opaque blob); a bespoke
binary format (rejected — not inspectable). Detail: [02](02-ticket-storage.md).

---

## 9.1a Automatic conflict resolution: **semantic merge driver** — **Decided** (maintainer, 2026-08-19)

**Decision.** Conflict resolution is a first-class goal: it must be _almost
entirely automatic_. A per-store git **merge driver** (`hotsheet merge-driver`,
registered via `.gitattributes` on `tickets/**/*.md`) performs a **format-aware
3-way merge** instead of git's line merge — frontmatter merged field-by-field
(last-writer-wins by `updated_at`; sets unioned), notes unioned by their
timestamp-ordered UUID, and only same-paragraph body edits able to surface a
human-visible conflict. File-per-ticket + the claim/lease single-writer rule remove
most conflicts before the driver even runs.

**Why.** A git-backed ticket store that spills `<<<<<<<` markers onto users would
be a failed design. The maintainer made "almost entirely automatic" an explicit
requirement. Timestamp-ordered UUIDs on notes (§9.4) exist specifically to make
note merges a clean union. Detail: [02](02-ticket-storage.md) §2.7.

## 9.1b Automatic repo syncing: **background sync engine** — **Decided** (maintainer, 2026-08-19)

**Decision.** For every `git-remote` store, Hot Sheet **aggressively** fetches,
auto-integrates (rebase/merge via the §9.1a driver), auto-commits local edits, and
auto-pushes — offline-tolerant, backing off on failure. Users _can_ run git by hand
but should almost never need to. Detail: [02](02-ticket-storage.md) §2.12; build:
HS2-19.

**Why.** Maintainer requirement. Paired with automatic conflict resolution (§9.1a),
it makes a shared git ticket store feel like a live database without the user
managing git.

## 9.1c Shared vs. local data: **on-disk gitignored overlay, index is a cache** — **Decided** (maintainer, 2026-08-19)

**Decision.** Ticket data is tiered: **shared** fields committed in the ticket file;
**per-user/per-machine** data (read tracking, feedback drafts, UI state, device
prefs) stored **on disk in gitignored overlay files** in the store, never
committed; and **local-only stores** for wholly-private tickets. The SQLite index
caches both but is **never the sole home** of any durable data — it must always
rebuild from disk. Detail: [02](02-ticket-storage.md) §2.11; build: HS2-21.

**Why.** Answers the maintainer's question directly and upholds the "everything
reconstructs from disk" principle — local data only in a disposable DB would be lost
on reindex.

## 9.1d Human assignment: **separate from machine claim/lease** — **Decided** (maintainer, 2026-08-19)

**Decision.** Human assignment (`assignees` + `review_requests` with a
`work`/`feedback`/`review`/`fyi` kind) is a **distinct, durable, shared** concept
from the ephemeral machine `claim/lease`. Identity = **git email** + a **committed
`people.json`** roster; **one "People…" control** in the UI; review requests are
**soft** (attention only — `blocked_by` handles hard ordering); attention delivered
in-app + live push + on-sync. Detail:
[10-assignment-and-collaboration.md](10-assignment-and-collaboration.md); build:
HS2-20. Two small follow-ups remain (§10.5: off-server notification transport;
GitHub-collaborators as a roster seed).

**Why.** Teams need to direct specific people to do work or give feedback; that is
not what claim/lease (worker coordination) models, and conflating them is the trap.

## 9.1e Server is always a separate process; clients never embed the core — **Decided** (maintainer, 2026-08-19)

**Decision.** `hotsheet-server` runs **independently of any client in every case,
local included.** No client embeds `hotsheet-core`. A client that finds no server
**auto-starts one, detached**, and connects; the server **outlives the client**
(closing the app leaves it running). One local server instance per machine serves
all local projects. Locally it uses loopback + shared secret; **mTLS is optional
even locally** where it adds security (a shared multi-user machine). Detail:
[04](04-core-server-cli.md) §4.3.1, [06](06-clients.md) §6.2; build: **HS2-59**.

**Why.** Makes the client/service split absolute and delivers what the maintainer
wants operationally: in-flight AI work, terminals, and the watcher keep running
when the GUI is closed; any client can attach to the already-running server; the
system has exactly one authority. It reverses HS1's Tauri-owns-a-Node-sidecar model
(server died with the app). The trade — a client must be able to _spawn and
supervise_ a detached process (double-fork / `setsid` / a launchd/systemd user
service) — is well-trodden and worth it. **Consequence:** the earlier
embedded-core / `uniffi` client plan is retired, which also reshapes the language
rationale (§9.2) and the client design (§9.5).

## 9.2 Implementation language: **Rust core** — **Decided** (maintainer, 2026-08-19)

**Decision (confirmed).** A **Rust core library** (`hotsheet-core`) with thin Rust
binaries for the server (`axum`/`tokio`) and CLI (`clap`). The core is used by those
**two binaries only**; clients do **not** embed it (§9.1e) — so no `uniffi`/JNI
bindings are needed.

> **Rationale update (2026-08-19).** Earlier drafts made "one core embedded in
> every native client via `uniffi`" the _decisive_ Rust-over-Go argument. The
> maintainer's server-always-separate decision (§9.1e) **retires that argument** —
> clients are pure API consumers now. Rust nonetheless stands, on the reasons
> below, and the maintainer has re-confirmed it. This entry is kept honest about
> the shift rather than pretending the original reason still holds.

**Why Rust still wins for the server + CLI:**

- **The Tauri shell is Rust regardless.** It launches/supervises the local server
  and holds the mTLS proxy (HS1 already scaffolded this in Rust). One systems
  language across server, CLI, and the desktop shell.
- **Best-in-class libraries for exactly this surface:** `rusqlite` (index),
  `notify` (watching), `portable-pty` (terminals), `tokio`/`axum` (server),
  `rustls`/`reqwest`/`tokio-tungstenite` (the mTLS remote path HS1 already proved
  in Rust).
  The workspace carries two `notify` versions: 8.2 for macOS waiters, which register
  every path before one event-stream start, and 6 everywhere else (HS2-N1QDZW,
  [file-watcher-start-cost-2026-11-12.md](file-watcher-start-cost-2026-11-12.md));
  moving to one version is HS2-7JKZET.
- **Correctness + performance** for a long-lived service hosting file-watch,
  indexing, process supervision, and terminals.
- **CLI ↔ server share one tested engine** — the direct-to-disk CLI and the server
  can't drift because they call the same functions.

**The cost, stated honestly.** Rust iterates slower than Go, and this app has a
_lot_ of small glue features (the HS1 long tail); Go's simplicity would genuinely
help there. With the client-embedding argument gone, **Go is now a closer call than
before** — a Go server + CLI would be perfectly viable, and clients (already
API-only) wouldn't care. The maintainer nonetheless **re-confirmed Rust**
(2026-08-19), on the server-surface library ecosystem + Tauri-shell-is-Rust
reasons above. Go remains the documented fallback of record.

---

## 9.3 Index: **SQLite + FTS5** — **Proposed**

**Decision.** A machine-local, disposable SQLite database (WAL mode) with FTS5 for
full-text search; both structured queries and text search in one store; rebuilt
from git on demand.

**Why.** Embedded, transactional, one store for both query shapes, great Rust
bindings, cheap cold start with incremental (git-diff-driven) reindex.

**Alternatives.** Tantivy/Bleve (search only — keep as a later add-on if FTS5
relevance disappoints, layered over SQLite); in-memory only (slow cold start, no
paging); DuckDB (analytics overkill); re-embed Postgres (reintroduces the fragility
we're removing). Detail: [03](03-indexing-and-query.md) §3.7.

---

## 9.4 Ticket IDs: **ULID + derived all-caps slug** — **Decided** (maintainer, 2026-08-19)

**Decision.** 128-bit ULIDs as the real key (no central sequence, mintable
offline, k-sortable for a free chronological default) + a short deterministic
**ALL-CAPS** display slug (`HS-7F3K9Q`). Note ids are ULIDs too, for automatic
merge (§9.1a).

**Why.** The ticket explicitly wants "uuid/random based instead of linearly
increasing." ULID beats plain UUIDv4 by being time-sortable (good default order,
even sharding) while staying coordination-free. The slug keeps a human handle.

**Cost.** We lose HS1's friendly monotonic `HS-1234`. Migration uses it transiently
to derive a stable HS2 ULID and remap references, but does not retain an HS1 identity
field. Detail: [02](02-ticket-storage.md) §2.4.

---

## 9.5 Clients: **Tauri + native SwiftUI, all pure API consumers** — **Decided** (maintainer, 2026-08-19)

**Decision.** Every client is a pure API consumer (HTTP/WS/MCP) — **none embeds the
core** (§9.1e). Tauri desktop (Rust shell that _launches/supervises_ the local
server + holds the mTLS proxy for remote) + native SwiftUI (macOS/iOS, HTTP/WS,
remote-first on iOS). Android later, same API. No `uniffi`/JNI bindings.

**Sequencing (confirmed, revised 2026-08-26):**

1. **Browser web UX** to feature floor first for the fastest iteration. Its
   `/ux-demo` route uses real production components with deterministic mock adapters.
2. **Tauri host** for that web client, adding desktop server lifecycle and proxy work.
3. **Native SwiftUI macOS**, following the same conceptual component structure.
4. **Native SwiftUI iOS** (remote-first — no local server on iOS).
5. **Android (Kotlin/Compose).**

Detail: [06](06-clients.md).

**Sub-decision (cross-client component architecture)** (maintainer, 2026-08-26).
The web and macOS SwiftUI clients use closely corresponding feature-component
boundaries, responsibilities, state inputs, and semantic actions. They do not mirror
rendering primitives: Kerf/Web Awesome and SwiftUI each use their platform's idioms.
The maintained inventory and `/ux-demo` contract are in
[ux-components.md](ux-components.md).

**Sub-decision (client UI framework) — Kerf (`kerfjs`)** (maintainer, 2026-08-22 —
**revises** the 2026-08-19 Solid pick). The Tauri web UI uses **Kerf**, the
maintainer's own fine-grained-signals + JSX framework (~12 KB, no virtual DOM, no
compiler; DOM morphing applies the smallest mutation that makes the live tree
match). It ships exactly the primitives this client needs: `signal` / `array-signal`
(keyed list reactivity for live, WS-driven ticket updates — the same fine-grained
class as Solid), `ref` / `scope` (imperative mount + lifecycle cleanup, e.g. an
xterm terminal), and **tree-shakable list virtualization** (kerf 4.2) for large
ticket lists; a small tree-shakable **router** is a planned kerf addition. _Rationale
for the reversal:_ kerf is now a **mature, published, well-tested** framework (v4.x),
not the hand-rolled runtime the earlier note worried about — so the maintenance-tax
argument that motivated Solid no longer holds. Using kerf also keeps the entire
self-hosting loop (including the AI agents that build HS2) in tooling the maintainer
owns and has already taught them — kerf ships an AI skill + `llms.txt`. Standing
caveat: single-maintainer bus factor, mitigated here because it's dogfooded by that
same maintainer. Client-local and revisitable.

**Sub-decision (component library) — Web Awesome Core** (validated 2026-08-25).
Use its standards-based custom elements for accessible UI primitives while Kerf
remains the application framework. Pin and self-host npm assets in Tauri, import only
used components, and style primarily through Web Awesome tokens/parts. A real-browser
spike (`spikes/kerf-webawesome/`) validates morph identity/focus/value preservation,
standard host `input`/`change` events (there are no `wa-input`/`wa-change` aliases in
3.11), delegated `wa-show`/`wa-hide` lifecycle events, theme switching, keyboard
dismissal, and an offline production bundle. Pro-only components remain optional and
require a separate license decision if adopted.

**Sub-decision (iconography) — Lucide only** (maintainer, 2026-08-26).
Use official Lucide icons as the shared symbolic vocabulary across clients. Emoji,
Unicode geometric shapes/dingbats, and other font characters must not serve as
decorative icons. Feature components consume a shared platform icon renderer rather
than embedding copied SVG paths. Decorative icons are accessibility-hidden when text
already communicates the state; icon-only controls are explicitly named. When more
than one Lucide metaphor is a genuinely good fit, the maintainer chooses the standard.

---

## 9.6 Transport & API: **JSON REST + WebSocket + MCP** — **Decided**

**Decision.** The server speaks data, not markup: JSON REST for CRUD/query, a
WebSocket bus for live push (+ long-poll fallback), MCP for AI tools. No
server-rendered HTML (the client/service split).

**Why.** Makes clients interchangeable and the service independent — the chartered
goal. Carries over HS1's WS-sync + long-poll + MCP-proxy patterns onto the new
core. Detail: [04](04-core-server-cli.md) §4.3.

---

## 9.7 AI-tool integration: **plugin-only, host-carries-machinery** — **Decided (design)**

**Decision.** One plugin interface; no first-class tool (Claude included); a
declarative half (client-safe data) + a behavioral half (host-side); shared
machinery in the host; absence-of-capability as the only feature test; a lint that
forbids tool-id branches outside a plugin.

**Why.** This is HS1's own end-state (docs/132), reached only after an eight-phase
epic unwinding scattered `if (tool === …)` branches. HS2 starts there. Detail:
[05](05-ai-tool-plugins.md).

---

## 9.8 Remote security: **tiered, mTLS off-box** — **Decided (carry over)**

**Decision.** Loopback = plaintext + shared secret; any off-box bind = mTLS +
per-device certs + ACLs or refuse to start. Per-project CA, `.p12`/QR enrollment,
revocation. Carried over unchanged from HS1's shipped design. Detail:
[08](08-distributed-and-remote.md) §8.4.

---

## 9.9 Migration: **two-step export(Node)/import(core)** — **Proposed**

**Decision.** A bundled Node exporter reads the PGLite cluster read-only → portable
JSON; `hotsheet migrate` imports JSON → git stores. Idempotent, UI-prompted,
non-destructive. Detail: [07](07-migration.md).

---

## 9.10 Testing & docs conventions — **Decided**

- **Double coverage** (unit + E2E), transition-matrix tests for stateful modules,
  merged coverage — carried over from the project's testing philosophy (see
  `CLAUDE.md`). The test-runner specifics get filled in once the language is
  confirmed and the first code lands (a follow-up ticket).
- **Requirements docs are the source of truth**, kept in sync with code in the same
  change; an AI-readable codebase-map + requirements-summary maintained (this
  `docs/` folder is that home). See [README.md](README.md).

---

## 9.12 Async model: **sync core, async at the edges** — **Decided** (maintainer, 2026-08-19)

**Decision.** The domain crates (`hotsheet-model`, `hotsheet-ticketing`) are
**synchronous**; the server wraps them in one thin **async facade** that centralizes
`spawn_blocking`. SQLite runs in **WAL mode with a read pool + a single serialized
writer** (matching the one-index-writer rule, §9.1/[03](03-indexing-and-query.md) §3.8).
Async lives only at inherent edges: the axum server, the watcher bridge, terminal
streams, and git-remote via `tokio::process`.

**Why.** rusqlite and local `gix` are synchronous; making the core async would only
hide `spawn_blocking` inside it while taxing pure logic with async coloring, for no
real concurrency win. Detail: [12](12-code-organization-and-testing.md) §12.3.

## 9.13 Git access: **gix local, git CLI network** — **Decided** (maintainer, 2026-08-19)

**Decision.** Two backends behind a `GitLocal`/`GitRemote` split: **`gix`** (pure
Rust) for local ops (commit-on-write, `diff old..new HEAD`, history); **shell out to
the `git` binary** for network + the claim compare-and-swap (fetch/push/`--force-with-lease`/`ls-remote`).
Per-op fallback to the CLI for any local op thin in gix.

**Why.** The git CLI uses the user's real config/credential-helper/SSH automatically
(essential for GitHub push — exactly what the HS2-63 spike proved), while gix avoids
subprocess overhead on hot local paths without a native C dependency. Detail:
[12](12-code-organization-and-testing.md) §12.4.

**Amended (maintainer, 2026-11-26, HS2-BZD7Q4).** The `GitLocal`/`GitRemote` split and
the `gix` local backend were not built. Every operation uses the `git` CLI through one
error-preserving runner in `hotsheet-ticketing/src/git.rs`; see
[12](12-code-organization-and-testing.md) §12.4.

## 9.14 Terminal process topology: **separable crate, split deferred** — **Decided** (maintainer, 2026-08-19)

**Decision.** Terminals are their own crate (`hotsheet-terminals`) so a full process
split is cheap later, but v1 starts with **one ticket+terminal server + the detached
PTY broker**: PTYs survive a server restart; a restart only briefly drops terminal
WebSockets. A fully separate durable terminal _server_ is revisited when survivability
needs are concrete.

**Why.** The detached broker already delivers PTY survival; a separate terminal
_process_ adds a third thing to launch/secure/discover before it's clearly needed.
The crate boundary keeps that split a later, cheap change. Detail:
[12](12-code-organization-and-testing.md) §12.5.

## 9.15 Ticketing: **pluggable authoritative providers; no mirroring** — **Decided** (maintainer, 2026-08-26)

**Decision.** Every Hot Sheet surface uses a normalized `TicketProvider` contract.
The existing Markdown/git engine is the default and fullest-featured provider, not a
required parallel store. GitHub Issues, Jira, GitLab, and future trackers are accessed
directly and remain authoritative. One code project may connect multiple provider
instances. Cross-provider copy/move is explicit and idempotent; Hot Sheet does not
continuously mirror tickets between providers.

**Why.** Requiring a second tracker is adoption friction for established teams. More
importantly, multiple collaborators asynchronously mirroring the same remote records
through git creates duplicate imports, ordering races, replayed comments, partial
failure, and split-brain ownership. External ids can assist deduplication but cannot
make that distributed mirror simple or reliable. Direct access removes the duplicate
authority; capability negotiation honestly handles tracker differences. Detail:
[16](16-external-sync-interface.md).

---

## 9.16 Notifier delivery libraries: **`lettre` + `pulldown-cmark`, existing `ureq`** — **Decided** (HS2-R5HTZN, 2026-10-29)

The `email` notifier needs SMTP with STARTTLS, implicit TLS, authentication, multipart
alternative bodies and attachments. `lettre` 0.11 provides these through its blocking
`SmtpTransport` with rustls and `webpki-roots`, without OpenSSL or native-tls. The original
choice used `ring` to match the workspace. HS2-C51KNF switched SMTP to `aws-lc-rs` along
with the outgoing TLS stack (§9.17). Hand-rolling SMTP and MIME would be a larger,
riskier surface. Channels without Markdown need an HTML or plain-text rendering of the
CommonMark body; `pulldown-cmark` (default features off, `html` on) is the small,
widely used parser for that, and the renderer turns raw HTML events into text so ticket
content cannot inject markup. HTTP notifiers (ntfy, later webhooks) reuse the existing
`ureq` dependency. Each transport sits behind an injectable trait so tests never open a
socket, speak aloud, or send mail. Detail: [32](32-notifier-plugins.md).

## 9.17 Outbound HTTP: **`ureq` 3 through one `hotsheet-http` baseline** — **Decided** (HS2-9ABVDW, 2026-11-27)

Every outbound HTTP request is blocking `ureq` 3 (3.5.2, released 2026-11-12). Agents are
made by the `hotsheet-http` crate (`config()` then `build()`), never from `ureq`'s own
defaults, so the behaviour the workspace had on `ureq` 2 is set in one place and pinned by
`crates/hotsheet-http/tests/baseline.rs`: proxy environment variables are never read, at
most four redirects are followed (each drops `Authorization` and `Cookie`), connecting is
bounded by 30 seconds, and TLS uses Mozilla's roots with verification on. Every outgoing
TLS connection (the shared agent, the Ably WebSocket, and lettre's SMTP) uses the aws-lc-rs
provider from `hotsheet_http::crypto_provider()`, which offers the hybrid post-quantum
X25519MLKEM768 key exchange first and falls back to X25519. rustls deprecates ring's provider
for lacking it (HS2-C51KNF). `hotsheet_http::failure_kind` sorts a failure into the kinds callers branch on (a
connection or TLS handshake that failed, a name that did not resolve, an unusable URL, too
many redirects, an HTTP status, a broken connection). `ureq` 3 was chosen over staying on
`ureq` 2 because `Agent::shutdown` closes a response being read from another thread, which
an abandoned claim wait needs (HS2-VDF7VS, HS2-4XC2Y3). On Windows a socket shutdown does not
wake a read that is already blocked, so `hotsheet_http::build_interruptible` adds an
`Interrupter` whose agent waits for input in 250 ms slices between TCP and TLS and stops at
the next slice once interrupted, with no network traffic (HS2-PA6DKE, HS2-SMPYAD).

## 9.18 Plugin author signatures: **Ed25519 via the existing `ring`** — **Decided** (HS2-A14SKY, 2027-01-01)

Third-party code-bearing plugins may be signed by their authors, and the signer is
pinned on first consent (maintainer decision on HS2-A14SKY: author keys, TOFU, unsigned
packages allowed and labelled, key expiry plus local revocation). The signature is
Ed25519 from `ring` 0.17, which the workspace already depends on for hashing and HMAC. No
crypto crate is added. Ed25519 is deterministic, has small fixed-size keys (32 bytes)
and signatures (64 bytes), and `ring` has been reviewed and audited extensively. Base64,
SHA-256 (`sha2`) and RFC 3339 times (`time`) are also existing workspace dependencies.
The alternatives were rejected:

- `ed25519-dalek` would add a second Ed25519 implementation.
- `aws-lc-rs` is in the tree for TLS (§9.17) but is not a dependency of the plugin host.
- Sigstore keyless signing needs network verification and a large dependency, and it
  makes offline installs hard.
- GPG would need an external binary or OpenPGP parsing.

The signed statement is a fixed line format with a domain-separating first line. It is
not canonical JSON, so no JSON canonicaliser is part of the trusted path. Format and
rules: [38](38-plugin-protocol.md) §38.7.2.

---

## 9.11 Decision status

**Resolved by the maintainer (2026-08-19):**

| #          | Decision                              | Resolution                                                                                                                                                                             |
| ---------- | ------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| L1         | Server/CLI/core language              | **Rust core** — §9.2                                                                                                                                                                   |
| —          | Default-provider storage / ID / index | Git files, ULID + all-caps slug, SQLite+FTS5; external providers retain native ids — §9.1/§9.15                                                                                        |
| —          | Automatic conflict resolution         | Required; semantic merge driver — §9.1a / [02](02-ticket-storage.md) §2.7                                                                                                              |
| S1         | Notes storage                         | **Inline**, each note a timestamp-ordered UUID — [02](02-ticket-storage.md) §2.6                                                                                                       |
| C1         | Client sequencing                     | **Browser web UX → Tauri host → SwiftUI macOS → SwiftUI iOS → Android** — §9.5                                                                                                         |
| —          | Attachments                           | Supported (first-class) — [02](02-ticket-storage.md) §2.5                                                                                                                              |
| —          | Server topology                       | **One server per machine** (all local projects) — [04](04-core-server-cli.md) §4.3                                                                                                     |
| —          | MCP delivery                          | **Per-project MCP shim** (not server-direct) — [05](05-ai-tool-plugins.md) §5.8                                                                                                        |
| —          | Statuses + close-reason               | **Keep HS1's status set unchanged**; `close_reason` is a _separate optional_ field (completed/not_planned/duplicate/obsolete), orthogonal to status — [02](02-ticket-storage.md) §2.6a |
| HS2-Y99VDF | Ticket-file sharding                  | **Random id-suffix (2-char)** — [02](02-ticket-storage.md) §2.3                                                                                                                        |
| —          | Multi-viewer PTY sizing               | **Focus-follows** default — [06](06-clients.md) §6.7                                                                                                                                   |
| —          | Human assignment                      | git email + **committed `people.json`**; **one "People…" control**; review = **soft** — [10](10-assignment-and-collaboration.md) §10.5                                                 |
| —          | Orchestration                         | **Live-mount only** — no auto-clone (users clone by hand → a normal local project) — [08](08-distributed-and-remote.md) O1                                                             |
| —          | Multi-machine coordination            | **Git-native decentralized self-claim** (ref/tag CAS), no central coordinator — [08](08-distributed-and-remote.md) §8.5                                                                |
| —          | Client UI framework                   | **Kerf (`kerfjs`)** — maintainer's own fine-grained-signals framework (revises the earlier Solid pick) — §9.5                                                                          |
| —          | Async model                           | **Sync core + async facade**; WAL read-pool + single writer — §9.12                                                                                                                    |
| —          | Git access                            | **gix local, git CLI network** — §9.13                                                                                                                                                 |
| —          | Terminal topology                     | **Separable crate, one server + broker; split deferred** — §9.14                                                                                                                       |
| —          | Ticket providers                      | **Normalized provider contract; git default; external trackers direct; no continuous mirroring** — §9.15 / [16](16-external-sync-interface.md)                                         |
| HS2-FR0PAE | Plugin crates                         | **Shared host and protocol, capability-specific runtime executables** — [12](12-code-organization-and-testing.md) §12.2.1 / [38](38-plugin-protocol.md)                                |
| —          | Notifier delivery                     | **`lettre` SMTP (rustls) + `pulldown-cmark`; HTTP via existing `ureq`** — §9.16 / [32](32-notifier-plugins.md)                                                                         |
| —          | Outbound HTTP                         | **`ureq` 3 agents built only through the `hotsheet-http` baseline** — §9.17                                                                                                            |
| —          | Deferred past v1                      | cross-server views (O2), iOS push (O5), remote terminals over wss (O6), iOS local stores (O4)                                                                                          |

**Still open:**

| #   | Decision                                                                           | Note                                      | Doc                                              |
| --- | ---------------------------------------------------------------------------------- | ----------------------------------------- | ------------------------------------------------ |
| F1  | Which HS1 features to port / change / drop                                         | Per-area decision tickets from the survey | doc 11 / HS2-22                                  |
| —   | git-claim marker: custom ref vs reserved tag (per-remote support)                  | De-risking spike                          | [08](08-distributed-and-remote.md) §8.5 / HS2-63 |
| —   | Assignment: off-server notification transport; GitHub-collaborators as roster seed | Smaller follow-ups                        | [10](10-assignment-and-collaboration.md) §10.5   |
| —   | Release / distribution strategy (npm likely wrong; GitHub Releases too rough)      | Deferred; decide with real artifacts      | HS2-72                                           |

**Decided housekeeping:** License = **MIT**, © Small Tale Inc. (see `LICENSE`);
project attribution = **Small Tale Inc.** (see `CLAUDE.md` → Project attribution).

The pivotal language decision (L1) is **settled: Rust.** With this round, the
architecture-level decisions are all made; remaining open items are the per-feature
inventory (doc 11) and small implementation-time details.
