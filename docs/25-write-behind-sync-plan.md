# Durable write-behind for ticket providers (HS2-BH3CSK)

## What is slow now

The original 100-ticket Completed-to-Verified Git batch spent roughly 15 seconds
persisting because the server performed a Git commit, index refresh, event, and
worklist update for every ticket. HS2-0JZDQ8 replaced that path with one commit per
store and one refresh. Two real Git-store runs persisted in 722 and 808 ms. The latest
`Server-Timing` sample was 71.5 ms admission, 115.8 ms file writes, 310.6 ms Git,
77.3 ms index, 1.7 ms events, 0.5 ms worklist, and 601.6 ms total server work; a
subsequent two-page query took 14 ms. The board projected the move and refill in
61 ms. There is no current local-Git evidence that a new log is needed for this
100-ticket action.

The web client already projects single and bulk changes before the request finishes.
Bulk Git updates use `/checkouts/{reference}/tickets/batch`; sources without atomic
batch support use one awaited PATCH per ticket and show progress. GitHub, GitLab,
and Jira adapters currently read the remote issue, check its concurrency token,
then write it. Their `offline_mutation` capability is false. With 100 external
tickets, serial network round trips and rate limits can dominate. This is a path
analysis, not a measured external-provider latency claim. The live GitHub adapter
has a ten-second issue-list read snapshot, but no durable pending-write overlay.

## Proposed contract

Keep the native provider authoritative. A separate **durable outbox** records local
intent until the provider confirms it. Do not put pending writes in the disposable
search index or rely on browser memory. A write-behind endpoint acknowledges only
after its outbox transaction is durable, returning an operation ID and projected
ticket(s) marked `pending`. It must not claim that the remote provider has committed.
Existing synchronous PATCH behavior remains available until every caller understands
that distinction.

Each intent stores provider connection and native ticket ID, operation ID and
idempotency key, actor, creation time, ordered per-ticket sequence, base remote
token and field values, patch, retry state, and last error. Credentials remain in
the existing keychain, never in the outbox. A small SQLite database using its own
WAL mode is a reasonable first implementation: one transaction can durably accept
a 100-ticket batch; the queue is distinct from the rebuildable index. Set a bounded
queue size and return explicit backpressure when full. Startup recovery must resume
accepted intents; compaction removes only confirmed and safely retained audit
records. A rotating file log is an alternative only if it provides the same atomic
batch, crash recovery, and compaction guarantees.

Reads merge the latest remote snapshot with pending intents in per-ticket order,
including list rows, counts, full ticket reads, search, and change events. The
overlay is always labeled provisional. A remote refresh never erases local intent
merely because the remote response is older. Pending updates survive browser and
server restart. On confirmation, replace the projection with the provider response
and advance the remote token; on rejection, keep the intent and show `needs
attention` until retry or explicit discard. Undo creates a compensating intent rather
than pretending an already dispatched write can be cancelled.

## Dispatch and contention

Use bounded concurrency per provider, serialize writes per ticket, honor provider
rate-limit reset and `Retry-After`, and retry transient failures with jitter. Distinct
fields can be rebased onto a fresh remote version. For a same-field conflict, retain
the local intent in the projection while the worker obtains a fresh remote version;
ordinary ticket fields should apply the latest local intent by default and record
the overwritten remote value for review. Destructive actions, cross-provider moves,
claims, and attachment mutations need explicit operation-specific conflict rules
before entering this queue. Never infer that a timed-out create or note append failed:
retry only with a provider idempotency key or a searchable operation marker, otherwise
pause it as an uncertain outcome for reconciliation.

The worker reports `queued`, `sending`, `rate_limited`, `needs_attention`, and
`confirmed` with operation IDs. The client shows pending counts and per-ticket
state, provides retry/discard where safe, and keeps the existing optimistic board
response. A successful transport response is not enough if its returned version
does not contain the intent; read back or use provider acknowledgement semantics.

## Delivery and evidence gates

1. Instrument external-provider GET, token check, PATCH, remote acknowledgement,
   queue wait, and projection latency with redacted `Server-Timing` and client timing.
   Run 1, 20, and 100-ticket fake-transport tests with controlled latency/rate limits
   plus an opt-in real-provider benchmark. Compare this with the current Git baseline.
