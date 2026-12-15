# 01. Architecture Overview

## 1.1 The shape

Hot Sheet 2 shares its domain logic across Rust crates. The server, CLI, and MCP
shim adapt those crates for different callers.

![Shared Rust domain crates support the server, CLI, and serverless MCP shim.
Graphical clients connect to the server over HTTP and WebSocket. AI tools use
the stdio MCP shim or the CLI.](diagrams/architecture.svg)

> Diagram source: [`diagrams/src/architecture.html`](diagrams/src/architecture.html)
> → rendered to [`diagrams/architecture.svg`](diagrams/architecture.svg) with
> `domotion capture` (see [diagrams/README.md](diagrams/README.md)).

## 1.2 Components

### Core Rust libraries

The core is the logical domain layer. Its implementation spans the crates in the
[workspace layout](12-code-organization-and-testing.md#122-workspace-layout-full-monorepo).
The server, CLI, and serverless MCP shim call those libraries. Graphical clients
use the server API. See [04-core-server-cli.md](04-core-server-cli.md).

Key modules:

- **model** — `Ticket`, `Note`, `Attachment`, `Category`, `Store`, `Project`,
  status/priority enums, the claim/lease fields.
- **ticket providers** — a normalized contract plus capability-aware routing and
  aggregation. The current file/git engine is the default provider; GitHub/Jira/etc.
  may be authoritative directly. [16](16-external-sync-interface.md).
- **git provider/store** — read/write/commit ticket files in a git-backed store;
  multi-store resolution. [02-ticket-storage.md](02-ticket-storage.md).
- **index** — SQLite schema, upsert-from-file, query, FTS.
  [03-indexing-and-query.md](03-indexing-and-query.md).
- **watch** — filesystem notifications → debounced incremental reindex.
- **query** — the list/filter/search/sort surface the UI and CLI call.
- **plugins** — AI-tool plugin registry + capability traits; the terminal
  manager and permission bridge. [05-ai-tool-plugins.md](05-ai-tool-plugins.md).
- **coord** — claim/lease primitive for distributed drain.

### hotsheet-remotes (shared library)

The CLI, HTTP service, and serverless MCP call the same live remote adapter
(HS2-NSA1V8). It owns authenticated HTTP and TLS transport, remote discovery,
pairing, and machine reads. The registry, credential and identity types, and
transport contracts live in the network-free `hotsheet-ticketing` crate.
Clap dispatch, HTTP routing, MCP routing, and the host's pairing authority
live in their own adapters.

The shared read-only local host finder resolves machine and project routes by
checking canonical instance records and process liveness (HS2-87W8D6). The server
owns instance registration and lifecycle. The CLI library retains its public
`remote_servers` re-export.

### Shared orchestration, coordination, and launch libraries

`hotsheet-orchestration` owns the hosted planning, scheduling, and execution
runtime. It calls `hotsheet-coordination` for dispatcher, integration, and
provisional claim workflows. Both share the detached Job monitor provided by
`hotsheet-launch`, which also owns local host bootstrap, setup, and Job process
reporting. The launcher and CLI use the same build-revision calculation for
workspace builds (HS2-JK8Z75).

The server and MCP call the libraries directly. The CLI retains its public
module paths as re-exports and owns command parsing, dispatch, and interactive
launch. A workspace dependency test checks that no package depends on the CLI.

### hotsheet-server (binary)

A thin `axum`/`tokio` process that wraps the core and exposes:

- **REST** over HTTP for CRUD/query.
- **WebSocket** for live push (index changes, claims, terminal streams,
  permission prompts).
- The **filesystem watcher** and **terminal/PTY manager** run here (they need a
  long-lived process).

Runs completely independently of any client. Multiple clients (local and remote)
attach to one server. See [04-core-server-cli.md](04-core-server-cli.md) §4.3.

### hotsheet-cli (binary)

A thin `clap` process that wraps the core for **direct-to-disk** operations —
create/list/edit/search/complete tickets without a running server. When a server
is running, disk changes it makes are picked up by the watcher and reindexed.
Also hosts developer/ops commands (`init`, `import`, `reindex`, `serve`,
`doctor`). Hot Sheet 1 migration runs through the separate `hotsheet-migrate`
binary. See [04-core-server-cli.md](04-core-server-cli.md) §4.4.

### hotsheet-mcp (binary)

The `hotsheet-mcp` stdio shim exposes the `hotsheet_*` tools through JSON-RPC.
It can forward requests to a running Hot Sheet server or use the core libraries
in serverless mode. See [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.8.

### Clients

**Graphical clients consume the server API over HTTP and WebSocket.** They use a
localhost server for local projects and a remote origin for remote projects.

- **Tauri desktop** — a Rust shell hosting a web UI. It **auto-starts and
  supervises the local server** when none is running, then talks to it over
  HTTP/WS; for a remote project it talks HTTP/WS over mTLS.
- **SwiftUI (macOS/iOS)** — native app over HTTP/WS. macOS auto-starts the local
  server; iOS is remote-first (it connects to a Mac's server).
- **Android (later)** — same API, a Kotlin/Compose UI.

The auto-started server is **detached and outlives the client** — closing the app
leaves the server running. See [06-clients.md](06-clients.md) and
[04-core-server-cli.md](04-core-server-cli.md) §4.3.

## 1.3 Data flow

**Write path (create/edit a ticket):** the server routes to the selected provider.
The diagram shows the default git-provider path; remote providers call their native
API and then refresh the same normalized index/event stream.

```mermaid
flowchart LR
  C[client] --> A[server API]
  A --> W["core.store.write(ticket)"]
  W --> F[file written + git commit]
  A --> U["core.index.upsert(ticket)"]
  U --> S[SQLite row + FTS updated]
  A --> B[broadcast over WebSocket] --> R[all clients redraw]
```

The CLI and a direct text-editor edit skip the API: they write the file, and the
watcher path below reconciles the index.

**Reconcile path (a file changed on disk out-of-band):**

```mermaid
flowchart LR
  FS[fs change] --> WA[watcher] --> D[debounce]
  D --> DF["diff (content hash vs indexed)"]
  DF --> RD["core.store.read(changed)"]
  RD --> UP["core.index.upsert / delete"]
  UP --> B[broadcast over WebSocket]
```

**Read path (draw the list / search):**

```mermaid
flowchart LR
  C[client] --> Q[server query API]
  Q --> IX["core.index.query(filter, sort, text)<br/>SQLite — no disk walk"]
  IX --> RW[rows] --> RN[client renders]
```

The UI never walks the store directory to draw a list; it always reads the index.

## 1.4 Process & trust model

- **The server is a standalone process in every case — local included.** There is
  no embedded-in-the-client mode. A client that finds no server running
  **auto-starts one, detached**, and connects to it; the server **survives the
  client closing**. One local server instance per machine serves every local
  project (the HS1 instance model). Lifecycle detail:
  [04-core-server-cli.md](04-core-server-cli.md) §4.3.
- **Local (Tier 0):** loopback HTTP, per-project shared secret. The server trusts
  anything that presents the secret from localhost. Same as HS1. **mTLS is
  optional even locally** (§4.6) — worth it on a shared multi-user machine where
  another local user could otherwise reach the port; unnecessary on a
  single-user box.
- **Exposed (Tier 1, HS2-W4JJJE):** an off-loopback bind defaults to the
  existing mTLS certificate and ACL model. An explicit `--remote-transport`
  selects HTTP or server-only HTTPS with paired application sessions, or mTLS.
  The machine bearer is usable only from the accepted loopback socket peer;
  forwarded headers do not change that decision. See
  [08-distributed-and-remote.md](08-distributed-and-remote.md).
- **Remote browser application access (HS2-7DBJMS):** a browser-facing host explicitly
  selects remote auth even when its upstream server is loopback. The host owner
  approves a short-lived pairing request from the trusted local CLI; the server
  keeps a revocable opaque browser session and enforces its read-only or read-write
  role on REST and live streams. The bridge forwards that session to the selected
  server and never adds its local bearer for remote requests. Browser sessions
  do not replace transport security: direct HTTP is an explicit operator choice,
  and HTTPS or a trusted terminating frontend protects sessions in transit.
  HS2-747RTD owns Serve/direct TLS launch.
- **One writer per store working copy at a time** for the _index_ is enforced by a
  lock; git itself arbitrates concurrent _content_ edits via normal merge. The
  index is per-machine and disposable, so cross-machine index locking is a
  non-issue.

## 1.5 What is deliberately NOT a component

- **No ORM, no migrations-as-code for user data.** The "schema" is the ticket file
  format (versioned in frontmatter). The SQLite index has its own schema, but it is
  disposable and rebuilt, so its migrations are "drop and rebuild," not data
  migrations.
- **No server-rendered UI.** HS1 rendered HTML on the server via a custom JSX
  runtime. HS2 clients are native/SPA and the server speaks data (JSON), not
  markup. This is the client/service split the rewrite is chartered to make.
- **No first-class AI tool.** There is no "Claude module" the server imports;
  Claude is a plugin like any other. See [05-ai-tool-plugins.md](05-ai-tool-plugins.md).

## 1.6 Cross-references

- Technology choices and rationale: [09-technology-decisions.md](09-technology-decisions.md)
- Storage: [02-ticket-storage.md](02-ticket-storage.md)
- Indexing: [03-indexing-and-query.md](03-indexing-and-query.md)

## 1.7 Deployment boundary (HS2-51HMCC)

Hot Sheet 2 currently has no Small Tale-hosted service, beta or production
environment, infrastructure definitions, state backend, or deployed URL. The
server runs as a detached process on a user's machine (§1.4); remote clients
attach to a server on another user's machine (§1.2). The web client is bundled
with the Tauri desktop app, and `clients/web` has build and local-server commands.
Those are build and local runtime paths, not an infrastructure deployment.

The shared deployment-scripts rule's environment argument, SHA-tagged deployable
image, credential and state preflight, phased infrastructure apply, secret
versions, and deployed-URL smoke test have no target in this repository today.
Creating a `deploy.sh` for a nonexistent environment would imply a deployment
that cannot run. The project-level deviation is recorded in
`.rulesync/rules/project-local.md`. HS2-VXQNVM decides whether a hosted service
will exist and, if so, its environments and infrastructure contract. Artifact
distribution for the server, CLI, and desktop clients uses public GitHub prerelease
downloads for the initial beta (HS2-BYXA4V). [Release preparation](releasing.md)
owns versioned packages and exact-platform publication gates. Once a hosted target is selected, its infrastructure directory must
contain the single checked-in deployment entry point and a repeatable smoke test.
