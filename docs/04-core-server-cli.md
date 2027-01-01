# 04. Core, Server & CLI

> **Status: Proposed.** The shared-core-in-Rust recommendation is the pivotal
> language decision — see [09-technology-decisions.md](09-technology-decisions.md)
> §9.2 and the maintainer-confirmation note there.

## 4.1 The shared core

The shared core is a logical domain layer implemented in the Rust workspace
crates. The server, CLI, and serverless MCP shim call those crates. Graphical
clients use the server API. See the [workspace layout](12-code-organization-and-testing.md#122-workspace-layout-full-monorepo)
for the crate boundaries.

The core is **I/O-capable but policy-free**: it performs file and process I/O
through injected adapters, so hosts inject real implementations and tests inject
fakes. Nothing in the core decides _where_ to bind a port or _whether_ to open a
browser — those are host policy.

Core modules (mirrors [01-architecture.md](01-architecture.md) §1.2):
`model`, `providers` (normalized contract, routing/capabilities, default git-backed
implementation), `index` (SQLite/FTS5), `watch`, `query`, `plugins` (AI-tool
**plugin loader + registry**, setup/instruction/skill/
MCP writers, terminal manager, permission bridge — [05](05-ai-tool-plugins.md) §5.1a,
§5.11), `settings` (shared/local project settings — §4.9), `coord` (claim/lease).

The CLI and server share setup and settings code. The CLI runs one-shot operations
headlessly (`hotsheet-cli setup`, `hotsheet-cli plugin …`, `hotsheet-cli settings …`).
The server uses the same code for client-driven flows and hosts persistent
work such as terminals, Drive, and busy-state tracking. This is
the §4.5 no-duplication rule applied to setup + settings, not just ticket ops — and
it's the reversal of HS1, where the _app layer_ owned tool setup and project config.

### Why a library, not just a server

The shared libraries let the CLI operate directly on disk with no server running,
as required for headless ticket access. A local `hotsheet-cli new …`, a server
request from the graphical client, and a ticket created through serverless MCP
all use the shared ticketing operations. A running server's watcher reconciles
local writes.

> **Clients do not embed the core** (maintainer decision, 2026-08-19). Earlier
> drafts had Tauri/SwiftUI run the core in-process for local projects; that is
> **retired**. The server is always a separate process, even locally (§4.3), so
> the client/service split is absolute and the server can outlive the client.
> `uniffi` Swift/JNI bindings are therefore **not needed** — clients speak HTTP/WS
> like any API consumer. See [06-clients.md](06-clients.md).

## 4.2 Concepts carried over from HS1 (worth keeping)

From the current codebase, these are proven and carry forward — reimplemented on
the git+index foundation:

- **Zod-style wire SSOT** → a single schema module defining wire types + validation,
  shared across surfaces. (Rust: `serde` + a schema crate; generated TS/Swift types
  for clients.)
- **Data-driven AI-tool plugin registry with a purity boundary** — the cleanest
  abstraction in HS1; carried wholesale. [05-ai-tool-plugins.md](05-ai-tool-plugins.md).
- **Claim/lease ticket primitive** orthogonal to status/up_next, with a
  conflict-guarded write chokepoint, lazy reclaim, poison quarantine, and append-only
  `claim_history` telemetry on full ticket responses.
- **PTY broker as a detached process** so terminals survive a server restart.
- **Byte-stream busy inference** (spinner detection) rather than tool-specific
  busy APIs.
- **Worklist-as-file** contract + MCP tools proxying the same core.
- **WS sync + long-poll fallback** for live updates.
- **Tiered auth**: loopback secret → trusted-origin → mTLS for exposed binds.

Dropped: the PGLite cluster and its whole crash-recovery apparatus (snapshots,
backups, repair, cluster eviction, lock recycling-PID guards) — obsoleted by
git + a rebuildable index ([02-ticket-storage.md](02-ticket-storage.md) §2.9).

## 4.3 The server (`hotsheet-server`)

### Checkout identity and discovery

A checkout is Hot Sheet's machine-local identity for one canonical working-directory
path; it is not a git object, ticket-store identity, or credential. Its readable id is
`<folder>-<12 path-hash hex>`, so nearby projects can discover it without receiving a
secret. `${HOTSHEET_HOME}/checkouts.json` records optional repository identity and zero or
more ticket stores, permitting many-to-many mappings. CLI `checkout
register|list|resolve`, authenticated server `/checkouts` routes, MCP list/resolve tools,
and `setup` registration share this registry. Only server instance records contain a
bearer token; those files are user-readable only on Unix.

A canonical path has one spelling on every platform (HS2-ECJ188, HS2-CTV942). On Windows,
Hot Sheet resolves 8.3 short names (`RUNNER~1`) to long names and never keeps the verbatim
`\\?\` prefix that the operating system's canonicalization returns, unless the ordinary
spelling would name another file (a path longer than `MAX_PATH`, a device name such as
`NUL`, or a trailing dot or space). Registered roots, store locators, checkout ids, Git
arguments, and printed commands all use that spelling, and Git's `C:/...` output is read
back as `C:\...`. Unix spellings are unchanged.

A registry written on Windows before that fix may hold verbatim or 8.3 spellings, with
checkout ids and Git connection ids hashed from them. Hot Sheet rewrites those paths and
keeps the ids (HS2-CTV942, maintainer decision "Rewrite paths, keep ids"): every read
shows a stored `\\?\` or `NAME~N` root, store, or Git locator whose directory still exists
under its canonical spelling, and a read under the registry lock persists that rewrite
alone. The checkout id, the Git connection id, and everything keyed by them (default
source, source colors, store identities, the `checkout:<id>` permission vault) are
unchanged, so re-registering or re-adding the same directory updates the old entry
instead of adding one. A spelling whose path no longer exists stays as stored, and a
rewrite that would duplicate another entry's root, or another Git locator in the same
checkout, is skipped. The rewrite is idempotent; a registry without such spellings is
never written by it.

Hot Sheet publishes every file it rewrites (registries, settings, ledgers, caches) by
writing a sibling temporary file and renaming it over the target, so a reader sees the
complete previous file or the complete new one. On Windows that rename uses POSIX
semantics and succeeds while other handles hold the target open; readers keep the
previous contents. A sharing failure from a handle that does not allow deletion is retried
briefly before it is reported. Windows can also refuse to open a file for the instant a new
copy is renamed over it, so readers of files that other processes replace, such as Git's
`info/exclude`, read through `hotsheet_sync::files::read_to_string`, which retries only
that sharing or access refusal with the same bounded backoff (HS2-WYDE4Y). `hotsheet_sync::files::persist` is the one publication path
for temporary files (HS2-J5DCJH), and `hotsheet_sync::files::replace` the one for any other
staged file renamed over a target, including ticket files (HS2-13KK94). A direct rename
remains only where it moves a directory, sets a stale lock aside, or claims a file, and a
source-scan test names each such site with its reason.

Registry mutations take an operating-system file lock across CLI and server processes,
then replace the JSON through a uniquely named, flushed temporary file. This preserves
every checkout when project opens overlap and prevents one writer from continuing through
another writer's renamed temporary file. On read, Hot Sheet can recognize the older
writer's narrow corruption signature—a complete registry followed by an exact duplicated
suffix—back up the original bytes beside the registry as
`checkouts.json.corrupt-<ULID>`, and restore the complete document automatically. Other
malformed trailing data remains an explicit error rather than being discarded.

Checkout-qualified `/checkouts/{id}/tickets` routes aggregate reads across every linked
hosted store. Get/update/close require the ticket to resolve uniquely; create selects the
only linked store or requires an explicit store id when several are linked. MCP ticket
tools accept the same optional `checkout` target (and `store` for ambiguous creates) in
both HTTP and serverless modes. Every checkout-qualified list, full-ticket read, and
mutation response resolves standing auto-context from that checkout's project settings;
one ticket store shared by several checkouts never supplies an implicit project identity.
Detail reads retain the ticket fetched during source resolution, including external-provider
payloads and historical connection aliases; they do not fetch it again after finding its
owner. Synchronous resolution runs on the blocking pool. A checkout-scoped duplicate close
validates its target against that checkout's linked sources (HS2-G0X8KH). Duplicate backlinks
also visit only that checkout's linked Git and enabled external sources. A shared store is
searched wherever it is linked, since a stored duplicate names the target checkout and carries
no source checkout provenance. Each hosted Git store supplies its maintained reverse index for
the exact qualified target plus historical bare-ULID references. The read never hosts a store
(HS2-V7NK9T): a remembered but unhosted source is
scanned once from its files on the blocking pool and released, so the GET starts no index,
watcher, or sync loop, and hosting stays the result of explicit open and host actions. An
already-hosted store stays hosted. No global registry lock spans a disk scan.
Only indexed matches are read to validate current source content, so a retained healthy
cache row does not expose a now-corrupt, removed, or retargeted backlink; the unhosted scan
omits corrupt files the same way.
Writes update the reverse index immediately, while CLI/Git changes use the existing watcher
and restart reconciliation. Missing checkout directories and absent store metadata are
skipped, and inaccessible sources remain reported. Until provider-native reverse lookup
(HS2-A0PDBP), external sources reuse a per-connection in-memory list of duplicate-closed
tickets for five minutes (HS2-4Y06PA). Successful hits require the current admitted
provider binding. A failed read is also remembered for five minutes and logged once with
the connection ID and a safe error class. The inaccessible-project summary can only name the
requested checkout. Server-side writes invalidate that connection, and a server
restart discards the cache.
Terminal-open preparation also runs on the blocking pool, including plugin setup and
model/effort discovery; a slow catalog lock or discovery subprocess cannot occupy an
async worker needed by another client's detail read.
`GET /providers` is built from each hosted store's id, root, and metadata prefix only; it
never opens a ticket file, so its cost does not grow with ticket count. The ticket counts
in `GET /stores` (and the single-store count returned by `POST /stores`) parse ticket files
on the blocking pool, so a large store cannot stall `/health` or other requests. `POST
/stores` also opens and indexes a newly hosted store on the blocking pool, so registering a
large store never occupies an async request thread (HS2-GM4FR2). `POST /projects/open`
(store discovery plus hosting each linked store) and `PUT
/checkouts/{reference}/sources/{connection_id}` (hosting a newly linked store) do the same
work on the blocking pool with unchanged status codes and responses (HS2-2VBN8Y). `POST
/setup/{tool}` (instruction, MCP, and permission file writes plus any tool probe) also runs
on the blocking pool with unchanged status codes and report shape, then invalidates the
AI-tool discovery memo (HS2-9TV33W). Background
sync, Trash-purge, and distributed-work loops enumerate hosted roots without parsing
tickets (HS2-4XXRJP).
Unqualified and `/stores/{id}` routes remain explicitly store-only compatibility APIs.
Browser collection reads opt into a bounded envelope with `page_size=1..500` and resume
with the opaque `next_cursor`; the response contains `items`, `next_cursor`, and SQL-backed
project `counts`. When the client supplies eight local-day boundaries, those counts also
include the exact seven-day completion trend across every linked source, independent of the
selected collection or retained page. The cursor walks linked stores without concatenating
their complete row sets. GitHub, GitLab, and Jira adapters return their own opaque native
page cursors and aggregate summaries page by page, so the host never materializes a complete
external-provider result merely to slice it or calculate navigation counts. The aggregate
counts keep Queue/Backlog/Archive and project-tab summaries exact.
Paged clients may pass `collection=queue|archive|trash|all` for the built-in multi-status
collections. `all` is every collection except Trash: Queue, Backlog, and Archive, with moved
tombstones included as in Archive. The web client's All Tickets search uses it (HS2-4J6764).
The lifecycle predicate is applied by each source index before the page cap, so a mixed-status
first page cannot make the browser show fewer rows than the selected collection contains.
Omitting `page_size` preserves the legacy array response for existing integrations.

Checkout corrupt diagnostics also expose a safe repair-ticket action. It revalidates the
reported path, routes the generated work item to the affected store, and returns the
existing open repair item on repeated requests. The operation schedules recoverable work for
an AI worker and leaves the unreadable source file intact. For the same workflow headlessly,
run `hotsheet-cli -C <store> doctor --create-repair-ticket <reported-path>` (HS2-K4HPAN).
The CLI prints the new or existing repair ticket's slug. Use the affected store's path and
the diagnostic's exact file path. Relative file paths resolve from the current directory.
A file that requires a newer release must be opened with a compatible Hot Sheet version.
`GET /checkouts/{reference}/corrupt-tickets` runs on the blocking pool and never stalls
other requests (HS2-QV8B7R). Each hosted store keeps a stat-validated corrupt-ticket cache
(`hotsheet_ticketing::CorruptTicketCache`, HS2-KYSBT2), prewarmed in the background when
the store is hosted. A request lists and `stat`s the ticket tree and re-reads only files
whose fingerprint changed: size, modification time, inode, change time, and the ticket's
attachment directory. A file modified within 2 s of being observed is re-read on the next
request, and read failures other than a parse error are never cached. The answer therefore
always matches the disk, including edits made outside the server, with the same wire
shape, so the web client keeps awaiting it before painting filtered rows. It does not
reuse the `/health` scan, which covers only the primary store and may answer from a stale
listing.

`POST /projects/open` is the client onboarding transaction: it validates a code checkout,
accepts explicit git-store paths or discovers a valid `.hotsheet2/store` checkout link,
falling back to an exact sibling `<checkout>.hs2` store,
hosts those stores, and registers the checkout links. Discovery only accepts a directory
containing `hotsheet-store.json`; it never creates a store or assumes a checkout has only
one source. An empty discovered source set remains valid at the core layer so a richer
client can present provider setup. Checkout ticket enumeration is also valid for that
empty source set and returns an empty array; it must not turn a successful project-open
transaction into a later conflict while the client presents source setup.
The web client requires the source list on a project-open response and checks the
connection id, provider and locator of every entry. Checkout list and read responses
still accept older replies that omit `sources`. Every present source list and known
checkout field is validated, and accepted replies retain additional server fields
(HS2-D3SXNB).
Reopening a registered checkout preserves its linked external ticket sources, selected
default, alias, and repository metadata. A newly selected sole git store replaces the
prior sole git link without removing external sources; conservative discovery only adds
sources. An explicitly supplied complete `sources` list remains authoritative. Source
removal and default changes use their dedicated checkout operations.
Clearing a checkout's default records that choice in the machine-local registry, so a
reload or source update does not select its sole remaining source again. Older registry
entries without an explicit-clear marker still infer a default from their legacy store
link or sole source (HS2-QC87XT).
The CLI's `setup --refresh`, repeated `bootstrap`, `link`, and repeat `checkout register`
use durable open/relink behavior, so the client setup refresh cannot erase an external
source before the server receives `/projects/open`.
The response path does not regenerate the checkout's local worklist. That projection runs
shortly afterward as best-effort blocking work over the already indexed active Up Next
rows, giving the client's initial ticket-index requests priority without rescanning every
ticket file. Server-owned writes queue the same bounded projection on one coalescing
background refresher instead of regenerating it inside the request (HS2-Z99TJN, about 19 ms
per write on the HS2 store in a debug build). After a 50 ms debounce the refresher
regenerates each affected store's checkouts once; a burst of writes shares one pass. A
write that arrives while a pass runs gets one more pass afterwards, so the worklist ends
on the last write's state. Every regeneration (writes, watcher batches, and the
project-open refresh) runs on that one worker, so two never overlap and an older
regeneration cannot overwrite a newer one. A graceful shutdown waits up to 2 s for the
queue to drain. Exact short-lived write hashes suppress the writes' watcher echoes.
Unmarked external filesystem changes are parsed into the index from their exact changed
paths before regenerating the same bounded projection.

**Hosting follows open projects (HS2-ARJ9J1).** Stores hosted because a project opened them
stay hosted only while they are in use. The primary store, stores listed in `stores.json`,
and stores added with `POST /stores` stay hosted for the life of the server. A client tags
each project's change stream, the checkout-scoped `tickets` channel (`/rt/tickets/ws` or
`/rt/tickets/poll` with `scope=checkout`, docs/40 §40.15), with `checkout=<id>` and
`client=<tab id>`. The web bridge adds `checkout`, since the browser only knows its project.
The legacy `/ws/sync` and `/ws/poll` routes are gone (HS2-WFNQKA, docs/40 §40.21).

- **Leases:** a lease stays live while a socket is open or a poll is in flight, and for 60 s
  after, which covers the gap between long-polls.
- **Explicit close:** a client closing a project calls `POST /checkouts/{reference}/close?client=<id>`.
  That drops its lease immediately and triggers an unhost sweep; an unknown checkout returns 404.
  Reopening in the same tab starts a fresh lease. Late teardown from the previous stream
  leaves the replacement lease active (HS2-ZRC3VS).
- **Removal:** `DELETE /checkouts/{reference}` (the server side of `checkout remove`,
  HS2-X4RZ73) answers 409 while any live lease names the checkout. After a removal it requests
  the same unhost sweep.
- **Shutdown and restart (HS2-CT4RBG):** the sweeper ends when the server starts stopping,
  whether it is idle or waiting for a due sweep. A due pass counts as background work, so
  `POST /lifecycle/restart` refuses with a `background_tasks` blocker while a pass runs. While
  a restart or compaction check holds admission closed, the due sweep waits, keeps its time,
  and runs once admission reopens.
- **What the sweep keeps:** it unhosts a project store only when no live lease names a checkout
  that references it, and nothing else needs it. Live needs are a drive on the store, a live
  terminal whose working directory lies inside such a checkout, or an unexpired claim in the
  store. A terminal's working directory is the one its shell last reported with OSC 7, or its
  launch directory until then, so a program that never reports one still counts (HS2-R5KV1Q).
  A terminal opened without a `cwd`, in-process or in the broker, launches in the primary
  store's root. Both paths are compared in canonical form.
- **Grace period:** without an explicit close, the sweep runs 10 minutes after the leases lapse.
- **Unhosting** drops the store's index, watcher, discovery file and writer lock, and stops the
  repository monitor of any checkout nobody has open.
- **Pinning:** a change stream that names no checkout, from an older client, pins every store.
- **Re-hosting:** a lease on a checkout, a checkout-scoped request, or a new `POST /projects/open`
  hosts the store again, so a tab that slept past the grace period keeps working.
- **Linked sources:** a Git source added with `PUT /checkouts/{reference}/sources/{connection_id}`
  is hosted as a project store, so the same sweep releases it (HS2-7AK1Q7). A store that is
  already pinned stays pinned, and an add that is refused releases a store it newly hosted.

### Headless platform APIs

The authenticated server exposes checkout-scoped repository snapshots at
`/checkouts/{id}/repository/status`, with bounded cursor pages for working-tree files
and commits at the sibling `/repository/files` and `/repository/commits` endpoints,
current ticket-flow aggregates at
`/analytics/tickets`, and settled-plus-live usage totals at `/analytics/usage`.

**Resource claims (HS2-FMHH9Y).** `GET /resource-claims/{namespace}` and
`GET /resource-claims/{namespace}/{resource}` read live claims, and
`POST /resource-claims/{namespace}/{resource}/acquire|renew|release|wait` change or await
them. `acquire` with `wait_ms` and `wait` are long polls bounded at 55 seconds per
request. `POST /resource-claim-token/renew|release` sits outside server authentication
and accepts a renewal token as its only credential, for that token's own claim only.
`hotsheet-cli resource` and MCP `hotsheet_resource_claim` run the same workflow without
a server. `/checkouts/{reference}/resource-claims/...` serves the same routes for a checkout's
project-scoped namespaces, as `--project` and the MCP `checkout` argument do (HS2-DJY6D4).
Behavior, JSON shapes, and the bind choice for guest VMs are in
[36-resource-claims.md](36-resource-claims.md) §36.10 and §36.11.

**Store-scoped project reads (HS2-82A7A7).** `GET /stores/{store_id}/analytics/tickets` and
`GET /stores/{store_id}/activity` return the same ticket-flow summary and filtered activity
window as the unprefixed routes for one store the host serves. `store_id` is the store's
path-derived id (`git_connection_id`). A store that a registered checkout links is hosted
again on demand, as checkout routes do after an unhost sweep (HS2-ARJ9J1); any other id is
`404` ("this Hot Sheet host does not serve store …"). The unprefixed routes read the host's
own store, which on the machine host is its empty bootstrap anchor.

**Checkout analytics (HS2-38RJMK).** `GET /checkouts/{reference}/analytics` returns the
current ticket-flow and settled-plus-live usage rollup for each distinct linked Git
store, identified by store id. It lists non-Git ticket sources separately as
unavailable, so clients never present partial totals as complete. Historical
cumulative flow remains unavailable until status transitions are persisted
(HS2-XKXE7V).

**Ticket-store sync health (HS2-ADHFKZ).** `GET /checkouts/{id}/repository/sync` returns
`{checkout_id, stores: [{connection_id, label, locator, health}]}` for every linked Git
ticket source. It reads local state only and never fetches. `health` is the
`sync_health::SyncHealth` contract of [02](02-ticket-storage.md) §2.12.2. The CLI twin is
`hotsheet-cli sync --status [--json]`, which prints one store's `health`; the read-only MCP
tool `hotsheet_sync_health` returns the endpoint's whole report for a checkout (HS2-G7RTP4). A cycle continues
an unfinished rebase that needs no decision by itself ([02](02-ticket-storage.md) §2.12.3,
HS2-QR1K8R). A stalled rebase or merge is aborted headlessly with
`hotsheet-cli sync --abort-stalled-rebase`; writes an interrupted abort stranded in its
backup ref are written back with `hotsheet-cli sync --restore-saved-writes <ref>`
(HS2-RDPT34). When sync cannot finish alone it
asks an AI through the same workflow as the server and reports it in `ai_help`;
`hotsheet-cli sync --adopt <commit>` adopts a history resolved in a temporary worktree
(§2.12.4).
`hotsheet-cli sync` exits non-zero for `rejected`, `blocked` (a Git lock file,
HS2-6ACT5Y), `rebase_in_progress`, and `history_recovery_required`. Each pass first moves
aside a provably stale Git lock it needs and prints what it moved;
`hotsheet-cli sync --recover-stale-locks` runs only that recovery, prints each moved and
kept lock, and exits non-zero while one stays held ([02](02-ticket-storage.md) §2.12.2,
HS2-T0V269). The background loop emits `ticket_store_sync` change
events, with the new state in `slug` and no reason text.

**Sync after headless writes (HS2-D9ZGAE).** The background loop also syncs every Git
store linked to a registered checkout, including projects no client has opened since the
host started. It reads the registry only, emits no events for those stores, and records
their sync health. After each command, `hotsheet-cli` sends `POST /sync/kick`
`{store: <absolute path>}` for every store the command committed to and published with
its own best-effort push. The route is authenticated. It answers `202 {accepted, store}`
for a hosted or registered store, `404` with code `store_not_registered` for any other
path, `400` for a relative path, and `503` with code `sync_not_running` when the host
runs no loop. The kick queues one prompt sync of that store, coalesced with other kicks
and with the regular pass ([02](02-ticket-storage.md) §2.12). When no host accepts, the
CLI prints on stderr that the commits may be local only and names
`hotsheet-cli -C <store> sync`. The serverless `hotsheet-mcp --path` backend sends the
same kick after each tool call that committed (HS2-4BG2QN). It appends the local-only
notice to the tool result as a second text item and never marks the call an error.

**Repository size (HS2-QF44T7).** `GET /checkouts/{id}/repository/size` measures the
checkout's code repository and every linked ticket source. The CLI twin,
`hotsheet checkout repo-size [reference] [--json]`, calls the same function in
`hotsheet-ticketing::repository_size`, prints the same JSON shape, and defaults the
reference to the current directory. The read-only MCP tool `hotsheet_repository_size`
(required `checkout` id, alias, or path) returns that same JSON, serverless or through the
server endpoint (HS2-R0131R).

**Repository setup (HS2-BHF2K5).** `hotsheet checkout repository-init [reference]
[--remote <url>] [--json]` is the headless twin of Repository Status's Initialize and Add
origin steps ([06](06-clients.md) §6.10). It and the server's
`POST /checkouts/{id}/repository/init` and `/repository/remote` routes share
`hotsheet-ticketing::repository_setup`. A live registered server performs the steps, so it
starts monitoring. Reruns succeed without changes, and a different existing `origin` exits
non-zero unchanged.

- **Git objects:** loose plus packed bytes from `git count-objects -v`. This is what a push
  to GitHub carries. Git for Windows reports apparent sizes in whole KiB, so a few small
  objects can read as 0; when objects exist but their size is 0, the report sums the loose
  object or pack file lengths instead (HS2-CWAYQQ).
- **Attachments:** for each git ticket store, the on-disk `attachments/` payload. The walk
  stops after 200,000 directory entries and reports `truncated: true`, so `bytes` becomes a
  lower bound.
- **Levels:** `ok`, `warning` at 5 GB or more (GitHub's soft limit), and `critical` at
  10 GB or more (its hard limit). The thresholds are named constants (`WARNING_BYTES`,
  `CRITICAL_BYTES`) echoed in the response. Each entry carries its own level, and the
  report carries the highest one. Clients display levels; they never recompute them.

**Rejected oversized attachments (HS2-VYPTN0).** The host-only
`POST /checkouts/{reference}/repository/attachment-repair` accepts a qualified linked
Git `source` with a `preview`, `apply`, or `recover` action. Preview takes a `backup`
path and returns exact review JSON. Apply takes the same path, its `confirmation`, and
`collaborators_can_use_lfs: true`. Recovery takes only the affected source. The preview
and approval are also available through `hotsheet-cli sync --repair-attachments`:

```sh
hotsheet-cli -C <store> sync --repair-attachments <new-backup.git> --json
hotsheet-cli -C <store> sync --repair-attachments <new-backup.git> --confirm-attachment-repair '<confirmation>' --confirm-lfs-ready
hotsheet-cli -C <store> sync --recover-attachment-repair
```

The reviewed apply transfers verified LFS payloads and adopts the local unpublished
candidate. The next ordinary sync publishes through Git's fast-forward check. Retain the
mirror until publication is confirmed. See [ticket-store sync recovery](02-ticket-storage.md#2122-sync-health-publication-failures-and-recovery).

**Attachment compaction (HS2-T2Q7KM, HS2-JRT1ZP).** Project statistics offers a read-only preview for
each dedicated Git ticket store. `GET /checkouts/{id}/repository/compaction?source=<connection-id>`
returns the same bounded plan as the headless CLI:

```sh
hotsheet checkout compact <connection-id> <project> --min-age-days 90 --oversized-bytes 10000000 --json
```

The plan lists duplicate and oversized payloads on completed, verified, or archived
tickets older than the chosen age. It also inventories historical attachment paths
that have been deleted from the working tree and are absent from all current ticket
metadata. That history scan is bounded to 64 MiB of Git change records, 20,000 paths,
and 20,000 blob identities; exceeding a bound fails the preview. Orphaned candidates
include each historical Git blob id and size plus the deletion commit. Their `sha256`
field is empty because no current payload remains to hash. The fingerprint binds all
candidates to the current branch head. The default oversized threshold is 10 MB. The
UI and CLI JSON show the full candidate list.

Execution is available from project statistics or the authoritative headless CLI. Install
`git-filter-repo`, choose a new backup path outside the store, and enter the exact
confirmation shown with the plan. The UI posts the reviewed head, branch, fingerprint,
and thresholds to `POST /checkouts/{id}/repository/compaction`. Because the backup is a
caller-named host path, the route needs host access (HS2-JTBA4F, see "Host-only server
routes"): a paired device without the local grant gets 403 `host_access_required`, and
the read-only preview stays available to it. The client disables the execute form on a
remote device before anyone submits it (HS2-9H01J2). The authenticated server
closes mutation admission, verifies that active work has drained, recomputes the plan,
and invokes the same engine. It returns the force-push result and recovery instructions.
The CLI equivalent is:

```sh
hotsheet checkout compact <connection-id> <project> --min-age-days 90 --oversized-bytes 10000000 --execute --backup <new-backup.git> --confirm 'rewrite <branch> <fingerprint>'
```

The engine rejects shared code/ticket repositories, dirty stores, stale previews, multiple
branches or tags, an unpushed or changed `origin` head, an existing backup destination, and
missing `git-filter-repo`. It makes a bare mirror backup, writes an audit note with each
removed attachment's filename, size, digest, and reason in a disposable clone, filters the
selected payload paths from history, then pushes with an exact remote-head lease. The audit
note also retains each attached payload's original purpose, provenance, and annotation metadata.
For orphaned paths, it commits `compaction/orphaned-<fingerprint>.json` with the
historical path, Git blob identities and sizes, and deletion commit before filtering
the selected paths. The backup retains the original bytes. Current attachment paths,
including paths still named by ticket metadata, cannot enter the orphaned selection.
The original checkout is deliberately left untouched and stale. Preserve its local work, then
re-clone or reset it to the rewritten branch; every collaborator must do the same before
another ticket write or push. Keep the backup until recovery is confirmed. A working-tree
attachment deletion alone cannot reclaim old Git objects.
The original store carries a private Git recovery marker before the rewrite starts. It
blocks further ticket writes and sync, including after server restart or a failed rewrite.
Queued autocommits, format activation, and Trash deletion also honor the guard.
Sync, rewrite execution, and recovery share a Git-private exclusion lock so an
already-running CLI sync cannot replay stale history and recovery cannot clear an
active rewrite's marker. Normal sync does not hold the local Git transaction lock
across network calls (HS2-RFJ1GN).
After preserving local work and restoring the checkout to a clean copy of the exact origin
head, run `hotsheet checkout compact <connection-id> <project> --recover` to verify the
checkout and clear the guard. Keep the mirror backup until collaborators confirm recovery.

For future images and other large media, install Git LFS in every collaborator's ticket
store environment, run `git lfs install`, then `git lfs track '*.png' '*.jpg' '*.webp' '*.mp4'`
inside the dedicated ticket repository and commit `.gitattributes` before new attachments.
Coordinate LFS availability with the hosting provider and every automated writer; tracking
new files does not migrate old objects, so use the compaction plan for existing history.

- **Explicit non-measurement:** a store kept inside the code repository is flagged
  `shared_with_code`, since its git size is the code repository's. A non-repository directory
  reports `not_repository`, a missing path `unavailable`, and a non-git provider source
  (GitHub Issues, Jira, ...) `unsupported`; each carries a `detail` sentence.
- **Cost:** the server measures on the blocking pool. Nothing polls it. The web client
  requests it once when a project is first shown (for the shell warning) and once each time
  the statistics view opens.
- **Proactive warnings (HS2-P1GYWH):**
  - `hotsheet doctor` prints a `Repository size:` line for the registered checkout of
    `--project` (default `.`), or for the store alone when no checkout is registered. Each
    repository over a limit gets its own line. Over the 10 GB hard limit is an issue (`  !`,
    nonzero exit) because GitHub rejects the push. Over the 5 GB soft limit is a
    `  warning:` that does not fail doctor.
  - `hotsheet sync` measures the store's git objects (one `git count-objects`, no attachment
    walk) before and after a sync that pulled or pushed. It prints a `warning:` to stderr
    only when the level rose across a threshold, so a repository already over a limit is not
    re-announced on every sync.
  - The server's background sync loop does the same for every hosted store (HS2-KKFEY5).
    It records each store's level when it first sees the store, measures again after
    every pass that reached the remote (`Synced`, or `UpToDate` after the store's own
    best-effort autocommit push already published the growth), and keeps the last level per store in memory. When the level
    rises, it logs a warning and publishes one replayable `repository_size` change event
    per checkout linking the store (`id` = checkout id, `slug` = the new level,
    `message` = the warning). A drop lowers the remembered level, so a later rise is
    announced again.
  - The web project shell shows a persistent warning strip while any repository is over a
    limit (see [06](06-clients.md) "Repository size").

The server also samples **its own host's health** (disk with a time-to-full projection, memory
pressure, CPU, sleep risk, network, thermal) on a server-local cadence and publishes each
threshold crossing as a replayable `host_health` change event (`store` empty, `id` = signal,
`slug` = status, `message` = reason code); clients re-read `GET /host-health` on each one. See
[host-health](host-health.md) (HS2-DTAVQA).

A change to the machine-wide **standby settings** is published as a replayable
`standby_settings` change event (`store`, `id`, and `slug` empty). `PUT /standby-settings` emits it;
`hotsheet-cli settings set standby.*` makes every running server emit it through
`POST /standby-settings/changed`. Clients re-read `GET /standby-settings` on each one
([34](34-glance-surfaces.md) §34.5, HS2-A5BTTK).

Historical cumulative-flow data is explicitly reported unavailable because current ticket
files do not preserve status transitions.
The CLI exposes the same live feed through the selected `-C` store's running server:

```sh
hotsheet ticket-flow
hotsheet live-state [--all]
hotsheet live-history [--hours 12]
hotsheet ci report --status success --branch main --sha <sha> --run-url <url> [--checkout <ref>]
hotsheet ci clear [--checkout <ref>] [--reported-at-ms <ms>] [--branch <name>] [--workflow <name>]
hotsheet activity --ticket HS-7f3k9q --min-importance high --limit 20
hotsheet notifications list --checkout web --recipient reviewer@example.com
hotsheet notifications ack <notification-id>
```

All five print JSON and use the server's loopback secret. `live-state` prints the selected
store's live snapshot from `GET /live-state`, or every hosted store's with `--all`
([32](32-notifier-plugins.md) §32.8.3, HS2-JTTQMY). `live-history` is the exception that needs
no server: it reads the selected store's recorded state transitions (`metrics/local/live-history.jsonl`)
and tickets, and prints the segments and completions of the last `--hours` (1–168), as
`GET /live-history` serves them ([34](34-glance-surfaces.md) §34.8, HS2-9AN4DN). `ci report` posts a CI
run a local tool observed to `POST /checkouts/{reference}/ci-status` for `--checkout` or the checkout of
the current directory, and prints whether it applied. The server stores one run per checkout, branch,
and workflow and publishes finished runs and verified active runs through live state's `ci_runs` and `ci` ([32](32-notifier-plugins.md) §32.8.5, HS2-M8HHEA, HS2-D3JJ49). `ci clear`
forgets runs stored for that checkout through `DELETE` on the same route: every run, or only those
matching `--reported-at-ms`, `--branch`, and `--workflow` when given, and prints whether it cleared and
the runs left (HS2-7PSBHQ, HS2-D3JJ49). Activity accepts `--session`;
notifications can filter by `--checkout`, `--store`, `--ticket`, and `--recipient`.
An absent server fails with a start-server instruction. The ticket-flow summary covers
the selected `-C` store and activity uses that store's persisted rolling window: both read
`/stores/{store_id}/…`, so they work on the machine host as well as a per-store host, and a
store the host does not serve fails with the host's `404` (HS2-82A7A7). Notifications use
the server's bounded server-process feed. Acknowledgement uses the same id and
authorization as the web client. A checkout read includes notices for its linked stores and
filters recipient-scoped records by that checkout's Git user identity (HS2-ZP869N). Each
record includes creation time. New records and acknowledgements emit live change events,
including ordered content-free nudges on the checkout-bound host channel (HS2-5K3XFW,
docs/40 §40.10). Assignment, review, and attached terminal OSC 9 messages enter this feed. Repeating an
unacknowledged dedupe key reuses the record without emitting a second arrival.

Checkout-scoped ticket usage is exposed at
`GET /checkouts/{checkout}/tickets/{ticket}/usage` (HS2-ZA7W6E, HS2-J14225): the ticket's
attributed AI usage events in time order plus the settled rollup's per-ticket cost and
rolled-up-through day from the owning git store (`docs/14` §14.5). A ticket on another
provider yields an empty history; an unknown ticket is `404`.
Native Claude terminal hooks report prompt and turn-end boundaries to the authenticated
`POST /terminals/{id}/claude-turn` route (HS2-W2GNTT). The route accepts only the
currently connected Claude session. Its first boundary starts a follow of the session's
transcript that records each assistant response's numeric usage as it completes, with
the unique live ticket claim captured at prompt time; turn end records the last response
(`docs/14` §14.5, HS2-SSMDQ1). Each response is recorded once by message identity, so
repeated hooks and transient failures never count it twice (HS2-F8578J). A terminal with no reported AI session (as
after a server restart, when the broker kept the terminal) gets `409` with code
`claude_session_not_connected`; the hook then re-sends its `SessionStart` connection report
and retries once. A different session's report stays a plain `409` (HS2-SSMDQ1). A
permission ask that names no session (Codex's hook) keeps the session the same agent's
`SessionStart` reported, so its rollout watch keeps running.

Checkout-scoped code review is exposed at
`GET /checkouts/{checkout}/tickets/{ticket}/code-review`. Discovery walks at most the
newest 2,000 reachable commits, returns each commit's subject and full message body, and
associates a commit when the ticket slug is a bounded token in its subject or an explicit
`Refs:`/`Refs …` line containing one or more ticket slugs. Ordinary body mentions remain
cross-references, not ownership.
Ticket discovery also makes a second bounded scan of commits on local branches and other
worktrees' detached `HEAD`s that the checkout's `HEAD` does not contain (worktrees share
one ref namespace), so ticket work done in another worktree is visible before it is merged
(HS2-0WZRK5). Each such commit carries `unmerged: { branch?, worktree? }` naming the local
branch and the worktree directory that has it checked out; unmerged commits are listed
first. Their ranges join only parent-linked commits from the same source, and the
changed-files summary stays on the merged commits when any exist (otherwise the newest
unmerged source's run). Launch validation accepts them exactly like merged commits.
The changed-files summary and file launches cover only the ticket's own commits
(HS2-F10Y9P). The summary's commits split into first-parent runs: a run continues
while exactly one ticket commit has the previous one as its first parent, so another
ticket's interleaved commit always ends a run. Runs are ordered by
`git rev-list --topo-order`, not by commit time, because rebases and clock skew can
misorder dates. Each run is diffed from its oldest commit's parent to its newest commit,
and the per-run changes compose by path: added then modified stays added; added then
deleted drops out; modified then deleted is deleted; deleted then added back is
modified; a rename chain keeps its first origin; a renamed path deleted later reports
its origin deleted. A one-run ticket keeps the plain diff unchanged. A file launch
starts one `git difftool` per run that changed any requested file, oldest run first,
each over that run's own base, tip, and run-local names, so no launch diffs across
the gap. A one-run ticket still opens one launch over exactly the requested paths.
Commit, range, and compare review, and file validation against the returned `files`,
are unchanged. The
ticket-list commit indicator counts unmerged work too; the repository browser stays on
`HEAD` history.
After a reviewed integration reaches remote main, `scripts/integration-record.mjs`
records the provider-qualified ticket, operation, worker commits, shipping commits,
branch and verified remote tip under the checkout's Git common directory
(`hotsheet-integrations/`; HS2-39D5YS). Retained non-branch refs keep source
objects reviewable after worker-branch cleanup. Code Review suppresses only
explicitly mapped originals, includes the recorded shipping commits even when
their messages differ, and keeps later branch work pending. A checkout behind
the recorded remote main tip reports that state separately. Replaying the same
operation is idempotent; a changed mapping requires a new reviewed operation.
Matching commits linked by first parents form reviewable ranges without spanning
unrelated work, newest range first; adjacency in the date-ordered log never joins them,
so a range across merge history excludes another ticket's commits (HS2-0WPFZV). The
response also reports the checkout's Git `diff.tool`. The matching `POST` accepts only a
single commit or adjacent range returned by a fresh discovery, rejects arbitrary refs,
and starts `git difftool --no-prompt` with an argument array in the registered checkout.
The repository-review endpoint additionally accepts two distinct, exact commits from a
fresh repository discovery for an A/B comparison. Repository commits selected from any
page are revalidated as full reachable commit IDs before launch; the ahead-range target
must still exactly match current repository metadata. The client never receives a
program path or executes a review command itself.

Project command settings use exact `program` + `args` arrays. `/commands` only starts a
configured id; requests cannot supply arbitrary shell text. Programs run as owned Jobs
(HS2-YT619Z), with the Jobs resource's bounded stdout/stderr feed and cancellation.
Direct shell/AI runs and shell/AI launch receipts keep the bounded legacy history. `/notifications` persists a
bounded server-process routing feed with checkout/store/ticket targets, deduplication, and
acknowledgement while also publishing live events. `/tts/synthesize` accepts text,
provider id, and voice only; provider adapters and their credential resolution remain in
the server process. `/tts/providers` lists configured server adapters, and
`/tts/voices?provider=<id>` lists one adapter's voices as `{name, lang}` entries (an
adapter that cannot list voices returns an empty list; an unknown provider is 404 and a
failed listing 503, HS2-CEZVSE). On macOS the server supplies `macos-say`, passing
narration through stdin and converting the temporary audio to WAV; the temporary files
are removed after the response is built. Its voices come from `say -v '?'`, parsed by
`tts::parse_say_voices`. `GET`/`PUT /announcer/settings` read and write the machine-wide
Announcer Highlights switches `{ai_importance, ai_rewrite}` (both default on; a `PUT` body may
name either), which decide whether ticket milestones are scored and worded by the person's AI
tool or by rules and templates (HS2-G3HJZH, `docs/15` §15.6.1).

#### Route reference: runs, views, lifecycle, bridge probe, announce

All routes below sit behind the loopback secret (`X-Hotsheet-Secret`) like the rest of
the authenticated API. Unscoped forms act on the server's primary store; the
`/checkouts/{reference}/…` forms act on a registered checkout and return 404/400 for an
unknown reference. Provider and GitHub sign-in routes are listed in
[16-external-sync-interface.md](16-external-sync-interface.md) §16.8.

| Method | Path                                                                           | Request                                                                             | Response                                                                                                                                                                                             |
| ------ | ------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `POST` | `/commands/{id}/run`, `/checkouts/{reference}/commands/{id}/run`               | Optional scoped program body `{ticket: {connection_id, native_id}}`                 | `202` JobView for a program, CommandRun for a direct shell/AI run. `400` invalid or unknown definition, `404` unknown qualified ticket, `409` Job state/storage conflict.                            |
| `GET`  | `/command-runs`, `/checkouts/{reference}/command-runs`                         | —                                                                                   | `200` legacy direct shell/AI runs and launches (newest 50 finished plus every running, HS2-PAG7HG). Programs use the checkout Jobs resource.                                                         |
| `GET`  | `/command-runs/{id}`, `/checkouts/{reference}/command-runs/{id}`               | query `after=<line cursor>` (legacy output only, default `0`)                       | `200` JobView for a program Job id, or legacy CommandRun with stdout/stderr lines after the cursor. `404` unknown or evicted id.                                                                     |
| `POST` | `/command-runs/{id}/cancel`, `/checkouts/{reference}/command-runs/{id}/cancel` | —                                                                                   | `200` JobView with a cancellation request, or cancelled legacy CommandRun. Settled runs return unchanged. `404` unknown id or wrong checkout, `409` conflict.                                        |
| `POST` | `/commands/{id}/launches`, `/checkouts/{reference}/commands/{id}/launches`     | `{kind: shell\|ai, ticket_id?, ticket_slug?, tool?, terminal_id?, terminal_label?}` | `201` a completed run carrying `launch`; `400` for an unknown command, a program command, or a kind that does not match the command (HS2-PWNPM2)                                                     |
| `GET`  | `/views`, `/checkouts/{reference}/views`                                       | —                                                                                   | `200` array of custom views from settings                                                                                                                                                            |
| `PUT`  | `/views`, `/checkouts/{reference}/views`                                       | JSON array of custom views (replaces the whole list)                                | `200` the saved array; `400` on validation failure. Emits a `views_updated` event on the tickets channel                                                                                             |
| `GET`  | `/lifecycle/quiescence`                                                        | —                                                                                   | `200` `{quiescing, report}`; `report.quiescent` says whether all server-owned work is idle                                                                                                           |
| `POST` | `/lifecycle/restart`                                                           | —                                                                                   | `202` `{restarting: true}` and the server shuts down for its supervisor to restart; `409` `{error, quiescence}` when work is active (nothing is interrupted) or a restart is already being evaluated |
| `GET`  | `/permissions/bridge-probe`                                                    | —                                                                                   | `200` `{bridge_reachable: true}`; `503` while stopping. Read-only: it never announces a session or changes a terminal's AI connection state                                                          |
| `POST` | `/announce`                                                                    | `{message, store?}` (`store` = store URL id, default the primary store)             | `204`; `400` for an empty message. Broadcast to live channel subscribers only — not persisted or replayed                                                                                            |

Configured program runs start with `POST /commands/{id}/run` (or its checkout form)
and return an ordinary owned `JobView` of kind `project-command` (HS2-YT619Z,
[33](33-jobs.md) §33.18). Each start creates an independent Job. Its `job_key` is
`project-command:` followed by the lowercase SHA-256 of the UTF-8 configured id.
Definitions return that derived key for programs, regardless of whether `kind` is
explicit. The key stays stable across title/argv edits, is omitted from shell/AI
responses, and is ignored on settings writes. ETags still describe persisted definitions.
Use `/checkouts/{reference}/jobs` and its feed/cancel resources for a program. Its exit
code is `outcome.refs.exit_code` when available. The owned runner stops the process tree
when the leader exits or cancellation is requested and drains the streams before the
terminal outcome (bounded to two seconds, with `feed_incomplete` if the drain fails).
Only failure or loss raises a notification for this Job kind. Native `jobs_changed`
invalidations, leases and retention are shared with other Jobs. A running server-owned
program is a `jobs` quiescence blocker; direct legacy runs remain `commands` blockers.

A scoped caller in a real ticket context may explicitly send its qualified ticket link.
The server verifies the source belongs to the checkout and resolves the exact native
record. Normal sidebar and context-free headless starts omit it. The existing ticket
session-start and intake automation paths start AI sessions, so they keep their AI launch
records. A linked program Job's content-free result is delivered by the shared result
queue in §33.17, including external providers (HS2-GM3FJJ). Unscoped program compatibility
routes use the primary store's path identity and accept no ticket link, without guessing
which code checkout consumes a linked store.

Shell and AI commands in the graphical client launch a terminal or AI session. The client
records each launch with `POST /commands/{id}/launches`: its `CommandRun` completes
immediately, has `started_at`, and `launch` names the terminal or queued ticket and AI tool.
Direct legacy server runs retain their cursor-addressable output and completion-after-drain
behavior (HS2-WDNJ0X). Their bounded, project-scoped in-memory history and `command_updated`
events remain (HS2-PWNPM2). The local project bridge scopes the command and Jobs requests to
the project's checkout.

> **Status: v1 built (HS2-7).** `crates/hotsheet-server` — axum HTTP REST
> (`/health`, `/tickets` list/create, `/tickets/{id}` get/patch,
> `/tickets/{id}/close`) + real-time channel push (`/rt/{channel}/ws`), over the shared engine
> `ops`, with **Tier 0** auth (`X-Hotsheet-Secret`) on loopback and **Tier 1 mTLS**
> (per-project CA + per-device client certs, HS2-VT3JMF) on off-loopback binds — see
> §4.6. It serves reads from the **SQLite/FTS index** (HS2-5)
> and owns the **filesystem watcher** (HS2-6) that reindexes changed files + emits
> change events, so a CLI/git edit shows up live. Terminal hosting, detached broker
> integration, lifecycle/discovery, and the long-poll fallback are also built. MCP is a
> separate shim, not served here (§5.8).

On Windows, terminals use the server's in-process manager (HS2-2TD7M7). The Unix
detached broker is unavailable there, so terminal sessions do not survive a server
restart. Startup reports which hosting mode is active; invoking the broker process
on Windows fails explicitly. Windows credential-cache routes remain available.

`GET /health` is intentionally unauthenticated and carries a non-secret protocol identity:
`generation: "hs2"`, `api_version`, ticket prefix, and store schema. An HS2 MCP HTTP
backend that receives 401/403 probes this marker so it can distinguish a bad HS2 secret
from an HS1/wrong-service endpoint instead of giving generic credential advice
(HS2-8H8BQM). A 403 whose JSON body carries a `code` (such as `permission_required`
with its `request_id`) is a refusal, not an authentication failure: the backend passes
it through whole and probes nothing (HS2-APSPVP).

`/health` also reports the primary store's healthy `tickets` count and its unparseable
`corrupt` files (HS2-PRVPCQ). That listing parses every ticket file, so it never runs on
an async request thread and never makes the probe wait on a large or blocked store
(HS2-9PPDR1): it runs single-flight on the blocking pool (concurrent probes share the scan
in flight) and is awaited for at most 250 ms. The additive `listing` field says where the
counts came from: `"fresh"` (a scan finished within the budget), `"cached"` (the scan is
still running; these are the last completed scan's results), or `"index"` (no scan has
completed yet; `tickets` is the index's row count and `corrupt` is empty). Every other
field keeps its wire shape.

A thin binary that wraps the core and is the **always-on service** every GUI talks
to — **local use included**. It runs completely independently of any client (a
chartered goal, made absolute by the maintainer 2026-08-19: there is no
embedded-in-client mode). One instance per machine serves all local projects.

Responsibilities:

- **HTTP REST** for CRUD + query (JSON, not HTML — the client/service split).
- **Real-time channels** (`/rt/{channel}/ws`, with the genuine long poll
  `/rt/{channel}/poll`) for live push: index changes, claim/lease events, terminal
  streams, permission prompts ([40-realtime-channels.md](40-realtime-channels.md)).
  They are the only change transport: the legacy `/ws/sync` socket and `/ws/poll`
  replay were removed with no compatibility period (HS2-WFNQKA, docs/40 §40.21).
  Watcher events enter the same change ring as API mutations, and the channels mirror
  every ring event with its monotonic `cursor` and the ring's `epoch` (§40.9). A
  restarted server uses a fresh epoch even when its cursor reuses the old number
  (HS2-BMBWF9).
  Every authenticated HTTP response carries `X-Hotsheet-Change-Cursor`, the change-ring
  cursor read before its handler ran (HS2-SQKJYG). A change after that cursor may be
  missing from the response, so a client whose read was stamped below its stream's
  handshake replays exactly that gap from the checkout-scoped tickets channel
  (`ring_epoch`/`ring_after`, HS2-X5ARXN) instead of reading again.
  The same responses list the header in `Access-Control-Expose-Headers` (HS2-M0EWHK).
  This names a header the browser can read after an independent origin grant.
  The [browser origin policy](#462-browser-origin-policy-hs2-2gre9m) defines the supported topology.
- **MCP** endpoint(s): the `hotsheet_*` tool surface for AI tools
  ([05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.8).
- **Owns the filesystem watcher** (→ incremental reindex) and the **terminal/PTY
  manager** (both need a persistent host).
- **Hosts client-owned AI connections.** `POST /drive/connections` prepares or attaches
  a project/tool connection through the shared `SafeTrigger`. Checkout drives bind to
  the checkout's explicit default ticket source (or a requested `source`); an ambiguous
  checkout must choose one, and providers without local activity persistence fail with an
  explicit capability error. Native activity, usage, and turn events are then recorded and
  identified against that linked source rather than the server's unrelated default store. `POST
/drive/connections/{id}/turns` sends a free-form turn and resumes the retained tool
  session; and `/interrupt` exists as an advertised connection action only when the
  concrete drive implements interruption. `GET /connections` reports state, session,
  errors, and semantic actions; `GET /drive/sessions` lists machine-local resumable
  sessions for the project. Busy/idle transitions emit replayable `drive_updated`
  events over WS/long-poll, so clients never poll connection state once per second
  (HS2-5DGFG2).
- **Tiered auth** (§4.6).

Stack (Rust recommendation): `axum` + `tokio`, `tower` middleware for auth/rate
limiting, `rusqlite` for the index, `notify` for watching, `portable-pty` for
terminals. Runs as plain HTTP on loopback by default; an off-box `--bind`
defaults to mTLS, while an explicit `--remote-transport` may select HTTP or
server-only HTTPS with paired sessions (HS2-W4JJJE).

### 4.3.1 Lifecycle — independent, auto-started, survives the client

The server's life is **decoupled from any client's** (maintainer requirement,
2026-08-19):

- **Started explicitly** by `hotsheet serve`, **or auto-started by a client.** When
  a client (Tauri, SwiftUI macOS) launches and finds no server, it **spawns one
  detached** — not as a child tied to the app's lifecycle, but as a background
  process (double-fork / `setsid`, or a launchd/systemd user service) — then
  connects over HTTP/WS.
- **Survives the client closing.** Because it's detached, quitting the app leaves
  the server running (in-flight AI work, terminals, and the watcher keep going).
  This is the whole point of the separation and the direct reversal of HS1's
  Tauri-sidecar model, where the server died with the app.
- **Join-don't-collide.** A per-project lock (index writer) + a global instance
  file (`${HOTSHEET_HOME:-~/.hotsheet2}/instances/<project-id>.json`, holding the port) lets a second launch — a CLI,
  another client, a second app window — **discover and join** the running server
  instead of starting a duplicate. Carried over from HS1's instance model, minus
  the DB-lock recycling complexity (there's no DB cluster to protect, only the
  disposable index).
- **Supervised, not owned.** A client may _supervise_ the local server it started
  (restart it if it crashed, surface its health) but never _owns_ it — any client
  can attach to a server another client started, and none closing it takes it down.
- **Shutdown is explicit** — `hotsheet serve --stop` / a tray/menu "Quit server"
  action / OS service stop — never an implicit side effect of a client exiting. Server
  shutdown preserves broker-hosted terminals by default; the project-scoped destructive
  variant is `hotsheet serve --stop --kill-all-terminals`. A server launched by the pinned
  production host (`launcher` = `local-host-snapshot`) is refused by an ordinary stop and
  needs `--force` while that host runs (HS2-9AWEX5, HS2-FDTZX3).
- **On iOS** there is no local server to auto-start (background-execution limits
  make an independent daemon impractical); iOS connects to a _remote_ server on a
  Mac. See [06-clients.md](06-clients.md) §6.4.

**Built (HS2-59, server-side; HS2-5A01DC/HS2-4072GM, CLI and client supervision):**
`hotsheet-server::lifecycle` implements the
machine-local **instance registry** (`${HOTSHEET_HOME:-~/.hotsheet2}/instances/
<project-id>.json` — not `~/.hotsheet`, which HS1 owns, HS2-104), **discovery**
(`find_instance`, validating the recorded pid is alive so a crash leaves no false
positive), the **per-store index-writer lock** (a second server is refused / told to
attach; a stale lock from a dead server is reclaimed). Taking, reclaiming, and releasing
that lock is atomic across processes (HS2-585JCP): each step runs under an OS advisory
lock on a persistent `<project-id>.lock.mutex` file. Lock contents are published by
temp-file rename, so a reader never sees an empty file. A fresh empty or garbage lock
file counts as another server starting, and goes stale after 5 s. A server drops only
a lock that still names its own pid. So simultaneous starts leave exactly one registered
server, and every loser exits. Then **stop** (`hotsheet-server
--stop` → SIGTERM). `serve` takes the lock, writes the instance file (removed by a
guard on **graceful shutdown**: SIGTERM/Ctrl-C), and if a live server already serves
the store it **prints how to attach and exits** instead of duplicating. E2E-verified.
On native Windows (HS2-AMAQSV), liveness opens the process and polls its exit state, the
registry mutex is a `LockFileEx` lock, and stop terminates the process, because a
windowless server has no SIGTERM. Stop waits (bounded) for the terminated process to exit,
then removes the instance file and writer lock it could not remove itself, only while they
still name that server, so a reused pid never reads as the stopped server (HS2-K0T4GR).
The CLI and the server share this probe (`hotsheet_cli::process_liveness::pid_alive`,
HS2-W7E2MJ). The CLI once had copies that called every Windows server dead, so
`checkout remove` skipped the running server and its open-project refusal.

The web host has a separate discovery record, `${HOTSHEET_HOME:-~/.hotsheet2}/client.json`,
containing its local `url`, `pid`, and start identity. It points to the browser client, while
the per-store instance records above point to the machine API server. External local tools
can combine that client URL with the ticket deep-link route in [06-clients.md](06-clients.md)
(HS2-RVSPQ9).

**CLI host discovery (HS2-VG3E8N).** The desktop app and headless launches run one machine
host anchored on `${HOTSHEET_HOME:-~/.hotsheet2}/server-bootstrap.hs2`, so its instance
record is keyed by that anchor, not by any project store. Every CLI command that talks to the
local server resolves its host through one helper, `external_launch::discover_local_host`:

- Host-wide commands (`remote sessions status|approve|reject|update|revoke|revoke-all`,
  `lifecycle status|restart`) use the machine host first, then a host started on the
  selected store with `hotsheet-cli serve`.
- Project commands (`live-state`, `commands`, `terminal open`, `terminal message`, `terminal feedback-primary`, `ci report`, `ci clear`,
  `notifications`, `ticket-flow`, `activity`, and the sync kick after a write) use a host anchored on the selected store
  first, then the machine host. `ticket-flow` and `activity` name the selected store in a
  store-scoped route, so the machine host reads the project rather than its bootstrap store
  (HS2-82A7A7).
- Host-wide commands need no store: without `-C`, a store link, or `$HOTSHEET_STORE` they
  still reach the machine host.
- A stale record (its pid is gone) does not count as a host. With no live host the error
  names the machine host and `hotsheet-cli serve`, and lists each record it looked for.

**Shutdown is bounded (HS2-W1KJR4).** The first SIGTERM/Ctrl-C (or an accepted quiescent
restart) enters a _stopping_ state. The listener stops accepting on both the plaintext
and mTLS tiers, and long waits end at once:

- a parked `POST /permissions/ask` answers `503`, so the permission hook falls back to the
  tool's native prompt, and its pending prompt is removed;
- an idle `GET /rt/{channel}/poll` returns its normal empty reply.
- the Jira write-behind dispatch loop, the notification router and the automatic grouper
  end (HS2-SDDD2A), as the unhost sweeper already did (HS2-CT4RBG).

Open connections then get a drain of 5 s (the hidden `--shutdown-drain-ms` flag changes it
for tests). The process force-exits when that deadline passes or a **second** stop signal
arrives. On every path it first releases each hosted store's instance file and
index-writer lock explicitly, so a stuck connection can no longer leave a dead URL
registered. After a clean drain, a watchdog thread also bounds any leftover blocking
background work. Dropping a store's file watcher never waits for its native stream to stop:
on a loaded Mac `fseventsd` can hold a stop for tens of seconds, so the stop runs on its own
thread and the exit no longer sits out the watchdog (HS2-R72NB4). AI-tool discovery (the startup catalog warmup and `GET /ai-tools`) runs its
tool probes on a detached thread rather than Tokio's blocking pool, because a dropping runtime
waits for every blocking task: a stop that lands while an installed tool's `--version` or
model probe hangs exits promptly instead of waiting out the drain (HS2-NPBZJ9). Each such
probe is itself bounded (HS2-BH3M53). It runs in its own process group with a 5 s deadline
(the hidden `--ai-probe-timeout-ms` flag changes it for tests). A probe that misses the
deadline is killed with everything it spawned, and that tool falls back to its manifest catalog,
so a hung tool can no longer hold the shared catalog lock that `/ai-tools`, `/ai-settings`,
and terminal-launch validation wait on. A stop kills every in-flight probe and refuses new
ones, so no probe child outlives the server. The short-lived `codex app-server` that lists
Codex's models is a probe too (HS2-BJ7A59): it leads its own process group, is killed and
reaped when its listing returns or times out, at the probe deadline, or when the server stops,
while long-lived drive sessions keep their own lifecycle. Every probe child, the app-server
included, is spawned and registered in one step against the stop, so a stop that lands
mid-spawn still kills it before the server exits (HS2-3EJNYY, HS2-F6S04C). A probe group is
signalled only while its leader is known to be unreaped, so a kill can never reach a pid the
kernel has handed out again (HS2-9820JG). When another owner holds the leader's `Child` (the
app-server's transport, which can reap it by observing its exit), the guard and a stop signal
the group only while holding that handle and only if it reports the leader still running, and
reap the leader through the handle instead of a raw `waitpid`.

**Owned servers stop with their owner (HS2-VQ8ZWT).** A process that owns a server,
such as a test harness or the scale-stress script, passes the hidden
`--exit-on-stdin-eof` flag and keeps a **pipe** on the server's stdin. When the owner
dies for any reason, even SIGKILL, the kernel closes that pipe. A blocking reader
thread sees EOF and begins the same bounded stop described above. No polling is
involved.

A Job monitor the server started on demand (HS2-DVJTQN) is a detached process, so it
outlives the server. The browser fixture's `stop()` therefore runs `hotsheet-cli job watch
stop` against the fixture home after the server exits and before it removes the home
(HS2-A15HW5). If the owner is killed before `stop()`, the monitor exits once the
fixture home is deleted (HS2-J8ZVCY, [33](33-jobs.md) §33.8). A runner killed before
its cleanup usually leaves the home behind as well, so the fixture also sets
`HOTSHEET_TEST_SERVER_OWNER_PID` (below) to its worker PID. The monitor inherits it
from the server and exits when that worker does (HS2-PGA8Z8).

The flag is safe even when the dead owner also held the server's stdout and stderr:
shutdown diagnostics never panic on a broken pipe, and the reader begins stopping
before it logs anything.

The watched pipe is never handed to the server's children (HS2-ME31D0). On Windows the
reader keeps a synchronous read pending on it, and a child that inherited it (every `git`
the server runs) blocked in its runtime start-up until the owner exited. The reader therefore
owns the original handle, made non-inheritable, and the process's standard input becomes
`NUL` before any child is spawned: the server takes it right after parsing its arguments,
before the terminal broker, sync, automation or any configured command can start
(HS2-JS6WAG). `crates/hotsheet-server/tests/stdin_eof_git_children.rs` asks for repository
status while the owner holds stdin, and the Windows-only `lifeline_tests` in
`crates/hotsheet-server/src/main.rs` check that no child holds the pipe's read end and
that a child started while a read is pending finishes.

Detached bootstrap servers launched by tests cannot use stdin ownership because the
short-lived CLI launcher closes stdin first. Those fixtures set
`HOTSHEET_TEST_SERVER_OWNER_PID` to their runner PID (HS2-BNGHKM). The server checks
that owner every 250 ms and begins the same bounded stop if it exits, including when
the runner is killed before teardown. A detached test broker using the same owner
also exits and removes its socket. Ordinary detached and pinned production hosts
do not set this test-only variable and retain their normal lifetime.
Browser fixtures set the value to `host`; their bridge resolves it to the current
host PID before launching the server, so each fixture's server and broker exit when
that host stops even if the larger test runner continues.

**Diagnostics (HS2-PD8NJ6).** Server stdout carries only the startup contract lines
(URL, `secret:`, `index:`, hosting summaries). Every other diagnostic is a `tracing`
event written to stderr by the binary's `fmt` subscriber, at `info` level by default;
set `RUST_LOG` (for example `RUST_LOG=debug` or `RUST_LOG=hotsheet_server=warn`) to
change the filter. Server events use a constant message plus structured fields
(`store`, `checkout`, `checkout_root`, `worker`, `terminal`, `ticket`, `error`) rather
than interpolated text, so logs can be filtered and parsed (HS2-79TVFH). Failures that are deliberately ignored carry a reason comment or
are logged rather than discarded with a bare `let _ =`. A comment on the discard's line or the
line above counts as the reason; library crates log with a crate-prefixed `eprintln!` until
the tracing adoption (HS2-74JG7Z). `scripts/swallowed-results.mjs` counts the production
`let _ =` / `expr.ok();` discards that carry neither, and
`scripts/instruction-policy.test.mjs` caps each file at its entry in
`scripts/swallowed-results-baseline.json`; a lower count must lower the entry, so the cap
only decreases (HS2-536K1P).

Detached client launches never pass this flag, because they must outlive their
client. Stdin on `/dev/null` would read EOF immediately, so the flag requires a held
pipe.
`hotsheet-cli serve` resolves the sibling `hotsheet-server` first, falls back to PATH,
requires its version to match the CLI, and forwards foreground/stop arguments with
clear missing-binary and mismatch diagnostics. Detached broker terminal hosting is the
normal server mode, so a stop or restart does not end PTYs; `--kill-all-terminals` is
accepted only with `--stop` and clears the selected project's retained terminals through
the existing broker protocol. New detached sockets use a short private per-user `/tmp`
namespace keyed by configured home and project, independent of `HOTSHEET_HOME` length;
non-socket state remains in that home. Live owned legacy sockets are still discovered.
Socket ownership, stale-path handling, and cleanup are described in [05](05-ai-tool-plugins.md)
§5.4. `hotsheet-cli serve --list` works without
selecting a store: it deduplicates registrations by server identity, health-checks live
processes with one patient `GET /health` probe (1 s connect, 3 s whole request, matching
the web bridge's first probe, so a live server on a busy machine is not labeled
unhealthy; HS2-H4CBZ5), labels stale/unhealthy/invalid records, lists every hosted store, and never
prints bearer secrets. Every registration a server writes also carries its `launcher`
label, `build_revision`, and `executable` path (HS2-GWFEAA): the binary takes
`--launcher <label>` (or `HOTSHEET_SERVER_LAUNCHER`), the CLI passes `cli`, and the web
bridge passes `local-host-snapshot`, `stable-dev`, or `dev-bridge` for the host kind that
started it; `GET /health` and `GET /compatibility` report the same `launcher` and
`executable`, so a maintainer can tell at a glance whether the pinned LAN host's server is
the one running. `serve --list` prints those fields per server and prunes registration
files whose recorded pid is dead (invalid records are kept for inspection), and
`hotsheet-server --stop` prints the launcher and build of the process it signals.

**Jobs (HS2-5TC1GQ).** `hotsheet-cli job list` and `job show <id>` read the
machine-local Job store under `${HOTSHEET_HOME:-~/.hotsheet2}/jobs` as JSON, without
a server or a selected ticket store. Both take `--checkout <id, alias, or path>`
and default to the current directory; `job show --feed-after <seq>` adds a page of
the Job's feed. `job watch start`, `job watch stop`, and `job watch status`
manage the one background monitor that hosts watch Jobs for the machine; start
and stop are idempotent. [33](33-jobs.md) §33.8 owns the behavior. Commands that
report, run, cancel, retry, dismiss, and tail Jobs are HS2-V4Q2MA.

**CI gate (HS2-3R9V0R).** `hotsheet-cli job watch ci --commit <full-sha>` starts or
finds the GitHub Actions watch for a commit and makes sure the monitor runs.
`--repo <owner>/<name>` defaults to the checkout's `origin` remote, `--branch` to
`main`, and `--workflow` to `CI`; `--ticket <connection_id>:<native_id>` links the
waiting ticket, `--rewatch` watches again after a red or cancelled verdict, and
`--no-cancel` withholds the cancel action. `job watch gate --commit <full-sha>`
prints the gate (`pending`, `green`, `red`, `superseded`, `cancelled`, or
`unknown`) from the local Job store, and `--wait-seconds <n>` waits for a verdict
without polling. The monitor reads the provider with a token from `GH_TOKEN`,
`GITHUB_TOKEN`, or `gh auth token`; `HOTSHEET_GITHUB_API_URL` selects a GitHub
Enterprise Server API root. [33](33-jobs.md) §33.9 owns the behavior.

**Child-process diagnostics (HS2-GDCMXE).** `hotsheet-cli processes` reads the
machine-local `${HOTSHEET_HOME:-~/.hotsheet2}/processes` journal as JSON without a
server or selected store. Each tracked PTY, AI drive, discovery-probe, utility,
or detached external launch has a unique ID in addition to its PID, the
supervisor PID and label, a fixed purpose, project and session identifiers when
known, the supervising build revision when available, and observed start/end times
and exit reason. It stores no command, arguments, environment, output, or customer
content. The journal retains the newest 1,024 ended and 1,024 unresolved records
for at most 30 days, attempting a sweep on each new launch. A launch skips that
retention sweep when another journal writer holds the lock, so the supervisor can
continue to manage its child (HS2-YT619Z). Finishing a launch and the sweep
serialize through one process-shared lock file in the journal directory, so the first
observed exit reason wins (a waiter's `completed` racing a kill path's `killed`), and
finishing a launch the sweep already removed fails without recreating it. The command
lists every readable record; a damaged record is counted on stderr rather than hiding
the others, and the next successful sweep removes it (HS2-3EZ1GR). After a supervisor crash, a
record with no observed exit remains unresolved; it does not assert that the child
is still alive. The existing server instance registration supplies the server's
launcher and build identity when correlating a child with its host. HS2-G9TF60
adds Codex queue and daemon commands, CLI external/setup and migration children,
configured server commands, code-review difftools, repository open helpers,
Rulesync and guidance source probes, and the detached broker supervisor. A
detached launch stays unresolved until its supervisor observes an exit; the
record does not claim that the child remains alive. Identifiers are bounded record
content (ASCII alphanumerics and `-_.:`, at most 128 bytes), never path components:
a record's file is named only by its launch ULID. The journal refuses a path,
unicode, or free-text identifier rather than encoding it, so no machine-local path
enters a record. The supervisor's log line for a refusal names the refused field with
a fixed string, for example `invalid diagnostic identifier: project_id`, and never the
value; any other start failure logs only its error kind (HS2-NNA91A). A record's
`project_id`, when present, always means one thing (HS2-PZRQC9): the 16-hex project
id (`hotsheet_tls::project_id`) of the ticket store hosting the supervising Hot Sheet
server, which is also the file name of that server's instance registration under
`instances/`. It is never a checkout id. A terminal records it in both hosting modes,
the detached broker and the in-process `--no-terminal-broker` server (HS2-F0S155);
configured server commands record the hosting store's id for every checkout; and
`hotsheet-cli launch` records the machine bootstrap store whose server the tool routes
back to, with the launch's worker id as `session_id`. The record has no separate
checkout field: records are read strictly, and an older supervisor's retention sweep
removes a record it cannot read, so a new field would let older builds delete newer
records.

**Ownership-aware stop (HS2-9AWEX5).** `lifecycle::stop_decision` makes an explicit stop
refuse a server whose registration names the pinned launcher `local-host-snapshot` (the
production local host) while a pinned host holds a live owner lease (`instances/pinned-host.json`,
`lifecycle::PinnedHostLease`: unexpired and its pid alive; HS2-FDTZX3). Once that host has exited,
an ordinary stop stops the server and prints that its pinned production host is no longer running.
While the host runs, `hotsheet-server --stop` and `hotsheet-cli serve --stop` exit non-zero
without signalling, print the owner's pid and build plus the deliberate alternatives, and skip
`--kill-all-terminals` cleanup. `--force` (which requires `--stop`) stops it anyway, for
deliberate relaunches such as `npm run prod:rebuild`. Servers launched by `cli`,
`dev-bridge`, `stable-dev`, an unspecified launcher, or a legacy registration without a launcher
stop as before. The decision to isolate the production host this way rather than through a
second per-profile machine server, and the bridge-side half (dev hosts never restart a pinned
server; a pinned host takes ownership of one another host launched), are recorded in
[06](06-clients.md) under the local production host. The Vite platform bridge supplies the client-side half: detached
launch, health-checked discovery, and event-driven supervision after project-open, API,
or terminal-WebSocket failures. It never starts a duplicate beside a registered live
process; the server is already separate, so it outlives the client by construction.

Clients negotiate the protected `GET /compatibility` contract before relying on the
application API. It reports the HS2 generation, semantic application version, optional
build revision, inclusive API-protocol and store-schema ranges, server start time when
available, and lifecycle capabilities. Hard compatibility is based on protocol-range
intersection, not exact version or revision equality, so rolling compatible builds can
coexist. Local development builds hash the workspace Rust crate sources, manifests,
lockfile, and bundled plugin guidance at compile time and cheaply monitor them at runtime.
The binary's `--revision-status` command reports the same build/source status without
opening a store. The CLI and standalone migrator expose the same no-store probe so the
local host can verify each companion before using it for setup or migration. Each
binary also has `--build-revision`, which reports only the embedded revision without
hashing the source tree: the local host hashes the source once, through the first full
probe of a current candidate, and then compares each remaining candidate's embedded
revision with that result (HS2-7JGDCC). A stale candidate's source revision is not
trusted, because a binary built in another worktree hashes that worktree's source root, so
the next candidate runs its own full probe (HS2-02RXF1). The
handshake reports the built and current source revisions plus
`source_stale`; the client can therefore detect a detached server built before a
dependency change without treating unrelated Git commits as staleness. Explicitly
revisioned release builds omit local source probing, and an
unavailable source tree is not reported as stale. The `--revision-status` probe also
reports `source_unavailable_reason` whenever `source_revision` is null (an explicit
build revision, or the source root's I/O error). A Hot Sheet terminal never inherits
the host's `HOT_SHEET_*` build pins, so a `cargo build` inside one hashes its own
checkout or worktree (HS2-6C7NQ7); neither does any non-PTY process launched through
`hotsheet_ticketing::git::launch` (AI tools, configured commands, the terminal broker,
external apps, `hotsheet-cli launch`; HS2-CGVHTM). Missing or invalid metadata is an
explicit unknown state. The server advertises authenticated restart and quiescence only
with its admission gate active. A restart first refuses new mutations/background passes,
then proceeds only when mutations, sync/drive passes, Jira write-behind dispatch passes,
automatic-grouping turns (HS2-SDDD2A), commands, setup refreshes, AI turns,
permission requests, in-flight authentication flows, and server-owned terminals are
quiescent. A GitHub device flow counts only while it is pending and before GitHub's
`expires_in` deadline; denied, expired, failed, cancelled, and authorized flows never block,
and each check prunes overdue flows without a timer (HS2-NNWG8H);
broker-hosted terminals may survive the process replacement. The client uses this path for
protocol or store-schema upgrades and local-host build replacement only when both
capabilities are explicit, waits for the
old registration to be relinquished, and then supervises the replacement. Ambiguous writes
are never replayed across recovery. Remote restart remains a separately authorized concern.
Headless parity (HS2-10T048): `hotsheet lifecycle status` prints the selected store's
running server quiescence report (`GET /lifecycle/quiescence`), and `hotsheet lifecycle
restart` sends the same authenticated `POST /lifecycle/restart`. A busy server refuses with
its blocker message and keeps its work, so the command exits non-zero and is safe to repeat;
an absent server fails explicitly. The CLI never stops the process itself. Saved command-run
cancellation is already headless through `hotsheet commands cancel <checkout> <run>`.
If a registered local process remains alive but cannot answer its health probe, automatic
supervision preserves it instead of launching a duplicate. The local client may offer an
explicit recovery action that rechecks the complete registered process identity, requests
graceful termination, and escalates to a forced stop only while that exact process remains
registered; it then supervises a healthy replacement. This action is never exposed by the
remote server API.

The headless CLI's `compatibility --json` response also includes
`setup_assets_fingerprint`, a SHA-256 digest of every embedded first-party plugin setup
asset. The source-backed web development bridge calculates the same digest from its live
`plugins/` tree before project-open refresh, bootstrap, or post-import setup. A missing or
mismatched digest stops before any setup mutation and tells the developer to run
`cargo build -p hotsheet-cli`; project open awaits this gate so the diagnostic is visible
instead of being discarded by a background refresh (HS2-EK0B1Z). The refusal never blocks
the project itself (HS2-0TXM8S): opening or restoring continues with the setup refresh
skipped, and the project carries `setupWarning`, shown as a dismissible **Project setup was
skipped** warning banner with the reason and fix. Bootstrap and post-import setup still stop,
because they would otherwise leave a project half set up. A refused config or instruction
file is the exception (HS2-DXTJ51): the server's project-open refresh reports that same file
in the notification inbox (HS2-52X9PN), so the bridge raises no banner for it and the file
shows once.

The open-time refresh runs in the background, so a user may delete the project folder
while it is still writing. Setup creates a missing directory inside the project one level at
a time from the existing project root and never recreates the root itself. A refresh that
loses that race fails quietly instead of rebuilding the folder with `.codex/` or
`opencode.json`, and the deleted project stays out of the remote project picker
(HS2-4YEA4M). The server also keeps the checkout root absent if it disappears
after project-open admission but before shared push-policy seeding or settings
migration (HS2-7EQSWX). An existing checkout still receives its settings directory
and migrated values. Machine-local targets outside the project, such as a client's
user config, still create their parent directories.

The stable local hosts (`npm run {prod,dev}:rebuild`) are deliberately pinned until the
user restarts them: the production host runs startup copies of its client bundle and
binaries (`HOTSHEET_LOCAL_HOST_SNAPSHOT=1`) and the stable dev server sets
`HOTSHEET_WEB_STABLE_DEV=1`. Template edits made in the checkout after such a host started are
expected drift, so a mismatched (but reported) digest silently skips the open-time refresh —
the pinned CLI would write older guidance — and no banner appears on any refresh or device;
the next deliberate rebuild/relaunch refreshes setup normally (HS2-A3C894, HS2-6VQ5RV).
Bootstrap and post-import setup still stop with a "restart the host" message. A missing
digest keeps the rebuild message.

Protocol ranges assume unsynchronized rollout. A non-intersecting range stops project API
use and identifies which side requires an update; exact build differences remain
informational. Store attachment is also negotiated before mutation: a server validates
metadata before registering a store, while `hotsheet-cli compatibility --json` reports
the schema the CLI creates and (with `-C`) the selected store's schema. A graphical
bootstrap compares those values with the active project's server range before creating
anything, so a newer CLI cannot leave an older detached server hosting a store it can
only fail to write later. Persisted-format compatibility is independently governed by
[19](19-format-compatibility.md): released readers permanently accept older released
ticket/store/project/settings fixtures, while newer incompatible markers produce a
specific upgrade-required result.

## 4.4 The CLI (`hotsheet-cli`)

A thin binary that wraps the same core for **direct-to-disk** operations, usable
with **or without** a running server. AI tools can use the CLI _or_ the MCP; humans
use it in a terminal.

The CLI sends tracing diagnostics to stderr at warning level by default. Set
`RUST_LOG` to change the filter. A failed best-effort run or gate event journal write
reports identifiers, its event kind, a stable error code and the process's failure count
(HS2-A7QXH9). Structured command results stay on stdout.

The [CLI/service parity audit](24-cli-service-parity-audit.md) maps current
high-level workflows across the three interfaces and tracks identified gaps.

> **Binary name (dev):** the compiled binary is currently **`hotsheet-cli`**, not
> `hotsheet`, to avoid colliding on `PATH` with a separately installed Hot Sheet 1
> `hotsheet` launcher on developer machines. The examples below use the conceptual
> `hotsheet` name; substitute `hotsheet-cli` when running against this repo's build.
> (A final shipped name is a release-time decision.)

Native profile bindings are managed on the current machine from any directory (HS2-AA5F0F).

```sh
hotsheet-cli native-auth-profile register codex work /path/to/codex-home
hotsheet-cli native-auth-profile register claude team /path/to/claude-config
hotsheet-cli native-auth-profile list
hotsheet-cli native-auth-profile unbind codex work
```

Register takes an existing absolute directory for the selected tool. An alias follows the
orchestration account identifier syntax. Hot Sheet reserves `default` and refuses a second alias
for the same directory within a provider, including that tool's current default
directory. Bundled tools declare native profile support in their plugin manifests
([05](05-ai-tool-plugins.md) §5.4, HS2-6HQ3TJ).
Re-registering the same physical directory at its existing path preserves its binding
generation. A replaced directory is unavailable even when its path is unchanged. Explicitly
registering the replacement or unbinding and registering again gives it a new generation.
Filesystems that cannot provide stable directory identity cannot be used for named bindings.

The command stores the association under the Hot Sheet machine home and returns the provider,
alias and directory availability. Directory availability describes filesystem identity, while
`provider-usage` reads the independently observed native profile's measurements (HS2-62M866).
A profile with no verified reading is unavailable. Bindings and generations are revalidated at
snapshot time, including immediately after unbind or a physical directory replacement.

Open an AI terminal in an explicitly selected named profile from its registered checkout:

```sh
hotsheet-cli terminal open --tool claude --native-auth-profile team
hotsheet-cli terminal open --tool codex --native-auth-profile work
```

`--cwd` selects a different launch directory. This uses `POST /terminals` with
`connect` and `native_auth_profile` and requires host access. An alias selects the verified
native directory for that tool, independent of orchestration's account labels. Claude requires
a compatible `auth status` home proof and enabled tool probes before a named launch. Setup for a
shared MCP configuration uses that selected profile's local MCP scope, keeping the project entry
portable. Its optional
status-line wrapper can then report the exact launched profile, as described in
[Host health](host-health.md#provider-allowances). Codex profile observation uses its own App
Server home proof. Neither command exports native directory paths or credentials.

Two families of commands:

**Ticket ops (direct to disk; server not required):**

```
hotsheet new "Fix dashboard flicker" --category bug --priority high --up-next
hotsheet ls --up-next --status started
hotsheet ls --max-confidence 69 --sort confidence   # low-confidence completions first (HS2-RD4M29)
hotsheet confidence-report [--json]        # reported confidence vs. later reopen/verified outcomes per band
                                           # (also GET /confidence-report, /checkouts/{ref}/confidence-report, MCP hotsheet_confidence_report)
hotsheet phase-report [--since D] [--until D] [--json]  # time per started_phase: wall vs. live-claim time (HS2-JS7E61)
                                           # (also GET /phase-report, /checkouts/{ref}/phase-report, MCP hotsheet_phase_report; HS2-8N7QZ2)
hotsheet digest --since 24h|7d|D [--until D] [--json]  # activity digest for a window: created, completed,
                                           # verified, new bugs, decisions; waiting on you and overdue now (HS2-D33WPH)
hotsheet checkout repo-size [ref] [--json] # git object + attachment sizes vs. GitHub's 5 GB / 10 GB limits (HS2-QF44T7)
hotsheet ls --text "flicker"              # text search via the local index
hotsheet edit HS-7f3k9q --group "Board drag"   # at most one group per ticket; a name resolves through the
                                           # checkout's group registry, an id is used as is; --clear-group removes it
hotsheet ls --group "board drag"          # also --has-group / --no-group; names ignore case and spacing
hotsheet ls --is started,needs-review     # web search is: states, all must hold (HS2-GSM9AG; MCP hotsheet_query `is`)
hotsheet groups [--json] [--all]          # groups in use: id, name, member count (also GET /groups, MCP hotsheet_groups);
                                           # --all adds registry groups with no members (HS2-GXKX1Q)
hotsheet group create "Board drag"        # find or create a registry group; prints its id (HS2-9KZSD4)
hotsheet group rename "Board drag" "Board DnD"   # one registry edit, no ticket changes; refuses another group's name
hotsheet group ungroup "Board DnD"        # remove every member (the registry entry stays)
hotsheet group merge <from-id> <into-id>  # fold a duplicate name created in another clone (HS2-9KZSD4);
                                           # --remove-source also deletes the source's registry entry (HS2-GXKX1Q)
                                           # several <from> groups merge one at a time (HS2-4RBNTY)
hotsheet group delete <id or name>...     # unassign every member, then delete the registry entry (HS2-GXKX1Q);
                                           # several groups are deleted one at a time (HS2-4RBNTY)
hotsheet milestones [--all] [--json]      # the checkout's milestones (HS2-9PYNCN, docs/38); --all adds closed ones
hotsheet milestone create "Toolchain 2.0" --due 2026-12-04 [--description-file notes.md]
hotsheet milestone edit <id or title> [--title …] [--due … | --clear-due] [--description-file …]
hotsheet milestone close <id or title> [--reason completed|not_planned]   # also `milestone reopen`
hotsheet milestone show <id or title> [--json]   # each write is committed in the checkout as it returns
hotsheet milestone delete <id or title>          # clears it from every ticket first (HS2-A820C1)
hotsheet milestone move-open <from> <to>         # relinks the unfinished tickets of <from>
hotsheet new "…" --milestone <id or title> [--due 2026-12-15]   # a title never creates a milestone
hotsheet --actor-role ai new "…" --on-behalf-of human   # an AI files a ticket a person asked for (HS2-BZQ5V6);
                                           # also provider-new; refused for any role but ai
hotsheet edit <slug> --milestone <id or title> | --clear-milestone [--due <date> | --clear-due]
hotsheet ls --milestone <id or title> | --has-milestone | --no-milestone [--due-before <date>]
hotsheet group migrate                    # explicit, idempotent: legacy group names -> registry ids
hotsheet show HS-7f3k9q
hotsheet attach HS-7f3k9q ./proof.png       # stable id + RFC3339 created_at
hotsheet attach HS-7f3k9q ./proof.png --json # [{"id":"...","filename":"proof.png"}]
hotsheet annotate HS-7f3k9q proof.png --file annotations.json # replace media annotations
hotsheet annotate HS-7f3k9q <attachment-id> --clear        # remove annotations
hotsheet edit HS-7f3k9q --status completed --note "fixed the pre-theme paint"
printf '%s' "$MARKDOWN" | hotsheet edit HS-7f3k9q --note-file - --note-kind feedback_needed
hotsheet edit HS-7f3k9q --blocked-by HS-abc123 --blocked-by HS-def456   # set blockers (slug|ULID)
hotsheet edit HS-7f3k9q --clear-blocked-by                              # remove all blockers
hotsheet edit HS-7f3k9q --add-blocked-by HS-abc123                      # add one blocker
hotsheet edit HS-7f3k9q --remove-blocked-by HS-abc123                   # remove one blocker
hotsheet batch HS-7f3k9q HS-abc123 --priority high --note-file update.md # one update, per-ticket results
hotsheet delete-note HS-7f3k9q <note-ulid>                                # remove a git ticket note
hotsheet claim-next --worker worker-1                       # self-select + claim + start
hotsheet claim-next --worker worker-1 --assignee me         # only my assigned tickets (or --unassigned)
hotsheet claim-next --checkout . --worker worker-1          # across every linked local store (HS2-7GG5PY)
hotsheet claim HS-7f3k9q --worker orchestrator-1 --label Codex # exact claim + start (blocked too; prints the reason)
hotsheet renew HS-7f3k9q --worker orchestrator-1             # extend active lease
hotsheet release HS-7f3k9q --worker orchestrator-1           # stop advertising work
```

`ls` queries one Git store. Use `hotsheet -C <store-path> ls` to select it,
or the checkout tickets API to query linked sources together (HS2-M0B4W2).

- `--claimed` and `--unclaimed` filter on the recorded claim holder. Use
  `--is active` to match a live lease. `--needs-review` and `--ai-created`
  use the same predicates as `--is needs-review` and `--is ai-created`.
- `--created-after` / `--created-before`, `--updated-after` / `--updated-before`,
  `--completed-after` / `--completed-before`, and `--verified-after` /
  `--verified-before` apply the inclusive lifecycle bounds from [docs/03](03-indexing-and-query.md).
  They accept a date or RFC 3339 timestamp.
- `--has-attachment` and `--has-media-annotation` select tickets with those
  properties. Repeat `--attachment '<pattern>'` to require a filename match
  for each case-insensitive pattern. `*` is the wildcard.
- `--collection queue|archive|trash|all` uses the existing collection filters.
  `all` excludes Trash. Add `--desc` for descending sort and keep the same
  `--sort` and `--desc` when continuing with `--page-after`.

Claim, claim-next, renew and release need the caller's own worker id: `--worker`, else
`HOTSHEET_WORKER_ID`, which a launched session sets. With neither the command fails with an
actionable error instead of sharing one default identity; the server and MCP tools refuse a
request without `worker` with 400, and the MCP server fills it from its own
`HOTSHEET_WORKER_ID`. `--lease-minutes` (MCP and HTTP `lease_minutes`) accepts 1 to 1440 and
defaults to 30; other values are refused, never an already-expired or overflowing lease
(HS2-1D5NM4).

`claim-next --assignee <email|me>` or `--unassigned` (MCP and HTTP `assignee` /
`unassigned`) scopes automatic selection by human assignment, so a person's agents drain
that person's queue (HS2-NHEJ10, [10](10-assignment-and-collaboration.md) §10.4).

```
hotsheet key set openai                    # hidden terminal prompt
printf '%s' "$PROVIDER_KEY" | hotsheet key set openai  # automation via stdin; never argv/settings
hotsheet key list                         # provider names only, never values
hotsheet providers --json                 # git + configured external connections/capabilities
hotsheet providers --linked --json        # only sources linked to the current registered checkout (HS2-J58Z4Y)
hotsheet github-sign-in                    # print GitHub device URL/code, then save a keychain reference
hotsheet github-connect acme/repo --credential github-app-<id> --checkout <checkout-id> --default
hotsheet github-connect acme/repo --credential github-app-<id> --attachment-repo acme/assets  # enable attachments
hotsheet provider-connect gitlab acme/app --credential gitlab-key --checkout <checkout-id> --default
hotsheet jira-sign-in --site https://acme.atlassian.net   # Atlassian OAuth 2.0 (3LO): print URL, read the pasted redirect, save a jira-oauth-* reference
hotsheet provider-connect jira APP --credential jira-oauth-<id>   # site and cloud id come from the sign-in (HS2-HP35HT)
hotsheet gitlab-sign-in --instance https://git.example.com   # GitLab OAuth (PKCE): print URL, read the pasted redirect, save a gitlab-oauth-* reference
hotsheet provider-connect gitlab acme/app --credential gitlab-oauth-<id>   # API root and bearer auth come from the sign-in (HS2-TQJBTF)
hotsheet provider-connect jira APP --credential jira-key --site https://acme.atlassian.net --email dev@example.com --checkout <checkout-id>
hotsheet provider-connect jira OPS --account jira-key --checkout <checkout-id>  # reuse a sign-in: credential, site, email
hotsheet provider-connect jira OPS --account jira-key --up-next-label ready-for-ai  # Up Next label (default up-next; HS2-W95F5Z)
hotsheet provider-attach-plugin example-ticket-source memory://sample --checkout <checkout-id>
hotsheet provider-get <plugin-connection> SAMPLE-1 --checkout <checkout-id>
hotsheet provider-attach github-main 42 screenshot.png log.txt   # upload through the provider (one batch)
hotsheet provider-ls github-main
hotsheet provider-get github-main 42
hotsheet provider-new github-main "Bug title"
hotsheet provider-edit github-main 42 --expected-token <opaque> --status started
hotsheet provider-delete-note github-main 42 <note-id> # requires note_delete capability
hotsheet provider-assign github-main 42 --to octocat # replace assignees where supported
hotsheet provider-restore <connection> <ticket-id> # git-backed, GitHub Issues, GitLab, or Jira Trash
hotsheet provider-report-not-working <git-connection> <ticket-id> --note-file report.md --evidence proof.png --expected-token <token>
hotsheet provider-report-not-working <plugin-connection> <ticket-id> --note-file report.md --evidence proof.png --checkout <checkout-id>  # installed source that advertises not_working_report (HS2-9953F3)
hotsheet provider-groups <connection> [--checkout <checkout-id>] [--json]                 # list a connection's groups by id (HS2-9953F3)
hotsheet provider-groups <connection> ungroup <group-id> [--checkout <checkout-id>]      # one provider mutation
hotsheet provider-groups <connection> merge <from-id> <into-id> [--checkout <checkout-id>]
hotsheet provider-outbox jira-main list          # queued Jira write-behind edits, via the running host (HS2-FGM2K4)
hotsheet provider-outbox jira-main retry <operation-id>    # idempotent: requeue a needs_attention edit
hotsheet provider-outbox jira-main discard <operation-id>  # idempotent: withdraw an edit that is not being sent
hotsheet provider-close github-main 42 --reason completed
hotsheet --actor-role ai provider-close github-main 42 --reason completed --commit <sha>  # AI: commits must be on the remote (HS2-Z0VYZ5)
hotsheet --actor-role ai provider-edit jira-main APP-7 --status completed --note-file done.md --note-confidence 85 --no-commit  # no code: records the opt-out
hotsheet provider-disable github-main           # temporary: no reads/writes, tickets hidden
hotsheet provider-enable github-main
hotsheet provider-remove github-main [--json]  # permanent, every project; the account stays signed in
hotsheet checkout remove-source web github-main [--json]  # this project only; deletes the connection if no other project uses it
hotsheet checkout remove <id|path|alias> [--dry-run] [--json]  # unregister a checkout; no-op when not registered (HS2-X4RZ73)
hotsheet checkout prune [--dry-run] [--json]  # unregister abandoned temporary checkouts (HS2-HM0Y6X)
hotsheet checkout source-color web github-main              # JSON: checkout_id, connection_id, effective color
hotsheet checkout set-source-color web github-main '#3b82f6' # set this project's source accent
hotsheet checkout set-source-color web github-main '#6b7280' # restore the default Gray mark
hotsheet checkout views web                # JSON: this project's saved views (HS2-JHHXJM)
hotsheet checkout set-view web docs --name Docs --query 'tag:docs AND is:open' # create or update; idempotent
hotsheet checkout remove-view web docs     # no-op when absent
hotsheet checkout review-source web <git-source-id> [--store <path>] [--yes] # review/record a Git store identity; writes only with --yes
hotsheet checkout repo-size web [--json]  # code repo + each store: git objects, attachments, GitHub-limit level (HS2-QF44T7)
hotsheet checkout repository-init web [--remote <url>] [--json] # Repository Status Initialize + Add origin headlessly; idempotent, never replaces origin (HS2-BHF2K5)
hotsheet account list [--json]            # machine-wide sign-ins, their sources, and the projects using each
hotsheet account backfill-logins [--limit 5] # resolve missing managed GitHub usernames in a bounded batch
hotsheet account sign-out github-app-<id> # refused while a ticket source still uses it
```

Ticket sources belong to projects and sign-ins are machine-wide accounts (HS2-SM9PM8, see
[16](16-external-sync-interface.md#project-owned-sources-machine-wide-accounts-hs2-sm9pm8)).
Source colors are also project-local: two checkouts linked to one connection may choose
different accents. Both color commands emit the same JSON object with `checkout_id`,
`connection_id`, and `color`; an unset color reads as Gray (`#6b7280`). The write command
accepts the same palette as the checkout color API and rejects an unlinked source or
unsupported value.

Saved views are the checkout's shared `views` setting, the same list the `/views` routes and
the web client edit. `set-view` matches ids ignoring case, keeps the stored id spelling and
name unless `--name` is given, and applies the route's validation (ids of letters, numbers,
and hyphens; unique names; a non-empty query). Notification rules name views by these ids
([32](32-notifier-plugins.md) §32.5).
`checkout remove-source`, `account list`, and `account sign-out` run the same workflows as
Project Settings → Ticket sources and App Settings → Accounts; like the other provider
commands they read this machine's one provider configuration, the same file the desktop
app reads, after merging any legacy copy of the `-C` store
([02](02-ticket-storage.md) §2.11.1, HS2-1M8E9D, HS2-7QPJ05). Listing accounts uses
the linked store's context and leaves checkout worklists and their indexes alone
(HS2-4DY08J). `providers` prints that file's path on its last line (`# configuration: …`).