2. Add the durable outbox and overlay behind a capability and feature flag for one
   provider. Preserve synchronous endpoints. Prove atomic batch acceptance, restart
   replay, idempotent retry, read-your-writes, and bounded backpressure.
3. Add provider-specific dispatch and conflict handling, then the pending/failed UI.
   Test remote update races, out-of-order events, partial batches, offline/reconnect,
   rate limits, timeout-after-success, and multi-client reads. Extend to the other
   providers only after the first provider passes those gates.

The local Git path stays synchronous for now: its measured persistence is under one
second for this case and gives immediate file durability. Revisit it only if a new
profile shows a concrete remaining bottleneck.

### Phase 1 measurement (HS2-ZHN7XS)

Provider ticket PATCH now reports redacted read, token-check, write, acknowledgement,
queue-wait, and total durations in `Server-Timing`. Queue wait is zero while there is
no durable provider outbox. The web client emits optimistic projection, request, and
single-ticket sequencer wait durations through `hotsheet:mutation-timing`; bulk events
include their count. These measurements preserve synchronous mutation semantics.

The controlled GitHub, GitLab, and Jira fake transports wait 2 ms for each GET
and 3 ms for each PATCH or PUT. Jira's current update path also reads the issue
and comments after PUT to acknowledge the result. GitLab and GitHub decode the
write response as their acknowledgement.
One local run of `cargo test -p hotsheet-extsync --test provider_latency -- --nocapture`
measured serial writes as follows; the numbers include test runner scheduling and are
diagnostic, not a real provider service-level claim:

| Provider | Tickets | Batch elapsed | Per-ticket p50 / p95 | Read p50 / p95 | Write p50 / p95 |   Ack p50 / p95 |
| :------- | ------: | ------------: | -------------------: | -------------: | --------------: | --------------: |
| GitHub   |       1 |        9.0 ms |         9.0 / 9.0 ms |   3.7 / 3.7 ms |    4.2 / 4.2 ms | response decode |
| GitHub   |      20 |      147.4 ms |         7.5 / 8.4 ms |   3.2 / 3.5 ms |    4.4 / 4.9 ms | response decode |
| GitHub   |     100 |      785.3 ms |        7.6 / 10.4 ms |   3.1 / 3.7 ms |    4.5 / 6.3 ms | response decode |
| GitLab   |       1 |        9.5 ms |         9.5 / 9.5 ms |   3.5 / 3.5 ms |    5.1 / 5.1 ms |    0.0 / 0.0 ms |
| GitLab   |      20 |      153.4 ms |         7.8 / 8.4 ms |   3.2 / 3.6 ms |    4.6 / 4.9 ms |    0.1 / 1.0 ms |
| GitLab   |     100 |      790.3 ms |        7.6 / 10.1 ms |   3.1 / 4.2 ms |    4.6 / 5.1 ms |    0.0 / 0.1 ms |
| Jira     |       1 |       14.7 ms |       14.7 / 14.7 ms |   3.5 / 3.5 ms |    4.6 / 4.6 ms |    6.6 / 6.6 ms |
| Jira     |      20 |      285.6 ms |       14.3 / 15.9 ms |   3.2 / 3.8 ms |    4.6 / 5.1 ms |    6.5 / 7.7 ms |
| Jira     |     100 |     1451.2 ms |       14.0 / 19.1 ms |   3.2 / 4.0 ms |    4.6 / 5.1 ms |    6.2 / 8.7 ms |

In a controlled 100-ticket run that returned a 429 for every twentieth GET, five
mutations failed explicitly; the current synchronous path did not queue them. The
roughly 0.8-second fake GitHub and GitLab 100-ticket results exceed the 601.6 ms
measured local Git 100-ticket server work above; Jira takes about 1.5 seconds with
its acknowledgement readback. These are controlled adapter costs, not live-provider
latency claims. Real provider round trips and rate limits should be measured before
committing to a write-behind implementation. The strongest phase 2 candidate is
Jira serial 20- and 100-ticket field edits because the required read, PUT, and
readback amplify latency. GitHub and GitLab multi-ticket field edits follow closely;
GitHub status updates use the same read/write path. Single-ticket edits and the local
Git batch do not yet justify an outbox. Jira status transitions use a separate action
and were not measured in this field-edit fixture.