`providers`, `provider-ls`, and `provider-get` leave checkout worklists and their
indexes alone (HS2-SCMVKB). The same applies when a gate reads its ticket profile
through these commands.

`checkout remove` takes a checkout out of the machine registry (`HOTSHEET_HOME/checkouts.json`,
HS2-X4RZ73), for example after a test or a deleted clone left a stale entry. It and the
server's `DELETE /checkouts/{reference}[?dry_run=true]` call one workflow,
`hotsheet_ticketing::checkout_removal::remove_checkout`:

- **What it accepts.** An exact checkout id, a root path (also after the directory was
  deleted), or an alias that names exactly one checkout. A shared alias is refused as
  ambiguous. Unlike `checkout resolve`, it never accepts an id prefix.
- **What it removes.** Under the registry lock it removes the entry and its retained source
  aliases. An external connection that no remaining checkout links is deleted from
  `providers.json`, as removing a project's last link with `remove-source` would.
- **What it keeps.** The code checkout, its worklist file and permission vault, every linked
  Git ticket store, every connection another checkout still links, and every account
  credential. The report lists each one.
- **Idempotent.** A reference that names nothing registered succeeds with `registered: false`
  and changes nothing. Registering the same root again restores the same readable id.
- **Running servers.** When live servers are registered under `HOTSHEET_HOME/instances`, the
  CLI asks each one for a dry run, and then removes through one of them. Only a server knows
  whether a window has the project open; in that case it answers 409 and nothing changes. A
  live server that cannot be reached also refuses the removal, because it cannot confirm
  that the project is closed. With no live server, the CLI runs the workflow directly against
  this machine's provider configuration for the `-C` store.

`--json` prints the report: `registered`, `removed`, `dry_run`, `checkout_id`, `alias`, `root`,
`kept_git_stores`, `removed_connections`, `shared_connections` (connection id to the
checkout ids still using it), and `kept_credentials`.
Provider configuration saves publish a complete sibling by atomic replacement,
preserving existing file permissions. Event-driven coordination readers therefore see
the previous or next complete configuration; malformed committed JSON still reports an
error instead of being treated as an empty source list (HS2-GBSPP8).
Source removal holds the checkout registry lock while it scans remaining links and updates
`providers.json`. Explicit `checkout add-source` checks for its provider record under that same
lock, so a concurrent orphan removal cannot leave a new dangling project link (HS2-PNCKJR).
Project registration and reopen validate requested external links under the same lock;
reopening without a newly requested external source retains existing links (HS2-2SFDY4).
`account backfill-logins` is an explicit keychain and GitHub network action; plain listing
does not look up usernames. It tries up to five missing managed GitHub logins by default
(`--limit` accepts 1–10); `--after <credential-ref>` reaches later accounts even if earlier
ones repeatedly fail. It saves each successful `/user` login in `keys.json` and reports
expired or unreachable credentials without discarding other successes. Each refresh and
login HTTP request has a 30-second transport timeout; a failed batch exits nonzero.
Each checkout stores its own source icon colors in `checkouts.json`, keyed by connection id;
linked projects can give a shared connection different colors. The checkout provider
descriptors include the effective color, and `PATCH /checkouts/{reference}/sources/{connection_id}/color`
accepts the eight ticket-source palette colors (Blue, Green, Orange, Red, Purple, Pink, Teal,
and Gray). Gray removes the stored override; Transparent is not a ticket-source option
(HS2-H1FZNV). Removing or renaming a source removes or moves its project color with it.