Ignored opt-in tests, `opt_in_real_github_mutation_latency`,
`opt_in_real_jira_mutation_latency`, and `opt_in_real_gitlab_mutation_latency`, perform `HOTSHEET_BENCH_SAMPLES` (default 3)
serial same-title edits against one designated issue and print per-phase median/p90.
All require `HOTSHEET_REAL_PROVIDER_BENCH=1`. GitHub also needs
`HOTSHEET_BENCH_GITHUB_REPOSITORY`, `HOTSHEET_BENCH_GITHUB_ISSUE`, and
`HOTSHEET_BENCH_GITHUB_TOKEN`; Jira uses the `HOTSHEET_JIRA_LIVE_*` settings plus
`HOTSHEET_BENCH_JIRA_ISSUE` (designated issues `HS2T-1`..`HS2T-3`, see
[12](12-code-organization-and-testing.md)); GitLab uses the `HOTSHEET_GITLAB_LIVE_*`
settings plus `HOTSHEET_BENCH_GITLAB_ISSUE` (designated issue `#1` in the throwaway
testing project, labeled `hs2-benchmark`). Run them only against benchmark issues.

Live measurement (HS2-EQMB0Y, 2026-10-14, one developer machine, 20 serial edits each;
GitHub on a throwaway issue in the testing ticket repository, Jira Cloud on `HS2T-1`,
gitlab.com on benchmark issue `#1`):

| Provider | Operation       |   n |    Median |       p90 | Controlled fake p50 |
| :------- | :-------------- | --: | --------: | --------: | ------------------: |
| GitHub   | Read            |  20 |  651.1 ms |  708.8 ms |              3.2 ms |
| GitHub   | Write (PATCH)   |  20 | 1206.7 ms | 1689.2 ms |              4.4 ms |
| GitHub   | Ack (decode)    |  20 |    0.1 ms |    0.1 ms |     response decode |
| GitHub   | End-to-end edit |  20 | 1885.8 ms | 2356.8 ms |              7.5 ms |
| Jira     | Read            |  20 |  308.1 ms |  419.7 ms |              3.2 ms |
| Jira     | Write (PUT)     |  20 |  442.4 ms |  519.6 ms |              4.6 ms |
| Jira     | Ack (readback)  |  20 |  571.1 ms |  712.6 ms |              6.5 ms |
| Jira     | End-to-end edit |  20 | 1308.5 ms | 1639.7 ms |             14.3 ms |
| GitLab   | Read            |  20 |  690.7 ms |  789.7 ms |              3.2 ms |
| GitLab   | Write (PUT)     |  20 |  668.5 ms |  998.3 ms |              4.6 ms |
| GitLab   | Ack (decode)    |  20 |    0.1 ms |    0.1 ms |              0.1 ms |
| GitLab   | End-to-end edit |  20 | 1355.4 ms | 1722.3 ms |              7.8 ms |

Real round trips are roughly 100-250x the controlled fakes, so a serial 20-ticket
field edit costs about 26 s on Jira and 38 s on GitHub, and 100 tickets several
minutes. That confirms the prediction that multi-ticket provider edits need
write-behind, but reverses the expected ordering: GitHub, not Jira, was the slowest
single edit in this sample because its PATCH dominated, despite Jira's extra
acknowledgement readback. GitLab (median 1.36 s) lands close to Jira: its read is the
slowest of the three, but its PUT is about half of GitHub's PATCH and it needs no
readback. No rate limit was hit at this volume on any provider.

### Phase 2 durable Jira admission (HS2-056R8P)

An explicit server flag, `HOTSHEET_JIRA_WRITE_BEHIND=1`, opens a separate Jira
field-edit route. It stores the operation ID, ticket base snapshot and concurrency
token, patch, and per-ticket sequence in `${HOTSHEET_HOME}/outbox/<store-id>.sqlite`.
SQLite WAL with full synchronous commits makes batch admission atomic and replayable
after restart. The initial queue limit is 1,000 unconfirmed operations; a full queue
returns HTTP 429. Credentials are never stored in this database.