`checkout prune` (HS2-HM0Y6X) cleans up throwaway checkouts that tests, reviews, and agents
created under the OS temporary directory, which running setup there registers. The server
runs the same prune at startup, so the machine project list recovers without user action:

- **Candidates.** A checkout whose root lies under a temporary directory (the OS temp
  directory, plus `/tmp`, `/var/tmp`, and `/var/folders` on Unix, in written and resolved
  forms), whose sources are all Git (so no provider connection is touched), and whose root
  is gone or holds nothing but Hot Sheet's generated `.hotsheet2/worklist.md`. A temporary
  checkout with any other content stays registered, as does a missing root elsewhere (an
  unmounted volume).
- **Removal.** Each candidate goes through the `checkout remove` workflow above, including
  its live-server handling. Afterwards only the generated worklist and the two
  then-empty directories are deleted, each non-recursively, after rechecking.
- **Test homes.** When the registry itself lives under a temporary directory (a hermetic
  test home), nothing is considered, and `--json` reports `skipped`.
- **Cause.** Older releases recreated a deleted checkout's root when they refreshed its
  worklist. Registered checkout worklists now skip a missing root ([03](03-indexing-and-query.md)
  §3.6).

Every path that creates a store defaults its ticket prefix to `HS`, HS1's prefix: CLI
`init`, `bootstrap`, `import` and `launch --create-ticket-store`, `hotsheet-migrate`, and the
GUI, which passes no prefix and so takes the CLI default. One shared constant,
`hotsheet_ticketing::DEFAULT_TICKET_PREFIX`, holds it (HS2-WCF6NY). `--prefix` still chooses
another prefix, and the source's prefix can be changed later as described below.

A Git source's descriptor carries its store's `ticket_prefix`; other providers omit it.
`PUT /checkouts/{reference}/sources/{connection_id}/ticket-prefix` accepts
`{"ticket_prefix":"<PREFIX>"}` for a Git source linked to that checkout (404 otherwise) and
returns the stored, upcased prefix (HS2-8QJ6W3). A prefix must be 2 to 16 ASCII letters or
digits starting with a letter (400 otherwise). The store rewrites `hotsheet-store.json`
under its writer lock, keeps every other field including `instanceId`, and commits the
change; repeating the current prefix writes nothing. Only tickets created afterwards use
the new prefix, because each ticket records its slug when it is created. The headless path
is `hotsheet-cli prefix [<PREFIX>] [--json]`, which prints or sets the selected store's
prefix through the same store operation.

`PATCH /checkouts/{reference}/sources/{connection_id}/relink` accepts
`{"path":"<new-ticket-store-folder>"}` for a moved Git ticket repository. The server
opens the destination as a Hot Sheet store before changing links; an invalid path returns
a save error. One locked registry write updates every checkout sharing the old Git source
id, its default and color mapping, and historical source-id aliases. The response names
the new `connection_id` and affected `checkouts`; new store hosting and index routing are
ready before the links switch (HS2-8BG4W9). Each Git checkout link records
the store's durable `instanceId` from `hotsheet-store.json` in
`store_instance_ids`; relink rejects a different valid store before changing
any shared checkout. New stores receive the id at initialization. A legacy
checkout link with no recorded identity cannot prove continuity from the path
alone, even while that path remains reachable; ordinary reads and relink return
verification guidance instead of adopting a replacement (HS2-EFBAPC, HS2-RQXJQV).
A source that a sourceless checkout only reads back through its root's
`.hotsheet2/store` link was never a persisted registry link, so registering it (for
example `bootstrap` into a project the app already opened before its store existed)
is a new selection and records the store identity (HS2-K2YHDE).
Checkout metadata remains readable when a link cannot be verified, and provider
descriptors remain readable for identity-less legacy links in the recovery UI;
unreviewed Git descriptors carry `identity_review_required`, and project opening
does not host or project tickets from those links.
The CLI's `checkout resolve`, `checkout register`, and `checkout source-color`
inspect configuration without opening ticket data, so they remain usable for
recovery. `checkout relocate <reference> <new root>` moves a checkout and keeps its
id and its former root; afterwards `checkout resolve <old root>`, `POST /projects/open`
with the old root, and `POST /projects/follow-relocation` (`{root}` to `{checkout}` or
`{checkout: null}`, host-only) all reach the checkout at its new root while the old
folder is gone (HS2-86ES0B). An existing folder, a root registered again, ambiguous
evidence, or a checkout whose current root is missing is never followed, and nothing
searches the disk for a folder moved without `checkout relocate`. Project launch retains an unverified registered source for review and
does not silently host a same-path replacement (HS2-TSXSH6).
For this case, `PATCH /checkouts/{reference}/sources/{connection_id}/relink`
accepts `review_unverified_recovery: true` only after the caller explicitly reviews the
destination, including when the path is unchanged. It never overrides a known identity
mismatch. The updated checkout records
the old locator in `unverified_store_sources` under the new connection id; the checkout
provider descriptor exposes `unverified_recovery: true`, and the marker survives later
verified moves and restart (HS2-RAQSX7).
The same recovery is available headless through
`hotsheet-cli checkout review-source <checkout> <source-id> [--store <path>] [--yes]`.
Without `--yes` it only prints the checkout, linked and reviewed locations, and the
recorded and on-disk identities. With `--yes` it calls the same registry workflow:
reviewed unverified recovery when no identity was recorded, or a verified relink when
`--store` names the moved location of a recorded store. A repeated `--yes` is a
no-op (HS2-47AFBK).
Checkout ticket and data reads also compare the recorded identity with the current
store at a linked path. A mismatch returns a conflict with restore/replacement guidance,
including when that path was already hosted before replacement. Other projects
continue to route normally (HS2-BGTDQ1).
Store-scoped and provider-scoped routes also stop using a hosted entry when its
recorded instance identity no longer matches the path; checkout routes provide
the restore/replacement guidance.
The primary store is pinned when the server starts; a legacy primary receives an
identity then. Unscoped primary-store reads and writes return an actionable
conflict if another store replaces its path. `/health` stays a successful
machine-liveness probe for unrelated projects, but reports the primary conflict
without reading replacement ticket data. Restore the original
store to recover the running server, or restart deliberately to select the new
store. Checkout and hosted-store routes for unrelated projects remain available
(HS2-34XE8B).

`github-sign-in` works without a running server. It prints GitHub's verification URL and
one-time code, waits for approval, and then prints a `github-app-*` credential reference;
it never prints the access or refresh token. Use `--web-base https://github.example.com`
for Enterprise after configuring that origin's public Client ID in
`HOTSHEET_GITHUB_ENTERPRISE_APP_CLIENT_IDS`.
For the installation step, the command prints the selected App's installation URL and
asks the user to grant repositories before `github-connect` (HS2-FDTJ98). GitHub.com
uses bundled slug `hot-sheet-2` or `HOTSHEET_GITHUB_APP_SLUG`; Enterprise uses the exact
origin entry in `HOTSHEET_GITHUB_ENTERPRISE_APP_SLUGS`. If that slug is missing, sign-in
still works and the command prints the exact operator configuration instructions.
`jira-sign-in` is the Jira Cloud counterpart (HS2-HP35HT): it prints the Atlassian
authorization URL, reads the pasted redirect URL or code from standard input and prints a
`jira-oauth-*` credential reference for `provider-connect jira`; it never prints a token
(docs/16, Jira Cloud OAuth 2.0 (3LO) sign-in). `gitlab-sign-in` does the same for
gitlab.com or a self-managed `--instance` (HS2-TQJBTF): it prints the GitLab authorization
URL, reads the pasted redirect URL or code and prints a `gitlab-oauth-*` reference for
`provider-connect gitlab` (docs/16, GitLab OAuth sign-in).
`github-connect` stores the non-secret
connection in `providers.json` and optionally links a registered checkout. Repeating it
for the same repository keeps the existing connection id and checkout source; `--id`
selects a specific existing id for a name or credential update. It accepts a keychain
reference from `github-sign-in` or `key set`, and GitHub App bundles refresh when a
provider command reads them (HS2-DJA052). `--attachment-repo OWNER/REPO` (with optional
`--attachment-folder`, default `hotsheet-attachments`, and `--attachment-branch`, default
`main`) enables GitHub attachments through an assets repository; a later reconnect without
those flags keeps the repository, and `--no-attachments` removes it (HS2-HSA64D, see
[16](16-external-sync-interface.md)). `provider-attach <connection> <id> <files…>` uploads
files to a provider-native ticket and fails explicitly when the connection reports no
attachment support.

GitHub issue change delivery (HS2-SGQ183) uses a separate webhook secret for each
connection. First create a random webhook secret and store it with `hotsheet-cli key set
<WEBHOOK_KEY_REFERENCE>`; the command prompts without echo, or reads standard input.
Run `hotsheet-cli github-webhook-setup <CONNECTION_ID> --secret-ref
<WEBHOOK_KEY_REFERENCE>` to record the reference and print callback and recovery
steps headlessly. With the local server bearer, `PUT /providers/<CONNECTION_ID>/webhook` with JSON
`{"secret_ref":"<WEBHOOK_KEY_REFERENCE>"}` records only that key reference in
`providers.json` through the same idempotent workflow. Repeating either request is
safe. `GET` on the same path returns the
relative delivery path, selected events, content type, key reference, whether the
source and key are configured, and whether an authenticated issue delivery succeeded in
this server process. The secret value is never returned.

In the GitHub repository's webhook settings, set the payload URL to the externally
reachable HTTPS origin plus the returned `/webhooks/github/<CONNECTION_ID>` path,
content type `application/json`, secret to the value stored above, and select
`issues` and `issue_comment` events. Also select pushes if that linked GitHub.com
source is the exact code origin of the home checkout that receives site handoffs
(HS2-9G7BPD), and `pull_request`, `pull_request_review` and `check_suite` for
pr-review integration (HS2-SHA5NM), which wake a waiting integrator through a
metadata-only signal and a `pull_request_changed` event. Configure an HTTPS ingress that forwards that
path to this server; the normal local loopback address cannot be reached by GitHub.
The ingress must preserve the raw body and `X-Hub-Signature-256`, `X-GitHub-Event`,
and `X-GitHub-Delivery` headers. GitHub Enterprise uses its own reachable webhook
origin. A webhook request never accepts the local Hot Sheet bearer in place of its
HMAC. Disabled connections and signed bodies naming another repository are rejected.
Each accepted issue event re-reads the issue from GitHub and emits a cursor-bearing
`changed` event into the existing bounded WebSocket/long-poll replay stream. The
client performs its normal authoritative refresh, including on replay overflow.
Delivery ids and issue revisions are deduplicated in bounded server memory; a
restart can cause an extra harmless invalidation. A successful synchronous write
through the provider routes (create, edit, close, restore, assign, note delete, Not
Working report) to a GitHub, GitLab or Jira connection emits the same `changed`
event, scoped to the connection and native id, so other open clients refresh
without a webhook (HS2-YBF6Y3). A refused write emits
nothing. Server provider descriptors
advertise GitHub `watch:true` only after a successful signed delivery bound to
the current connection, repository, resolved key value, and linked checkout during
this server process. Rotating the value under the same key reference clears support
until a delivery verifies with the new value. Disabling or unlinking the source
clears advertised support.
An accepted push wakes the home's handoff checks for a matching released ticket.
The issue-watch capability still requires successful issue delivery.
Each server mirrors the sources it verified during its current process, metadata
only, to `<machine home>/coordination-watch/<pid>.json`; a key-reference change
withdraws the entry. The coordinator counts a bound source with an Up Next selector
as covered only while such a proof is live (HS2-SFQ7C0; definition in
[05](05-ai-tool-plugins.md)).
GitHub does not automatically retry a failed webhook delivery. After correcting
reachability, credentials, or provider-read failure, use the repository's
**Settings → Webhooks → [hook] → Recent Deliveries → Redeliver** for each failed
delivery. The GitHub delivery GUID is deduplicated after a successful receipt;
failed authoritative reads leave it retryable.

Jira and GitLab issue change delivery (HS2-J3N1TR) follows the same contract.
Store a random webhook key with `hotsheet-cli key set <WEBHOOK_KEY_REFERENCE>`, then
run `hotsheet-cli provider-webhook-setup <CONNECTION_ID> --secret-ref
<WEBHOOK_KEY_REFERENCE>`. It calls the same idempotent workflow as `PUT
/providers/<CONNECTION_ID>/webhook` and prints the remote steps. A GitHub
connection is handed to the `github-webhook-setup` workflow. Hot Sheet does not
register the remote hook itself. That needs Jira administrator or GitLab project
Maintainer rights plus a public HTTPS origin that Hot Sheet cannot verify, so the
provider-neutral steps are printed instead. The key reference must differ from the
connection's credential reference.

- **Jira** (`POST /webhooks/jira/<CONNECTION_ID>`): create an admin webhook under
  **System → WebHooks** and set its secret to the stored value. Restrict it with
  the JQL `project = <KEY>` and select issue created, updated and deleted plus
  comment created, updated and deleted. Jira signs the raw body as
  `X-Hub-Signature: sha256=<hex>` and repeats `X-Atlassian-Webhook-Identifier` on
  retries. Jira retries 408, 409, 425, 429 and 5xx responses.
- **GitLab** (`POST /webhooks/gitlab/<CONNECTION_ID>`): add a project webhook
  under **Settings → Webhooks** with the secret token set to the stored value.
  Select the Issues, Confidential issues, Comments and Confidential comments
  triggers. GitLab sends the token as `X-Gitlab-Token`, which is compared in
  constant time. The delivery id is `webhook-id`, with `Idempotency-Key` as the
  fallback. Hooks and comments on other objects answer `200` with
  `accepted:false`, so GitLab does not count them as failures and auto-disable
  the hook.

The server binds a delivery to the source's project key or project path. It
re-reads the issue through the same provider detail path as GitHub. It emits
`changed`, or `deleted` after an authoritative 404, into the cursor replay
stream. Jira reports deletions explicitly. GitLab has no deletion hook, so a 404
after any issue delivery means removal.

A re-read that returns an already-emitted revision emits nothing. This covers
delayed, stale and replayed deliveries. A revision is the issue's update instant
plus its comment fingerprint, so a comment edit still invalidates. A signed
revision newer than the provider's read answers 502, so the provider redelivers
it. `watch:true` and the setup `active` flag appear only after a verified,
re-read delivery in the current server process, with the same rotation and
disable rules as GitHub. Coordinator coverage still lists these sources as
uncovered until it consumes the events (HS2-3ETJ26).

`batch <ids…>` accepts the same field and note options as `edit`, reads a `--note-file`
once, and applies the update to each id independently. It prints JSON with `updated`
slugs and `errors` containing the requested id and message, like `POST /batch`; an
invalid id does not prevent valid tickets from updating. The MCP `hotsheet_batch` tool has
the same shape and applies the update to each id through the route `hotsheet_update`
takes, so the session's default checkout (or an explicit `checkout` or `connection`)
resolves every slug, ULID, or provider id exactly as for one ticket (HS2-0ADMDX); the root
`POST /batch` resolves only in the server's own store. `delete-note` uses the same
git-store deletion as the service, including removal of feedback tied to the deleted
note. `provider-delete-note` checks the connection's `note_delete` capability and
fails explicitly when unsupported. Neither deletion command changes other notes.
`provider-assign` accepts repeated `--to` values, `--clear`, repeated
`--review email:kind` requests, and repeated `--remove-review <email|request-id>`
removals, which are applied first (HS2-GWT24J). It checks assignment and review
capabilities before a provider write. `provider-restore` restores a Trash ticket from a git-backed provider, from
GitHub Issues (GH-5), from GitLab (HS2-DBKM89), or from Jira (HS2-73Z1R8); other trackers refuse by capability. `provider-report-not-working` requires a
note (`--note` or `--note-file`) or one or more `--evidence` files, checks the atomic
report capability, reads all evidence before mutation, and accepts an optional opaque
`--expected-token` to reject a stale report. These commands print the resulting native
ticket as JSON.

`provider-outbox <connection> list|retry <operation>|discard <operation>` is the headless
path to the Jira write-behind controls the web inspector offers (HS2-FGM2K4,
[write-behind plan](25-write-behind-sync-plan.md#phase-3-jira-dispatch-and-pending-controls-hs2-ysf8tv)).
It calls the same `/providers/{connection}/outbox` routes on the store's running host, so
the host's dispatcher wakes and discard keeps its Jira read-back. It prints one line per
operation (id, ticket, state, attempts, last error), or the host's JSON with `--json`. Retry
and discard are idempotent; retrying a discarded operation is refused. With no running host
the command fails with the host-discovery message, and a host started without
`HOTSHEET_JIRA_WRITE_BEHIND=1` refuses with the `write_behind_unavailable` code.

`--note` accepts one argument exactly as supplied by the caller. For multiline Markdown,
use `--note-file <path>` or `--note-file -` (stdin) so real line breaks are preserved
without shell-escape interpretation. `--note-file` works for both appended notes and
`--edit-note` replacements. To prevent escaped line breaks from silently becoming visible
text, direct `--note` input containing a literal `\n` sequence outside Markdown inline
code or fenced backtick code is rejected with guidance to use `--note-file`. Intentional
literal text outside code may be passed with `--allow-literal-backslash-n`; the file/stdin
form also accepts intentional literal sequences without needing the override.
`edit` and `provider-edit` accept `--response-to <request-note-id>` when appending a
regular reply or `No response needed` acknowledgement. The request must be a note on
that ticket that reads present as a feedback request: a typed `feedback_needed` note or
a legacy implicit regular note carrying the marker, never an explicit Regular note
(HS2-VBFSZJ). An invalid target is a 400, not a stale-token conflict. The server PATCH routes and MCP
`hotsheet_update` accept the same `response_to` JSON field. Without `note_id` it needs
note text. New feedback requests are independently tracked, while
older notes without the linkage retain sequential review state (HS2-W1ENZD).

An existing note can become the response itself (HS2-J4G9GB). Use `--edit-note <id>
--response-to <request-id>`, or `note_id` plus `response_to` in the API and MCP, so a
decision recorded without the link closes its request without a duplicate note.
`--clear-response-to`, or JSON `null`, removes the link. The target follows the append
rule and must also be a different request created before the note. The note must read
as Regular after any kind change in the same edit. An invalid link is a 400 that
refuses the whole request before any field changes. Repeating the same link writes
nothing. The edit bumps `edited_at` and, for a human linking AI text, sets
`human_edited` while keeping the author. The ticket's `expected_token` guards
concurrent edits (HTTP, provider routes, MCP `hotsheet_update`, and
`provider-edit --expected-token`). Git advertises `note_response_link: true`. GitHub,
Jira and GitLab advertise false and refuse with `Unsupported { capability:
"note_response_link" }` (HTTP 409, CLI error) before any accompanying field changes.
`--note-kind regular` explicitly preserves a Regular note even if its text contains
the legacy feedback marker (HS2-CV5NMC). Omitting the flag retains legacy inference.
With `--edit-note <id>`, `--note-kind <kind>` intentionally corrects only that note's
classification; no replacement text is required. API/MCP callers use `note_id` plus
`note_kind`. The atomic correction preserves note identity, body, author, creation,
responses and evidence, updates request metadata consistently, and records an id/kind-only
activity audit. Repeating it is safe. Local-only `feedback_draft` is refused before
mutation. Git advertises `note_kind_edit: true`; remote providers advertise false and
refuse kind edits before any accompanying ticket fields change. Their appended explicit
kind is retained in native comment metadata; no provider mirroring is introduced.
Generic add-note UI requests omit an implicit kind, while intentional choices remain
explicit. Older readers/writers may infer or strip explicit intent; upgrade all
writers before depending on this behavior (see §17.3).

`hotsheet note doctor <slug> [--note <ulid>] [--json]` (HS2-F1QJ03) reports
read-only, deterministic note findings. It checks feedback markers and request
links, malformed CHOICE prompts, likely unlinked decisions, redundant details
pointers, missing timeline summaries, and literal backslash-n text. On an open ticket
that does not need feedback, it reports the latest substantive AI note when that note asks
the maintainer a question but is Regular (`unflagged_feedback_prompt`), and it reports AI
feedback requests that cite a note id (`feedback_request_cites_note_id`) (HS2-4ZC8VT). The same
report is available through MCP `hotsheet_note_doctor` and authenticated
`GET /tickets/{id}/note-doctor` or
`GET /checkouts/{reference}/tickets/{id}/note-doctor` with optional `?note=<ulid>`.
The checkout route reports unsupported external providers explicitly. A finding
is a repair suggestion; the doctor never edits a note.

`hotsheet note doctor --all [--finding <id>] [--json]` (HS2-AYSFZ1) sweeps the store in
one read-only call: the index lists the open tickets (Not Started, Started or Backlog,
with no close outcome), only those files are read, and the same per-ticket report runs on
each. The result lists only tickets with findings (`ticket_id`, `slug`, `title`, `status`,
`findings`) plus `tickets_scanned`; `--finding` keeps one finding id, for example
`unflagged_feedback_prompt` to find tickets that wait on the maintainer without showing
Feedback Needed. An unknown finding id is an error, and `--all` cannot be combined with
a ticket id or `--note`. MCP `hotsheet_note_doctor` takes `all: true` and optional
`finding` (without `id` or `note`), and the server answers authenticated
`GET /note-doctor?finding=<id>` for the primary store (400 for an unknown id). Repairs
stay per finding through the existing note edit commands.

`hotsheet note doctor --all --checkout <reference> [--finding <id>] [--json]` (HS2-ZD72B0)
sweeps every ticket source linked to one checkout (id, alias or root path such as `.`;
`-C` is ignored) in registry source order. Each linked Markdown/Git store is swept as
above, through its index, and every listed ticket also carries its `connection_id` and
`qualified_id` (`connection_id:ULID`, the id checkout routes accept). The result adds
`checkout_id` and one `sources` row per linked source (`connection_id`, `provider`,
`status`, `tickets_scanned`, optional `reason`): `swept`; `unsupported` for GitHub,
GitLab, Jira and installed providers, whose notes the doctor cannot read; or
`unavailable` for a Git store that could not be read. No linked source is skipped
silently, and `tickets_scanned` sums the swept stores. MCP `hotsheet_note_doctor` takes
`all: true` with `checkout`, and the server answers authenticated
`GET /checkouts/{reference}/note-doctor?finding=<id>` (400 for an unknown finding id, 404
for an unknown checkout). The sweep is read-only and runs once per request; nothing polls.

`--note-confidence <0-100>` (HS2-DWTJ43) records the author's completion confidence on the
**appended** note, where it requires `--note`/`--note-file`. Anything but a plain integer
from 0 to 100 is rejected before any write. With `--edit-note <note-ulid>` (HS2-CY4CWC) it
instead corrects that note's score, and `--clear-note-confidence` removes it. The note text
is then optional: a confidence-only edit keeps the text, and a text-only edit keeps the
score. `provider-edit` accepts the same flags. The server's `PATCH /tickets/{id}`, checkout and
provider ticket routes, and MCP `hotsheet_update` take the equivalent `note_confidence`
JSON integer with identical validation (400 for a non-integer, out-of-range, or orphan
append value; 409 when the provider's `note_confidence` capability is off). With `note_id`,
an absent `note_confidence` leaves the score unchanged, an integer replaces it, and JSON
`null` clears it; on an append, `null` simply means "no score". A human text edit of an
AI-authored `feedback_needed` note through `note_id` is refused with 409 unless the body also
sets `edit_feedback_prompt: true`, the client's signal that the user explicitly opened the
prompt for editing rather than replying to it (HS2-MB2Q10, HS2-ZXGEFE). Correcting a score does not
rewrite the note's `## Confidence` prose, so an author fixing a mistyped score should edit
both in the same call.
Every command accepts the global `--actor-role human|ai|system` and `--actor-id <id>`
(falling back to `HOTSHEET_ACTOR_ROLE` / `HOTSHEET_ACTOR_ID`). Server mutating request
bodies accept `"actor": {"role": "...", "id": "..."}`; an invalid role is a 400. An
`ai` actor completing a ticket without a score in the current cycle is refused before any
write, with 422 and `{"code": "confidence_required"}` (`docs/05` §5, HS2-RD4M29). Full ticket
responses carry each note's `confidence` and the derived `latest_confidence` (`docs/02`
§2.6); both are omitted when absent, so older clients see an unchanged shape. `show`
prints the stored `confidence: NN` marker token.
Appending or editing a note remains successful when an `attachment:` reference does not
resolve yet, which supports note-before-upload workflows. The CLI prints an actionable warning
to stderr, and mutation API responses include a non-persisted `warnings` array. Resolution uses
the longest actual attachment filename after the marker, so sentence punctuation such as the
last period in `attachment:proof.png.` is retained as prose rather than treated as part of the
filename. `hotsheet attach` prints the canonical filename reference before the opaque durable id
so its result can be copied directly into a note. As a final write-boundary safeguard, Git-backed
note append/edit operations translate unambiguous bare attachment ULIDs in prose to same-ticket
`attachment:filename` or cross-ticket `attachment:[TICKET-SLUG]filename` references. Inline and
fenced code, URL/path segments, ids duplicated across multiple other tickets, and filenames the
current reference grammar cannot represent remain literal; the repair never guesses when
identity or author intent is ambiguous (the backtick-filename grammar gap is HS2-H2PTVZ).

The server equivalent is `POST /tickets/{id}/attachments` with raw file bytes and
an `x-hotsheet-filename` header. Browser clients percent-encode Unicode filenames and
declare `x-hotsheet-filename-encoding: percent`; the server decodes them before normal
filename sanitization. Optional `x-hotsheet-attachment-batch`, batch-label, actor, and
purpose headers add durable provenance; percent-encoded metadata declares
`x-hotsheet-metadata-encoding: percent`. The returned `ApiTicket.attachments` carries the
stable id, sanitized filename, creation timestamp, and optional provenance. Checkout-scoped clients use
`POST /checkouts/{reference}/tickets/{id}/attachments`, which resolves the ticket's
linked store and returns the same ticket plus its store identity. `PATCH` on that
collection atomically applies batch/actor/purpose metadata to a selected id set (reuse an
id to merge; generate one to split), while `PATCH` on an individual attachment renames it.
Every checkout-scoped single-ticket route (reads, updates, notes, assignment, restore,
batch updates, attachments, and code review) accepts a ticket slug, native id, or qualified
`connection_id:native_id`; a qualified id selects its linked source directly (HS2-QS9EQD).
Attachment `GET` accepts one byte range and responds with native media MIME, `Accept-Ranges`,
and exact `Content-Range`/`Content-Length` headers. The checkout server asynchronously seeks
to the requested offset and streams only that bounded span; it does not materialize the whole
attachment for a small media probe or seek.
For a video attachment, `GET
/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/thumbnail` returns its
content-addressed cached JPEG or `404` when none exists. A capable client publishes that
same path with `PUT`, `Content-Type: image/jpeg`, and a body of at most 5 MiB. Writes are
idempotent last-write-wins, so concurrent browser backfills are harmless; the cache key is
the SHA-256 digest of the source video rather than a platform path. A server may fill a
miss with an available `ffmpeg`, but missing or unsuccessful `ffmpeg` is still `404`, not
a dependency/setup error.
CLI uploads accept `--actor-role human|ai|system|unknown` plus optional `--actor-id` and
`--actor-name`. Automated evidence must declare its actual role instead of relying on the
legacy-safe `unknown` default. `hotsheet attachment-actor <ticket> <attachment-id>…`
repairs provenance on existing attachments without changing their batch, label, or purpose.
For git-backed tickets, `hotsheet attachment-rename <ticket> <attachment-ulid> <filename>`
renames a file while retaining its stable id, and `hotsheet attachment-delete <ticket>
<attachment-ulid>` removes the record and payload. `hotsheet attachment-metadata <ticket>
--attachment <attachment-ulid> [--attachment <attachment-ulid>…] --file <json-path|->`
replaces batch, actor, and purpose metadata for the selected ids as one operation; the JSON
uses `batch_id`, `batch_label`, `actor`, and `purpose` fields. A label requires an id.
Renaming to the current sanitized filename or applying the current metadata is a no-op,
including the git commit and `updated_at`. A missing id fails explicitly. The CLI commands
operate on the local git store; external providers expose attachment changes according to
their capabilities through the provider API.
`hotsheet annotate` accepts a unique attachment filename or ULID and a JSON file (or `--file -`
for stdin) containing either `{"annotations":[…]}` or the bare array. It prints the resulting
attachment with `--json`. The shared store validator rejects duplicate ids, rectangles outside
the normalized 0–10,000 range, and incomplete or reversed time ranges before writing. An
unchanged replacement makes no commit or activity note. The server supports the same `PUT`
body at `/tickets/{id}/attachments/{attachment_id}` and the checkout-scoped path; an optional
`actor` attributes the activity note. MCP `hotsheet_annotate_attachment` accepts the same array,
resolves an attachment by ULID or unique filename, and accepts `actor_role`/`actor_id`.
`--blocked-by` (repeatable, on `new` and `edit`) takes a slug **or** ULID and is
resolved to a ULID, rejecting unknown tickets and self-references; on `edit` a present
`--blocked-by` **replaces** the set and `--clear-blocked-by` empties it. The same edge
is settable over the API and MCP: `blocked_by` (an array of slug/ULID strings) on
`hotsheet_create` / `hotsheet_update` and the server's `POST` / `PATCH /tickets` — on
update a present `blocked_by` replaces the set (`[]` clears), absent leaves it. All
surfaces share one resolver (`ops::resolve_blockers`), mirroring how `duplicate_of` is
resolved on close. `edit --add-blocked-by` and `--remove-blocked-by` (repeatable) change
one blocker at a time against the stored set, like the web Inspector's Add Blocker and
Remove actions (HS2-CHH28E). Removal also accepts the raw ULID of a blocker that no longer
exists. They conflict with `--blocked-by` and `--clear-blocked-by`. The shared resolver
also refuses a **dependency cycle** (HS2-CHH28E): when a new blocker already depends on
the edited ticket, directly or through its own blockers, every surface fails with
"`<blocker>` already depends on `<ticket>`, so it cannot also block `<ticket>` (dependency
cycle)". The server answers 400, and MCP answers a bad request. The walk follows the
blockers' stored `blocked_by` through the same resolver, ends a branch at a ticket that no
longer resolves, and terminates on an already-cyclic store. A create has no target yet,
so it cannot close a cycle.
`follow_ups` is a separate durable relation from a source ticket to tickets created as
follow-ups (HS2-2Z11A5). `hotsheet new --follow-up-to <source> --project <checkout-id>`
creates a target and then records its project, connection, and native identity on the
source. `POST /checkouts/{project}/tickets` accepts `follow_up_to` as an exact
`@project/connection:native` source reference; it validates the source before target
creation and links only after creation succeeds. Source providers without relation
writes reject the request explicitly. Checkout-scoped MCP `hotsheet_create` accepts
the same qualified `follow_up_to` and writes the link in serverless mode. Code Review
resolves each target independently;
missing or unavailable targets remain visible as diagnostics without blocking the source.
If target creation succeeds and saving the source link fails, HTTP and MCP return the
created target with `follow_up_link_error`. The CLI prints its `Created` result and
writes a warning with the link-only repair command to stderr (HS2-ST2FMD). Retry the
idempotent link for the existing target with `POST /checkouts/{reference}/follow-up-links`,
`hotsheet-cli link-follow-up <source> <qualified-target>`, or MCP
`hotsheet_link_follow_up`.

#### Ticket groups (HS2-PDSHNN, HS2-8CDFKR, HS2-9KZSD4)

A ticket belongs to at most one group, stored as a group id; the checkout's group registry
names each id ([02](02-ticket-storage.md) §2.7.1, [35](35-ticket-groups.md)). `group` is a
presence-aware nullable field on the same write routes as `blocked_reason`: `POST
/tickets` accepts an optional `group`; `PATCH /tickets/{id}` and each update of `POST
/batch` accept `group` as a string (set), JSON `null` or an empty string (clear), or
absent (unchanged). The checkout routes (`/checkouts/{reference}/tickets`,
`/tickets/{id}`, `/batch`), the store routes, and the provider routes accept the same
field. List rows carry `"group"` (the id, or an unmigrated legacy name) when set and
ticket details always carry it (`null` when ungrouped). Lists filter with `group=<id or
name>` and `has_group=true|false` ([03](03-indexing-and-query.md) §3.5). Each provider
descriptor's `capabilities.groups` says whether a connection supports any of this.

On a checkout route a requested value is resolved through the checkout's registry: an id
is used as is, and a name resolves to the group with that name key, creating a registry
entry when none exists. A batch resolves each distinct value once before the first
write, and an invalid name refuses the request before any write. A store or provider
route has no registry: it accepts an id and refuses a name with
`group_registry_required`.

| Route                                                            | Body                                                                  | Response                                                                                                                                                                                                                                                               |
| ---------------------------------------------------------------- | --------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /groups` · `/stores/{id}/groups` · `/providers/{id}/groups` |                                                                       | `{"registry":false,"groups":[{"id","name","count","named","legacy","duplicate"}]}`                                                                                                                                                                                     |
| `GET /checkouts/{reference}/groups`                              |                                                                       | the same with `registry: true`; `?all=true` adds registry groups with no members (HS2-GXKX1Q), merged across the Git sources, plus `registry_sync` `{"state","detail","committed","at"}` once the registry was published (HS2-9EGWC4, [35](35-ticket-groups.md) §35.7) |
| `POST /checkouts/{reference}/groups`                             | `{"name":"X","actor":{…}}`                                            | `{"id","name","created"}` (find or create)                                                                                                                                                                                                                             |
| `POST …/groups/rename` (same four prefixes)                      | `{"group":"<id or name>","to":"New"}`                                 | `{"id","name","updated"}`; a store or connection refuses                                                                                                                                                                                                               |
| `POST …/groups/ungroup` (same four prefixes)                     | `{"group":"<id or name>"}`                                            | `{"updated":<n>}`                                                                                                                                                                                                                                                      |
| `POST …/groups/merge` (same four prefixes)                       | `{"from":"<id or name>","into":"<id or name>","remove_source":false}` | `{"id","name","updated"}`                                                                                                                                                                                                                                              |
| `POST /checkouts/{reference}/groups/delete` (HS2-GXKX1Q)         | `{"group":"<id or name>"}`                                            | `{"name","updated"}`: every member unassigned, then the registry entry deleted                                                                                                                                                                                         |
| `POST /checkouts/{reference}/groups/migrate`                     | optional `{"actor":{…}}`                                              | `{"created","reused","updated"}`                                                                                                                                                                                                                                       |

The pre-registry body fields `from` (rename) and `name` (ungroup) are still accepted. A
listed group has `named: false` when its name is the placeholder `Group <id>` (the
registry does not name the id), `legacy: true` for an unmigrated name value (its `id` is
that value), and `duplicate: true` when another listed named group has the same name key.
Groups are sorted by name without regard to case, then by id, and `count` and `updated`
count tickets outside Trash; a rename of an id group rewrites no ticket and reports
`updated: 0`. A checkout is one namespace: its listing merges counts by id across every
connection with the `groups` capability, and ungroup, merge, and migrate rewrite the
members in each of them, one locked write and one commit per store, publishing the same
index updates and change events as a batch update. Errors use the standard
`{"error":"…","code":"…"}` body:

| Status | `code`                    | When                                                                                                                              |
| ------ | ------------------------- | --------------------------------------------------------------------------------------------------------------------------------- |
| 400    | `invalid_group_name`      | The name is empty (create, rename target), over 120 characters, or holds a control character                                      |
| 400    | `group_registry_required` | A name, rename, create, or migrate on a store or connection, which has no registry                                                |
| 400    | `invalid_group_merge`     | `from` and `into` are one group, or `into` is a legacy name (migrate first)                                                       |
| 404    | `group_not_found`         | No listed group matches the id or name; on a project ticket write, an id the registry never named and no ticket uses (HS2-00K0M0) |
| 409    | `group_name_taken`        | `to` is a different listed group; a case- or spacing-only change is allowed                                                       |
| 409    | `group_ambiguous`         | A name matches several (duplicate) groups; use an id                                                                              |
| 409    | (none)                    | `provider connection '<id>' does not support 'groups'`                                                                            |

Headless parity: `hotsheet-cli new --group`, `edit --group/--clear-group`, `batch
--group/--clear-group`, `ls --group/--has-group/--no-group`, `groups [--json]`, and `group
create|rename|ungroup|merge|migrate` call the same `hotsheet_ticketing::groups` workflows
against one store. The CLI finds the registry by walking up from the working directory to
a checkout linked to the store (its `.hotsheet2/store` link, or a registered checkout);
outside one it takes ids only. MCP `hotsheet_create`, `hotsheet_update`, and
`hotsheet_batch` take `group`, `hotsheet_query` takes `group` and `has_group`, and
`hotsheet_groups` (`action: list | create | rename | ungroup | merge | delete | migrate`) calls
these routes with or without a running server ([05](05-ai-tool-plugins.md)).
`all: true`, `remove_source: true`, and `delete` require a checkout without a
connection override (HS2-7Y4J3E).

`blocked_reason` is an independently presence-aware nullable update field and the single
source of truth for whether a ticket is blocked: omission
leaves the current reason unchanged, a string sets its trimmed value, and JSON `null`
(or an empty/whitespace string) clears it. Checkout, local git-provider, and serverless
MCP paths preserve that distinction instead of treating null as an omitted patch;
external-provider capability handling is tracked separately. `blocked_by` remains structured
dependency context, but an edge without a non-empty reason never creates an invisible block.
A blocked reason is a re-evaluable note about known state, not a claim fence (HS2-BAK4BC).
Automatic selection (`claim-next`, the checkout cross-source queue, distributed claim-next,
and dispatcher assignment) skips a blocked ticket, but an explicit exact claim takes it and
keeps the reason: CLI `claim` and `renew` print `Blocked: <reason>.` with the `edit
--blocked-reason` and `--clear-blocked-reason` commands, MCP `hotsheet_claim` and
`hotsheet_renew` results carry `blocked_notice`, and the HTTP claim returns the ticket with its
`blocked_reason`. "Skipped by auto-selection" and "refused by claim" are different: a claim is
refused only for a closed ticket or another worker's live lease. Automatic selection also
skips Backlog tickets: Backlog is parked work, not ready work, even with a legacy Up Next
flag, and moving a ticket back to Not Started makes it selectable again (HS2-K6Q8TW).
Orchestration project plans name their tickets explicitly and are not automatic queue
selection. Every claim surface (CLI, MCP, HTTP) starts a Not Started or Backlog ticket in
the claim's write unless an exact claim opts out with CLI `--no-start` or HTTP/MCP
`start: false`, which leases a Not Started or Backlog ticket without starting it and is
refused for claim-next (HS2-QZVKDV, HS2-GC7T9C). The Started and Analyzing activity a
starting claim writes names the claiming actor: CLI `--actor-role` / `--actor-id` (or
`HOTSHEET_ACTOR_ROLE` / `HOTSHEET_ACTOR_ID`), MCP `actor_role` / `actor_id`, or the HTTP
claim and claim-next body's optional `actor` (HS2-0YMSNB). A started-phase edit starts a Not Started or
Backlog ticket at that phase, and on closed work is refused rather than ignored
([02](02-ticket-storage.md) "Started phases", HS2-K6KG1T, HS2-QZVKDV).
Create requests may also carry an initial `status` of `not_started`, `started`, or
`backlog`; omitting it remains backward-compatible and defaults to `not_started`.
Backlog creation clears `up_next`, and terminal/archive statuses must be reached through
an update so lifecycle timestamps and close behavior remain coherent. The server,
serverless MCP backend, and git-backed provider boundary preserve the same initial-state
contract; capability-aware GitLab/Jira behavior is tracked separately.
These write ticket files directly and **auto-commit** each mutation to the store's git
repo, then publish without holding the user-facing mutation open for network latency
(HS2-VJD1W4, HS2-0RDWSW). Headless CLI/MCP writes launch a reaped best-effort push in the
background; server-owned stores defer publication to the server's kicked, coalescing sync
loop. Thus a headless `work` run remains clean and shareable while browser/server writes
return after local durability rather than waiting several seconds for a remote. The
headless nonblocking contract is regression-tested under deliberate CPU and filesystem-I/O
saturation: deterministic child-spawn and remote-hook handshakes establish that the remote
is blocked before the bounded local-return assertion, without relying on a startup-speed
deadline. The shared
`ops` layer routes every mutation through `FsStore::write_ticket_committing`, so CLI + MCP

- server all commit. After the one-time legacy Finder-metadata cleanup, single-ticket and
  attachment mutations stage and commit only their exact touched paths, preserving unrelated staged/user work;
  the subsequent checkout worklist refresh queries only indexed active Up Next rows instead
  of scanning the store. It's a no-op when the store isn't a git repo, and
  `HOTSHEET_NO_AUTOCOMMIT` disables it for batch work.
  A checkout-scoped multi-ticket update validates every concurrency token before writing,
  then writes the affected ticket files and commits their paths once per Git store. It
  refreshes the live index and queues one background regeneration of each affected checkout
  worklist after the commit (its `worklist` Server-Timing split is only the queueing cost), while publishing an update event for each ticket. A later update error still
  commits and publishes the earlier successful items, matching the existing partial-write
  behavior. Other staged or untracked files are not included in the batch commit.
  Server-owned stores also commit in the background (HS2-0DH8ZS): an API mutation returns
  once its ticket file is written and indexed, and a process-wide committer thread lands
  the path-scoped commit moments later, coalescing queued jobs into one commit per store.
  The sync loop flushes queued commits before each fetch/rebase/push pass and graceful
  shutdown flushes before releasing the store; an uncommitted file left by a forced exit
  is picked up by the next sync commit. Note saves dropped from ~1 s (two synchronous
  commits) to ~20–35 ms on the 1.5 GB development store.
  Every routed request is timed (`request_timing` middleware): a request over its budget
  logs a `warn` with method, matched route template (never concrete ids), status,
  `elapsed_ms`, and `budget_ms`. Ordinary API requests have a 100 ms budget; attachment,
  provider-attachment, and speech routes 2 s; WebSocket, long-poll, and terminal-attach
  routes are not timed. Every timed response also carries `Server-Timing: handler;dur=<ms>`
  (appended after any route-specific entries) so clients can separate server time from
  queueing (HS2-ZGBQ5Q).
  A machine server started by the web bridge (`dev`, `stable-dev`, and `local-host-snapshot`
  launchers) appends its stderr, and so these warnings, to
  `${HOTSHEET_HOME:-~/.hotsheet2}/logs/server.log`. Each launch rotates a log over 8 MiB to
  `server.log.old`. A home that cannot hold the log discards stderr rather than failing the
  launch (HS2-DSYPTN).
  A store list (`GET /tickets` and the store-scoped list) also reports its phases ahead of
  `handler`: `index-wait` (waiting for the index mutex), `index-query`, `index-phases`,
  `settings`, and `encode` (HS2-P867K1).
  The store watcher's full resync, run at hosting time and after every lost-event rescan,
  reads and hashes every ticket file _before_ taking the index mutex. It then compares
  them against one `content_hashes` query, so a resync no longer blocks lists, details,
  and note saves for the length of a whole-store read (HS2-P867K1).
  Watcher startup may create the direct `tickets/` child of an existing store. If the
  store has been removed, startup fails and leaves the original path absent (HS2-2CA8A9).
  Explicitly rehosting the same registered store after it returns retries its missing
  watcher and keeps the existing index. Concurrent reopens share one watcher. The
  server startup path continues to own the primary store watcher (HS2-7CS248).
  Request handlers never run blocking store work on the async workers (HS2-9Z0Q8N): the
  router-wide `blocking_offload` layer runs every non-streaming request (auth plus handler)
  on tokio's blocking pool, so a handler stuck on a ticket-file `flock`, an index mutex, a
  slow disk, or SQLite blocks only its own pool thread and never starves unrelated requests.
  WebSocket, long-poll, and terminal-attach routes stay on the async workers. At most 256
  requests are offloaded at once (half the default pool cap), so nested `spawn_blocking`
  calls inside handlers always find a free thread; a panicking handler answers 500. A client
  disconnect still cancels its handler at the next await point (a dropped permission hook
  withdraws its pending prompt exactly as before).
  Long-wait routes, whose response waits on a person or an external event rather than local
  work, are never offloaded and never timed (HS2-V3S89Q): `POST /permissions/ask` (parks for
  up to the 24 h permission timeout) and `GET /github-auth/device/{session_id}` (parks until
  device authorization finishes). Cursor long polls whose wait is for the next event are
  classified the same way (HS2-PHTZ5Y): `GET /checkouts/{checkout}/target-events` (a run
  follower waits up to 8 s) and `GET /host-health/cpu` / `GET /host-health/hardware` (wait for
  the sampler's next frame). They no longer log false slow-request warnings or hold an API slot
  while they wait. A policy test pins every source that reads a `wait_ms` or `timeout_ms`
  parameter to its routes. Routes that serve both ordinary requests and long polls are
  classified per request (HS2-EDX523): the orchestration target waits, run events, timeline,
  target lines and target capacity, `GET /checkouts/{reference}/workers`,
  `GET /terminals/{id}/question` and `POST /remote-auth/redeem` are long waits only when the
  request asks to wait (`wait_ms` in the query or, for redeem and the POST capacity read, the
  JSON body; a Workers `after` cursor). The same route without the wait is still a timed,
  offloaded API request. The timing layer classifies each request once and the offload layer
  reads that class. To read a body wait it buffers only a declared body of at most 16 KiB.
  The authenticated `GET /remote-identity/credential-access` stays on the async workers
  when it receives a numeric revision cursor and an explicit positive wait (HS2-70PY7W).
  Only a cursor matching the current revision can park. Snapshot reads remain timed.
  Handlers that now wait on an async worker run their registry, store and catalog work in
  `spawn_blocking`. Any number of pending prompts therefore leaves all 256 API slots free. The pending permission ask also waits asynchronously on the bridge, so it parks
  no blocking-pool thread either (HS2-43YT58): more open hooks than the 512-thread pool still
  leave offloaded requests prompt. A hook that disconnects drops the wait, which withdraws its
  prompt as a one-time deny; tool threads keep the synchronous `request_blocking` API. When the pool is saturated anyway, a request that waited for a slot carries a
  `Server-Timing: queue;dur=<ms>` entry and logs a saturation `warn` with its route
  template, `waited_ms`, `in_use`, and `capacity`. `GET /health`
  reports the live pool as `api_offload: {in_use, capacity, waiting, long_waits}`.
  The checkout batch response includes `Server-Timing` measurements for admission,
  ticket writes, Git commit enqueue, index refresh, event publication, worklist refresh, and total
  handling time. The path-scoped Git commit runs on the process-wide background committer and is
  flushed at shutdown; `git;dur` measures enqueue time, not commit completion. These timings describe local server work; clients can measure their
  subsequent page query separately.
  `POST /checkouts/{reference}/batch` is all-or-nothing (HS2-A8TTD7), unlike the root
  `POST /batch` and the CLI/MCP `batch`, which report per-id results. An empty batch and a
  batch that lists one ticket twice (by any id spelling) are refused with 400 before any
  write. The route then holds every involved store's ticket transaction for the whole batch,
  in canonical path order, and snapshots each ticket file. When any item fails (a stale
  `expected_token` checked under the lock, a validation or completion rule, or an I/O
  error), the files already written, including the failing item's own partial write, are
  restored under the same locks. Nothing is committed or published, and the item's error is
  returned. Another writer therefore sees the selection before or after the whole batch,
  never part-way. A restore that itself fails is named in the error message.
  Aggressive fetch/rebase/merge-on-conflict is the sync engine (`docs/03`; HS2-19); the
  semantic merge driver (§2.7) resolves concurrent edits. Bounded `ls`/full-text reads and
  slug resolution for `show` use the same file-backed SQLite index as the server. Opening
  that index reconciles committed and uncommitted Git ticket deltas first, so direct external
  file edits remain visible while warm read cost follows changed files and result size rather
  than total store size. Exact-ULID `show` remains a direct one-file read. A missing, stale-
  schema, or corrupt index is disposable and rebuilt from the source files; `hotsheet
reindex` performs the same explicit full rebuild. If a server is running, its watcher also
  observes CLI file changes and reindexes + broadcasts them live.

**Ops / lifecycle:**

```
hotsheet init          # create/register a project + default store (+ install the merge driver)
hotsheet init --standalone [--at <path>] [--remote <url>]  # create/link a standalone store
hotsheet bootstrap [--project <path>] [--store <path>] [--remote <url>] [--tool <id> ...]
                       # idempotently prepare store, link, tools/MCP, and remote
hotsheet serve         # run the server
hotsheet serve --stop  # stop the server; preserve detached terminals
hotsheet serve --stop --kill-all-terminals  # stop it and explicitly clear project terminals
hotsheet terminal-relay install [--server <path>] [--json]
hotsheet terminal-relay status [--server <path>] [--json]
hotsheet terminal-relay uninstall [--json]
                       # macOS: per-user LaunchAgent that starts terminal brokers in the
                       # desktop session (HS2-HYF56Y, 05-ai-tool-plugins.md)
hotsheet terminal-brokers prune [--min-age-hours <n>] [--json]
                       # remove stale detached-broker socket/lock files no live broker owns
                       # (default: untouched 24 h; brokers also prune on start; HS2-RHJ221)
hotsheet screensaver install [--bundle <HotSheet.saver>] [--json]
hotsheet screensaver status [--json]
hotsheet screensaver uninstall [--json]
                       # macOS: the screen saver that shows the standby screen, so macOS asks
                       # for the account password when it ends (HS2-MZM988, 34-glance-surfaces.md §34.12)
hotsheet serve --stop --force  # also stop a server owned by the pinned production host
hotsheet reindex       # drop + rebuild the index from disk; prune idle older-schema index files
hotsheet doctor --project .  # store health + read-only tool/HS1 onboarding guidance
hotsheet-cli doctor host      # terminal bootstrap, existing broker, FSEvents, and DNS observations
hotsheet doctor --repair-attachment-names  # first rename attachment names HS2-SY15VS refuses (HS2-Z8X4XP, 17-ticket-file-format.md)
hotsheet merge-driver  # git-invoked semantic 3-way merge for ticket files (02-ticket-storage.md §2.7)
```

**AI-tool setup + plugins (core-owned, headless — [05](05-ai-tool-plugins.md) §5.1a, §5.11):**

```
hotsheet setup claude          # write CLAUDE.md/skills/MCP config for a tool   [built: HS2-98]
hotsheet setup --detect        # set up every AI tool detected on this machine   [built: HS2-98]
hotsheet setup --refresh --json --project <code-repo> # structured paths/notices [HS2-4AR09Z]
hotsheet setup --diagnose --tool codex --project <code-repo> --json # read-only plan and connection findings [HS2-9N8KVR]
hotsheet setup --guidance-owner rulesync --project <code-repo> # delegate instruction files; preserve their content [HS2-QS38E1]
hotsheet setup --guidance-owner builtin --project <code-repo> # restore the default writer after reviewing local guidance
hotsheet guidance --project <code-repo> register --repository <git-url-or-path> --ref <tag-or-sha> # pin and validate a source [HS2-2RD1M1]
hotsheet guidance --project <code-repo> list [--query <text>] [--owner <owner>] [--tag <tag>] # browse available/installed versions
hotsheet guidance --project <code-repo> select --source <id> --rule <name> [--skill <name>] # replace this source's selection
hotsheet guidance --project <code-repo> owner builtin|rulesync # select instruction writer
hotsheet guidance --project <code-repo> apply # reconcile selected rules and skills offline
hotsheet guidance --project <code-repo> merge --section <name> [--file AGENTS.md|CLAUDE.md] [--result-file <f> | --keep-mine | --use-new] [--expected-sha256 <sha>] # review or resolve a customized section [HS2-762WT3]
hotsheet plugin list           # installed + detected AI-tool plugins            [HS2-92]
hotsheet plugin install <path|url>   # add an external plugin (trust-gated)      [HS2-93]
hotsheet plugin verify <id>    # run the conformance suite against a plugin      [HS2-93]
hotsheet plugin remove <id>                                                    # [HS2-92]
```

These run **with no server and no client** — the loader + setup writers live in the
core (§4.1), so a purely terminal workflow prepares a project for its AI tools on
its own. When a client is in play it asks the _server_ to run the same code.
`setup <tool>` is **built (HS2-98)**: it writes a merge-safe managed block into the
tool's instruction file (e.g. `CLAUDE.md`), the worklist skill, and an `.mcp.json`
entry registering `hotsheet-mcp --project <code project>` (an **absolute**
`hotsheet-mcp` path when one sits next to the CLI, so it works without PATH munging —
HS2-117); re-running refreshes the managed pieces in place. The permission-bridge
install is still to come.
The `plugin` and `ai-tools` commands use machine-local state from any directory
and leave a linked checkout's ticket index and worklist untouched (HS2-APV5X0).

`hotsheet setup --refresh --project <code-repo>` is the explicit headless freshness
check (HS2-40HZMB). It always applies. `--on-open` makes it behave as opening the project
does under `ai_setup.refresh_on_open` (HS2-K99RB5, [05](05-ai-tool-plugins.md) §5.1a):
`ask` prints the files it would change and the exact `setup --refresh` command, `off`
writes nothing, and `--json` adds `held: {mode, changes, apply}` to the report. The local
development bridge passes `--on-open`. It migrates existing readable settings, then refreshes enabled
tools that are detected or already have Hot Sheet-managed setup. The server schedules
that same core refresh in the background whenever a project opens or reopens (including
remembered projects restored at client startup), so opening is not blocked by filesystem
work. Clean bytes are never rewritten; instruction content outside managed blocks and
unrelated MCP configuration remain user-owned. The local development bridge awaits
the current CLI refresh report before opening, preserving project access if refresh fails.
This repairs projects attached to a still-compatible detached server built before the
server hook existed. Bundled managed skills
carry the same workflow version as the repository adapters, preventing a refresh from
downgrading current instructions. Executable detection includes Windows `PATHEXT`
wrappers such as `.cmd` as well as native binaries.

`setup --json` (explicit, detected, or refresh setup) returns `{set_up, removed}` without
human progress text. Successful setup reports contain `tool`, `wrote`, and optional `notices`.
When Codex hooks bytes change, `codex_hooks_changed` carries their project-relative `path`;
the human CLI prints a checkout-specific `/hooks` review instruction. Byte-identical setup
omits the notice. See [05](05-ai-tool-plugins.md) §5.7 for the trust-review behavior.
Setup writes Claude's machine-specific permission hook to `settings.local.json`. When it
creates a tool's project MCP config (or recognizes that the complete existing config is
Hot Sheet-owned), it records only that exact path in the checkout-local `.git/info/exclude`;
mixed user-owned configs remain visible, and the repository's shared `.gitignore` is not changed.

`hotsheet ai-tools --json` reports detected drivable plugins and their effective
model/effort catalogs. A drive may expose the optional runtime-catalog capability; when
it does, the core queries the installed provider, merges live ids and effort levels with
manifest labels/default fallbacks, and degrades to the manifest when the runtime is
offline. The server caches results by plugin id plus runtime version; authenticated
`GET /ai-tools?refresh=true` bypasses the same-version cache so clients can refresh after
provider changes. The server also memoizes a complete discovery for 10 s inside the same
catalog lock, so `/ai-tools`, `/ai-settings`, and terminal-launch validation share one scan
and concurrent callers coalesce onto it; `refresh=true` bypasses and repopulates the memo,
and `POST /setup/{tool}` (or replacing the plugin roots) invalidates it. Tools installed
outside the server appear once the memo expires or on the next refresh (HS2-QV8B7R). A caller is
timed from its arrival rather than from when it gets the lock, and the memo is stamped when
its scan completes. A request that queued behind a running scan is therefore answered by that
scan even when the scan outlasts the TTL, and the TTL counts from completion. Before this, each
queued request rescanned in turn: with two tools at the 5 s probe deadline, an A→B→A
activation's six AI reads answered after 10, 20, ... 60 s instead of all at about 10 s
(HS2-XZ3TTH). `hotsheet ai-settings get --json` and `ai-settings set --tool <id>
[--model <id>] [--effort <level>]` provide headless parity for the machine-local defaults
exposed by `/ai-tools` and `/ai-settings`; `ai-settings set-provider --tool <id> [--model <id>]
[--effort <level>]` saves one provider's own default model and effort without changing the
default provider (HS2-EK24KF).

`hotsheet-cli ai-tools --catalog-diagnostics --json` reports a fresh model
catalog probe by stage and identifies the source selected for that probe.
See [AI tool plugins](05-ai-tool-plugins.md) for the stages and metadata
(HS2-YYDTGS).

**Headless bootstrap (HS2-J90FXF):** `bootstrap` is the idempotent composition for a
new or existing code project. It initializes or reuses a standalone HS2 store, links
and registers the checkout, installs or refreshes every detected AI-tool integration
(or each repeated `--tool`), and optionally configures an existing Git remote without
replacing a different `origin`. Bootstrap creates a committed store baseline before
remote setup, so the first `git push -u origin HEAD` is valid even before any ticket
has been created. With no remote it prints exact provider-neutral rerun
and first-push commands. It preserves user-authored instruction and MCP configuration,
and the graphical project's Git-source flow invokes this same CLI workflow.

**Git ownership on init and recovery (HS2-V6JEBR):** `init`, `init --standalone`,
`bootstrap`, import store creation, and the launch flow's `--create-ticket-store` share
one helper that reads the store's Git owner (docs/02 §2.2) instead of checking for
`<store>/.git`. Re-running any of them on any state changes nothing further.

| Owner                  | Setup                                       | Commits                                                                        |
| ---------------------- | ------------------------------------------- | ------------------------------------------------------------------------------ |
| Owned                  | no `git init`                               | as before                                                                      |
| Designated             | never `git init` (no nested repository)     | only the store's own paths (`add -A -- .`, `commit --only -- .`); never pushed |
| NoRepository / Unowned | `git init` makes the store its own repo     | as Owned afterwards                                                            |
| Unavailable            | refused with the ownership diagnostic first | none                                                                           |

Bootstrap on a designated root makes the store-scoped initial commit (the enclosing
repository's first commit when it is unborn). When it cannot commit (for example under
`HOTSHEET_NO_AUTOCOMMIT`), it prints the exact scoped `git -C <toplevel> add`/`commit`
commands instead of failing. It refuses `--remote` there, because the enclosing
repository owns its remotes, and sync reports no remote for a designated root rather than
rebasing or pushing the code repository. `backup-remote` and the migrator's automated
backup require an owned standalone Git working-tree root, and refuse a designated or
unowned nested store before changing its origin or pushing (HS2-ZMAGPB).
Designated-store onboarding, linking and repair explain that the enclosing repository
owns publication and its entire outgoing history must be reviewed. A standalone store
can publish independently. Headless `link` registers the repository-local ticket and
roster merge drivers immediately, just as init and repair do (HS2-X76TFB).
Bootstrap of an existing store that no repository owns repairs it with `git init` and
the initial commit.

**Ticket-store admission (HS2-726EXJ):** every entry point that selects a Git ticket
store as a source uses the shared role and ownership checks in
`crates/hotsheet-ticketing/src/store_git.rs`. The ordinary entry point is
`admit_store(root, StoreRole)`.

| Role            | Admits                                                          | Refuses                                                              |
| --------------- | --------------------------------------------------------------- | -------------------------------------------------------------------- |
| `TicketSource`  | an Owned or Designated store                                    | NoRepository, Unowned, Unavailable, and the machine bootstrap anchor |
| `MachineAnchor` | only `${HOTSHEET_HOME}/server-bootstrap.hs2`, with no Git check | any other store                                                      |

The anchor is metadata-only by contract, so it can never become a checkout source or be
wrapped in a `GitProvider`.

The entry points:

- **CLI:** `link` and `bootstrap`, through `link_store`.
- **Checkout registry:** every new or changed Git link and every relink. This covers
  `checkout register`, `checkout add-source`, project open, and the server's
  checkout routes.
- **Server:** `host_store`, behind `POST /stores`, project hosting and startup, and the
  primary store, whose role comes from its path.
- **Serverless MCP:** every store the backend opens, including every source in a checkout listing.
- **Providers and worklists:** `configured_provider` when it builds a `GitProvider`, and
  checkout worklist generation.

A refusal carries the ownership diagnostic and its exact recovery step: `git init`
followed by `hotsheet-cli init`, or tracking the store as a designated root. The server
answers 409, the CLI exits non-zero, and MCP returns a 409 error.

In a warm serverless MCP checkout listing, designated stores that share a Git
worktree can read its index once for the call (HS2-3PKM43). The cached Git
discovery only decides whether to try grouping. The backend checks the current
worktree and each source, and reuses neither the tracking result nor a refusal
on the next call. A missing entry, failed Git read, or changed source uses the
ordinary admission path and preserves the source order and refusal details.
Cold listings, standalone owners, single-source calls and writes retain the
ordinary path.

`setup` identifies the anchor by its role rather than by path equality. It does not link
an unadmitted store; it warns and leaves the project source-free. The check runs when a
store is linked or first hosted, not on every request. A configured store that no longer
qualifies is logged and skipped at server startup.

**Headless first run (HS2-MNHGT3):** `init` prints the same read-only onboarding
report available from `doctor --project <code-repo>`. It detects installed plugin
tools and recommends explicit, idempotent `setup` commands. It recognizes HS1 only
when `<project>/.hotsheet/db/PG_VERSION` exists, warns the user to close HS1, and
prints the exact one-project `hotsheet-migrate` command. Setup and migration remain
report-only on these headless first-run paths. A person runs the recommended commands
explicitly. Opening or adding a project in the app gives consent to the default automatic
setup refresh, including subsequent opens, with Ask and Off available as described in
[05](05-ai-tool-plugins.md) §5.1a (HS2-8B0YZX, HS2-K99RB5). The app offers HS1 import
through its migration banner and requires a separate explicit import action.

**Drive a tool (the headless "play") + the work loop:**

```
hotsheet trigger [<tool>] [--prompt …] [--project DIR] [--mcp-config F] [--env K=V]
hotsheet work [<tool>] [--max 50] [--max-stall 3] [--project DIR] [--worker]
```

The tool argument of `trigger`, `work` and `launch` is optional (HS2-XYX602). A named tool is
an explicit pick and never falls back; omitting it starts the first available tool in the saved
AI order and prints which one started ([13](13-drive-transport-interface.md) §13.13).

`work` is the **headless loop (HS2-118)**, the north-star bootstrap step: it drives the
tool one turn at a time — each turn takes the single highest-priority Up Next ticket —
until Up Next is drained, a turn cap (`--max`) is hit, or the queue stops changing for
`--max-stall` turns (a **thrash guard**, so a stuck tool doesn't spin forever). It reuses
`trigger`'s HS2-103 launch safety and exits cleanly (no setup required) when nothing is
Up Next. Each turn currently spawns a fresh process; cross-turn session resume is
**HS2-3C1XK3**.

`trigger` launches/injects one turn into an AI tool and streams it (HS2-109). It is
**safe by default (HS2-117 launch safety):** it prepends a `hotsheet` → `hotsheet-cli`
shim (plus the CLI's own dir) to the tool's PATH so a bare `hotsheet` can't hit an HS1
launcher and kill the dev instance (§4.4); refuses to run when the project holds a live
HS1 store unless the selected HS2 store contains a schema-valid completed-import receipt
whose canonical `sourceProject` is that exact checkout; refuses when the tool isn't set up;
and defaults `--mcp-config` to the tool's project config so the tool can reach **only**
the Hot Sheet MCP (Claude via `--strict-mcp-config`). Missing, malformed, relative-path,
or unrelated migration receipts fail closed. Codex reads its MCP servers from
`$CODEX_HOME`, so `trigger`
**auto-builds a throwaway MCP-free `CODEX_HOME`** for it (HS2-YRDQNX): a copy of the
user's `auth.json` plus a `config.toml` whose only server is the Hot Sheet shim — so a
bare `trigger codex` can't load the user's global MCP servers (pass `--env CODEX_HOME=…`
to override). The launch pins the selected `HOTSHEET_HOME` in both the tool environment
and its Hot Sheet MCP server entry, so a tool that filters inherited environment
variables cannot register the checkout in another machine home (HS2-2KNVV0). For
Claude, a temporary copy of the selected MCP config carries that home; the portable
project config stays unchanged. That copy is named `hs2-mcp-<pid>-*.json` after the
launching process. Each launch removes copies whose owner process has exited, plus
owner-less copies from older builds once they are a week old, so a host that exits without
dropping its launch cannot leave them behind indefinitely (HS2-3FCV2C). The safety primitives live in
`crates/hotsheet-aitools/src/launch_safety.rs`.

Launch shims and private probe workspaces similarly use owner-qualified names,
`hs2-shim-<pid>-*` and `hotsheet-ai-probe-<pid>-*` (HS2-N7G94F). Their guards
remove the directories on normal drop. Creating either kind sweeps recognized
directories whose owner is known to have exited. Live/current owners, legacy or
malformed names, and symlinks are kept. If process liveness cannot be established
(including the non-Unix fallback), cleanup keeps the directory. This sweep does
not infer ownership of old ownerless directories from their age. Scheduled
occurrences release their newly created connection guards when the turn ends;
reused user connections remain open (see §6 scheduled command delivery).

**Project settings (core-owned; shared + local scopes — §4.9):**

```
hotsheet settings get <key> [--scope global|shared|local]
hotsheet settings set <key> <value> [--scope global|shared|local]
hotsheet settings unset <key> --scope global|shared|local   # Reset (HS2-K99RB5)
hotsheet settings list [--scope global|shared|local]
```

`settings unset` removes a key from one scope, so a wider scope or the built-in default
applies again; it is the headless twin of the settings view's Reset and refuses a scope a
registered key does not allow. Repeating it changes nothing.

Worker coordination's fairness delay is a Shared-only positive integer in seconds
(HS2-JXQJKR), defaulting to 1800. Run `hotsheet-cli settings set
coordination.starvation_delay_seconds 1800 --scope shared` from the linked project to
set it; Reset restores the default. The current assignment authority observes the
unmatched set through `coordination next`, and `next --after` wakes at the next pending
threshold. `coordination status` and `coordination workers` read current starvation
without recording episodes ([05](05-ai-tool-plugins.md), Worker preferences).

Milestone focus is a Shared-only JSON array of open milestone registry IDs
(HS2-P3JFZW, [38](38-milestones.md)). From the linked checkout, obtain IDs with
`hotsheet-cli milestones --json` and run
`hotsheet-cli settings set coordination.focused_milestones '["<milestone-id>"]' --scope shared`.
Specify multiple IDs in the array to focus on multiple milestones. Set the array to
`[]` or reset the shared setting for the unrestricted queue. `claim-next` combines
this selection with the supplied human assignment scope. A focused exact work start
outside the selected milestones is refused.

Terminal history isolation is the default. The explicit opt-out is local-only:
`hotsheet-cli settings set terminal.inherit_global_shell_history true --scope local`.
The browser's Project Settings → Terminals control writes the same key.

The **HS1→HS2 migrator is a separate, disposable bundled tool** (may be Node),
**not** part of this long-lived CLI — it runs once per old project and is retired
once data is moved. Invoke it directly (`hotsheet-migrate <old-project>`) or via the
UI prompt; see [07-migration.md](07-migration.md). (If we ever want a `hotsheet
migrate` alias, it just shells out to that bundled tool.)

`hotsheet merge-driver` is not run by hand — it is the binary git calls for the
`merge=hotsheet-ticket` driver registered in each store's `.gitattributes`. It
lives in the CLI so the format-aware merge logic is the **same core code**, tested
once, that powers automatic conflict resolution. `hotsheet init` writes the
`.gitattributes` line and configures the local git repo to use it.

`clap` (Rust) for arg parsing. The CLI and server share the core, so an operation
behaves identically whichever path invokes it — a key maintainability win over
HS1, where the CLI and server were the same Node process but the client re-derived
logic separately.

#### Configure local billing shares (HS2-CAJY7Q)

`hotsheet-cli provider-usage share add` configures a machine-local billing share
(HS2-CAJY7Q). Select exactly one `--openai-admin-key-ref` or
`--anthropic-admin-key-ref`, an opaque `--binding`, and optionally the matching
`--project-id` or `--workspace-id`. Supply a registered reference, never a key.
`provider-usage share list` shows provider, binding, reference and whether it is scoped;
it omits the provider scope ID. `provider-usage share remove --provider <openai|anthropic>
--binding <label>` removes that provider's configuration and reports whether it existed.
These commands work without a ticket store or running host and never resolve credentials
or contact providers. The host reads the shares at startup and on
`hotsheet-cli provider-usage refresh`, which asks the running host for one more background
pass; see [API billing on the host](host-health.md#api-billing-on-the-host).

The versioned registry accepts at most 32 distinct provider/binding pairs and 64 KiB.
Every entry is validated before use; malformed or duplicate records block writes rather
than being replaced as empty. Writers serialize updates with an OS file lock and publish
a private unique temporary file atomically. Every replacement receives a fresh generation,
including an identical remove/re-add. Registry and lock files are created mode 0600 on Unix.

#### Read OpenAI API billing (HS2-GBRC9J)

`hotsheet-cli provider-billing` makes an explicit read as the local machine user. First register
an OpenAI-issued Admin API key with `hotsheet-cli key set-openai-admin openai-admin-east`.
Enter the key at the hidden prompt or supply it on stdin from a trusted secret manager.
The registration writes encrypted machine storage dedicated to OpenAI Admin billing.
`--openai-admin-key-ref` resolves a reference from that storage. Generic key aliases and
environment fallbacks are outside that namespace. Re-register the same reference to replace
its key, or remove it with `hotsheet-cli key delete-openai-admin openai-admin-east`.

The read sends the credential to the fixed OpenAI API host and can run outside a ticket store.
Use an opaque local `--binding` label for each account and selected scope. The label appears in
the JSON. Use a distinct label for each project view.

```sh
hotsheet-cli provider-billing --openai-admin-key-ref openai-admin-east \
  --binding billing-east --start-time 1795996800 --end-time 1796083200
```

The UTC Unix timestamp range uses an inclusive start and exclusive end in seconds, up to 31 days.
The default scope reads the organization. `--project-id` filters both time series and selects
the project hard spend limit. Results show daily completions usage and costs, the current configured
hard spend limit, and independent availability for each reading. Costs preserve decimal amounts in
the reported currency. Limit amounts use the provider's cents. No timestamp or balance is inferred
from the monthly limit. An omitted cost amount stays null, while an explicit zero stays zero.
See the provider's [completions usage](https://developers.openai.com/api/reference/resources/admin/subresources/organization/subresources/usage/methods/completions),
[cost](https://developers.openai.com/api/reference/resources/admin/subresources/organization/subresources/usage/methods/costs),
and [spend limit](https://developers.openai.com/api/docs/guides/spend-limits) definitions.

The command performs bounded GETs. It omits provider account and project identifiers, authentication,
raw responses, and contact details from the JSON. It leaves the normal `provider-usage` cached
subscription read intact. Throughput remains unavailable pending a supported owned model-response
observation. A prepaid balance read is unsupported by the documented public API. Shared snapshot
ingestion remains part of the broader provider billing work.

#### Read Anthropic API billing (HS2-1JGQBW)

The same command reads Anthropic API billing. Register an Anthropic Admin API key with
`hotsheet-cli key set-anthropic-admin anthropic-admin-east`. It has its own encrypted namespace,
separate from OpenAI Admin keys, generic aliases and environment fallbacks. Remove it with
`hotsheet-cli key delete-anthropic-admin anthropic-admin-east`. `--anthropic-admin-key-ref` and
`--openai-admin-key-ref` are exclusive. `--workspace-id` is Anthropic-only and `--project-id`
OpenAI-only. Mixed flags, and ranges that fail validation, are refused before any credential lookup.

```sh
hotsheet-cli provider-billing --anthropic-admin-key-ref anthropic-admin-east \
  --binding billing-east --start-time 1772323200 --end-time 1772582400
```

Anthropic ranges use whole UTC days (multiples of 86,400 seconds), span at most 31 days, start on
or after 2026-01-01 and within the last 365 days, and end no later than the end of the current UTC
day. The default scope is the organization. `--workspace-id wrkspc_…` filters and groups both
reports by that Claude Console workspace and reads only that workspace's spend cap.

The read sends fixed-host GETs to `api.anthropic.com` with the pinned `anthropic-version` and a
separate beta header for each surface:

- **Usage and costs.** [Usage and Cost Analytics](https://platform.claude.com/docs/en/manage-claude/usage-cost-analytics-api),
  in daily buckets, limited to the API products `messages_api`, `message_batches_api` and
  `managed_agents_api` and grouped by product. Rows for other products, other workspaces or other
  days invalidate that report alone. Days without use have no row. Each report carries the
  provider's `data_refreshed_at`, and each row says whether its day ends before that watermark, so a
  missing later day is never read as zero. A report with no export yet is `not_refreshed`. An
  expired cursor (HTTP 410) restarts the series once, then reports `cursor_expired`.
- **Costs.** `amount_minor` (after discounts, before credits) and `list_amount_minor` keep the
  provider's exact decimal strings in the currency's minor unit, for example `"41280.000000"` cents
  for $412.80.
- **Spend limits.** [List Spend Limits](https://platform.claude.com/docs/en/api/http/beta/organization/spend_limits/list)
  is an early-access preview, so a refusal there leaves usage and costs intact. An organization read
  keeps the configured `organization` cap and the provider-set `usage_tier` cap distinct and leaves
  member, group, seat and workspace caps out. Each cap keeps its period, integer minor-unit amount
  (null when no numeric cap is set) and `enabled` (false when extra usage is switched off).

The JSON omits workspace, actor, key and limit identifiers and raw responses. Prepaid credit balance
is unsupported because the public Admin API has no balance read, and throughput stays unobserved.

### 4.4.1 Subcommand index

`hotsheet-cli --help` lists top-level subcommands under area headings. The index below
links each subcommand to the document that owns its behavior.
`hotsheet-cli <command> --help` is the authoritative flag reference. Full-text search is `ls --text`; there is no separate
`search` subcommand.

| Area                                    | Subcommands                                                                                                                                                                                                                                                                                                            | Owning docs                                                                                                               |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Store setup                             | `init`, `bootstrap`, `link`, `prefix`                                                                                                                                                                                                                                                                                  | [02](02-ticket-storage.md) §2.8                                                                                           |
| Format compatibility                    | `activate-format`, `compatibility`                                                                                                                                                                                                                                                                                     | [19](19-format-compatibility.md), [02](02-ticket-storage.md)                                                              |
| Ticket CRUD and query                   | `new`, `ls`, `show`, `edit`, `close`, `batch`                                                                                                                                                                                                                                                                          | [02](02-ticket-storage.md), [03](03-indexing-and-query.md), [17](17-ticket-file-format.md)                                |
| Notes and follow-up links               | `note`, `delete-note`, `link-follow-up`                                                                                                                                                                                                                                                                                | §4.4 above, [02](02-ticket-storage.md), [06](06-clients.md)                                                               |
| Ticket groups and milestones            | `groups`, `group`, `milestones`, `milestone`                                                                                                                                                                                                                                                                           | [35](35-ticket-groups.md), [38](38-milestones.md)                                                                         |
| Trash                                   | `restore`, `purge-trash`                                                                                                                                                                                                                                                                                               | [02](02-ticket-storage.md)                                                                                                |
| Attachments                             | `attach`, `attachment-rename`, `attachment-delete`, `attachment-metadata`, `attachment-actor`, `annotate`                                                                                                                                                                                                              | [02](02-ticket-storage.md), [17](17-ticket-file-format.md)                                                                |
| Ticket providers                        | `providers`, `provider-ls`, `provider-get`, `provider-new`, `provider-edit`, `provider-close`, `provider-assign`, `provider-restore`, `provider-report-not-working`, `provider-groups`, `provider-delete-note`, `provider-advisory-claim`, `provider-outbox`, `provider-disable`, `provider-enable`, `provider-remove` | [16](16-external-sync-interface.md)                                                                                       |
| Ticket-source setup                     | `github-sign-in`, `github-connect`, `github-recover`, `github-webhook-setup`, `provider-webhook-setup`, `jira-sign-in`, `gitlab-sign-in`, `provider-connect`, `provider-attach`, `provider-attach-plugin`                                                                                                              | [16](16-external-sync-interface.md)                                                                                       |
| Cross-store and cross-provider transfer | `copy`, `move`, `provider-copy`, `provider-move`                                                                                                                                                                                                                                                                       | [02](02-ticket-storage.md), [16](16-external-sync-interface.md)                                                           |
| Collaboration                           | `assign`, `people`, `read`                                                                                                                                                                                                                                                                                             | [10](10-assignment-and-collaboration.md)                                                                                  |
| Claims                                  | `claim`, `claim-next`, `renew`, `release`, `claim-run`                                                                                                                                                                                                                                                                 | [02](02-ticket-storage.md), [05](05-ai-tool-plugins.md), [10](10-assignment-and-collaboration.md)                         |
| Resource claims                         | `resource`                                                                                                                                                                                                                                                                                                             | [36](36-resource-claims.md) §36.10                                                                                        |
| Git sync and store health               | `sync`, `doctor`, `reindex`, `worklist`                                                                                                                                                                                                                                                                                | [02](02-ticket-storage.md) §2.12, [03](03-indexing-and-query.md), [05](05-ai-tool-plugins.md)                             |
| Worker coordination and managed Git     | `coordination`, `managed-admission`, `managed-commission`, `managed-complete`, `managed-handover`                                                                                                                                                                                                                      | [05](05-ai-tool-plugins.md) §5.9.1, [34](34-development-strategies.md)                                                    |
| AI tool setup and driving               | `setup`, `guidance`, `plugin`, `ai-tools`, `ai-settings`, `launch`, `trigger`, `work`                                                                                                                                                                                                                                  | [05](05-ai-tool-plugins.md), [13](13-drive-transport-interface.md)                                                        |
| Permission hooks                        | `permission-hook`, `permission-discard`, `hook-diagnose`                                                                                                                                                                                                                                                               | [05](05-ai-tool-plugins.md) §5.7                                                                                          |
| AI feedback                             | `feedback-synthesis`                                                                                                                                                                                                                                                                                                   | [23](23-ai-feedback-synthesis.md)                                                                                         |
| Provider usage and billing              | `provider-usage`, `claude-status-line`, `provider-billing`                                                                                                                                                                                                                                                             | [Provider allowances](host-health.md#provider-allowances), [Read OpenAI API billing](#read-openai-api-billing-hs2-gbrc9j) |
| Metrics and confidence                  | `metrics`, `reprice`, `confidence-report`, `phase-report`, `digest`                                                                                                                                                                                                                                                    | [14](14-metrics-interface.md), §4.4 above                                                                                 |
| Server platform APIs and feeds          | `commands`, `ticket-flow`, `live-state`, `live-history`, `ci`, `activity`, `notifications`                                                                                                                                                                                                                             | [Headless platform APIs](#headless-platform-apis), [15](15-activity-narration-interface.md)                               |
| Notifier plugins                        | `notify`                                                                                                                                                                                                                                                                                                               | [32](32-notifier-plugins.md)                                                                                              |
| Settings and keys                       | `settings`, `key`, `host-disks`                                                                                                                                                                                                                                                                                        | §4.7, [Manage disks](host-health.md#managing-disks)                                                                       |
| Checkouts and accounts                  | `checkout`, `account`, `native-auth-profile`                                                                                                                                                                                                                                                                           | §4.3 Checkout identity, §4.4 above, [16](16-external-sync-interface.md)                                                   |
| Migration                               | `import`, `backup-remote`                                                                                                                                                                                                                                                                                              | [07](07-migration.md)                                                                                                     |
| Server lifecycle and security           | `serve`, `lifecycle`, `processes`, `cert`                                                                                                                                                                                                                                                                              | §4.3.1, §4.6                                                                                                              |
| Remote servers and Git notices          | `remote`, `remote-change`                                                                                                                                                                                                                                                                                              | [08](08-distributed-and-remote.md), [37](37-remote-change-notifications.md)                                               |
| Terminal sessions                       | `terminal`, `terminal-relay`, `terminal-brokers`                                                                                                                                                                                                                                                                       | [05](05-ai-tool-plugins.md), [13](13-drive-transport-interface.md)                                                        |
| macOS screen saver                      | `screensaver`                                                                                                                                                                                                                                                                                                          | [34](34-glance-surfaces.md) §34.12                                                                                        |
| Orchestration projects                  | `orchestration`                                                                                                                                                                                                                                                                                                        | [26](26-orchestration-projects.md)                                                                                        |
| Jobs                                    | `job`                                                                                                                                                                                                                                                                                                                  | [33](33-jobs.md) §33.8, §33.9                                                                                             |
| Command help                            | `help`                                                                                                                                                                                                                                                                                                                 | §4.4.1                                                                                                                    |

The help output also lists `jobs` as an alias for `job`.
The internal `merge-driver` command is hidden from help and reserved for
[the store's Git merge drivers](02-ticket-storage.md#27-concurrency--automatic-conflict-resolution).

### 4.4.2 Attach evidence to a Git-store ticket (HS2-T2824S)

Group proof files under one durable batch ID and label their purpose separately
from their filenames.

```sh
hotsheet-cli -C ./tickets.hs2 attach "$ticket" proof.png checks.txt \
  --batch-label "Verification" --purpose correctness_evidence --json
```

This labels both attachments as `correctness_evidence` in the same batch. The
other supported purposes are `problem_evidence`, `reference`, and `other`.
Without `--batch-id`, the CLI assigns one for the invocation. Supply the same
batch ID when adding more files to an existing batch. `--json` returns each
file's stable `id` and `filename`. `hotsheet-cli -C ./tickets.hs2 show "$ticket"`
displays the persisted attachment metadata.

To reclassify an existing attachment, pass its returned ID and the complete
replacement descriptor.

```sh
hotsheet-cli -C ./tickets.hs2 attachment-metadata "$ticket" \
  --attachment "$attachment_id" --file metadata.json
```

`metadata.json` can contain `batch_id`, `batch_label`, `actor`, and `purpose`.
Preserve the current batch and actor fields in the object when changing only its
purpose. The command replaces all four optional fields on the selected
attachments, so an omitted field is cleared and `{}` clears them all. A
`batch_label` requires a `batch_id`. Repeat `--attachment` for multiple IDs or
use `--file -` to read JSON from standard input. The metadata edit keeps the
attachment IDs, filenames, and file contents.

## 4.5 How the three stay consistent

The versioned shared development policy (HS2-BF79YX) is described in
[34-development-strategies.md](34-development-strategies.md). Headless
`coordination development-strategies`, `development-strategy-set`,
`development-custom-set`, `development-custom-select`, and
`development-strategy-resolve` read, update, and preview it. Authenticated
`GET`/`PUT /checkouts/{reference}/development-strategy` use the same validated
settings model. An unset checkout retains its existing integration-policy default
and risk-tier local gate; a staged or batch strategy needs an explicit allow rule.
Version 2 adds named custom definitions with validated CI, local minimums,
staging and recovery fields. The REST report exposes the selected definition and
project, session, or ticket provenance. See [34](34-development-strategies.md) for
strict and fast examples and bounded AI-proposed additional checks.
New integrator generations may explicitly choose `register --development-strategy`
or `next --development-strategy`; a live generation keeps its recorded strategy.
Authenticated `POST /checkouts/{reference}/release-train/depart` is the REST form
of `coordination train-depart` for a ci-staged strategy's release train
(HS2-15VJSS); it answers 409 without a train.

Keep each domain operation in the shared Rust crate that owns it. The server,
CLI, and serverless MCP shim reuse those operations and own their respective
transport and invocation behavior. Clients use the server API for domain
operations.

## 4.6 Auth & trust tiers (carried from HS1, simplified)

- **Tier 0 — loopback:** plain HTTP + per-project shared secret. The default; the
  single-user local case. Trusts localhost.
- **Tier 1 — exposed:** an off-loopback bind retains **mTLS + per-device client
  certs** by default. `--remote-transport http|https|mtls` selects an explicit
  direct listener mode. HTTP is never selected implicitly. HTTP and server-only
  HTTPS require a host-approved application session; mTLS authenticates the device
  certificate and applies its role. The machine bearer is accepted only from the
  accepted loopback socket peer, including on a wildcard listener (HS2-W4JJJE).
  See [08-distributed-and-remote.md](08-distributed-and-remote.md).

  > **Built (HS2-VT3JMF):** a **per-project CA** (`hotsheet-tls`, rcgen) signs the
  > server leaf + every device's client cert; `hotsheet-cli cert init|issue|list|renew|export|renew-host|role|revoke`
  > manages it (material under `${HOTSHEET_HOME}/tls/<project-id>/`, machine-local —
  > the CA key is a secret, never committed). An off-loopback `serve` bind loads a
  > rustls `ServerConfig` and serves over a manual `tokio-rustls` acceptor (axum 0.8
  > has no built-in TLS), **requiring** a client cert that chains to the CA and isn't
  > on the `revoked` fingerprint list; loopback stays Tier-0 plaintext. Chain
  > validation is delegated to rustls's `WebPkiClientVerifier` (not hand-rolled), with
  > a revocation gate layered on. The verifier **re-reads the revocation list per
  > handshake** (HS2-MPC0QF), so `cert revoke` applies **live** — no server restart. A
  > CA is valid for ten years, server leaves for 397 days, and device leaves for 90 days;
  > `cert list` shows each leaf's expiry and status. `cert renew` approves a renewal that the
  > device collects over its still-valid leaf (HS2-MSXYJN, docs/08 §8.2.2): the old leaf works
  > until the new one completes its first handshake, which retires it, and the ACL role carries
  > forward. `cert export` writes an approved renewal as a pairing bundle or a `.p12` for a device whose leaf
  > already expired, and `cert renew-host` re-signs the server leaf, which a running mTLS
  > listener serves from its next handshake. ACLs are opt-in: without `acl.json`, CA membership retains read-write
  > access; once a role is assigned, unknown fingerprints are denied and each device may be
  > `read-only`, `read-write`, or `deny`, reloaded per request. The role and the revocation list are
  > read for every request and re-parsed only when a file changed, so Make Read-Only, `deny` or a
  > revoke applies to the next request on an open keep-alive connection too (HS2-5EWGT1). Full live mTLS E2E proves
  > valid-in / no-cert-out / revoked-out-live plus read-only/write/unknown authorization.
  > **`.p12` packages (HS2-KQ8NEP):** `cert issue <name> --p12 <file>`, `cert renew <name> --p12 <file>` and
  > `cert export <name> --p12 <file>` write the device certificate, its private key and the project CA as one
  > password-protected PKCS#12 file (mode 0600, never replacing a file, the device name as the key's friendly
  > name), for a device that imports a client identity itself: an iPhone or iPad (Settings profile install),
  > Keychain Access, Firefox, or Chrome through the system store. `--p12` excludes `--bundle`. The passphrase
  > comes from `--password-file <file>` or `--password-stdin` (one trailing newline ignored; at least 12
  > characters, no control characters) and never from the command line. Without either, the CLI generates one
  > from the operating system's random source (six groups of four lowercase base32 characters, 120 bits) and
  > prints it once, as the `passphrase` field of its JSON answer; it is stored nowhere. A chosen passphrase is
  > never echoed. Keys and certificates use `pbeWithSHAAnd3-KeyTripleDES-CBC` and the archive an HMAC-SHA1
  > MAC (10,000 iterations each), the set every targeted importer accepts, including iOS and macOS releases
  > before 17 and 14 that refuse OpenSSL 3's default PBES2/AES-256 archives; the passphrase carries the
  > protection. Export and renewal share the one-time export with `--bundle` and Download Renewal: one export
  > per approval in either format. Every input is checked before a certificate is issued or an export is
  > recorded.
  > **QR enrollment (HS2-KQ8NEP):** `cert enroll <name> --role read-only|read-write --ttl 10m [--host <name-or-IP>]`
  > starts the same one-time HTTPS listener as App Settings → Devices → Add Device on the running local host serving
  > the selected project. TTL accepts 1–600 whole seconds (default 10 minutes). Choose a concrete host certificate SAN
  > with `--host` if more than one non-loopback address is configured. The command prints the URL, CA fingerprint and
  > passphrase once in its JSON answer. Establish trust in the CA over a trusted separate channel before opening the
  > link on a new device. The host issues the certificate and assigns its explicit role only on successful token
  > redemption. `cert cancel-enrollment <id>` idempotently cancels an unredeemed link. The server closes the listener
  > on expiry or redemption. The normal mTLS handshake is unchanged. See [08 §8.3](08-distributed-and-remote.md#83-mobile-ios-configuration--connection).
  > **Deferred:** intermediate-CA UX.

  > **Direct listener modes (HS2-W4JJJE):** `hotsheet-cli -C <store> serve --bind 0.0.0.0:8787 --remote-transport http` deliberately serves plaintext with
  > paired-device session authorization. `https` uses the `cert init` server leaf
  > and CA without requiring a client certificate; `mtls` retains the certificate
  > handshake and live ACL. The server prints its selected mode and actual URL.
  > A trusted local CLI can approve pairing only over an accepted loopback peer;
  > forwarded IP headers never confer that privilege. HTTP exposes session cookies
  > to network observers; choose HTTPS or a trusted TLS-terminating frontend when
  > that exposure is unacceptable. A TLS client never falls back to HTTP.

  > **Local listener beside a remote one (HS2-QPJQ7A):** a server with any remote
  > listener also binds a loopback-only plain-HTTP listener (`--local-bind`, default
  > `127.0.0.1:0`; a non-loopback address is refused). It is the Tier-0 model: the
  > machine bearer from a loopback peer, no client certificate. The discovery record's
  > `url` names this listener and `remote_url` names the remote one, so the machine's
  > own CLI (`serve --list` health, server reads), the sync kick after CLI writes, the
  > sessions it launches (`HOTSHEET_SERVER`) and their permission hooks keep working
  > while remote peers still need the mTLS handshake. `serve --list` prints
  > `remote listener: <url>`. Pass `--local-bind 127.0.0.1:<port>` to keep one local
  > URL across restarts.

### 4.6.1 Host-approved remote browser sessions (HS2-7DBJMS)

The browser host must explicitly set `HOTSHEET_BROWSER_AUTH_MODE=remote` before
serving a remote client, including a Serve proxy whose backend is loopback. A
direct non-loopback browser-host bind refuses to start without it. In that mode
the Vite and production hosts hide local-only bridge routes, authenticate before
project proxying or WebSocket upgrades, and forward the browser session to the
same machine server without injecting `X-Hotsheet-Secret`. A trusted local host
continues to use its local bearer and needs no routine browser login. The
production desktop storage bridge is unavailable in remote mode.

A remote browser posts a device label to `/remote-auth/pair`. The response has a
random 256-bit challenge, a request id, the existing durable machine server id,
and a 15-minute expiry (HS2-DXM0YN). The challenge stays in page memory; the screen shows
the two ids, never the challenge. On the host Mac, `hotsheet-cli remote sessions
status` lists pending requests and paired devices. The owner verifies the id,
server id, label, and browser origin, then runs `hotsheet-cli remote sessions
approve <request-id> --role read_only|read_write [--admin] [--local]`. The
server checks the same approved role on every protected route; read-only
sessions cannot mutate projects or hosted stores.

**Device grants (HS2-85W6BE, HS2-DXM0YN).** Besides its read role a session
carries two independent grants. **Admin** lets it list, approve, reject,
revoke and change other devices. **Local** marks the browser as the host
owner's own: on a remote-mode host it may use host-only bridge routes (the
folder chooser, opening a project by path, ticket-store setup and HS1
migration) and the client treats it as same-device. Neither grant is derived
from the URL, peer address, `Host` or forwarded headers: Tailscale Serve reaches
the browser host through the same loopback port the owner opens locally, so the
request cannot tell them apart. A plain session keeps the remote route set. The
grants persist in the catalog; a catalog written before them loads with both
false. Changing a device's grants, revoking one device or all of them, and a
session signing out push a `browser_grants` change event on the cursored change
ring, which the host channel mirrors. It names no store, device, or grant value;
each open remote-mode page re-reads its own `GET /remote-auth/me` (HS2-A3TDNH).
A new pairing request, and approving or rejecting one, push a `pairing_requests`
change event on the same channel (HS2-BZHMEV). It names no request id, label,
origin or challenge, and the server delivers it only to subscribers that may
manage devices: the machine-secret or client-certificate host, or a browser
session that holds the admin grant when the event is sent. The channels check
that per event (HS2-C47C43), so a session without the grant never receives it
(its cursor still advances past it). A device manager's page then
re-reads `GET /remote-auth/owner`.

**Host-only server routes (HS2-S8R3PD).** The bridge forwards any project API path,
so the server enforces the local grant itself. After authentication
`require_secret` records the caller (machine-secret bearer, client certificate, or
browser session with its local grant), and the shared `HostAccess` check in
`routes/auth.rs` answers a browser session without local, and a client certificate,
with 403 and `code: "host_access_required"` before the body is parsed or the checkout
resolved.
The checked routes either start a host program or name an arbitrary host path:

| Route                                                                                                | Host effect                                          |
| ---------------------------------------------------------------------------------------------------- | ---------------------------------------------------- |
| `POST /checkouts/{ref}/tickets/{id}/code-review`                                                     | `git difftool` for a ticket's commits or files       |
| `POST /checkouts/{ref}/repository/review`                                                            | `git difftool` for the ahead range or worktree files |
| `POST /checkouts/{ref}/repository/files/action`                                                      | open or reveal a repository file                     |
| `POST /checkouts/{ref}/tickets/{id}/attachments/{aid}/action`, `…/attachments/by-name/{name}/action` | open, reveal, or report the attachment's host path   |
| `POST /projects/open`, `POST /checkouts`                                                             | open or register a project at any host path          |
| `POST /projects/follow-relocation`                                                                   | report where a relocated checkout's host path moved  |
| `POST /stores`                                                                                       | host a ticket store at any host path                 |
| `PUT /checkouts/{ref}/sources/{id}` with `provider: "git"`                                           | host a Git source at its locator path                |
| `PATCH /checkouts/{ref}/sources/{id}/relink`                                                         | re-point a Git source to another host path           |
| `POST /checkouts/{ref}/repository/compaction`                                                        | write the compaction's mirror backup to a host path  |

The machine-secret bearer and a local session keep these routes. A device
certificate belongs to a remote device, so it needs the same explicit grant and
certificates carry none (HS2-QGDQRV, maintainer decision). The one exception is
`POST /checkouts`: registering a checkout only records its root and sources and
starts no host program, so a headless remote CLI authenticated by its certificate
keeps it through the narrower `CheckoutRegistration` check; a browser session
without local is still refused there. Reads, code-review discovery (`GET …/code-review`), attachment downloads,
and provider (non-Git) source links stay remote features, as do terminals,
command runs and AI launches, which run on the host by design. A unit-level
policy test fails when a route handler calls a host launcher without `HostAccess`.

Device management (`/remote-auth/owner`, `/owner/changes?after=<revision>`,
`/owner/approve`, `/owner/reject`, `PATCH|DELETE /owner/devices/{id}`) accepts
the machine secret from the trusted host or an admin session; a session change
also needs its paired Origin and CSRF token, and the read role does not limit
it. Any manager may grant or remove local, an admin session included, even for
itself (HS2-KTHQE5, a maintainer decision): the admin grant is therefore enough to
gain host access, so grant admin only to devices you would trust with the host.
`revoke-all` stays with the trusted host.
The list answer names its change cursor and its caller (`manager.device_id`,
`manager.local`, whether the caller itself has host access); `/owner/changes` is a 25-second long poll that answers when
the cursor moves and re-authorizes after the wait. The headless equivalents are
`remote sessions reject <request-id>` and `remote sessions update <device-id>
[--role read_only|read_write] [--admin true|false] [--local true|false]`. A
remote session without the admin grant cannot approve another device or
bootstrap itself, and `remote sessions revoke <device-id>` and `revoke-all`
remain idempotent.

After approval, the browser redeems the challenge once. Five failed attempts
disable it; the server admits at most ten new requests per minute. Successful
redeem sends a host-only, HttpOnly, SameSite=Strict session cookie and a separate
CSRF cookie. HTTPS sets Secure on both; explicit HTTP does not, so its session
cookie is exposed to observers of that transport. The server stores only SHA-256
digests of the random tokens in a private atomic catalog under
`${HOTSHEET_HOME}/remote-auth/machine.json`, one per machine whichever primary store
the server runs on; the first open merges the earlier per-store catalogs
(HS2-YDDPN4, [08](08-distributed-and-remote.md) §8.2.2). Each server watches that
catalog, so a device-list long poll wakes when another server on the machine changes
the list (HS2-Q5FFWN). The catalog is bound to the
durable machine server id and fails startup if it belongs to another identity.
Sessions expire after 30 days without use or 90 days after approval or the last
renewal (HS2-4B0KSD, [08](08-distributed-and-remote.md) §8.2.2); active-use timestamps,
open streams included, persist at most once per minute. `remote sessions renew
<device-id>` renews one device in place, before or after it expired, keeping its
credential, role and grants. A desktop asks a remote host to renew its own binding with
`remote renew <binding-id>` and reads its lifetime with `remote session <binding-id>`.
`remote machine <binding-id>` reads a paired remote's host health, live CPU and
capacity with no open project, over the same binding connection (HS2-VQ92XZ,
[08](08-distributed-and-remote.md) §8.2.1). The `hotsheet_remotes` MCP tool offers all
three as its `machine`, `session` and `renew` actions (HS2-SW03MK).
A refused session answers 401 with `code` `session_expired`, `session_revoked` or
`session_invalid`. The browser host checks same-origin writes,
and for the session cookie the server requires the matching Origin and CSRF token
(`csrf_required` otherwise). A paired machine's server-to-server call may present
the same session as `Authorization: Bearer <token>` instead: a browser never sends
that header on its own, so it needs no Origin or CSRF proof, while revocation,
expiry and the read-only role (`read_only`) still apply (HS2-AW2AKF). An mTLS
listener refuses a read-only certificate's write with `read_only` and a denied
certificate with `certificate_denied`. WebSocket upgrades
require the approved Origin, with terminal input requiring write role and CSRF.
Every terminal attach, including a desktop bridge's attach to a remote project's
PTY, is input-capable and so needs the read-write role and CSRF; REST terminal
mutations need the same (HS2-PPHJMZ).
Revocation, logout and rotation invalidate the old session immediately; open
sync and terminal streams recheck within one second; ending a terminal stream also
stops its output writer, so a revoked viewer receives nothing further. Reloads and server restarts
recover a still-valid cookie from the durable catalog. No bearer or session
token is placed in a URL, browser storage, telemetry or logs.

The remote bridge can use an explicitly selected direct HTTP, HTTPS, or mTLS
listener. **Cross-transport acceptance (HS2-WSGZZY).** One remote-mode host is checked over real
sockets three ways: direct HTTP, a TLS-terminating proxy that keeps the browser's Host and adds
`X-Forwarded-*` as Tailscale Serve does, and direct TLS. Each path must:

- refuse a request with no session, a spoofed machine secret, Tailscale identity headers, or a
  forwarded loopback address;
- pair only after host approval, and redeem once;
- set `HttpOnly`, `SameSite=Strict` cookies that are `Secure` exactly on HTTPS;
- refuse reads, writes and WebSockets from a missing or foreign Origin;
- close a revoked session's open stream within 3 s.

The bridge derives the CSRF token from the session cookie for a same-origin write, so the paired
Origin is its browser-facing guard. Forwarded requests drop hop-by-hop headers (HS2-GJMDQN).

**Tailscale Serve launch (HS2-747RTD).** `hotsheet-cli remote serve start|status|stop
[--port <host port, 4175>] [--https-port <tailnet port, 443>]` is the one headless workflow
that scripts and any setup screen use to put the loopback browser host behind Tailscale Serve.

- **`start`** checks, in order:
  - Tailscale is installed: `HOTSHEET_TAILSCALE_BIN`, then `tailscale` on `PATH`, then the macOS
    app's bundled CLI.
  - The node is connected, has a MagicDNS name, and has HTTPS certificates enabled.
  - The host answers on `127.0.0.1:<port>` with the `hotsheet-browser-auth` stamp `remote`.
    Serve reaches the host from loopback, so a local-mode host would grant every tailnet browser
    this machine's trust.
  - No other route, raw TCP forward or Funnel uses the tailnet port.

  Every failed check stops `start` before it changes anything and prints the exact next step.
  `start` adds only `tailscale serve --bg --yes --https=<port> http://127.0.0.1:<port>`. It
  records the route in `${HOTSHEET_HOME}/remote-access/tailscale-serve.json`, re-reads the
  configuration to confirm, and prints the `https://<node>.ts.net[:port]/` URL. A repeat
  changes nothing.

- **`status`** reports the same checks, the route and whether Hot Sheet added it. It changes
  nothing.
- **`stop`** removes the route only when Hot Sheet recorded it and it is unchanged. An
  identical route added by hand is reported, never removed. A route changed since `start` is
  left alone and forgotten. Unrelated Serve configuration is never edited, and Funnel is never
  enabled.

Serve's TLS and tailnet membership are transport only. Every browser still pairs through the
host-approved session above. The machine-wide `remote identity` and reviewed
remote-server registry are separate from these browser device sessions.

The trusted desktop host uses the same headless registry for HS2-BT4KN6:
`remote list`, `remote checkouts <binding-id>`, `remote select-project
<binding-id> <checkout-id>`, `remote selected-projects`, and `remote
unselect-project <binding-id> <checkout-id>`. The selected pairs are nonsecret
machine-local data; only the Node host reads a binding's private connection
and keeps the reply in memory. The desktop and local host read it from their
running server with `GET /remotes/{id}/bridge-connection` (HS2-5NH6E4). That
route answers only the local secret from a loopback peer with the
`x-hotsheet-bridge-credential: 1` header, which the bridge strips from every
request it forwards; any other caller sees 404. Discovery, session, renewal
and revocation also use the server's `/remotes` routes, so one process reads
the machine's credential store. The hidden `remote bridge-connection
<binding-id>` command is the headless equivalent. Pairing stores a revocable
session plus the approved Origin and CSRF proof in the secret store. The
browser gets metadata and a temporary pairing handle, never that reply.

### 4.6.2 Browser origin policy (HS2-2GRE9M)

Serve the browser application and its HTTP and WebSocket bridge routes on one
origin. The bridge keeps the local server bearer on the host. A paired browser
uses the existing device session and its origin and CSRF checks. Expose both the
application and its bridge at the same public origin when deploying through a
reverse proxy.

Direct browser access to the raw server from another origin is outside the
supported topology. The raw server sends no `Access-Control-Allow-Origin` and
provides no CORS preflight policy. The change-cursor exposure header grants no
origin access. The authenticated CLI, desktop bridge, and server-to-server
transports keep their existing contracts.
[Fetch Standard, CORS protocol](https://fetch.spec.whatwg.org/#http-cors-protocol)

## 4.7 Project settings (shared / local / client) — core-owned

> **Built (HS2-94, HS2-34, HS2-REF96F, HS2-48XDJR):** `hotsheet_ticketing::settings::Settings` — a flat
> `key -> JSON` map per scope: **global** `${HOTSHEET_HOME}/settings.json`
> (machine-wide and project-independent), **shared**
> `<project-root>/.hotsheet2/settings.json` (committed with the code project), and
> **local** `<project-root>/.hotsheet2/settings.local.json` (kept out of Git by the
> managed `.gitignore` block, §4.7.0). The effective value resolves in precedence **global < shared < local**
> (most specific wins). Driven headless by `hotsheet-cli settings get|set|list
[--scope global|shared|local]`. Client/device-only settings still never enter core.
>
> **Decided (maintainer, 2026-08-20):** project settings are **core-owned and
> CLI-manageable**, not app-only. The client owns _only_ device-specific settings.
> Build: **HS2-94**.

The `.hotsheet2` project directory is intentionally distinct from HS1's `.hotsheet`
runtime directory. This lets both applications operate in one checkout without either
rewriting the other's settings, store link, or generated worklist. On first setup or
settings migration, HS2 reads schema-marked files from the former `.hotsheet` location
and writes their values to `.hotsheet2`; it never treats an unmarked HS1 settings file as
HS2 input and does not delete the compatibility source. The machine-wide default was
already `${HOTSHEET_HOME:-~/.hotsheet2}` and is unchanged.

Every binary resolves that machine home through one resolver,
`hotsheet_ticketing::machine_home` (HS2-1D4DQF). An unset, empty, or whitespace-only
`HOTSHEET_HOME` counts as unset and falls back to `~/.hotsheet2`; a blank `HOME` falls
back to `<temp>/.hotsheet2`, so a failed `HOTSHEET_HOME=$(mktemp -d)` substitution never
writes the index, settings, or checkout registry into the working directory. A non-empty
relative value is an explicit choice and is used as given, relative to the working
directory. `HOTSHEET_CACHE_DIR` follows the same blank-means-unset rule. The web
client's Node bridges apply the same rule to `HOTSHEET_HOME` and `HOTSHEET_LEGACY_HOME`
(default `~/.hotsheet`) through `clients/web/src/machine-home.ts` (HS2-N2HB7G).

The rule itself lives in the dependency-free `hotsheet_sync::env_path` (HS2-15ZN8E) so
crates that do not depend on `hotsheet-ticketing` apply it too: the terminal relay's
`HOTSHEET_LAUNCH_AGENTS_DIR`, `HOTSHEET_LAUNCHCTL` and `HOME` fallback, and the terminal
broker's `HOTSHEET_PROCESS_JOURNAL_HOME`. The desktop shell, a separate Cargo workspace,
keeps a local copy for `HOTSHEET_DESKTOP_STORAGE_DIRECTORY`, and the Node local host reads
the same variable through `machine-home.ts`'s `nonBlank` (HS2-1VF50T). A blank LaunchAgents override
falls back to `~/Library/LaunchAgents`, a blank `HOME` is an error rather than a relative
`Library/LaunchAgents`, a blank `launchctl` override runs `/bin/launchctl`, and a blank
journal home disables broker provenance.

The web client's other path-valued overrides read through the same `nonBlank` (HS2-GVSJ5Y):
`HOTSHEET_REPO_ROOT`, `HOTSHEET_CLI_BIN`, `HOTSHEET_MIGRATE_BIN`, `HOTSHEET_SERVER_BIN`,
`HOTSHEET_HOOK_CLI_BIN`, `HOTSHEET_MCP_BIN`, `HOTSHEET_MIGRATOR`, `HOTSHEET_MIGRATION_JOBS`,
`HOTSHEET_CLIENT_READY_FILE`, `HOTSHEET_DEV_LATENCY_LOG`, and `HOTSHEET_VITE_CACHE_DIR`. A blank
binary override selects the checkout's (or the production host's selected) binary, and a blank
`HOTSHEET_REPO_ROOT` resolves to the checkout two levels above the working directory, as an unset
one does, rather than to the working directory itself. On Windows a `HOTSHEET_CLI_BIN`,
`HOTSHEET_MIGRATE_BIN`, or `HOTSHEET_SERVER_BIN` that names the binary without its `.exe` suffix
passes the bridge's existence check when the `.exe` is present, as `spawn` resolves it (HS2-C4AK2J).

The plain-Node launchers in `clients/web/scripts/` apply the same rule through
`scripts/non-blank.mjs`, a twin of `nonBlank` that `machine-home.test.ts` pins to it (HS2-MVF6X3):
`stable-dev.mjs` reads `HOTSHEET_REPO_ROOT`, `HOTSHEET_WEB_STABLE_TEMP_ROOT`,
`HOTSHEET_WEB_STABLE_SOURCE_ROOT`, and `HOTSHEET_WEB_STABLE_DEPS_CACHE`, and `prepare-desktop.mjs`
reads `HOTSHEET_DESKTOP_NODE`. A blank value takes the unset default: the checkout two levels above
the web package, the per-user cache directory, the web package itself, `vite-deps` beside the
snapshots, and the running Node executable. The launcher passes the pre-bundle store to Vite as
`HOTSHEET_VITE_SHARED_DEPS_DIR`, which the stable-dev Vite plugin reads through `nonBlank` too
(HS2-H3X4JB).

Settings split by **scope**, which maps directly onto the already-decided
shared-vs-local on-disk model ([README](README.md); [02-ticket-storage.md](02-ticket-storage.md)
§2.11). Each scope has a clear owner and a clear on-disk home:

| Scope                    | Examples                                                                                                                                                                                                            | On disk                                                                                                                   | Managed by                                              |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- |
| **Global**               | cross-project personal defaults (default AI tool, editor) set once per machine                                                                                                                                      | **`${HOTSHEET_HOME}/settings.json`** (machine-wide, not tied to a store)                                                  | core → **CLI + server**                                 |
| **Shared**               | auto-context guidance (HS2-25), categories, per-category instructions, custom views, `trash_cleanup_days` retention policy, the project `time_zone` (shared-only, HS2-SZF152), enabled-plugin set for the _project_ | **`<project-root>/.hotsheet2/settings.json`**, committed with the code project and independent of its ticket sources      | core → **CLI + server + client**                        |
| **Local**                | which tools are enabled _on this machine_, index location, machine paths                                                                                                                                            | **`<project-root>/.hotsheet2/settings.local.json`**, gitignored in the code project (machine-local, not device-app-local) | core → **CLI + server**; client via checkout-scoped API |
| **Client / device-only** | window geometry, theme, per-viewer PTY size prefs (§6.7)                                                                                                                                                            | the client's own app storage                                                                                              | **client only — never enters core**                     |

The dividing test: _does a headless CLI or the server ever need this value?_ If yes,
it's shared or local and lives in core-owned settings. If it only means something to
a running GUI on one device, it's client-only and the core never sees it. This is
why `hotsheet settings` (§4.4) can manage the first two scopes with no client at all,
while a window position stays out of the core entirely.

### 4.7.1 The settings key registry and provenance (HS2-Y3D3SW)

The effective-first settings UI (HS2-BDW1BN) shows each setting's effective value with one
scope chip, and offers only the scopes that setting allows. `settings_registry::REGISTRY`
(`crates/hotsheet-ticketing/src/settings_registry.rs`) records, for each user-facing key:

- the scopes a write may target;
- the default write scope, which is the scope the key's feature route already writes, so
  the registry changes no behavior.

The time zone's Shared-only rule is a registry entry, and a test pins its agreement with
`validate_time_zone_write`. `Settings::provenance` reports a key's effective value, the
most specific layer that sets it (none means the built-in default), and each layer's own
value.

The generic routes serve only registered keys:

- `GET /checkouts/{reference}/settings?keys=…` returns that provenance.
- `PUT /checkouts/{reference}/settings/{key}` with `{scope, value}` writes one key to one
  scope.
- `DELETE /checkouts/{reference}/settings/{key}?scope=…` removes the key from that scope
  (Reset).

Refusals:

- An unregistered key gets `unknown_setting` (404).
- A disallowed scope gets `scope_not_allowed` (400).
- The key's ordinary validation still applies.

The Global layer is the server's machine home. After a write or reset, the route runs the
key's feature-route side effects from the new effective value: the Trash "apply now" purge,
and the time-zone baseline and change announcement.

Admitting a key therefore means auditing its feature route first. The first entries are
`auto_group_new_tickets`, `trash_cleanup_days`, `time_zone` and `milestone_rollup_thresholds`.
`auto_context` (HS2-6HNKGA) allows all three scopes and writes Shared by default. It has no
feature route, because it is read when each ticket is served. Its provenance also carries
`built_in`, which holds the built-in category guidance a settings view shows beside the
layers. Keys with a fixed default carry it in `built_in` too (HS2-BDW1BN): `true` for
`auto_group_new_tickets`, `30` for `trash_cleanup_days`, `false` for
`terminal.inherit_global_shell_history`, and Off after 60 seconds for
`permissions.automation`, and `"automatic"` for `ai_setup.refresh_on_open`. Choosing a scope from the built-in default writes that value, and a
test pins that each one passes its key's write validation. Keys without a fixed default,
such as `time_zone`, omit the field. `Settings::set` validates every `auto_context` write:
the value must be a list of `{type, key, text}` entries, every key must be non-blank, and
each `type:key` may appear once per scope. Tag keys compare case-insensitively, because
tags match that way. The CLI and the registry route refuse a malformed or duplicate array.
`terminal.inherit_global_shell_history` (Project › Terminals, HS2-BDW1BN) allows Global and
Local, defaults to Local, and refuses Shared, because shell history is personal. Terminal
launches and both terminal-settings routes read its effective value with the Global layer in
the machine home, so a value for every project on this machine applies to a project without
its own. `Settings::set` refuses a non-boolean value. `permissions.automation` (Project ›
Permissions) is Local only, as `Settings::set` already enforces; Reset removes it, so the
built-in Off applies. Neither key's feature route has side effects to reproduce.
`ai_setup.refresh_on_open` (Project › Project guidance, HS2-K99RB5) is an app setting with a
per-project override: it allows Global (the default write scope, every project on this
machine) and Local (this project on this machine) and refuses Shared, because whether to be
asked before Hot Sheet writes is each person's consent. `Settings::set` refuses any value but
`automatic`, `ask` or `off`. After a write or Reset the generic route forgets a denied update
for that checkout and withdraws its waiting card when the effective mode is no longer Ask.
`project_type` goes through
orchestration logic and is not listed. HS2-KGAA88 admits the other keys as each settings
view adopts the chip. The CLI's `settings get|set --scope` remains the headless path for
any key.

### 4.7.0 The managed project `.gitignore` block (HS2-61ZMVA)

Hot Sheet changes a code project's `.gitignore` through one function,
`hotsheet_ticketing::project_gitignore::ensure_project_block`. Local settings writes
(`settings set --scope local` and the server's checkout settings route) and
`hotsheet-cli link` / `init --standalone` call it, so the CLI and the server keep the
file the same way. It owns one delimited block:

```gitignore
# >>> Hot Sheet 2 (managed; edit outside this block) >>>
/.hotsheet2/*
!/.hotsheet2/settings.json
!/.hotsheet2/groups/
!/.hotsheet2/milestones/
!/.hotsheet2/orchestration.json
!/.hotsheet2/orchestration-plan.json
!/.hotsheet2/orchestration-policy.json
!/.hotsheet2/orchestration-templates.json
!/.hotsheet2/validation-profiles.json
!/.hotsheet2/resource-claims.json
!/.hotsheet2/guidance-owner.json
# <<< Hot Sheet 2 <<<
```

- Everything under `.hotsheet2/` is machine-local except the paths in
  `project_gitignore::SHARED_PROJECT_PATHS`: the shared settings file, the group registry
  ([02](02-ticket-storage.md) §2.7.1), the milestone registry ([38](38-milestones.md) §38.2,
  HS2-9PYNCN), and the shared orchestration files: the target
  manifest, the shared plan, the policy, the plan templates (HS2-A4RVYA), the validation
  profiles, and the project resource-claim registry (HS2-GY8C2D), plus the guidance-writer marker
  `guidance-owner.json` (HS2-77HQZ7), which `setup --guidance-owner` writes and then restores
  the block for. A new machine-local file needs no new ignore line.
  A new shared file must be added to that list. A policy test fails when an orchestration
  `Storage::shared_named` writer or a shared-path constant names a file the list misses,
  and checks with `git check-ignore` that every listed path is committable.
- A project whose block, or equivalent hand-written rules, predates a newly listed path
  gets the current block from the next writer (setup, settings, link, or init). Until then
  the probes report each hidden shared file as a conflict.
- Lines outside the block are never changed. The only exception is the exact
  single-file lines earlier releases appended (`.hotsheet2/settings.local.json`,
  `.hotsheet2/store`); the block replaces them.
- An edited, duplicated, or unterminated block is restored to the rules above in place.
  CRLF files stay CRLF.
- When no block exists and `git check-ignore` reports that the existing rules already
  give every Hot Sheet path the expected outcome, the file is left alone.
- After writing, Git is asked how the shared and machine-local paths resolve. A rule that
  hides a shared path (a bare `.hotsheet2/` ignores the directory, so no `!` rule can
  re-include `settings.json`) or re-includes a machine-local one prints a warning naming
  the rule. Hot Sheet does not edit that rule. Outside a Git work tree the block is
  written without the check.
- `setup --diagnose` reports a `.gitignore` write only when this function would write.
- Group registry writes do not touch `.gitignore`; they change only registry paths
  (HS2-9EGWC4).
- AI-tool MCP configs owned wholly by Hot Sheet stay in `.git/info/exclude` (§4.4 setup),
  and a ticket store's own `.gitignore` is maintained by the store.
- Git reads `info/exclude` and `info/attributes` while Hot Sheet edits them. Each edit
  replaces the whole file atomically, so a concurrent `git status` never reads a partial
  file. Attribute registration also holds a lock and re-reads the file before writing, so
  it never loses another registration's line; worklist refreshes leave no lock file in
  the user's Git directory (their racing writers append the same rule). A writer creates only
  `info/` inside a Git directory that still exists, never a removed Git directory
  (HS2-2JEWJE, HS2-070XT5). An exclude file that is not UTF-8 text is left unchanged by a
  worklist refresh. Setup plans its exclude lines as line additions and removals and
  replays them on the file as it is at apply time, so a rule a worklist refresh or the
  user added after planning is kept (HS2-10Z39T).

Checkout-owned settings remain available when a project has zero ticket sources and have
one identity when it has several. Older `hotsheet-settings.json` and
`hotsheet-settings.local.json` files beside linked git stores are deterministic read-through
inputs (default source first) until the project file is written or setup migration copies
them forward; legacy store-only/serverless APIs retain their old paths rather than creating
`<ticket-store>/.hotsheet`. Global settings and ticket-source discovery are unchanged.
Settings rewrites replace each scope file atomically so concurrent CLI and server readers see
complete JSON before or after a write. `set`, `unset`, and migration hold a cross-process
lock for the entire read-modify-write transaction of each scope, preventing concurrent
writers from silently dropping different keys. Lock files live under
`${HOTSHEET_HOME}/settings-locks`, outside the committed project settings directory. Each
lock file records the settings path it guards. On Unix, at most once an hour
(`.last-prune` marker), a writer removes unheld locks whose settings file no longer
exists, plus legacy empty locks, so a lock is not left behind for every temp project ever
seen (HS2-MZ1TMH). A writer re-checks after locking that its open file is still the one at
the lock path, and retries if a prune replaced it. Windows does not prune.

`ticket_store_sync.ask_ai` is `off`, `session`, or `start` (the default when unset); the
settings writer rejects any other value. It chooses how a ticket-store sync that cannot
finish alone asks an AI ([02](02-ticket-storage.md) §2.12.4, HS2-QR1K8R), together with
the project's `ai.defaults.tool`.

`time_zone` is the project time zone (HS2-SZF152, [38](38-milestones.md) §38.3): an IANA zone
name from the zone database, or `UTC`, stored **only** in Shared scope so every clone computes
the same due-date deadline. Unset reads as `UTC`, never the device's zone. A write to the local or
global scope is refused with `time_zone_shared_only`, and an unknown name with
`invalid_time_zone`; a written name is stored in the database's own spelling (`utc` becomes
`UTC`). A value found in another scope is ignored. A hand-edited unknown shared name reads as
`UTC`: `hotsheet-cli settings get time_zone` prints `UTC` and warns on stderr naming the value,
and `GET /checkouts/{id}/time-zone-settings` returns it as `invalid_value` with a
`diagnostic` sentence. `settings set time_zone <zone>` defaults to the shared scope, and
`PUT /checkouts/{id}/time-zone-settings` (`{ "time_zone": "Europe/Berlin" }`) is its HTTP twin;
both refusals carry the stable code (the HTTP error's `code`, the CLI message's trailing
parenthesis).

`trash_cleanup_days` is a positive whole number stored in Shared scope. Its documented and
runtime default is 30. The server validates checkout-scoped writes, the generic CLI settings
writer rejects invalid values, and `hotsheet-cli purge-trash` reads the effective project
value unless `--older-than-days` explicitly overrides the current run.

The `commands` key is a machine-local array of typed definitions: `id`, `title`, exact
`program` + `args`, optional `group`/`confirmation`, and optional `cwd`. Without `cwd`
the checkout-scoped command runner uses the code-project root; HS1 migration sets it to the original
code-project root so imported shell and AI command buttons retain their working-directory
semantics without embedding a shell-formatted `cd` string. Definitions, run history,
lookup, and cancellation are isolated by checkout on a shared server. Program Jobs use
shared Job cancellation and outcomes. The legacy direct-run server records a successful
cancel signal before publishing the resulting exit. A natural exit observed first retains
its completion state (HS2-H4CXHV).
The command editor sends `X-Hotsheet-Command-Write-Session` and an increasing
`X-Hotsheet-Command-Write-Sequence` with each `PUT /commands`. Both headers must
be present together. The server returns `409` when a request's sequence is no
newer than the last committed one for that checkout and editor session, so a
delayed autosave cannot replace a later page-hide save. The write and live
definition update share the ordering guard. The browser keeps its sequence in
session storage across reloads. `GET /commands` and `GET /command-groups` return
strong content revisions in `ETag`; both root and checkout-scoped `PUT` routes
require `If-Match` with the revision the writer read. Missing preconditions return
`428`, and a stale revision returns `409`. `If-Match: *` explicitly requests an
unconditional administrative replacement. Revisions derive from persisted content,
so a stale editor remains stale after a server restart or a CLI settings edit. A
newer sequence from the same editor can follow its own in-flight save's revision,
but a write by a different editor still conflicts (HS2-X2A3C1).
The server repeats the revision check while holding the global, shared, and
local settings file locks, so a separate `hotsheet-cli settings set` or
`unset` cannot write between the final comparison and replacement
(HS2-KYP8ZT).
The CLI exposes that same live runner without opening the web client. Start a server for
the selected `-C` ticket store, then use a registered checkout id, alias, or path:

```sh
hotsheet commands list web
hotsheet commands groups web
hotsheet commands run web build
hotsheet job list --checkout web
hotsheet job show <job-id> --checkout web
hotsheet job tail <job-id> --checkout web --after 0 --follow
hotsheet job cancel <job-id> --checkout web
hotsheet commands history web
hotsheet commands get web <legacy-run-id> --after 0
hotsheet commands cancel web <legacy-run-id>
```

Each command prints JSON. `commands run` returns a JobView immediately for a configured
program, using ordinary `job list`, `show`, `tail` and `cancel` for its state, output and
cancellation. `commands get` and `cancel` also accept the program Job id for existing
callers. A direct shell/AI run returns the legacy CommandRun; legacy `get` accepts a
sequence cursor, and `history` lists only direct legacy runs and launch records in the
server's bounded in-memory history. Program Jobs survive a server restart until ordinary
Job retention or dismissal. From a genuinely ticket-spawned invocation, use
`commands run web build --ticket <connection_id:native_id>` to deliver the qualified result
summary. Omit the option for a transient run. The CLI discovers the local server for `-C`,
sends its machine-local secret only in the request header, and uses checkout-scoped routes.
An absent server, unknown checkout or command, non-linked source, and a run from another
checkout fail explicitly.

Run an AI command's configured action with `hotsheet-cli -C <store> commands ai-run <checkout> <id>`
(HS2-PYYY35). Start the Hot Sheet app or run `hotsheet-cli -C <store> serve` first. The command
waits for the server's JSON receipt, which includes `action`, `delivery` (`queued`, `started`, or
`failed`), `ticket.slug`, and `reason` when delivery fails. An AI command with no configured action
queues its ticket. Use `commands run` for the separate shell and program command runner.

Command schedules have their own headless commands (HS2-ZYWCKS). Every command kind can be
scheduled (HS2-8J7ZRF): a shell or program schedule takes `--action command-default`
(Run Command), `run-command` or `create-ticket`, and runs each occurrence as a background
Job linked to its ticket (`docs/06-clients.md`, Shell and program schedules):

```sh
hotsheet commands schedule list web
hotsheet commands schedule set web review --repeats weekly --weekdays mon,wed --at 09:00 \
  --time-zone America/New_York --start 2027-01-04 --exclude "2027-12-24 - 2028-01-01"
hotsheet commands schedule preview web --repeats monthly --days 1,3-5 --at 08:00
hotsheet commands schedule delete web review
```

- **Flags.** There is a flag for every field of the Schedule Command dialog: `--repeats`, `--at`, `--time-zone` (default: this machine's zone; every name resolves against the bundled time-zone database, so each host reads it the same way, HS2-NS1B5Q), `--date`, `--start` (default: today), `--every`, `--weekdays`, `--on day-of-month|last-day|weekday-occurrence`, `--days`, `--occurrence`, `--weekday`, `--month`, `--dates`, `--end`, `--count`, `--exclude`, `--action` and `--paused`. `--dates` and `--exclude` take the dialog's dates and ranges, and `--days` takes `1,3-5`.
- **Output.** `set` and `preview` print the next three runs.
- **Idempotency.** Repeating a `set` changes nothing; pass `--start` so a rerun on a later day is identical. A changed rule starts from now and never backfills. Deleting a missing schedule changes nothing.
- **With a server.** With a server running for `-C`, each command goes through `/checkouts/{reference}/command-schedules`, so the scheduler wakes and open windows update.
- **Without a server.** `set` and `delete` write the checkout's local `command_schedules` setting directly, and `list` and `preview` compute from the same engine. stderr says so, and a server started later picks the schedules up. Both paths share `command_schedules::saving` for validation and cursors.
- **Shared commands (HS2-SAFSHN).** A command committed in the project's shared settings can be scheduled like a machine-local one. The schedule stays in this machine's Local scope on every path. `settings set command_schedules` refuses the shared and global scopes ("command schedules must be project-local"). The scheduler never reads a `command_schedules` value committed to the shared file, so a pull never schedules anything on another machine.

The sibling machine-local `command_groups` key is an ordered list of group names the
command settings editor keeps even while no command is in them (HS2-EZ5KMC), so an empty
"Add group" group, or a group emptied by deleting or moving its last command, survives a
reload until the user deletes it. `GET`/`PUT /command-groups` (and the checkout-scoped
`/checkouts/{reference}/command-groups` the client uses) read and replace it; writes are
trimmed, blank names dropped, and duplicates collapsed. The generic settings writer
rejects anything but a list of strings, so `hotsheet-cli settings set command_groups`
is the equivalent headless path. Group writes use their own `ETag`/`If-Match`
revision, independent of command definitions. The browser retains a conflicting
draft and asks the editor to copy it before reloading the current remote settings.

Rich-activity distillation is a stricter case: consent is read from the **local scope
only**, even though normal effective settings permit shared/global fallback. A committed
project must not opt another collaborator into summarization. Enable the built-in,
no-network deterministic adapter with:

```sh
hotsheet settings set activity_distillation \
  '{"enabled":true,"adapter":"deterministic","deterministic_fallback":true}' \
  --scope local
```

The failure fallback defaults to `false`; the example opts into it explicitly. This is
separate from selecting the deterministic adapter itself.

Set `enabled` to `false` (or unset the local key) to stop it immediately; pending
in-memory windows for that checkout are discarded. Project-attributed events resolve the
explicit checkout id/root, verify that the checkout links the target store, and keep each
checkout's candidate window separate even when the store is shared. Events without a
project identity retain the legacy store-only policy; an invalid explicit identity is not
silently guessed. Native clients can select a client-owned adapter such as
`apple_foundation_models`. The server records and broadcasts the normalized local stream
but never loads Apple Foundation Models or any other client model.

Shared settings are versioned by the code project's git, independently of whether its
tickets use zero, one, or several stores; local settings are disposable machine state. The
`plugins` module reads the enabled-plugin set from settings to decide what `hotsheet
setup` writes ([05](05-ai-tool-plugins.md) §5.1a).

### 4.7.1 Secure provider keys

> **Built (HS2-M1XMSX):** `hotsheet_ticketing::secrets` provides an injected
> `SecretStore` port, native macOS Security.framework Keychain, Linux Secret Service
> (`secret-tool`), and Windows Credential Manager adapters, plus a global provider registry. `hotsheet key
set|get|list|delete|recover` is the headless CLI surface; `set` uses a hidden prompt when
> stdin is a terminal and accepts piped stdin for automation. `${HOTSHEET_HOME}/keys.json` contains provider names and fallback environment
> variable names and non-secret account labels, is mode `0600` on Unix, and never contains
> secret values. A Hot Sheet GitHub sign-in records its `site` (the web origin signed in to)
> and, when available, its authenticated login as `identity`; both survive token refreshes
> (HS2-16MYXN, HS2-1D350D).

Machine key commands use `${HOTSHEET_HOME}` independently of the checkout's
ticket store. Their successful operations leave its ticket index and worklist
untouched (HS2-C3ST2S).

**Serialized metadata updates (HS2-HWC0FS):** the metadata mutators use one
stable per-account operation lock followed by short metadata transactions. Native
set/delete run outside the metadata lock; each successful native result is followed
by a fresh merged, owner-only staged write, file sync, atomic rename and directory
sync. Set/delete publish even an unchanged or empty map. Unchanged site/identity
backfills do not publish. The legacy JSON map and public metadata fields are retained.
No native value is blindly deleted or restored if metadata completion fails:
`MetadataCommitIncomplete` reports the partial outcome, and the account then needs
explicit recovery (below). A failure after rename may already have published a
complete map; this is not a native/metadata atomic transaction.

**Unfinished changes and explicit recovery (HS2-67SP63):** inside the same account
transaction, a set or delete first durably writes one private pending record,
`key-metadata-locks/<sha256(account)>.pending`. The record is owner-only, holds the
operation kind, an operation id, the generation a set will publish, and whether a
delete began with a row. It never holds secret material. The record is written
before the backend call and removed only after the operation's metadata publication
is observed, or when the backend proves the failure changed nothing. The
machine-secret backend proves this for failures before the account's envelope write,
such as a denied or missing master. Any other backend error, any publication
failure, and any process interruption leave the record in place. While it exists:

- the stored value is fenced: `get`/`get_exact`, credential resolution and the
  server's managed cache return `RecoveryRequired` without reading the backend or
  serving a cached value; a read that overlaps a newly written record is discarded;
- a further set or delete for that account is a typed `RecoveryRequired` conflict
  before any backend call; other accounts proceed normally;
- `key list` marks the account `[recovery required]`; public metadata and the
  legacy `keys.json` projection are unchanged, and the record lives outside it.

`hotsheet key recover <name>` (`KeyRegistry::recover`) is the explicit, idempotent
recovery step. With nothing pending it writes nothing. If the recorded operation's
publication is already visible (its generation is published, or a delete's row is
gone), recovery lifts the fence without backend writes. Otherwise an unfinished
delete is deleted again. An unfinished replacement needs the key entered again: a
terminal is prompted, while scripts pass `--reenter` with piped stdin. `--delete`
removes the key instead. The resolution is itself fenced like any change, so a
recovery that is interrupted can be repeated. The explicit environment fallback
`HOTSHEET_API_KEY_<NAME>` is not fenced. A value already returned to a caller before
the change began is not revoked. The fence adds no lock: it is owned by the existing
per-account lock, the account → metadata order is unchanged, and no lock is held
across a backend call. The healthy path makes the same backend calls as before
(one per set/get/delete). Cached managed reads still need one backend read per
published generation.

**Restoring `keys.json` by hand is unsupported (HS2-67SP63).** There is no restore
command. A restored old map can bring back old generations and labels that no
longer match the stored values. To recover from a lost or damaged map, re-enter
each key with `hotsheet key set` (or sign in again) instead.

Windows uses the same owner contract. Unsupported platforms explicitly refuse mutation,
with get/list unchanged. Older writers do not participate in these locks.

**Windows owner:** one shared transaction owner uses
concrete Unix/Windows filesystem helpers. Windows uses effective TokenUser ownership,
live volume/file IDs, real LockFileEx, reparse/special/hardlink refusal, and current-path
handle checks. Existing directories accept mutating allow ACEs only for the current SID,
SYSTEM or Administrators; unknown ACL forms and unproved ownership refuse, without ACL
repair. New objects get an explicit current-user owner and protected user-only DACL
before any metadata byte is written. Native SecretStore calls remain outside metadata,
provider and checkout locks. Unix preparation syncs newly created components and their
parent entries before native work; existing Unix ownership policy is retained.

Windows publication flushes a private staged file, requests same-volume write-through
replacement, then flushes/verifies the published object. This is not a portable Windows
directory-fsync or universal power-loss guarantee. Failure after native success remains
`MetadataCommitIncomplete`; no ACL takeover, destructive compensation, copy fallback or
old-map restore is automatic. Ordinary valid-map recovery runs `key recover` after
fixing the filesystem condition (HS2-67SP63). Malformed/foreign-owned
metadata requires explicit review, not silent initialization to an empty map. Platform
fixtures and actual Windows parent flows are selected by platform CI.

**Managed cache eligibility (HS2-HWC0FS):** the same top-level account map
privately stores an optional canonical 26-character ULID `credential_generation` beside
the unchanged public metadata fields. Successful native set followed by metadata commit
rotates it; site/identity updates preserve it, true no-ops leave bytes unchanged, delete
removes the row, and legacy backfill never creates one. Public list/account DTOs do not
contain this field. Managed values and denials are cached only while the selected row
has a valid generation and the observed document remains unchanged at installation.
Missing rows/fields, null, wrong-type, malformed or oversized single generations bypass
the cache. Old well-formed serde-map readers ignore the field; successful old whole-map
writers drop it, so repeated identical generation-less maps still bypass caching.

A duplicate known `credential_generation` property is now a malformed document, like
duplicate known public fields: list and mutations refuse, with no native mutation;
cache observation treats it as uncacheable. This is deliberately narrower than accepting
every unknown-field JSON shape the old projection ignored. A new writer does not silently
repair duplicates during refusal; an explicit well-formed replacement can remove them.
Native success with incomplete metadata publication is still not atomic. Since
HS2-67SP63 it is fenced until explicit `key recover`. Restoring an old map by hand
is unsupported and is not rollback-proof; re-enter keys instead. Stable eligible
reads keep their managed fast path; generation-less legacy reads may access the
underlying store repeatedly.

Settings refer to a secret as `{ "secret": "provider-id" }`; consumers call the
shared resolver. Since HS2-5A6JNS, the OS credential store holds one machine master.
Provider values and permission-vault master values live in authenticated, owner-only
envelopes under `${HOTSHEET_HOME}/machine-secrets/`, with a distinct derived key per
account. A successful master read is cached for the current machine-local revision.
Native master lookups release the directory and process-cache locks while the OS
may prompt, then check the revision and any pending rotation before using the result
(HS2-TWPFNG). Root creation, rotation and restore invalidate old observations before
replacing the native item. The first access to an
old per-account Keychain item copies and verifies its envelope; the old item remains
for recovery, but later reads use the envelope. Corrupt envelopes and a missing or
denied master fail closed rather than falling back to old credentials. The first
migration launch may still request access to those old items.

`hotsheet key master-export --output <backup>` writes a new owner-only root backup;
`master-restore --input <backup>` verifies it against existing envelopes before
restoring a missing root. `master-rotate` re-encrypts envelopes under a new root;
`master-resume` completes a rotation interrupted after the native root changed.
`master-cleanup-legacy --backup <backup>` verifies the current backup and every
envelope before removing migrated per-account OS items.
Keep the backup outside the repository and treat it as access to every local secret.

**Stale native items (HS2-R7Y4H0).** `hotsheet key native-items [--accounts]` lists this app's native items by family
(machine master, unfinished rotation, legacy `permission-rules-v3-*` keys, legacy
permission vault masters, provider and other legacy keys) and says how many are
migrated to an envelope in this machine home. It reads item attributes only, never
a value, and is macOS-only: Linux `secret-tool search` prints values and Windows
`CredEnumerateW` returns them, so on those platforms it prints manual steps
(`cmdkey /list:com.smalltale.hotsheet2*` on Windows, the keyring manager on Linux).
`hotsheet key native-prune --family permission-rules-v3` counts the legacy v3
permission keys and removes them only with `--delete`. Each v3 key opens one v3 rules
file, and every such file becomes v4 on its first load, so the remaining keys are
consumed leftovers or orphans of deleted test directories. A key whose v3 file was
never loaded since would take that file's remembered approvals with it. Both commands
use the guarded native adapter, so test processes (`cfg(test)`,
`HOTSHEET_NATIVE_SECRETS=deny`) are refused; `crates/hotsheet-ticketing/tests/native_keychain_policy.rs`
pins that no other source calls a native credential API and only one Linux shim test
lifts the deny.

Early unisolated test runs and per-build development binaries each added an
application and a code-hash partition to the master item's access list; HS2-K30Y2Y
tracks keeping development rebuilds on one identity. To reset that list on macOS,
quit the desktop app and stop local servers, then:

1. `hotsheet key master-export --output <backup>` (outside the repository).
2. `security delete-generic-password -s com.smalltale.hotsheet2 -a machine-secrets-v1-master`.
   Never add `-g` or `-w`; they print the value.
3. `hotsheet key master-restore --input <backup>`. It authenticates an existing
   envelope with the backup before recreating the item, whose access list then names
   only the restoring binary. With no envelopes there is nothing to restore; the next
   key write creates a new master.
4. Start Hot Sheet and allow its one Keychain request. Then delete the backup or keep
   it as securely as the master itself.

If no credential exists, the only fallback is the explicit read-only environment variable
`HOTSHEET_API_KEY_<NORMALIZED_PROVIDER>`. There is deliberately no plaintext file
fallback: an unavailable keychain makes writes fail closed. Secret values must not be
placed in project/global settings, ticket files, logs, diagnostics, or command arguments.

#### Credential resolution by opaque reference (HS2-TVWKMS)

`hotsheet_ticketing::credential_resolution` is the single contract a consumer (a ticket
provider, a live test tier, a future egress proxy for cloud workers) uses to obtain a
credential. The consumer holds only an opaque `CredentialRef` and receives a value with
an `expires_at`. It must ask again after expiry: the resolver never serves a cached value
within `EXPIRY_MARGIN` (30 s) of its expiry. Each reference names one strategy:

- `static`: a pasted key in the `SecretStore`, re-read after 5 minutes so a replaced key
  takes effect.
- `vault_read`: a vault item, re-read after the vault's own TTL.
- `oauth_refresh`: a persisted `Grant` in a `GrantStore` (HS2-BTPA9Q) that holds:
  - the refresh token;
  - the last access token and its `expires_at`;
  - non-secret provider details such as the token type and scope.

  A persisted access token that is still valid outside the store's refresh margin
  (`EXPIRY_MARGIN` by default) is returned as is, so short-lived CLI processes reuse it.
  Otherwise the resolver:
  1. takes a process-wide refresh lock for that grant;
  2. reads the grant again, because another caller may have refreshed it;
  3. runs the store's `before_refresh` check;
  4. mints through a `TokenEndpoint`;
  5. saves the new access token, its expiry and the rotated (or previous) refresh token in
     one write before returning the token.

  A due grant without a refresh token fails as `Expired` ("sign in again"). A revoked grant
  purges the cache and fails with "sign in again". A transient failure, a refused check and a
  refused save write nothing and keep the stored grant. `SecretGrant` is the generic store:
  JSON in one `SecretStore` account, where a bare value is read as a refresh token, for
  sign-ins that store nothing else (GitLab HS2-TQJBTF); Jira's sign-in keeps its app and
  site with the grant in its own bundle store (below). `resolve_grant` resolves one grant
  once, without a cache, for stores that borrow request state. Refreshes are serialized only
  within one process; two processes can still refresh the same grant at once (HS2-C5XFEN).

A provider instance declares its supported strategies, and any other fails explicitly
rather than falling back. Each resolution emits one `hotsheet::credentials` tracing event
with the reference, strategy, consumer and outcome (`fetched`, `cached`, `persisted`,
`refreshed` or `refused`),
never the value; `Resolved` prints its value as `<redacted>`. `credential_resolution::fixtures`
provides a fake clock, a scripted token endpoint, a fake vault and an in-memory secret store
for consumers' tests.

**Consumers (HS2-77WFZ4).** Each provider kind declares its strategies in
`provider_capabilities`: `github`, `jira` (HS2-HP35HT) and `gitlab` (HS2-TQJBTF) accept
`static` and `oauth_refresh`; installed-source kinds accept `static` only.

- Pasted keys resolve as `static` references through `resolve_registry_key`: the Jira and
  GitLab token read in `connection_access_token` (which still honors the
  `HOTSHEET_API_KEY_*` override) and installed-source credential references (read exactly,
  without the override). The resolver lives for one read, so a replaced key applies on the
  next read as before; no value is cached across reads. A missing key still fails as "no API
  key registered", and any other storage failure keeps its original type, so routes render
  it as before. Each read emits the `hotsheet::credentials` audit event, consumer named by
  the provider kind (`installed-source` for packages).
- The local-only live tiers (HS2-JMPW92) read each `op run`-injected token as a
  `vault_read` reference over `EnvironmentVault` (`hotsheet_extsync::live_credentials`).
  The GitHub tiers fall back to the `github-live` registry key as a `static` reference. The
  live tier declares its own strategies (`static`, `vault_read`), since it is a consumer
  rather than a provider connection.
- GitHub token reads (`connection_access_token`, `public_connection_access_token` and
  `access_token_from_raw`) resolve through the contract (HS2-BTPA9Q, the maintainer's choice
  on HS2-77WFZ4). Each read emits one audit event with consumer `github`.
  - **Device sign-in bundle.** The bundle is an `oauth_refresh` grant whose `GrantStore` is
    the keychain item.
    - Loading uses the bundle already read, so a valid token costs no second keychain read.
    - The access token is due 60 s before `obtained_at + expires_in`.
    - The store calls `ConnectionRead::check()` before each re-read, refresh and save.
    - On a connection read, the store reads the item again under the refresh lock and refuses
      (`Drift`) a bundle that is no longer the same sign-in, meaning a changed client id or
      web base, or a personal token. An explicit account lookup (`access_token_from_raw`)
      keeps its single keychain read (HS2-6H8ZY6) and re-uses the value already read, so only
      connection reads pick up a refresh that another thread saved meanwhile.
    - Saving rewrites the whole bundle: `obtained_at = now`, every field of the refreshed
      token, and the previous refresh token when GitHub does not rotate it.
  - **Checks and errors.** The origin and web-base checks, `validate_bundle_origin` and the
    checks before and after the read are unchanged. Typed errors (`Endpoint`, `Secret`,
    `Invalid`, `Expired`, `Refresh`) come back exactly as before.
  - **Personal tokens.** A GitHub personal token resolves as a `static` reference over the
    value already read.
- Jira OAuth 2.0 (3LO) sign-ins (HS2-HP35HT, `hotsheet_extsync::jira_oauth`) resolve
  through the same contract with consumer `jira`. A Jira source whose settings carry
  `cloud_id` reads its credential reference as a `jira_oauth` keychain bundle: the app's
  client id (and client secret, when the app has one), redirect URI, auth and API gateway
  bases, the site, its cloud id and the persisted `Grant`. The bundle's `GrantStore` reads
  the item (honoring the `HOTSHEET_API_KEY_*` override like other connection reads), refuses
  a pasted token, a bundle for another cloud id and clear-text (non-loopback `http`)
  endpoints, refreshes 60 s before `expires_at`, and saves by rewriting the whole bundle
  with the rotated refresh token in one write. The client id and endpoints for a refresh come
  from the stored bundle, never from the source settings. Sources without `cloud_id` keep
  the pasted-token `static` read unchanged.
- GitLab OAuth sign-ins (HS2-TQJBTF, `hotsheet_extsync::gitlab_oauth`) resolve the same way
  with consumer `gitlab`. A GitLab source whose settings carry `auth: "oauth"` reads its
  credential reference as a `gitlab_oauth` keychain bundle: the application id (and secret,
  when confidential), redirect URI, instance, API root, username and the persisted `Grant`.
  The bundle's `GrantStore` refuses a pasted token, a bundle whose API root differs from the
  source's `api_base` (default `https://gitlab.com/api/v4`) and clear-text endpoints,
  refreshes 60 s before `expires_at` and rewrites the whole bundle with the rotated refresh
  token in one write. Sources without `auth: "oauth"` keep the pasted-token `static` read.

## 4.8 Implementation decisions

- **Implementation language.** Rust implements the shared core, server, and CLI.
  See [09-technology-decisions.md](09-technology-decisions.md) §9.2.
- **MCP transport.** The shipped `hotsheet-mcp` shim exposes the tool surface over
  stdio JSON-RPC 2.0. It can read a store directly or use a server-backed mode.
  See [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.8.

## 4.9 Cross-references

- Storage: [02-ticket-storage.md](02-ticket-storage.md) · Index: [03-indexing-and-query.md](03-indexing-and-query.md)
- AI-tool plugins (loader, setup ownership, external plugins): [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.1a, §5.11
- Clients (API consumers) + server auto-start lifecycle: [06-clients.md](06-clients.md) §6.2
- Language/runtime decisions + server-separation ADR: [09-technology-decisions.md](09-technology-decisions.md) §9.1e, §9.2