Only title, details, category, priority, and tags can enter this queue. The 202
response and read DTOs identify provisional tickets with `pending_operation_ids`.
The direct provider and checkout full/list/search paths apply pending operations
before search, sorting, and cursor selection. Summary counts do not change for
these fields. A pending read uses a complete native Jira list to preserve search
and order; this opt-in path's full-list cost must be measured before broader
rollout. Native PATCH routes retain their existing
synchronous behavior. A connection without a durable outbox refuses the queued
batch with 409 and the typed `code: "write_behind_unavailable"`; clients take the
synchronous path only on that code, never on the message, and treat every other
409 as a refusal (HS2-DEVEYE). [Phase 3](#phase-3-jira-dispatch-and-pending-controls-hs2-ysf8tv)
ships dispatch, confirmation, conflict handling, retry and attention states, events,
and the pending-state UI for these opt-in Jira field edits.

The standalone server can source Jira detail and bounded list reads from its
exact-approved installed package when that package declares write-behind
(HS2-5P32MR). The host still owns the outbox, pending operation IDs, and projected
ticket. Older packages use the native provider for those reads.

The pending overlay's paged read now walks 100-issue native pages and retains only
the best `limit + 1` projected candidates plus pending operations (HS2-93Y887).
It applies pending edits before search, sort, and keyset comparison, including a
pending ticket omitted from a stale native page. A read over more than 100,000
native issues fails explicitly instead of allocating an unbounded ticket list.
Unpaged reads still return all matching tickets. They now filter each 100-issue
native page after applying pending edits, so a selective query retains only its
matching output rows rather than materializing every issue at once (HS2-E7GMSR).

**Native JQL pushdown (HS2-5XXM4P).** The Jira adapter now pushes superset-safe
predicates into JQL: status (status-category ids `3` done, `4` in progress, neither
for Not Started), `closed`/`open_only`, and each tag as `labels = "…"`. The exact
client-side filter still runs, so a pushed clause can only drop issues that could
never match. Text, category, priority, assignee, and created/updated-before bounds
stay client-side: JQL stemming, unknown-value errors, unmapped priority names, and
user-timezone dates could otherwise drop real matches.

With pending edits, the overlay no longer scans the whole project. An issue without
pending edits is judged by remote state alone, so the native (pushed-down) query
decides it exactly as the no-pending path does. Pending issues are removed from the
native result, re-read individually (falling back to the durable admission
snapshot), projected, filtered, and merged. Keyset pages request
`limit + pending + 1` native rows so dropping pending rows cannot hide the next
page. Above 50 pending issues one bounded full scan is cheaper than per-issue reads
and the earlier scan path is used.

| Read (fake Jira, 10,000 issues, 100 labeled, 3 pending tag edits) | Search pages | Issue GETs |
| ----------------------------------------------------------------- | ------------ | ---------- |
| Before: pending overlay, any filter                               | 100          | 0          |
| After: unpaged `tags=[hot]`                                       | 1            | 3          |
| After: all six 20-row keyset pages for `tags=[hot]`               | ≤ 12 total   | 3 per page |

Unfiltered reads and text/title-sorted reads still page the matching set (the
whole project when nothing is pushable). A 100,000-issue project with a pushable
filter matching 1% now needs about 10 pages instead of 1,000. Live Jira validation
uses 2,000 seeded `[HS2 benchmark]` issues in the `HS2T` test project (label
`hs2-benchmark` + `hs2-bench-scale`; every 100th also `hs2-bench-hot`); the free
site cannot practically hold 100,000 issues, so larger sizes are extrapolated from
page counts. Run `jira_live_pushdown_profile` (ignored, `HOTSHEET_JIRA_LIVE_*` plus
`HOTSHEET_JIRA_LIVE_PROFILE_LABEL=hs2-bench-hot`).

Live result on the `HS2T` site (2026-10-15, 2,003 issues, one run):

| Read (live Jira Cloud)             | Rows | Search requests | Elapsed |
| ---------------------------------- | ---: | --------------: | ------: |
| Full project (nothing pushable)    | 2003 |              21 |  9.84 s |
| `tags=[hs2-bench-hot]` pushed down |   20 |               1 |  0.46 s |
| Label plus open-only, pushed down  |   20 |               1 |  0.37 s |

A pushable 1% filter therefore costs one search request instead of one per
100 issues, about 21x faster at this size; at 100,000 issues the full read
extrapolates to about 1,000 requests and 8 minutes.

Opt-in synthetic Jira transport profile, 50-row title-sorted page, one pending
title edit, separate processes per sample. Times exclude real network latency;
peak RSS includes the Rust test harness and adapter. The transport returned 100
issues per page, so request counts are the same in both modes.

|  Issues | Native pages | Full-list elapsed | Full-list peak RSS | Bounded elapsed | Bounded peak RSS |
| ------: | -----------: | ----------------: | -----------------: | --------------: | ---------------: |
|   1,000 |           10 |             38 ms |           19.6 MiB |           37 ms |         17.0 MiB |
|  10,000 |          100 |            364 ms |           43.3 MiB |          366 ms |         17.3 MiB |
| 100,000 |        1,000 |          3,607 ms |          262.2 MiB |        3,597 ms |         17.3 MiB |

### Phase 3 Jira dispatch and pending controls (HS2-YSF8TV)

When the same flag is set, the server starts a dispatch loop. It has no fixed
interval (HS2-SDDD2A): a new admission, manual retry or discard wakes it, and
otherwise it sleeps until the outbox's earliest retry time or `sending` lease expiry,
or indefinitely while nothing can be claimed. A failed pass backs off from 2 s to
about a minute. Each pass counts as background work in `/lifecycle/restart`
quiescence, no pass starts while a restart or compaction check holds admission
closed, and the loop ends as soon as the server starts stopping. Each pass
claims at most four ready operations, only the oldest unconfirmed operation for a
ticket. Claims and states are persisted in the outbox; a `sending` operation returns
to the queue for readback before any new write. A Jira rate limit defers its connection
until `Retry-After` or a conservative fallback, while transient errors use bounded
backoff and enter attention after eight attempts. A manual retry opens another
eight-attempt window. Authentication, missing tickets, and unsupported writes
require attention.

The worker reads Jira before writing. A field edit already present is confirmed
without another PUT, including after a timed-out success. Otherwise, it rebases
the patch onto the fresh token. The local value wins for the five admitted fields;
overwritten remote values are retained for review. A provider acknowledgement
that does not contain the edit enters `needs_attention`. Unsupported status,
claim, dependency, note, and attachment operations still use their synchronous
paths and never enter this queue.

#### Dispatch leases (HS2-NJQVQF)

Any process may open the same outbox, and each open is a potential dispatcher with
a random id (process id plus ULID). A claim records that id and a ten-minute
wall-clock lease on the row (`dispatcher_id`, `lease_expires_at`). Opening the
outbox and every dispatch pass return a `sending` row to the queue only when its
lease has expired, so an overlapping server start or stop never re-sends another
live dispatcher's write. The dispatcher renews its lease immediately before the
Jira PUT and skips the write when the renewal fails. Confirm, defer, attention,
and conflict transitions are fenced on the holder's id, so a stalled dispatcher
whose row was taken over cannot settle the new owner's attempt.
When such a stalled dispatcher's provider call then fails, its fenced defer or
attention transition misses, and the dispatcher yields the row quietly: no
dispatch-pass error, no warning, and no change to the new owner's row
(HS2-N1987W).

A graceful stop releases the rows that instance still holds when the outbox is
dropped. The server shares one outbox through an `Arc` that each in-flight
dispatch clones, so this happens only after sends finish. A crash releases nothing;
another dispatcher recovers the row after the lease expires and reads Jira before
any write. Outbox files written before leases gain the two nullable columns on
open; a `sending` row without a lease counts as expired, which preserves the
earlier restart recovery. An older binary ignores the lease columns, so a
mixed-version overlap retains the old requeue behavior.

The operation-status route lists recent results and supports retry from attention
and discard while no write is in flight. Discard reads Jira after any attempted
send: an already applied edit is marked confirmed; otherwise local projection is
removed. A never-sent edit can be discarded while Jira is offline. The web
client submits eligible single and homogeneous batch Jira field edits with stable
operation IDs, keeps the provisional ticket visible, and shows pending counts and
states in ticket rows and the inspector. The inspector offers retry and discard
when those transitions are available. `hotsheet-cli provider-outbox` and the
`hotsheet_provider_outbox` MCP tool call the same routes on the running host for
headless recovery (HS2-FGM2K4). Retry and discard are idempotent for every caller:
retrying an operation that is already pending or confirmed, or discarding one that is
already discarded or confirmed, returns its unchanged status without a Jira request.
Retrying a discarded operation is refused, so a withdrawn edit is never resent. A
server without the outbox refuses all three routes with `write_behind_unavailable`. Other providers and non-field Jira edits
remain synchronous.

### Settled outbox retention (HS2-X5AJ7M)

Confirmed and discarded operations keep their full snapshots and exact retry
responses for 30 days. After that, the outbox replaces ticket, patch, error, and
conflict payloads with a compact row retaining the operation ID, payload digest,
provider identity, and per-ticket sequence. A late reuse of a compacted operation
ID receives a conflict, whether the caller resends the original intent or changes
it; the payload digest distinguishes those cases when the original base snapshot
is available. Neither can create another Jira write. Pending operations are never
compacted. Compacted rows leave recent-status and operation-detail responses; their
IDs remain reserved for admission. Legacy settled rows begin the
30-day window on the first upgraded open because their original settlement time
was not recorded. Compaction runs on startup and admission; SQLite can reuse the
released pages, though the database file need not shrink immediately.

### Bounded retry fence (HS2-QZ46NP, HS2-QA1VEF)

The current API accepts opaque caller-generated operation IDs. Once a settled
row for such an ID is deleted, an arbitrarily late retry is indistinguishable
from a new edit. A finite cache, digest, or Bloom filter cannot give an exact
rejection proof for every old opaque ID. The outbox therefore must retain
legacy ID rows while new legacy admissions remain possible.

The v2 admission contract uses `v2:<13-digit Unix milliseconds>:<random id>`,
generated once per edit and reused for every retry. The server validates the
format and rejects IDs more than five minutes in the future,
and persists a monotonic minimum admissible ID timestamp in the same SQLite
database. Admission looks up the exact ID first so queued and recent operations
can return their existing result. An unknown ID older than the floor receives
an expired-operation conflict, regardless of whether it was ever admitted.
The floor advances transactionally and never retreats on restart or wall-clock
rollback. An unknown stale ID is deliberately rejected even if its first
request arrived only after the floor passed it.
The web client must distinguish this terminal expiry from a transient failure
and generate a fresh ID only for a genuinely new user edit, never an automatic
retry of the expired intent.

After the 30-day exact-response window, settled v2 rows below the floor are
deleted. Queued rows stay until settled even if their ID ages past the
floor; exact-ID lookup still finds them. A per-connection, per-native-ID
sequence high-water mark prevents sequence reuse after deletion. This leaves
metadata proportional to pending and
recent edits plus the number of edited provider tickets, rather than all
historical edits. Each row records the admission version, so an older opaque
ID that happens to begin with `v2:` still follows the legacy cutoff. The
existing terminal-state/settled-time index supports
cleanup; SQLite can reuse freed pages. Restart tests cover the durable floor
and sequence record.

Migration uses a deliberate legacy admission cutoff: while an old client may
submit a previously unseen opaque ID, its rows still need a permanent fence.
The cutoff is persisted as 30 days after the database first opens on this
version. At cutoff, _all_ unknown legacy IDs are rejected; settled legacy
rows can then age out after their 30-day response window. Exact lookup for
pending and recent legacy IDs continues during and after the transition. The
web client now emits v2 IDs. The server never turns an opaque retry into a
fresh v2 operation.

Verification walks a repeated/reordered batch, a lost response followed
by a retry before and after pruning, a pending ID older than the floor, a
future-dated ID, clock rollback, restart, and a mixed legacy/v2 store. The
HTTP test must prove that a pruned retry does not cause a second Jira write.
